// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::cast_vote::get_due_vote_notification_voters;
use crate::services::celery_app::{
    get_celery_app, get_celery_connection, try_get_celery_app, Queue,
};
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::serialize_tasks_logs::append_general_log;
use crate::services::tasks_execution::{update, update_fail};
use crate::services::users::get_username_by_id;
use crate::services::vote_notifications::notify::{self, http_client, Notified, Voter};
use crate::services::vote_notifications::resend::{resend, Unsent};
use crate::services::vote_notifications::slots::{
    with_connection, with_username_connection, Slots,
};
use crate::services::vote_notifications::status::GRACE;
use crate::types::error::Result;
use anyhow::{anyhow, Context};
use celery::error::TaskError;
use chrono::SecondsFormat;
use deadpool_postgres::Pool;
use futures::stream::{self, StreamExt, TryStreamExt};
use lapin::options::QueueDeclareOptions;
use lapin::types::FieldTable;
use lapin::Channel;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::hasura::extra::TasksExecutionStatus;
use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::time::{interval, timeout, timeout_at, Instant, MissedTickBehavior};
use tracing::{debug, error, info, instrument, warn};
use uuid::Uuid;

/// Longest an accepted vote waits for its task to be sent.
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// Tasks a review sends a second. Neither an endpoint that is back nor the
/// database that votes are stored in gets all the notifications the endpoint
/// missed at once.
const REVIEW_RATE: usize = 300;
/// Most voters one review sends tasks for, less the tasks that still wait in
/// the queue: those of 50 seconds.
const REVIEW_LIMIT: usize = 50 * REVIEW_RATE;
/// Longest a review takes, so that it ends before the next.
const REVIEW_TIMEOUT: Duration = Duration::from_secs(55);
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
    let hasura = get_hasura_pool().await;
    notify_in_slot(&hasura, get_keycloak_pool, http()?, &voter, username).await;
    Ok(())
}

/// Notifies of the voter ([`notify::notify_voter`]) in one of the slots of
/// their tenant, or leaves them to the review, as they are, when there is
/// none ([`Slots`]).
#[instrument(skip_all)]
pub(crate) async fn notify_in_slot(
    hasura: &Pool,
    keycloak: impl AsyncFnOnce() -> Arc<Pool>,
    http: &reqwest::Client,
    voter: &Voter,
    username: Option<String>,
) -> Option<Notified> {
    let slots = Slots::of(&voter.tenant_id);
    let no_slot = || debug!("No slot for the voter, who is left to the review");
    let username = match username {
        Some(username) => Some(username),
        None if !slots.has_any() => {
            no_slot();
            return None;
        }
        // The review sends the task without the voter's username. No other
        // task depends on Keycloak's database.
        None => match username_of(keycloak, voter).await {
            Ok(username) => username,
            Err(err) => {
                warn!(error = %format!("{err:#}"),
                    "The voter's username could not be read; the voter is left to the review");
                return None;
            }
        },
    };
    let Some(_slot) = slots.take().await else {
        no_slot();
        return None;
    };
    Some(notify::notify_voter(hasura, http, voter, username.as_deref()).await)
}

/// The username of the voter, as the identity provider has it.
#[instrument(skip_all)]
async fn username_of(
    keycloak: impl AsyncFnOnce() -> Arc<Pool>,
    voter: &Voter,
) -> anyhow::Result<Option<String>> {
    let realm = get_event_realm(
        &voter.tenant_id.to_string(),
        &voter.election_event_id.to_string(),
    );
    let keycloak = keycloak().await;
    with_username_connection(&keycloak, async |client| {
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
    let sent = timeout(SEND_TIMEOUT, async {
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
    let end = Instant::now() + REVIEW_TIMEOUT;
    let celery_app = get_celery_app().await;
    let waiting = timeout_at(end, waiting_tasks())
        .await
        .context("Timed out reading the length of the queue")??;
    let limit = REVIEW_LIMIT.saturating_sub(waiting);
    if limit == 0 {
        warn!(
            waiting,
            "The communication queue is too long to review the vote notifications"
        );
        return Ok(());
    }
    let pool = get_hasura_pool().await;
    let voters = with_connection(&pool, async |client| {
        let transaction = client.transaction().await?;
        get_due_vote_notification_voters(&transaction, GRACE, limit as i64).await
    })
    .await?;
    if voters.is_empty() {
        return Ok(());
    }
    info!(
        voters = voters.len(),
        "Sending the task of the voters with a due vote notification"
    );
    send_paced(voters, end, |voter| {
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
    })
    .await?;
    Ok(())
}

/// Calls `send` for each of `items`, in order, for [`REVIEW_RATE`] of them a
/// second. Stops at the first error, or at `end`.
async fn send_paced<T, F>(items: Vec<T>, end: Instant, send: impl Fn(T) -> F) -> anyhow::Result<()>
where
    F: Future<Output = anyhow::Result<()>>,
{
    let mut items = items.into_iter();
    let mut seconds = interval(Duration::from_secs(1));
    seconds.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let sent = timeout_at(end, async {
        while items.len() > 0 {
            seconds.tick().await;
            stream::iter(items.by_ref().take(REVIEW_RATE))
                .map(Ok)
                .try_for_each_concurrent(REVIEW_CONCURRENCY, &send)
                .await?;
        }
        Ok(())
    })
    .await;
    sent.unwrap_or_else(|_| {
        Err(anyhow!(
            "Timed out sending the tasks; {} were not started",
            items.len()
        ))
    })
}

/// Leaves pending again the notifications an administrator sends again
/// ([`resend`]), and writes how many on the record of the task. The review
/// sends them. A worker that stops with the task leaves it to another, which
/// goes on with the votes that are left.
#[instrument(skip(task_execution), err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(acks_late = true, max_retries = 0)]
pub async fn resend_vote_notifications(
    tenant_id: String,
    election_event_id: String,
    unsent: Vec<Unsent>,
    task_execution: TasksExecution,
) -> Result<()> {
    let parse = |id: &str| Uuid::parse_str(id).map_err(|err| format!("Invalid ID: {err}"));
    let (tenant, election_event) = (parse(&tenant_id)?, parse(&election_event_id)?);
    let hasura = get_hasura_pool().await;
    let resent = match resend(&hasura, &tenant, &election_event, &unsent).await {
        Ok(resent) => resent,
        Err(err) => {
            update_fail(&task_execution, &format!("{err:#}")).await?;
            return Err(err.into());
        }
    };
    let logs = append_general_log(
        &task_execution.logs,
        &format!(
            "Votes whose notification is sent again: {}, of {} voters. The last voter is due at {}",
            resent.votes,
            resent.voters,
            resent.until.to_rfc3339_opts(SecondsFormat::Secs, true)
        ),
    );
    update(
        &tenant_id,
        &task_execution.id,
        TasksExecutionStatus::SUCCESS,
        serde_json::to_value(logs)?,
        None,
    )
    .await?;
    Ok(())
}

/// The tasks in the communication queue that no worker has taken.
#[instrument(err)]
async fn waiting_tasks() -> anyhow::Result<usize> {
    let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
    let connection = get_celery_connection().await?;
    let channel = connection
        .create_channel()
        .await
        .context("Error creating RabbitMQ channel")?;
    waiting_messages(&channel, &Queue::Communication.queue_name(&slug)).await
}

/// The messages in `queue` that no consumer has taken. A queue that cannot be
/// read is an error; `Celery::check_consumer_health` counts none in it.
async fn waiting_messages(channel: &Channel, queue: &str) -> anyhow::Result<usize> {
    let options = QueueDeclareOptions {
        passive: true,
        ..Default::default()
    };
    let declared = channel
        .queue_declare(queue, options, FieldTable::default())
        .await
        .with_context(|| format!("Error reading the length of {queue}"))?;
    Ok(declared.message_count() as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lapin::options::BasicPublishOptions;
    use lapin::{BasicProperties, Connection, ConnectionProperties};
    use std::cell::RefCell;
    use tokio::time::sleep;

    /// As from a Harvest that has not reached the broker yet.
    #[tokio::test]
    async fn an_accepted_vote_stands_without_a_broker() {
        std::env::set_var("AMQP_ADDR", "amqp://127.0.0.1:1");
        let id = Uuid::new_v4().to_string();
        send_notify_voter(&id, &id, &id, &None).await;
    }

    #[tokio::test]
    #[ignore = "requires RabbitMQ"]
    async fn a_queue_that_cannot_be_read_is_not_an_empty_one() {
        let url =
            std::env::var("ELECTORAL_LOG_TEST_AMQP_URL").expect("ELECTORAL_LOG_TEST_AMQP_URL");
        let connection = Connection::connect(&url, ConnectionProperties::default())
            .await
            .unwrap();
        let queue = format!("test_communication_{}", Uuid::new_v4());
        // The failure closes the channel it happens in.
        let missing = connection.create_channel().await.unwrap();
        assert!(waiting_messages(&missing, &queue).await.is_err());

        let channel = connection.create_channel().await.unwrap();
        let options = QueueDeclareOptions {
            exclusive: true,
            ..Default::default()
        };
        channel
            .queue_declare(&queue, options, FieldTable::default())
            .await
            .unwrap();
        for waiting in 0..3 {
            assert_eq!(waiting_messages(&channel, &queue).await.unwrap(), waiting);
            let (options, properties) =
                (BasicPublishOptions::default(), BasicProperties::default());
            channel
                .basic_publish("", &queue, options, b"task", properties)
                .await
                .unwrap();
        }
    }

    /// Also after the broker held a task up: the others do not make up for
    /// the time at once.
    #[tokio::test(start_paused = true)]
    async fn a_full_review_is_spread_over_the_minute_until_the_next() {
        for held_up in [0, 5] {
            let start = Instant::now();
            let sent = RefCell::new(Vec::new());
            send_paced(
                (0..REVIEW_LIMIT).collect(),
                start + REVIEW_TIMEOUT,
                |item| {
                    sent.borrow_mut().push((start.elapsed().as_secs(), item));
                    async move {
                        if item == 0 {
                            sleep(Duration::from_secs(held_up)).await;
                        }
                        Ok(())
                    }
                },
            )
            .await
            .unwrap();

            let sent = sent.into_inner();
            assert!(sent.iter().map(|(_, item)| *item).eq(0..REVIEW_LIMIT));
            for second in sent.chunk_by(|(one, _), (other, _)| one == other) {
                assert_eq!(second.len(), REVIEW_RATE);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_review_ends_before_the_next_when_the_broker_is_slow() {
        let start = Instant::now();
        // The list of the voters took its time too.
        sleep(Duration::from_secs(20)).await;
        let sent = RefCell::new(0);
        let voters = (0..REVIEW_LIMIT).collect();
        let outcome = send_paced(voters, start + REVIEW_TIMEOUT, |_| async {
            sleep(Duration::from_secs(1)).await;
            *sent.borrow_mut() += 1;
            Ok(())
        })
        .await;
        assert!(outcome.is_err());
        assert!(start.elapsed() < Duration::from_secs(60));
        assert!(sent.into_inner() > REVIEW_RATE);
    }

    #[tokio::test(start_paused = true)]
    async fn a_review_that_cannot_send_its_tasks_stops() {
        let sent = RefCell::new(0);
        let end = Instant::now() + REVIEW_TIMEOUT;
        let outcome = send_paced((0..REVIEW_LIMIT).collect(), end, |item| {
            *sent.borrow_mut() += 1;
            async move {
                (item < REVIEW_RATE)
                    .then_some(())
                    .context("the broker is down")
            }
        })
        .await;
        assert!(outcome.is_err());
        assert!(sent.into_inner() < 2 * REVIEW_RATE);
    }
}
