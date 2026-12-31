// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::database::get_hasura_pool;
use crate::postgres::lock;
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Duration, Local};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::services::connection;
use sequent_core::services::date::ISO8601;
use tokio_postgres::row::Row;
use tracing::{instrument, warn};

#[derive(Debug, Clone)]
pub struct PgLock {
    pub key: String,
    pub value: String,
    pub expiry_date: Option<DateTime<Local>>,
}

impl PgLock {
    #[instrument(skip(self), err)]
    pub async fn update_expiry(&self) -> Result<()> {
        self.update_expiry_for(120).await
    }

    /// Extends the lock's expiry to `seconds` from now. Long-running holders
    /// (e.g. the Datafix processing task) renew with a longer window than the
    /// default heartbeat so the lock survives a slow external call.
    #[instrument(skip(self), err)]
    pub async fn update_expiry_for(&self, seconds: i64) -> Result<()> {
        let mut hasura_db_client: DbClient = get_hasura_pool()
            .await
            .get()
            .await
            .with_context(|| "Error acquiring hasura connection pool")?;
        let hasura_transaction = hasura_db_client
            .transaction()
            .await
            .with_context(|| "Error acquiring hasura transaction")?;
        let new_expiry_date: DateTime<Local> = ISO8601::now() + Duration::seconds(seconds);
        lock::upsert_lock(
            &hasura_transaction,
            self.key.as_str(),
            self.value.as_str(),
            new_expiry_date,
        )
        .await?;
        hasura_transaction
            .commit()
            .await
            .with_context(|| "error comitting transaction")?;
        Ok(())
    }

    /// Fails with [`lock::LockHeldError`] when another holder has the lock,
    /// which is logged at DEBUG; any other failure is logged at ERROR.
    #[instrument(skip_all, fields(key = %key, value = %value))]
    pub async fn acquire(
        key: String,
        value: String,
        expiry_date: DateTime<Local>,
    ) -> Result<PgLock> {
        let result = Self::try_acquire(key, value, expiry_date).await;
        if let Err(err) = &result {
            lock::log_lock_failure(err);
        }
        result
    }

    async fn try_acquire(
        key: String,
        value: String,
        expiry_date: DateTime<Local>,
    ) -> Result<PgLock> {
        let mut hasura_db_client: DbClient = get_hasura_pool()
            .await
            .get()
            .await
            .with_context(|| "Error acquiring hasura connection pool")?;
        let hasura_transaction = hasura_db_client
            .transaction()
            .await
            .with_context(|| "Error acquiring hasura transaction")?;
        let lock = lock::upsert_lock(
            &hasura_transaction,
            key.as_str(),
            value.as_str(),
            expiry_date,
        )
        .await?;
        hasura_transaction
            .commit()
            .await
            .with_context(|| "error comitting transaction")?;

        Ok(lock)
    }

    /// Extends the expiry only while this holder still owns the lock; never
    /// re-creates a lock that was released or taken over. Returns whether it
    /// was still held.
    async fn renew_on_lease_pool(&self, seconds: i64) -> Result<bool> {
        let pool = lease_pool().await?;
        let mut hasura_db_client: DbClient = pool
            .get()
            .await
            .with_context(|| "Error acquiring hasura connection pool")?;
        let hasura_transaction = hasura_db_client
            .transaction()
            .await
            .with_context(|| "Error acquiring hasura transaction")?;
        let new_expiry_date: DateTime<Local> = ISO8601::now() + Duration::seconds(seconds);
        let held = lock::renew_lock(
            &hasura_transaction,
            self.key.as_str(),
            self.value.as_str(),
            new_expiry_date,
        )
        .await?;
        hasura_transaction
            .commit()
            .await
            .with_context(|| "error comitting transaction")?;
        Ok(held)
    }

    /// Fails unless this holder still owns the lock, and row-locks it in
    /// `hasura_transaction` so nobody can take it over before that
    /// transaction ends. Call it before committing the work the lock guards.
    #[instrument(skip(hasura_transaction), err)]
    pub async fn ensure_held(&self, hasura_transaction: &Transaction<'_>) -> Result<()> {
        if lock::lock_if_held(hasura_transaction, &self.key, &self.value).await? {
            Ok(())
        } else {
            Err(anyhow!(
                "Lock {} is no longer held by this task; another run took it over",
                self.key
            ))
        }
    }

    #[instrument(err)]
    pub async fn release(self) -> Result<()> {
        let mut hasura_db_client: DbClient = get_hasura_pool()
            .await
            .get()
            .await
            .with_context(|| "Error acquiring hasura connection pool")?;
        let hasura_transaction = hasura_db_client
            .transaction()
            .await
            .with_context(|| "Error acquiring hasura transaction")?;
        lock::delete_lock(&hasura_transaction, self.key.as_str(), self.value.as_str()).await?;
        hasura_transaction
            .commit()
            .await
            .with_context(|| "error comitting transaction")
    }
}

/// What one renewal attempt of a held lock found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewalResult {
    /// The row still had this holder's value and its expiry was extended.
    Renewed,
    /// The row is gone or holds another value: another holder took it over.
    NotHeld,
    /// The renewal could not run (for example the database was unreachable).
    Failed,
}

/// What a [`LeaseKeeper`] does after a renewal attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeartbeatAction {
    /// Keep renewing; `last_renewal` is when the lock was last known held.
    Continue { last_renewal: std::time::Instant },
    /// Ownership is lost or can no longer be vouched for: stop the work.
    Lost,
}

/// Decides whether a lock holder can keep working after a renewal attempt.
/// A renewal that fails for a transient reason is retried until `ttl` has
/// passed since the last successful one: after that the lock may have
/// expired and been taken over, so the holder must assume it is lost.
pub fn heartbeat_action(
    result: RenewalResult,
    last_renewal: std::time::Instant,
    now: std::time::Instant,
    ttl: std::time::Duration,
) -> HeartbeatAction {
    match result {
        RenewalResult::Renewed => HeartbeatAction::Continue { last_renewal: now },
        RenewalResult::NotHeld => HeartbeatAction::Lost,
        RenewalResult::Failed if now.saturating_duration_since(last_renewal) >= ttl => {
            HeartbeatAction::Lost
        }
        RenewalResult::Failed => HeartbeatAction::Continue { last_renewal },
    }
}

/// How a task run under [`run_while_held`] ended.
#[derive(Debug)]
pub enum LeaseOutcome<T> {
    Finished(T),
    /// The lock was lost; the task was cancelled and has been dropped, and
    /// with it the temporary files and directories it owned. Work it left on a
    /// blocking thread goes on until it ends, and has to own what it writes.
    Lost,
}

/// Awaits `task` while `lost` stays `false`. When `lost` turns `true`, the
/// task is aborted and awaited, so no copy of it keeps running (a dropped
/// `JoinHandle` does not stop a spawned task).
pub async fn run_while_held<T: Send + 'static>(
    mut task: tokio::task::JoinHandle<T>,
    mut lost: tokio::sync::watch::Receiver<bool>,
) -> std::result::Result<LeaseOutcome<T>, tokio::task::JoinError> {
    loop {
        if *lost.borrow_and_update() {
            task.abort();
            // Wait until the task is dropped, so its temporary files are gone
            // before the caller lets another run start.
            let _ = (&mut task).await;
            return Ok(LeaseOutcome::Lost);
        }
        tokio::select! {
            result = &mut task => return result.map(LeaseOutcome::Finished),
            changed = lost.changed() => {
                if changed.is_err() {
                    // The keeper stopped without reporting a loss.
                    return (&mut task).await.map(LeaseOutcome::Finished);
                }
            }
        }
    }
}

/// Default lifetime of a lock kept by a [`LeaseKeeper`], in seconds.
pub const DEFAULT_LEASE_SECONDS: i64 = 120;

/// A runtime of its own for lock renewals. Long synchronous work on the
/// worker runtime (archive extraction, report rendering, board verification)
/// can stall every worker thread; renewals scheduled there then stop, the
/// lock expires while its holder is still working, and a second run of the
/// same task takes it over. Renewals here, with database connections driven
/// by this runtime, keep going whatever the worker runtime is doing.
fn lease_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("pg-lock-lease")
            .enable_all()
            .build()
            .expect("failed to build the lock lease runtime")
    })
}

/// A pool whose connections are created, and so driven, on
/// [`lease_runtime`]. Only use it from tasks running there.
async fn lease_pool() -> Result<std::sync::Arc<deadpool_postgres::Pool>> {
    static POOL: tokio::sync::OnceCell<std::sync::Arc<deadpool_postgres::Pool>> =
        tokio::sync::OnceCell::const_new();
    POOL.get_or_try_init(crate::services::database::generate_hasura_pool)
        .await
        .cloned()
}

/// Renews a [`PgLock`] in the background until dropped, and reports through
/// [`LeaseKeeper::lost`] when the lock was taken over or can no longer be
/// renewed. Run the guarded work with [`run_while_held`].
pub struct LeaseKeeper {
    lost: tokio::sync::watch::Receiver<bool>,
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl LeaseKeeper {
    /// Starts renewing `lock` for `seconds` at a quarter of that interval.
    pub fn start(lock: &PgLock, seconds: i64) -> LeaseKeeper {
        let (lost_tx, lost_rx) = tokio::sync::watch::channel(false);
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
        let lock = lock.clone();
        let ttl = std::time::Duration::from_secs(seconds.max(1) as u64);
        let interval = ttl / 4;
        lease_runtime().spawn(async move {
            let mut last_renewal = std::time::Instant::now();
            loop {
                tokio::select! {
                    // Resolves when the keeper is dropped.
                    _ = &mut stop_rx => break,
                    _ = tokio::time::sleep(interval) => {}
                }
                let result =
                    match tokio::time::timeout(interval, lock.renew_on_lease_pool(seconds)).await {
                        Ok(Ok(true)) => RenewalResult::Renewed,
                        Ok(Ok(false)) => RenewalResult::NotHeld,
                        Ok(Err(err)) => {
                            warn!("Error renewing lock {}: {err:?}", lock.key);
                            RenewalResult::Failed
                        }
                        Err(_) => {
                            warn!("Timed out renewing lock {}", lock.key);
                            RenewalResult::Failed
                        }
                    };
                match heartbeat_action(result, last_renewal, std::time::Instant::now(), ttl) {
                    HeartbeatAction::Continue { last_renewal: at } => last_renewal = at,
                    HeartbeatAction::Lost => {
                        warn!("Lock {} lost ({result:?})", lock.key);
                        let _ = lost_tx.send(true);
                        break;
                    }
                }
            }
        });
        LeaseKeeper {
            lost: lost_rx,
            _stop: stop_tx,
        }
    }

    /// Turns `true` once the lock is lost.
    pub fn lost(&self) -> tokio::sync::watch::Receiver<bool> {
        self.lost.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration as StdDuration, Instant};

    const TTL: StdDuration = StdDuration::from_secs(120);

    #[test]
    fn a_renewal_keeps_the_lock_and_resets_the_clock() {
        let start = Instant::now();
        let now = start + StdDuration::from_secs(30);
        assert_eq!(
            heartbeat_action(RenewalResult::Renewed, start, now, TTL),
            HeartbeatAction::Continue { last_renewal: now }
        );
    }

    #[test]
    fn a_lock_taken_over_by_another_holder_is_lost_at_once() {
        let start = Instant::now();
        assert_eq!(
            heartbeat_action(RenewalResult::NotHeld, start, start, TTL),
            HeartbeatAction::Lost
        );
    }

    #[test]
    fn failed_renewals_are_retried_until_the_lock_could_have_expired() {
        let start = Instant::now();
        assert_eq!(
            heartbeat_action(
                RenewalResult::Failed,
                start,
                start + StdDuration::from_secs(90),
                TTL
            ),
            HeartbeatAction::Continue {
                last_renewal: start
            }
        );
        assert_eq!(
            heartbeat_action(RenewalResult::Failed, start, start + TTL, TTL),
            HeartbeatAction::Lost
        );
    }

    #[tokio::test]
    async fn a_task_that_finishes_returns_its_result() {
        let (_lost_tx, lost_rx) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(async { 42 });
        match run_while_held(task, lost_rx).await.unwrap() {
            LeaseOutcome::Finished(value) => assert_eq!(value, 42),
            LeaseOutcome::Lost => panic!("the lock was not lost"),
        }
    }

    #[tokio::test]
    async fn losing_the_lock_cancels_the_task_and_removes_its_temp_dir() {
        let (lost_tx, lost_rx) = tokio::sync::watch::channel(false);
        let (path_tx, path_rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("tally.tar"), b"data").unwrap();
            path_tx.send(dir.path().to_path_buf()).unwrap();
            // Work that would never end on its own.
            std::future::pending::<()>().await;
            drop(dir);
        });
        let path = path_rx.await.unwrap();
        assert!(path.exists());

        lost_tx.send(true).unwrap();
        let outcome =
            tokio::time::timeout(StdDuration::from_secs(5), run_while_held(task, lost_rx))
                .await
                .expect("run_while_held returns once the lock is lost")
                .unwrap();

        assert!(matches!(outcome, LeaseOutcome::Lost));
        assert!(!path.exists(), "the cancelled task's temp dir is removed");
    }

    #[tokio::test]
    async fn a_lost_signal_sent_before_waiting_is_not_missed() {
        let (lost_tx, lost_rx) = tokio::sync::watch::channel(false);
        lost_tx.send(true).unwrap();
        let task = tokio::spawn(std::future::pending::<()>());
        let outcome =
            tokio::time::timeout(StdDuration::from_secs(5), run_while_held(task, lost_rx))
                .await
                .unwrap()
                .unwrap();
        assert!(matches!(outcome, LeaseOutcome::Lost));
    }
}
