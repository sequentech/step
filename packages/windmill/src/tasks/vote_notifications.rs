// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::celery_app::get_celery_app;
use crate::services::database::{get_hasura_pool, get_keycloak_pool, PgConfig};
use crate::services::vote_notifications::event::load_vote;
use crate::services::vote_notifications::marker::{take_overdue, OVERDUE_AFTER};
use crate::services::vote_notifications::notify::{
    http_client, notify_vote_cast as notify, Notified, VoteCast,
};
use crate::services::vote_notifications::reconcile::usernames;
use crate::types::error::Result;
use anyhow::{anyhow, Context};
use celery::error::TaskError;
use celery::prelude::TaskResult;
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

fn http() -> std::result::Result<&'static reqwest::Client, TaskError> {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(http) = HTTP.get() {
        return Ok(http);
    }
    let http = http_client().map_err(|err| TaskError::UnexpectedError(format!("{err:#}")))?;
    Ok(HTTP.get_or_init(|| http))
}

/// Notifies of an accepted vote, if the election event's vote notification
/// contract asks for it. It calls a service outside the platform, so it runs
/// on the communication queue.
///
/// The vote's marker is the notification's state, and `attempts` is what the
/// marker counted when the task was sent. An attempt that must be repeated
/// is written in the marker and sent as a new task for its time. The task is
/// acknowledged when it ends, so a worker that stops with it leaves it to
/// another; a task that is lost is sent again by `review_vote_notifications`.
/// Either way a request may be sent twice, with the same notification ID.
#[instrument(skip_all, fields(cast_vote_id = %cast_vote_id))]
#[celery::task(acks_late = true, max_retries = 0)]
pub async fn notify_vote_cast(
    tenant_id: String,
    election_event_id: String,
    cast_vote_id: String,
    username: Option<String>,
    attempts: u32,
) -> TaskResult<()> {
    let parse = |id: &str| {
        Uuid::parse_str(id).map_err(|err| TaskError::UnexpectedError(format!("Invalid ID: {err}")))
    };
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
    if let Notified::Retry(delay) = notify(&pool, http()?, &cast).await {
        let delay = chrono::Duration::from_std(delay)
            .map_err(|err| TaskError::UnexpectedError(err.to_string()))?;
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
async fn username_of(cast: &VoteCast) -> anyhow::Result<Option<String>> {
    let voter_id = {
        let client = get_hasura_pool()
            .await
            .get()
            .await
            .context("Error getting DB pool")?;
        let vote = load_vote(
            &client,
            &cast.tenant_id,
            &cast.election_event_id,
            &cast.cast_vote_id,
        )
        .await?;
        match vote {
            Some(vote) => vote.voter_id,
            None => return Ok(None),
        }
    };
    let keycloak = get_keycloak_pool().await;
    let keycloak = keycloak
        .get()
        .await
        .context("Error getting the Keycloak DB pool")?;
    let realm = get_event_realm(
        &cast.tenant_id.to_string(),
        &cast.election_event_id.to_string(),
    );
    let mut usernames = usernames(&keycloak, &realm, std::slice::from_ref(&voter_id)).await?;
    Ok(usernames.remove(&voter_id))
}

/// Sends the task of a vote: of an accepted vote after its commit, or of a
/// vote whose attempt is to be repeated at `eta`. The vote stands whatever
/// happens here: when the task cannot be sent the error is logged and the
/// vote's marker leaves it to `review_vote_notifications`.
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
    let limit: i64 = PgConfig::from_env()?.default_sql_batch_size.into();
    let expires_in = u32::try_from(OVERDUE_AFTER.as_secs()).unwrap_or(u32::MAX);
    let celery_app = get_celery_app().await;
    for _ in 0..REVIEW_BATCHES {
        let overdue = {
            let client = pool
                .get()
                .await
                .map_err(|err| anyhow!("Error getting DB pool: {err:?}"))?;
            take_overdue(&client, limit).await?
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
        if i64::try_from(overdue.len()).unwrap_or(i64::MAX) < limit {
            break;
        }
    }
    Ok(())
}
