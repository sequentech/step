// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::celery_app::get_celery_app;
use crate::services::database::get_hasura_pool;
use crate::services::vote_notifications::notify::{
    http_client, notify_vote_cast as notify, Notified, VoteCast,
};
use celery::error::TaskError;
use celery::prelude::TaskResult;
use chrono::Utc;
use std::sync::OnceLock;
use std::time::Duration;
use tracing::{error, instrument};
use uuid::Uuid;

/// Longest an accepted vote waits for its task to be sent.
const SEND_TIMEOUT: Duration = Duration::from_secs(2);

fn http() -> Result<&'static reqwest::Client, TaskError> {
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
/// The task is the notification's only state. It is acknowledged when it
/// ends, so a worker that stops with it leaves it to another; the request may
/// then be sent twice, with the same notification ID. An attempt that must be
/// repeated ends the task with a retry at a time of its own choosing, and the
/// retry window of the election event's settings, not `max_retries`, is what
/// ends them.
#[instrument(skip_all, fields(cast_vote_id = %cast_vote_id))]
#[celery::task(bind = true, acks_late = true, max_retries = 100000)]
pub async fn notify_vote_cast(
    task: &Self,
    tenant_id: String,
    election_event_id: String,
    cast_vote_id: String,
    username: Option<String>,
    authorized_election_ids: Option<Vec<String>>,
) -> TaskResult<()> {
    let parse = |id: &str| {
        Uuid::parse_str(id).map_err(|err| TaskError::UnexpectedError(format!("Invalid ID: {err}")))
    };
    let cast = VoteCast {
        tenant_id: parse(&tenant_id)?,
        election_event_id: parse(&election_event_id)?,
        cast_vote_id: parse(&cast_vote_id)?,
        username,
        authorized_election_ids,
    };
    let pool = get_hasura_pool().await;
    let attempt = task.request.retries.saturating_add(1);
    match notify(&pool, http()?, &cast, attempt).await {
        Notified::Retry(delay) => {
            let delay = chrono::Duration::from_std(delay)
                .map_err(|err| TaskError::UnexpectedError(err.to_string()))?;
            Err(TaskError::Retry(Some(Utc::now() + delay)))
        }
        _ => Ok(()),
    }
}

/// Sends the task of an accepted vote, after its commit. The vote stands
/// whatever happens here: when the task cannot be sent the error is logged
/// and the voter is left to the reconciliation.
pub async fn send_notify_vote_cast(
    tenant_id: &str,
    election_event_id: &str,
    cast_vote_id: &str,
    username: &Option<String>,
    authorized_election_ids: Option<&[String]>,
) {
    let task = notify_vote_cast::new(
        tenant_id.to_string(),
        election_event_id.to_string(),
        cast_vote_id.to_string(),
        username.clone(),
        authorized_election_ids.map(<[String]>::to_vec),
    );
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
