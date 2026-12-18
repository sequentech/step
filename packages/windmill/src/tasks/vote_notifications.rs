// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::cast_vote::{
    get_cast_vote_for_notification, take_overdue_cast_vote_notifications,
};
use crate::services::celery_app::get_celery_app;
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::users::get_username_by_id;
use crate::services::vote_notifications::marker::OVERDUE_AFTER;
use crate::services::vote_notifications::notify::{http_client, notify_vote, Notified, VoteCast};
use crate::types::error::Result;
use anyhow::{anyhow, Context};
use celery::error::TaskError;
use chrono::{DateTime, Utc};
use sequent_core::services::keycloak::get_event_realm;
use std::sync::OnceLock;
use std::time::Duration;
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

/// Longest an accepted vote waits for its task to be sent.
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// Most batches of overdue votes one review sends.
const REVIEW_BATCHES: usize = 20;
/// Votes in a batch. Each batch is one statement that locks and rewrites its
/// votes, so it stays small whatever batch size the deployment sets for
/// other work.
const REVIEW_BATCH_SIZE: i64 = 1000;

fn http() -> Result<&'static reqwest::Client> {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(http) = HTTP.get() {
        return Ok(http);
    }
    let http = http_client().map_err(|err| format!("{err:#}"))?;
    Ok(HTTP.get_or_init(|| http))
}

/// Notifies of an accepted vote, if it is the one that finishes its voter.
/// It calls a service outside the platform, so it runs on the communication
/// queue.
///
/// The vote's marker is the notification's state, and `attempts` is what the
/// marker counted when the task was sent. An attempt that must be repeated
/// is written in the marker and sent as a new task for its time. The task is
/// acknowledged when it ends, so a worker that stops with it leaves it to
/// another; a task that is lost is sent again by `review_vote_notifications`.
/// Either way a request may be sent twice, with the same notification ID.
#[instrument(skip_all, fields(cast_vote_id = %cast_vote_id))]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(acks_late = true, max_retries = 0)]
pub async fn notify_vote_cast(
    tenant_id: String,
    election_event_id: String,
    cast_vote_id: String,
    username: Option<String>,
    attempts: u32,
) -> Result<()> {
    let parse = |id: &str| Uuid::parse_str(id).map_err(|err| format!("Invalid ID: {err}"));
    let mut cast = VoteCast {
        tenant_id: parse(&tenant_id)?,
        election_event_id: parse(&election_event_id)?,
        cast_vote_id: parse(&cast_vote_id)?,
        username,
        attempts,
    };
    if cast.username.is_none() {
        // A vote the review task sends comes without its voter's username.
        match username_of(&cast).await {
            Ok(username) => cast.username = username,
            Err(err) => {
                warn!(error = %format!("{err:#}"),
                    "The voter's username could not be read; the vote is left to the review");
                return Ok(());
            }
        }
    }
    let pool = get_hasura_pool().await;
    if let Notified::Retry(delay) = notify_vote(&pool, http()?, &cast).await {
        let delay = chrono::Duration::from_std(delay).map_err(|err| err.to_string())?;
        send_notify_vote_cast(
            &tenant_id,
            &election_event_id,
            &cast_vote_id,
            &cast.username,
            attempts.saturating_add(1),
            Some(Utc::now() + delay),
        )
        .await;
    }
    Ok(())
}

/// The username of the vote's voter, as the identity provider has it.
#[instrument(skip_all)]
async fn username_of(cast: &VoteCast) -> anyhow::Result<Option<String>> {
    let voter_id = {
        let mut client = get_hasura_pool()
            .await
            .get()
            .await
            .context("Error getting DB pool")?;
        let transaction = client.transaction().await?;
        let vote = get_cast_vote_for_notification(
            &transaction,
            &cast.tenant_id,
            &cast.election_event_id,
            &cast.cast_vote_id,
        )
        .await?;
        transaction.commit().await?;
        match vote {
            Some(vote) => vote.voter_id,
            None => return Ok(None),
        }
    };
    let keycloak = get_keycloak_pool().await;
    let mut keycloak = keycloak
        .get()
        .await
        .context("Error getting the Keycloak DB pool")?;
    let transaction = keycloak.transaction().await?;
    let realm = get_event_realm(
        &cast.tenant_id.to_string(),
        &cast.election_event_id.to_string(),
    );
    get_username_by_id(&transaction, &realm, &voter_id).await
}

/// Sends the task of a vote: of an accepted vote after its commit, or of a
/// vote whose attempt is to be repeated at `eta`. The vote stands whatever
/// happens here: when the task cannot be sent the error is logged and the
/// vote's marker leaves it to `review_vote_notifications`.
#[instrument(skip(username))]
pub async fn send_notify_vote_cast(
    tenant_id: &str,
    election_event_id: &str,
    cast_vote_id: &str,
    username: &Option<String>,
    attempts: u32,
    eta: Option<DateTime<Utc>>,
) {
    let mut task = notify_vote_cast::new(
        tenant_id.to_string(),
        election_event_id.to_string(),
        cast_vote_id.to_string(),
        username.clone(),
        attempts,
    );
    if let Some(eta) = eta {
        task = task.with_eta(eta);
    }
    let sent = tokio::time::timeout(SEND_TIMEOUT, async {
        get_celery_app().await.send_task(task).await
    })
    .await;
    match sent {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => error!(%cast_vote_id, %election_event_id, error = %err,
            "The vote notification task could not be sent"),
        Err(_) => error!(%cast_vote_id, %election_event_id,
            "Timed out sending the vote notification task"),
    }
}

/// Sends again the votes whose notification is pending and overdue: their
/// task could not be sent, or was lost. A task it sends that is not taken
/// before the vote is overdue again is dropped, so a slow queue is not
/// filled with repeats.
#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0, expires = 120)]
pub async fn review_vote_notifications() -> Result<()> {
    let pool = get_hasura_pool().await;
    let expires_in = u32::try_from(OVERDUE_AFTER.as_secs()).unwrap_or(u32::MAX);
    let celery_app = get_celery_app().await;
    for _ in 0..REVIEW_BATCHES {
        let overdue = {
            let mut client = pool
                .get()
                .await
                .map_err(|err| anyhow!("Error getting DB pool: {err:?}"))?;
            let transaction = client.transaction().await?;
            let overdue = take_overdue_cast_vote_notifications(
                &transaction,
                OVERDUE_AFTER,
                REVIEW_BATCH_SIZE,
            )
            .await?;
            transaction.commit().await?;
            overdue
        };
        if overdue.is_empty() {
            break;
        }
        info!(
            votes = overdue.len(),
            "Sending again votes with an overdue notification"
        );
        for vote in &overdue {
            celery_app
                .send_task(
                    notify_vote_cast::new(
                        vote.tenant_id.to_string(),
                        vote.election_event_id.to_string(),
                        vote.cast_vote_id.to_string(),
                        None,
                        vote.attempts,
                    )
                    .with_expires_in(expires_in),
                )
                .await
                .map_err(|err| anyhow!("Error sending the vote notification task: {err:?}"))?;
        }
        if i64::try_from(overdue.len()).unwrap_or(i64::MAX) < REVIEW_BATCH_SIZE {
            break;
        }
    }
    Ok(())
}
