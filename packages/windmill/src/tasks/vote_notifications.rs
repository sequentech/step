// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::cast_vote::{get_due_vote_notification_voters, DueVoter};
use crate::services::celery_app::{get_celery_app, try_get_celery_app, Queue};
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::users::get_username_by_id;
use crate::services::vote_notifications::notify::{self, http_client, Notified, Voter};
use crate::services::vote_notifications::slots::{with_connection, Slots};
use crate::services::vote_notifications::status::GRACE;
use crate::types::error::Result;
use anyhow::{anyhow, Context};
use celery::error::TaskError;
use celery::Celery;
use deadpool_postgres::Pool;
use futures::stream::{self, StreamExt, TryStreamExt};
use sequent_core::services::keycloak::get_event_realm;
use std::collections::HashSet;
use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::time::{interval, Instant, MissedTickBehavior};
use tracing::{debug, error, info, instrument, warn};
use uuid::Uuid;

/// Longest an accepted vote waits for its task to be sent.
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// Tasks a review sends a second. Neither an endpoint that is back nor the
/// database that votes are stored in gets all the notifications the endpoint
/// missed at once.
const REVIEW_RATE: usize = 300;
/// Longest a review sends tasks, so that a run ends before the next.
const REVIEW_TIME: Duration = Duration::from_secs(50);
/// Most tasks one review sends, less those that still wait in the queue, and
/// most due votes of a tenant it reads at once.
const REVIEW_LIMIT: usize = REVIEW_TIME.as_secs() as usize * REVIEW_RATE;
/// Tasks a review sends to the broker at once.
const REVIEW_CONCURRENCY: usize = 50;
/// How long a task the review sends waits to be taken. A task taken later is
/// dropped, and the next review sends the voter again if they are still due,
/// so a slow queue is not filled with repeats.
const REVIEW_TASK_EXPIRES_SECS: u32 = 90;

fn http() -> Result<&'static reqwest::Client> {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(http) = HTTP.get() {
        return Ok(http);
    }
    let http = http_client().map_err(|err| format!("{err:#}"))?;
    Ok(HTTP.get_or_init(|| http))
}

/// Decides which notifications of the voter are to be sent now, and sends
/// each once ([`notify_in_slot`]). It calls a service outside the platform,
/// so it runs on the communication queue.
///
/// An attempt to be repeated is left pending on the voter's vote, and the
/// review sends the voter's task again when it is due. The task is
/// acknowledged when it ends, so a worker that stops with it leaves it to
/// another; a task that is lost leaves the vote to the review. Either way a
/// request may be sent twice, with the same notification ID.
#[instrument(skip_all, fields(election_event_id = %election_event_id))]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(acks_late = true, max_retries = 0)]
pub async fn notify_voter(
    tenant_id: String,
    election_event_id: String,
    voter_id: String,
    username: Option<String>,
) -> Result<()> {
    let parse = |id: &str| Uuid::parse_str(id).map_err(|err| format!("Invalid ID: {err}"));
    let voter = Voter {
        tenant_id: parse(&tenant_id)?,
        election_event_id: parse(&election_event_id)?,
        voter_id,
    };
    let (hasura, keycloak) = (get_hasura_pool().await, get_keycloak_pool().await);
    notify_in_slot(&hasura, &keycloak, http()?, &voter, username).await;
    Ok(())
}

/// Notifies of the voter ([`notify::notify_voter`]) in one of the slots of
/// their tenant, or leaves them to the review, as they are, when there is
/// none ([`Slots`]).
#[instrument(skip_all)]
pub(crate) async fn notify_in_slot(
    hasura: &Pool,
    keycloak: &Pool,
    http: &reqwest::Client,
    voter: &Voter,
    username: Option<String>,
) -> Option<Notified> {
    let slots = Slots::of(&voter.tenant_id);
    let Some(_slot) = slots.take().await else {
        debug!("No slot for the voter, who is left to the review");
        return None;
    };
    let username = match username {
        Some(username) => Some(username),
        // The review sends the task without the voter's username.
        None => match username_of(keycloak, voter).await {
            Ok(username) => username,
            Err(err) => {
                warn!(error = %format!("{err:#}"),
                    "The voter's username could not be read; the voter is left to the review");
                return None;
            }
        },
    };
    Some(notify::notify_voter(hasura, http, voter, username.as_deref()).await)
}

/// The username of the voter, as the identity provider has it.
#[instrument(skip_all)]
async fn username_of(keycloak: &Pool, voter: &Voter) -> anyhow::Result<Option<String>> {
    let realm = get_event_realm(
        &voter.tenant_id.to_string(),
        &voter.election_event_id.to_string(),
    );
    with_connection(keycloak, async |client| {
        let transaction = client.transaction().await?;
        get_username_by_id(&transaction, &realm, &voter.voter_id).await
    })
    .await
}

/// Sends the task of the voter of an accepted vote, after its commit. The
/// vote stands whatever happens here: when the task cannot be sent the error
/// is logged and the vote's pending notification leaves the voter to
/// `review_vote_notifications`.
#[instrument(skip(voter_id, username))]
pub async fn send_notify_voter(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    username: &Option<String>,
) {
    let task = notify_voter::new(
        tenant_id.to_string(),
        election_event_id.to_string(),
        voter_id.to_string(),
        username.clone(),
    );
    let sent = tokio::time::timeout(SEND_TIMEOUT, async {
        let celery_app = try_get_celery_app().await?;
        anyhow::Ok(celery_app.send_task(task).await?)
    })
    .await;
    match sent {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => error!(%election_event_id, error = %format!("{err:#}"),
            "The vote notification task could not be sent"),
        Err(_) => error!(%election_event_id, "Timed out sending the vote notification task"),
    }
}

/// Sends the task of each voter with a pending vote that is due: a
/// notification to be sent again, a vote whose confirmation was awaited, or
/// a vote whose task could not be sent, was lost or got no slot (never
/// decided on and older than [`GRACE`]).
#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0, expires = 120)]
pub async fn review_vote_notifications() -> Result<()> {
    let celery_app = get_celery_app().await;
    let waiting = waiting_tasks(&celery_app).await?;
    let limit = REVIEW_LIMIT.saturating_sub(waiting);
    if limit == 0 {
        warn!(
            waiting,
            "The communication queue is too long to review the vote notifications"
        );
        return Ok(());
    }
    let pool = get_hasura_pool().await;
    let send = |voter: DueVoter| {
        let task = notify_voter::new(
            voter.tenant_id.to_string(),
            voter.election_event_id.to_string(),
            voter.voter_id,
            None,
        )
        .with_expires_in(REVIEW_TASK_EXPIRES_SECS);
        let celery_app = celery_app.clone();
        async move {
            let sent = celery_app.send_task(task).await;
            sent.context("Error sending the vote notification task")?;
            Ok(())
        }
    };
    let voters = send_due(limit, || due_voters(&pool), send).await?;
    if voters > 0 {
        info!(
            voters,
            "Sent the task of the voters with a due vote notification"
        );
    }
    Ok(())
}

/// The voters of the votes that have been due the longest.
async fn due_voters(pool: &Pool) -> anyhow::Result<Vec<DueVoter>> {
    with_connection(pool, async |client| {
        let transaction = client.transaction().await?;
        get_due_vote_notification_voters(&transaction, GRACE, REVIEW_LIMIT as i64).await
    })
    .await
}

/// Calls `send` once for each voter `list` gives, in order, [`REVIEW_RATE`]
/// of them a second, until it has for `limit` or [`REVIEW_TIME`] is over.
/// Stops at the first error. Returns how many voters there were.
///
/// `list` gives the voters of a limited number of votes, and one voter can
/// have many of them. It is asked again for the voters behind those, until
/// it gives less than a second's worth of new ones: any others are left to
/// the next review.
async fn send_due<L, S>(
    limit: usize,
    list: impl Fn() -> L,
    send: impl Fn(DueVoter) -> S,
) -> anyhow::Result<usize>
where
    L: Future<Output = anyhow::Result<Vec<DueVoter>>>,
    S: Future<Output = anyhow::Result<()>>,
{
    let start = Instant::now();
    let mut seconds = interval(Duration::from_secs(1));
    seconds.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut sent = HashSet::new();
    loop {
        let mut voters = list().await?;
        voters.retain(|voter| !sent.contains(voter));
        voters.truncate(limit - sent.len());
        for voters in voters.chunks(REVIEW_RATE) {
            seconds.tick().await;
            if start.elapsed() >= REVIEW_TIME {
                return Ok(sent.len());
            }
            stream::iter(voters.iter().cloned())
                .map(Ok)
                .try_for_each_concurrent(REVIEW_CONCURRENCY, &send)
                .await?;
            sent.extend(voters.iter().cloned());
        }
        if voters.len() < REVIEW_RATE {
            return Ok(sent.len());
        }
    }
}

/// The tasks in the communication queue that no worker has taken.
#[instrument(skip_all, err)]
async fn waiting_tasks(celery_app: &Celery) -> anyhow::Result<usize> {
    let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
    let queue = vec![Queue::Communication.queue_name(&slug)];
    let health = celery_app
        .check_consumer_health(&queue)
        .await
        .map_err(|err| anyhow!("Error reading the length of the queue: {err:?}"))?;
    Ok(health
        .iter()
        .map(|queue| queue.message_count as usize)
        .sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use tokio::time::sleep;

    /// As from a Harvest that has not reached the broker yet.
    #[tokio::test]
    async fn an_accepted_vote_stands_without_a_broker() {
        std::env::set_var("AMQP_ADDR", "amqp://127.0.0.1:1");
        let id = Uuid::new_v4().to_string();
        send_notify_voter(&id, &id, &id, &None).await;
    }

    fn voter(number: usize) -> DueVoter {
        DueVoter {
            tenant_id: Uuid::nil(),
            election_event_id: Uuid::nil(),
            voter_id: number.to_string(),
        }
    }

    /// Voters with a number of due votes each, which their task settles at
    /// once.
    struct Backlog {
        start: Instant,
        votes: RefCell<VecDeque<DueVoter>>,
        /// Who a task was sent for, and at which second.
        sent: RefCell<Vec<(u64, DueVoter)>>,
    }

    impl Backlog {
        fn new(voters: usize, votes_each: usize) -> Self {
            let votes = (0..voters).flat_map(|number| vec![voter(number); votes_each]);
            Self {
                start: Instant::now(),
                votes: RefCell::new(votes.collect()),
                sent: RefCell::default(),
            }
        }

        async fn list(&self) -> anyhow::Result<Vec<DueVoter>> {
            let votes = self.votes.borrow();
            let mut voters: Vec<DueVoter> = votes.iter().take(REVIEW_LIMIT).cloned().collect();
            voters.dedup();
            Ok(voters)
        }

        async fn send(&self, voter: DueVoter) -> anyhow::Result<()> {
            let mut votes = self.votes.borrow_mut();
            while votes.front() == Some(&voter) {
                votes.pop_front();
            }
            let second = self.start.elapsed().as_secs();
            self.sent.borrow_mut().push((second, voter));
            Ok(())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_full_review_is_spread_over_the_minute_until_the_next() {
        let backlog = Backlog::new(REVIEW_LIMIT + 1, 1);
        let voters = send_due(REVIEW_LIMIT, || backlog.list(), |voter| backlog.send(voter));
        assert_eq!(voters.await.unwrap(), REVIEW_LIMIT);
        assert!(backlog.start.elapsed() < Duration::from_secs(55));

        let sent = backlog.sent.into_inner();
        let in_order = (0..REVIEW_LIMIT).map(voter);
        assert!(sent.iter().map(|(_, voter)| voter.clone()).eq(in_order));
        for second in sent.chunk_by(|(one, _), (other, _)| one == other) {
            assert_eq!(second.len(), REVIEW_RATE);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_review_goes_on_behind_the_voters_with_many_votes() {
        let backlog = Backlog::new(5_000, 9);
        assert!(backlog.list().await.unwrap().len() < 2_000);
        let voters = send_due(REVIEW_LIMIT, || backlog.list(), |voter| backlog.send(voter));
        assert_eq!(voters.await.unwrap(), 5_000);
        assert_eq!(backlog.sent.into_inner().len(), 5_000);
    }

    /// As while their endpoint is down.
    #[tokio::test(start_paused = true)]
    async fn voters_who_stay_due_are_sent_once_a_review() {
        let start = Instant::now();
        let sent = Cell::new(0);
        let voters = send_due(
            REVIEW_LIMIT,
            || async { Ok((0..1_000).map(voter).collect()) },
            |_| {
                sent.set(sent.get() + 1);
                async { Ok(()) }
            },
        );
        assert_eq!(voters.await.unwrap(), 1_000);
        assert_eq!(sent.get(), 1_000);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    /// Lists of `number` voters each, none of them listed before.
    struct NewVoters {
        number: usize,
        lists: Cell<usize>,
    }

    impl NewVoters {
        async fn list(&self) -> anyhow::Result<Vec<DueVoter>> {
            let first = self.lists.replace(self.lists.get() + 1) * self.number;
            Ok((first..first + self.number).map(voter).collect())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_review_leaves_the_few_who_come_due_meanwhile_to_the_next() {
        let new = NewVoters {
            number: 10,
            lists: Cell::default(),
        };
        let voters = send_due(REVIEW_LIMIT, || new.list(), |_| async { Ok(()) });
        assert_eq!(voters.await.unwrap(), 10);
        assert_eq!(new.lists.get(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_review_ends_before_the_next_when_the_broker_is_slow() {
        let new = NewVoters {
            number: 1_000,
            lists: Cell::default(),
        };
        let start = Instant::now();
        let send = |_| async {
            sleep(Duration::from_secs(1)).await;
            Ok(())
        };
        let voters = send_due(REVIEW_LIMIT, || new.list(), send).await.unwrap();
        assert!((1..REVIEW_LIMIT).contains(&voters), "{voters}");
        assert!(start.elapsed() < Duration::from_secs(60));
    }

    #[tokio::test(start_paused = true)]
    async fn a_review_that_cannot_send_its_tasks_stops() {
        let sent = Cell::new(0);
        let voters = send_due(
            REVIEW_LIMIT,
            || async { Ok((0..REVIEW_LIMIT).map(voter).collect()) },
            |_| {
                sent.set(sent.get() + 1);
                let is_up = sent.get() <= REVIEW_RATE;
                async move { is_up.then_some(()).context("the broker is down") }
            },
        );
        assert!(voters.await.is_err());
        assert!(sent.get() < 2 * REVIEW_RATE);
    }
}
