// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::cast_vote::get_due_vote_notification_voters;
use crate::services::celery_app::{get_celery_app, Queue};
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::users::get_username_by_id;
use crate::services::vote_notifications::notify::{self, http_client, Voter};
use crate::services::vote_notifications::slots::{connection, Slots};
use crate::services::vote_notifications::status::GRACE;
use crate::types::error::Result;
use anyhow::{anyhow, Context};
use celery::error::TaskError;
use celery::Celery;
use futures::stream::{self, StreamExt, TryStreamExt};
use sequent_core::services::keycloak::get_event_realm;
use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::time::interval;
use tracing::{debug, error, info, instrument, warn};
use uuid::Uuid;

/// Longest an accepted vote waits for its task to be sent.
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// Tasks a review sends a second. Neither an endpoint that is back nor the
/// database that votes are stored in gets all the notifications the endpoint
/// missed at once.
const REVIEW_RATE: u32 = 300;
/// Most voters one review sends tasks for, less the tasks that still wait in
/// the queue: those of 50 seconds, so that a run ends before the next.
const REVIEW_LIMIT: u32 = 50 * REVIEW_RATE;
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
/// each once ([`notify::notify_voter`]). It calls a service outside the
/// platform, so it runs on the communication queue, for a limited number of
/// voters at once ([`Slots`]).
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
    let slots = Slots::of(&voter.tenant_id);
    let Some(_slot) = slots.take().await else {
        debug!("No slot for the voter, who is left to the review");
        return Ok(());
    };
    let username = match username {
        Some(username) => Some(username),
        // The review sends the task without the voter's username.
        None => match username_of(&voter).await {
            Ok(username) => username,
            Err(err) => {
                warn!(error = %format!("{err:#}"),
                    "The voter's username could not be read; the voter is left to the review");
                return Ok(());
            }
        },
    };
    let pool = get_hasura_pool().await;
    notify::notify_voter(&pool, http()?, &voter, username.as_deref()).await;
    Ok(())
}

/// The username of the voter, as the identity provider has it.
#[instrument(skip_all)]
async fn username_of(voter: &Voter) -> anyhow::Result<Option<String>> {
    let (_share, mut keycloak) = connection(&*get_keycloak_pool().await).await?;
    let transaction = keycloak.transaction().await?;
    let realm = get_event_realm(
        &voter.tenant_id.to_string(),
        &voter.election_event_id.to_string(),
    );
    get_username_by_id(&transaction, &realm, &voter.voter_id).await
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
        get_celery_app().await.send_task(task).await
    })
    .await;
    match sent {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => error!(%election_event_id, error = %err,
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
    let voters = {
        let mut client = pool
            .get()
            .await
            .map_err(|err| anyhow!("Error getting DB pool: {err:?}"))?;
        let transaction = client.transaction().await?;
        let voters = get_due_vote_notification_voters(&transaction, GRACE, limit.into()).await?;
        transaction.commit().await?;
        voters
    };
    if voters.is_empty() {
        return Ok(());
    }
    info!(
        voters = voters.len(),
        "Sending the task of voters with a due vote notification"
    );
    send_paced(voters, |voter| {
        let task = notify_voter::new(
            voter.tenant_id.to_string(),
            voter.election_event_id.to_string(),
            voter.voter_id,
            None,
        )
        .with_expires_in(REVIEW_TASK_EXPIRES_SECS);
        let celery_app = celery_app.clone();
        async move { celery_app.send_task(task).await.map(|_| ()) }
    })
    .await
    .map_err(|err| anyhow!("Error sending the vote notification task: {err:?}"))?;
    Ok(())
}

/// Calls `send` for each of `items`, in order, for [`REVIEW_RATE`] of them a
/// second. Stops at the first error.
async fn send_paced<T, E, F>(items: Vec<T>, send: impl Fn(T) -> F) -> std::result::Result<(), E>
where
    F: Future<Output = std::result::Result<(), E>>,
{
    let mut items = items.into_iter();
    let mut seconds = interval(Duration::from_secs(1));
    while items.len() > 0 {
        seconds.tick().await;
        stream::iter(items.by_ref().take(REVIEW_RATE as usize))
            .map(Ok)
            .try_for_each_concurrent(REVIEW_CONCURRENCY, &send)
            .await?;
    }
    Ok(())
}

/// The tasks in the communication queue that no worker has taken.
#[instrument(skip_all, err)]
async fn waiting_tasks(celery_app: &Celery) -> anyhow::Result<u32> {
    let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
    let queue = vec![Queue::Communication.queue_name(&slug)];
    let health = celery_app
        .check_consumer_health(&queue)
        .await
        .map_err(|err| anyhow!("Error reading the length of the queue: {err:?}"))?;
    Ok(health.iter().map(|queue| queue.message_count).sum())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn a_full_review_is_spread_over_the_minute_until_the_next() {
        let start = Instant::now();
        let sent = RefCell::new(Vec::new());
        send_paced((0..REVIEW_LIMIT).collect(), |item| {
            sent.borrow_mut().push((start.elapsed().as_secs(), item));
            async { Ok::<_, ()>(()) }
        })
        .await
        .unwrap();
        assert!(start.elapsed() < Duration::from_secs(55));

        let sent = sent.into_inner();
        assert!(sent.iter().map(|(_, item)| *item).eq(0..REVIEW_LIMIT));
        for second in sent.chunk_by(|(one, _), (other, _)| one == other) {
            assert_eq!(second.len(), REVIEW_RATE as usize);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_review_that_cannot_send_its_tasks_stops() {
        let sent = RefCell::new(0);
        let outcome = send_paced((0..REVIEW_LIMIT).collect(), |item| {
            *sent.borrow_mut() += 1;
            async move {
                if item < REVIEW_RATE {
                    Ok(())
                } else {
                    Err("the broker is down")
                }
            }
        })
        .await;
        assert_eq!(outcome, Err("the broker is down"));
        assert!(sent.into_inner() < 2 * REVIEW_RATE);
    }
}
