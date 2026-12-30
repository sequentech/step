// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! How much of a worker, of an endpoint and of the database the
//! notifications take.
//!
//! The broker does not limit it: with quorum queues the worker's
//! `--prefetch-count` is not in force, and the worker is given up to 2,000
//! tasks at once. An endpoint that accepts requests and does not answer
//! would get as many, and the tasks would take every connection of the
//! worker's pools to the database that votes are stored in.
//!
//! So a worker notifies up to [`SLOTS`] voters of a tenant at once, with up
//! to [`CONNECTIONS`] database connections for all of them. While the
//! endpoint is down it tries one voter at a time. The usernames that are not
//! in their tasks are read with connections of their own, before a slot is
//! taken: the other votes do not wait for the identity provider's database. A
//! voter who gets no slot is left to the review: their votes are pending, and
//! nothing was written on them.

use anyhow::{anyhow, Context, Result};
use dashmap::DashMap;
use deadpool_postgres::{Client, Pool};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::timeout;
use tracing::{info, warn};
use uuid::Uuid;

/// Voters of a tenant notified of at once: enough for 200 votes a second and
/// an endpoint that takes two seconds to answer.
const SLOTS: usize = 500;

/// Longest a task waits for a slot, so that the other tasks of the queue do
/// not wait for long behind a slow endpoint.
const SLOT_WAIT: Duration = Duration::from_secs(5);

/// Database connections the notifications of a worker hold at once: enough
/// for 500 notifications a second with a database one millisecond away.
pub(super) const CONNECTIONS: usize = 20;

/// Longest one of those connections is held: well below
/// [`CLAIM`](super::status::CLAIM), and much longer than a decision takes.
const DATABASE_TIMEOUT: Duration = Duration::from_secs(30);

/// Connections to the identity provider's database that the usernames of a
/// worker's tasks are read with at once: enough for the tasks a review sends.
const USERNAME_CONNECTIONS: usize = 5;

/// Longest a task waits for one of those, and holds it. While that database
/// does not answer, the tasks a review sends every second wait this long.
pub(super) const USERNAME_TIMEOUT: Duration = Duration::from_secs(2);

/// Failed requests in a row after which the endpoint is taken to be down.
pub(super) const FAILURE_LIMIT: usize = 20;

/// The slots of a tenant in this worker.
pub(crate) struct Slots {
    all: Arc<Semaphore>,
    /// The one slot there is while the endpoint is down.
    trial: Arc<Semaphore>,
    /// Failed requests since the last one that did not fail.
    failures: AtomicUsize,
}

impl Default for Slots {
    fn default() -> Self {
        Self {
            all: Arc::new(Semaphore::new(SLOTS)),
            trial: Arc::new(Semaphore::new(1)),
            failures: AtomicUsize::new(0),
        }
    }
}

impl Slots {
    pub(crate) fn of(tenant_id: &Uuid) -> Arc<Self> {
        static TENANTS: LazyLock<DashMap<Uuid, Arc<Slots>>> = LazyLock::new(DashMap::new);
        TENANTS.entry(*tenant_id).or_default().clone()
    }

    /// A slot, held until it is dropped, or nothing when none is free within
    /// [`SLOT_WAIT`]. The one there is while the endpoint is down is not
    /// waited for.
    pub(crate) async fn take(&self) -> Option<OwnedSemaphorePermit> {
        if self.is_up() {
            let slot = timeout(SLOT_WAIT, self.all.clone().acquire_owned())
                .await
                .ok()?
                .ok()?;
            if self.is_up() {
                return Some(slot);
            }
        }
        self.trial.clone().try_acquire_owned().ok()
    }

    /// Whether [`Self::take`] can give a slot: not while the endpoint is down
    /// and the one there is is taken.
    pub(crate) fn has_any(&self) -> bool {
        self.is_up() || self.trial.available_permits() > 0
    }

    pub(super) fn is_up(&self) -> bool {
        self.failures.load(Ordering::Relaxed) < FAILURE_LIMIT
    }

    /// A request got no answer, or one that asks for it to be repeated.
    pub(super) fn record_failure(&self) {
        if self.failures.fetch_add(1, Ordering::Relaxed) + 1 == FAILURE_LIMIT {
            warn!("The vote notification endpoint is down: trying one voter at a time");
        }
    }

    /// A notification was accepted, or refused for good.
    pub(super) fn record_success(&self) {
        if self.failures.swap(0, Ordering::Relaxed) >= FAILURE_LIMIT {
            info!("The vote notification endpoint is back");
        }
    }
}

/// Runs `work` with a connection of `pool`, one of the [`CONNECTIONS`]. None
/// is held during a request.
pub(crate) async fn with_connection<T>(
    pool: &Pool,
    work: impl AsyncFnOnce(&mut Client) -> Result<T>,
) -> Result<T> {
    static FREE: Semaphore = Semaphore::const_new(CONNECTIONS);
    let _share = FREE.acquire().await?;
    run_within(DATABASE_TIMEOUT, pool, work).await
}

/// Runs `work` with a connection of `pool`, the identity provider's, one of
/// the [`USERNAME_CONNECTIONS`].
pub(crate) async fn with_username_connection<T>(
    pool: &Pool,
    work: impl AsyncFnOnce(&mut Client) -> Result<T>,
) -> Result<T> {
    static FREE: Semaphore = Semaphore::const_new(USERNAME_CONNECTIONS);
    let _share = timeout(USERNAME_TIMEOUT, FREE.acquire())
        .await
        .context("No connection was free in time")??;
    run_within(USERNAME_TIMEOUT, pool, work).await
}

/// Runs `work` with a connection of `pool`. What takes longer than `limit` is
/// given up, and its connection closed: a database whose host is lost does
/// not close its connections, and a query on one of them can wait for hours.
async fn run_within<T>(
    limit: Duration,
    pool: &Pool,
    work: impl AsyncFnOnce(&mut Client) -> Result<T>,
) -> Result<T> {
    let mut client = None;
    let done = timeout(limit, async {
        let client = client.insert(pool.get().await.context("Error getting DB pool")?);
        work(client).await
    })
    .await;
    done.unwrap_or_else(|_| {
        drop(client.map(Client::take));
        Err(anyhow!("The database did not answer in {limit:?}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::vote_notifications::status::CLAIM;
    use crate::services::vote_notifications::test_fixture::silent_database;
    use tokio::time::{sleep, Instant};

    fn fail(slots: &Slots, times: usize) {
        for _ in 0..times {
            slots.record_failure();
        }
    }

    async fn take_all(slots: &Slots) -> Vec<OwnedSemaphorePermit> {
        let mut taken = Vec::new();
        for _ in 0..SLOTS {
            taken.push(slots.take().await.unwrap());
        }
        taken
    }

    #[tokio::test(start_paused = true)]
    async fn a_voter_waits_a_short_time_for_a_slot() {
        let slots = Slots::default();
        let mut taken = take_all(&slots).await;
        let start = Instant::now();
        assert!(slots.take().await.is_none());
        assert!(start.elapsed() >= SLOT_WAIT);

        let freed = async {
            sleep(SLOT_WAIT / 2).await;
            taken.pop();
        };
        let (slot, ()) = tokio::join!(slots.take(), freed);
        assert!(slot.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn one_voter_is_tried_at_a_time_while_the_endpoint_is_down() {
        let slots = Slots::default();
        fail(&slots, FAILURE_LIMIT - 1);
        let (first, second) = (slots.take().await, slots.take().await);
        assert!(first.is_some() && second.is_some());

        fail(&slots, 1);
        let start = Instant::now();
        let trial = slots.take().await;
        assert!(trial.is_some());
        assert!(slots.take().await.is_none());
        drop(trial);
        assert!(slots.take().await.is_some());
        assert_eq!(start.elapsed(), Duration::ZERO);

        slots.record_success();
        let (first, second) = (slots.take().await, slots.take().await);
        assert!(first.is_some() && second.is_some());
    }

    /// As when the host of the database is lost while a connection is made.
    #[tokio::test(start_paused = true)]
    async fn a_database_that_does_not_answer_is_given_up() {
        let (_silent, pool) = silent_database().await;
        for _ in 0..=CONNECTIONS {
            let unanswered = with_connection(&pool, async |_| Ok(()));
            let err = timeout(CLAIM, unanswered).await.unwrap().unwrap_err();
            assert!(err.to_string().contains("did not answer"), "{err:#}");
        }
    }

    #[test]
    fn only_failures_in_a_row_show_that_the_endpoint_is_down() {
        let slots = Slots::default();
        for _ in 0..2 {
            fail(&slots, FAILURE_LIMIT - 1);
            assert!(slots.is_up());
            slots.record_success();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_voters_who_wait_for_a_slot_are_left_when_the_endpoint_goes_down() {
        let slots = Slots::default();
        let mut taken = take_all(&slots).await;
        let going_down = async {
            sleep(SLOT_WAIT / 2).await;
            fail(&slots, FAILURE_LIMIT);
            taken.clear();
        };
        let (first, second, ()) = tokio::join!(slots.take(), slots.take(), going_down);
        assert_eq!([first, second].iter().flatten().count(), 1);
    }

    #[test]
    fn each_tenant_has_its_own_slots() {
        let (one, other) = (Uuid::from_u128(1), Uuid::from_u128(2));
        fail(&Slots::of(&one), FAILURE_LIMIT);
        assert!(!Slots::of(&one).is_up());
        assert!(Slots::of(&other).is_up());
    }
}
