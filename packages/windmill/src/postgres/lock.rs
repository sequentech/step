// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::pg_lock::PgLock;
pub use crate::types::hasura_types::*;
use anyhow::{anyhow, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::Transaction;
use std::fmt;
use tokio_postgres::row::Row;
use tracing::{event, instrument, Level};

impl TryFrom<Row> for PgLock {
    type Error = anyhow::Error;
    fn try_from(item: Row) -> Result<Self> {
        Ok(PgLock {
            key: item.get("key"),
            value: item.get("value"),
            expiry_date: item.get("expiry_date"),
        })
    }
}

/// What [`upsert_lock`] fails with when another holder has the lock and it
/// has not expired.
pub const LOCK_HELD: &str = "Couldn't upsert lock";

/// Another holder has the lock and it has not expired. When several tasks
/// race for the same lock this is the expected outcome for all but one, not
/// a failure of the lock.
#[derive(Debug)]
pub struct LockHeldError;

impl fmt::Display for LockHeldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(LOCK_HELD)
    }
}

impl std::error::Error for LockHeldError {}

/// Whether taking a lock failed only because another holder has it.
pub fn is_lock_held(err: &anyhow::Error) -> bool {
    err.downcast_ref::<LockHeldError>().is_some()
}

/// Logs a failure to take a lock: at DEBUG when another holder has it, which
/// its caller reports in its own terms, and at ERROR otherwise.
pub fn log_lock_failure(err: &anyhow::Error) {
    if is_lock_held(err) {
        event!(Level::DEBUG, error = %err);
    } else {
        event!(Level::ERROR, error = %err);
    }
}

#[instrument(skip(hasura_transaction))]
pub async fn upsert_lock(
    hasura_transaction: &Transaction<'_>,
    key: &str,
    value: &str,
    expiry_date: DateTime<Local>,
) -> Result<PgLock> {
    let result = try_upsert_lock(hasura_transaction, key, value, expiry_date).await;
    if let Err(err) = &result {
        log_lock_failure(err);
    }
    result
}

async fn try_upsert_lock(
    hasura_transaction: &Transaction<'_>,
    key: &str,
    value: &str,
    expiry_date: DateTime<Local>,
) -> Result<PgLock> {
    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.lock (
                        key,
                        value,
                        expiry_date,
                        last_updated_at
                    )
                VALUES
                    ($1, $2, $3, now())
                ON CONFLICT (key) DO UPDATE
                SET
                    value = EXCLUDED.value,
                    expiry_date = EXCLUDED.expiry_date,
                    last_updated_at = now()
                WHERE
                    sequent_backend.lock.expiry_date < now() OR
                    sequent_backend.lock.value = EXCLUDED.value
                RETURNING
                    key, value, expiry_date, last_updated_at;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[&key.to_string(), &value.to_string(), &expiry_date],
        )
        .await
        .map_err(|err| anyhow!("Error running query: {}", err))?;

    if 1 == rows.len() {
        let mut locks = rows
            .into_iter()
            .map(|row| -> Result<PgLock> { row.try_into() })
            .collect::<Result<Vec<PgLock>>>()?;
        Ok(locks.remove(0))
    } else {
        Err(LockHeldError.into())
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn delete_lock(
    hasura_transaction: &Transaction<'_>,
    key: &str,
    value: &str,
) -> Result<()> {
    let statement = hasura_transaction
        .prepare(
            r#"
                DELETE FROM
                    sequent_backend.lock
                WHERE
                    key = $1 AND
                    value = $2
                RETURNING key;
            "#,
        )
        .await?;

    let _rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&key.to_string(), &value.to_string()])
        .await
        .map_err(|err| anyhow!("Error running query: {}", err))?;

    Ok(())
}

/// Extends the expiry of `key` only while `value` holds it. Unlike
/// `upsert_lock` it never re-creates a lock that was released or taken over,
/// so a holder that lost its lock finds out instead of stealing it back.
/// Returns whether the lock was still held.
#[instrument(skip(hasura_transaction), err)]
pub async fn renew_lock(
    hasura_transaction: &Transaction<'_>,
    key: &str,
    value: &str,
    expiry_date: DateTime<Local>,
) -> Result<bool> {
    let changed = hasura_transaction
        .execute(
            r#"
                UPDATE
                    sequent_backend.lock
                SET
                    expiry_date = $3,
                    last_updated_at = now()
                WHERE
                    key = $1 AND
                    value = $2;
            "#,
            &[&key.to_string(), &value.to_string(), &expiry_date],
        )
        .await
        .map_err(|err| anyhow!("Error running query: {}", err))?;

    Ok(changed == 1)
}

/// Row-locks `key` in `hasura_transaction` if `value` still holds it, and
/// returns whether it does. While the transaction lasts, `upsert_lock` from
/// another holder waits, so the lock cannot be taken over before it commits.
/// An expired lock that nobody took over still counts as held.
#[instrument(skip(hasura_transaction), err)]
pub async fn lock_if_held(
    hasura_transaction: &Transaction<'_>,
    key: &str,
    value: &str,
) -> Result<bool> {
    let row = hasura_transaction
        .query_opt(
            r#"
                SELECT key FROM sequent_backend.lock
                WHERE key = $1 AND value = $2
                FOR UPDATE;
            "#,
            &[&key.to_string(), &value.to_string()],
        )
        .await
        .map_err(|err| anyhow!("Error running query: {}", err))?;

    Ok(row.is_some())
}

/// These run against the PostgreSQL server named by `HASURA_DB__*` and
/// create `sequent_backend.lock` there if it is missing.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::database::hasura_test_pool;
    use ::uuid::Uuid;
    use chrono::Duration;
    use deadpool_postgres::Pool;
    use sequent_core::services::date::ISO8601;
    use std::sync::{Arc, Mutex};
    use tokio::sync::OnceCell;
    use tracing::{Event, Level, Subscriber};
    use tracing_subscriber::layer::{Context as LayerContext, SubscriberExt};
    use tracing_subscriber::Layer;

    /// The levels of the events logged while `f` runs.
    fn logged_levels(f: impl FnOnce()) -> Vec<Level> {
        struct Levels(Arc<Mutex<Vec<Level>>>);
        impl<S: Subscriber> Layer<S> for Levels {
            fn on_event(&self, event: &Event<'_>, _: LayerContext<'_, S>) {
                self.0.lock().unwrap().push(*event.metadata().level());
            }
        }
        let levels = Arc::new(Mutex::new(vec![]));
        let subscriber = tracing_subscriber::registry().with(Levels(Arc::clone(&levels)));
        tracing::subscriber::with_default(subscriber, f);
        let levels = levels.lock().unwrap().clone();
        levels
    }

    /// A lock held by another holder is the expected outcome of a race, logged
    /// below ERROR; any other failure to take a lock stays at ERROR. The error
    /// itself, and its message, are what they were.
    #[test]
    fn a_lock_held_elsewhere_is_not_logged_as_an_error() {
        let held: anyhow::Error = LockHeldError.into();
        assert!(is_lock_held(&held));
        assert_eq!(held.to_string(), LOCK_HELD);
        assert_eq!(
            logged_levels(|| log_lock_failure(&held)),
            vec![Level::DEBUG]
        );

        let failed = anyhow!("Error running query: connection closed");
        assert!(!is_lock_held(&failed));
        assert_eq!(
            logged_levels(|| log_lock_failure(&failed)),
            vec![Level::ERROR]
        );
        // with context added by a caller, still told apart
        let held_with_context = anyhow::Error::from(LockHeldError).context("acquiring");
        assert!(is_lock_held(&held_with_context));
    }

    async fn pool() -> &'static Pool {
        static POOL: OnceCell<Pool> = OnceCell::const_new();
        POOL.get_or_init(|| async {
            let pool = hasura_test_pool();
            pool.get()
                .await
                .unwrap()
                .batch_execute(
                    "CREATE SCHEMA IF NOT EXISTS sequent_backend;
                     CREATE TABLE IF NOT EXISTS sequent_backend.lock (
                         key text PRIMARY KEY,
                         value text NOT NULL,
                         expiry_date timestamptz,
                         last_updated_at timestamptz
                     );",
                )
                .await
                .unwrap();
            pool
        })
        .await
    }

    async fn acquire(key: &str, value: &str, seconds: i64) -> Result<PgLock> {
        let mut client = pool().await.get().await?;
        let tx = client.transaction().await?;
        let lock =
            upsert_lock(&tx, key, value, ISO8601::now() + Duration::seconds(seconds)).await?;
        tx.commit().await?;
        Ok(lock)
    }

    async fn renew(key: &str, value: &str) -> bool {
        let mut client = pool().await.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let held = renew_lock(&tx, key, value, ISO8601::now() + Duration::seconds(120))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        held
    }

    async fn held(key: &str, value: &str) -> bool {
        let mut client = pool().await.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        lock_if_held(&tx, key, value).await.unwrap()
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn concurrent_acquires_of_a_free_lock_have_one_winner() {
        let key = format!("test-{}", Uuid::new_v4());
        let attempts = (0..8).map(|_| {
            let key = key.clone();
            tokio::spawn(async move { acquire(&key, &Uuid::new_v4().to_string(), 120).await })
        });
        let results = futures::future::join_all(attempts).await;
        let winners = results
            .into_iter()
            .filter(|r| r.as_ref().unwrap().is_ok())
            .count();
        assert_eq!(winners, 1);
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn an_acquire_waiting_on_an_uncommitted_takeover_loses() {
        let key = format!("test-{}", Uuid::new_v4());
        acquire(&key, "dead-holder", -10).await.unwrap();

        let mut first_client = pool().await.get().await.unwrap();
        let first = first_client.transaction().await.unwrap();
        upsert_lock(
            &first,
            &key,
            "first",
            ISO8601::now() + Duration::seconds(120),
        )
        .await
        .unwrap();
        let second_key = key.clone();
        let second = tokio::spawn(async move { acquire(&second_key, "second", 120).await });
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(!second.is_finished(), "the second acquire waits on the row");
        first.commit().await.unwrap();

        assert!(second.await.unwrap().is_err());
        assert!(held(&key, "first").await);
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_live_lock_is_not_taken_over_and_its_holder_renews_it() {
        let key = format!("test-{}", Uuid::new_v4());
        acquire(&key, "holder", 120).await.unwrap();
        assert!(acquire(&key, "other", 120).await.is_err());
        assert!(renew(&key, "holder").await);
        assert!(held(&key, "holder").await);
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn an_expired_lock_is_taken_over_and_the_old_holder_notices() {
        let key = format!("test-{}", Uuid::new_v4());
        acquire(&key, "old", -10).await.unwrap();
        // Expired but not taken over: still the old holder's.
        assert!(held(&key, "old").await);

        acquire(&key, "new", 120).await.unwrap();

        assert!(!renew(&key, "old").await, "renewal must not steal it back");
        assert!(!held(&key, "old").await);
        let mut client = pool().await.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        delete_lock(&tx, &key, "old").await.unwrap();
        tx.commit().await.unwrap();
        assert!(held(&key, "new").await, "the old holder's release keeps it");
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_released_lock_is_not_renewed_back() {
        let key = format!("test-{}", Uuid::new_v4());
        acquire(&key, "holder", 120).await.unwrap();
        let mut client = pool().await.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        delete_lock(&tx, &key, "holder").await.unwrap();
        tx.commit().await.unwrap();
        assert!(!renew(&key, "holder").await);
        assert!(acquire(&key, "next", 120).await.is_ok());
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_holder_that_checked_its_lock_blocks_a_takeover_until_it_commits() {
        let key = format!("test-{}", Uuid::new_v4());
        acquire(&key, "holder", -10).await.unwrap();

        let mut client = pool().await.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        assert!(lock_if_held(&tx, &key, "holder").await.unwrap());
        let other_key = key.clone();
        let other = tokio::spawn(async move { acquire(&other_key, "other", 120).await });
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(!other.is_finished(), "the takeover waits for the holder");
        tx.commit().await.unwrap();

        // The holder's commit ends its use; the expired lock can now move on.
        assert!(other.await.unwrap().is_ok());
    }
}
