// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::cast_vote::get_due_vote_notification_voters;
use crate::services::celery_app::get_celery_app;
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::users::get_username_by_id;
use crate::services::vote_notifications::notify::{self, http_client, Voter};
use crate::services::vote_notifications::status::GRACE;
use crate::types::error::Result;
use anyhow::{anyhow, Context};
use celery::error::TaskError;
use futures::stream::{self, StreamExt, TryStreamExt};
use sequent_core::services::keycloak::get_event_realm;
use std::sync::OnceLock;
use std::time::Duration;
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

/// Longest an accepted vote waits for its task to be sent.
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
/// Most voters one review sends tasks for: the notifications an endpoint
/// missed go out at up to this many per run once it is back.
const REVIEW_LIMIT: i64 = 20_000;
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
/// platform, so it runs on the communication queue.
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
    let keycloak = get_keycloak_pool().await;
    let mut keycloak = keycloak
        .get()
        .await
        .context("Error getting the Keycloak DB pool")?;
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
/// a vote whose task could not be sent or was lost (never decided on and
/// older than [`GRACE`]).
#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0, expires = 120)]
pub async fn review_vote_notifications() -> Result<()> {
    let pool = get_hasura_pool().await;
    let voters = {
        let mut client = pool
            .get()
            .await
            .map_err(|err| anyhow!("Error getting DB pool: {err:?}"))?;
        let transaction = client.transaction().await?;
        let voters = get_due_vote_notification_voters(&transaction, GRACE, REVIEW_LIMIT).await?;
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
    let celery_app = get_celery_app().await;
    stream::iter(voters)
        .map(Ok)
        .try_for_each_concurrent(REVIEW_CONCURRENCY, |voter| {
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
