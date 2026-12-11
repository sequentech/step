// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sends the notification of an accepted vote and writes how it went in the
//! vote's [`marker`](crate::services::vote_notifications::marker).

use crate::services::vote_notifications::backoff::{retry_delay, MAX_DELAY};
use crate::services::vote_notifications::contract::{
    contract_for, Contract, Outcome, Refused, Request, Response, Signer,
};
use crate::services::vote_notifications::event::{
    all_ballots_cast, load_vote, required_elections, Vote, VoterEvent,
};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::marker::{self, Marker, Status};
use crate::services::vote_notifications::settings::{self, Settings, DEFAULT_RETRY_WINDOW_SECS};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::{GenericClient, Pool};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};
use uuid::Uuid;

/// Longest a request may wait for its response, whatever the contract asks.
pub const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// The part of a response body the contract gets.
pub const RESPONSE_BODY_LIMIT: usize = 64 * 1024;

/// The HTTP client notifications are sent with. Redirects are not followed:
/// a signed notification goes to the configured endpoint only.
pub fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("Error creating the HTTP client")
}

/// The ID of the notification a contract's key names in an election event.
/// It is made of them, so every attempt, a vote sent twice and the
/// reconciliation all give the same notification the same ID.
pub fn notification_id(election_event_id: &Uuid, contract: &str, key: &str) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(b"vote-notification\0");
    hash.update(election_event_id.as_bytes());
    hash.update(contract.as_bytes());
    hash.update(b"\0");
    hash.update(key.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.finalize()[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// The vote a notification may be due for, as the task carries it.
#[derive(Debug, Clone)]
pub struct VoteCast {
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub cast_vote_id: Uuid,
    /// The voter's username.
    pub username: Option<String>,
    /// The attempts the vote's marker had when the task was sent. A task
    /// whose vote has moved on since is another's repeat and does nothing.
    pub attempts: u32,
}

/// How an attempt to notify ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notified {
    /// No notification is due for the vote.
    Nothing(&'static str),
    Delivered,
    /// Refused for good by the endpoint.
    Failed,
    /// Not delivered within the retry window.
    Expired,
    /// Try again after this long: the marker says so, and the caller sends
    /// the vote again for then.
    Retry(Duration),
    /// The vote or its marker could not be read or written. The marker is
    /// as it was, and the review task sends the vote again.
    Unknown,
}

/// What an attempt is logged with.
#[derive(Default)]
struct Detail {
    /// The vote's marker, once it is read and found to be this task's.
    marker: Option<Marker>,
    /// When the retry window ends, once the vote is read: the default one
    /// until the settings are read too.
    window_ends: Option<DateTime<Utc>>,
    notification_id: Option<Uuid>,
    contract: Option<String>,
    http_status: Option<u16>,
    code: Option<String>,
    error: Option<String>,
}

/// What a notification is sent with.
struct Bound {
    settings: Settings,
    contract: Arc<dyn Contract>,
    keys: Arc<dyn Signer>,
}

/// Notifies of the vote if its contract asks for it: builds the voter event
/// from the committed votes, asks the contract, and sends the request once.
/// The outcome is written in the vote's marker. A vote that is not valid
/// yet, settings or a contract that cannot be read and an answer that asks
/// for it give [`Notified::Retry`] until the retry window, counted from the
/// vote, ends.
pub async fn notify_vote_cast(pool: &Pool, http: &reqwest::Client, cast: &VoteCast) -> Notified {
    let attempt = cast.attempts.saturating_add(1);
    let mut detail = Detail::default();
    let outcome = match attempt_once(pool, http, cast, attempt, &mut detail).await {
        Ok(outcome) => outcome,
        // The database, the settings, the key or the contract: they may come
        // back.
        Err(err) => {
            detail.error = Some(format!("{err:#}"));
            match (&detail.marker, detail.window_ends) {
                (Some(_), Some(window_ends)) if Utc::now() + MAX_DELAY >= window_ends => {
                    Notified::Expired
                }
                (Some(_), _) => Notified::Retry(MAX_DELAY),
                (None, _) => Notified::Unknown,
            }
        }
    };
    let outcome = match record(pool, cast, detail.marker.as_ref(), &outcome).await {
        Ok(true) => outcome,
        Ok(false) => Notified::Nothing("superseded"),
        Err(err) => {
            detail.error = Some(format!("{err:#}"));
            Notified::Unknown
        }
    };
    // Neither the request nor the voter is logged.
    let label = match &outcome {
        Notified::Nothing(reason) => reason,
        Notified::Delivered => "delivered",
        Notified::Failed => "failed",
        Notified::Expired => "expired",
        Notified::Retry(_) => "retry",
        Notified::Unknown => "unknown",
    };
    let retry_in_secs = match &outcome {
        Notified::Retry(delay) => Some(delay.as_secs()),
        _ => None,
    };
    let notification = detail.notification_id.map(|id| id.to_string());
    macro_rules! log {
        ($level:ident) => {
            $level!(
                cast_vote_id = %cast.cast_vote_id,
                election_event_id = %cast.election_event_id,
                notification_id = notification,
                contract = detail.contract,
                attempt,
                http_status = detail.http_status,
                code = detail.code,
                error = detail.error,
                retry_in_secs,
                outcome = label,
                "Vote notification attempt"
            )
        };
    }
    match &outcome {
        Notified::Failed | Notified::Expired => log!(error),
        Notified::Retry(_) | Notified::Unknown => log!(warn),
        _ => log!(info),
    }
    outcome
}

/// Writes the outcome of an attempt in the vote's marker. Without a marker
/// of this task's there is nothing to write. Returns whether the marker was
/// still as the task read it: when it was not, another task of the same vote
/// has written first.
async fn record(
    pool: &Pool,
    cast: &VoteCast,
    marker: Option<&Marker>,
    outcome: &Notified,
) -> Result<bool> {
    let Some(marker) = marker else {
        return Ok(true);
    };
    let next = match outcome {
        Notified::Nothing(reason) => marker.settled(Status::NotDue, Some(reason)),
        Notified::Delivered => marker.settled(Status::Delivered, None),
        Notified::Failed => marker.settled(Status::Failed, None),
        Notified::Expired => marker.settled(Status::Expired, None),
        Notified::Retry(delay) => marker.postponed(Utc::now() + *delay),
        Notified::Unknown => return Ok(true),
    };
    let client = pool.get().await.context("Error getting DB pool")?;
    marker::replace(
        &client,
        &cast.tenant_id,
        &cast.election_event_id,
        &cast.cast_vote_id,
        marker.attempts,
        &next,
    )
    .await
}

async fn attempt_once(
    pool: &Pool,
    http: &reqwest::Client,
    cast: &VoteCast,
    attempt: u32,
    detail: &mut Detail,
) -> Result<Notified> {
    // The connection goes back before the request is sent.
    let (bound, vote, event, key) = {
        let mut client = pool.get().await.context("Error getting DB pool")?;
        let transaction = client.transaction().await?;
        let Some(vote) = load_vote(
            &transaction,
            &cast.tenant_id,
            &cast.election_event_id,
            &cast.cast_vote_id,
        )
        .await?
        else {
            return Ok(Notified::Nothing("no_vote"));
        };
        let Some(marker) = vote.notification.clone() else {
            return Ok(Notified::Nothing("no_marker"));
        };
        if !marker.is_pending() {
            return Ok(Notified::Nothing("settled"));
        }
        if marker.attempts != cast.attempts {
            return Ok(Notified::Nothing("superseded"));
        }
        detail.window_ends = Some(vote.created_at + Duration::from_secs(DEFAULT_RETRY_WINDOW_SECS));
        detail.marker = Some(marker.clone());
        let Some(settings) =
            settings::load(&transaction, &cast.tenant_id, &cast.election_event_id).await?
        else {
            return Ok(Notified::Nothing("no_settings"));
        };
        let window_ends = vote.created_at + settings.retry_window();
        detail.window_ends = Some(window_ends);
        let expired = Utc::now() >= window_ends;
        if vote.is_in_progress() {
            // Its confirmation is still to come.
            return Ok(if expired {
                Notified::Expired
            } else {
                Notified::Retry(backoff(attempt, None))
            });
        }
        if !vote.is_valid() {
            return Ok(Notified::Nothing("vote_not_valid"));
        }
        let contract = contract_for(&settings).await?;
        detail.contract = Some(contract.name().to_string());
        let authorized = marker.authorized_election_ids.as_deref();
        let required = required_elections(&transaction, &vote, authorized).await?;
        let event = vote.event(
            cast.username.clone(),
            all_ballots_cast(&transaction, &vote, &required, false).await?,
        );
        let key = match contract.notification_key(&event).await {
            Ok(Some(key)) => key,
            Ok(None) => return Ok(Notified::Nothing("no_notification")),
            Err(err) if err.is::<Refused>() => {
                detail.error = Some(format!("{err:#}"));
                return Ok(Notified::Nothing("refused"));
            }
            Err(err) => return Err(err),
        };
        detail.notification_id = Some(notification_id(
            &cast.election_event_id,
            contract.name(),
            &key,
        ));
        if already_due(&transaction, &*contract, &vote, &event, &required, &key).await? {
            return Ok(Notified::Nothing("duplicate"));
        }
        if expired {
            return Ok(Notified::Expired);
        }
        let keys: Arc<dyn Signer> = Arc::new(
            KeyRing::load(
                &transaction,
                &cast.tenant_id,
                &cast.election_event_id,
                &settings.keys,
            )
            .await?,
        );
        (
            Bound {
                settings,
                contract,
                keys,
            },
            vote,
            event,
            key,
        )
    };
    let id = notification_id(&cast.election_event_id, bound.contract.name(), &key);
    let window_ends = vote.created_at + bound.settings.retry_window();
    // A retry that would come after the window is not made.
    let retry = |delay: Duration| {
        if Utc::now() + delay >= window_ends {
            Notified::Expired
        } else {
            Notified::Retry(delay)
        }
    };
    let request = match bound.contract.build_request(&id, &event, &bound.keys).await {
        Ok(request) => request,
        Err(err) => {
            detail.error = Some(format!("build_error: {err:#}"));
            return Ok(retry(backoff(attempt, None)));
        }
    };
    let response = match send(http, request).await {
        Ok(response) => response,
        Err(err) => {
            detail.error = Some(format!("network_error: {err:#}"));
            return Ok(retry(backoff(attempt, None)));
        }
    };
    detail.http_status = Some(response.status);
    Ok(match bound.contract.classify_response(&response).await {
        Ok(Outcome::Delivered(code)) => {
            detail.code = code;
            Notified::Delivered
        }
        Ok(Outcome::Failed(code)) => {
            detail.code = code;
            Notified::Failed
        }
        Ok(Outcome::Retry(requested)) => retry(backoff(attempt, requested)),
        Err(err) => {
            detail.error = Some(format!("classify_error: {err:#}"));
            retry(backoff(attempt, None))
        }
    })
}

/// Whether the notification was already due before the vote: the voter's
/// vote before this one gave the contract the same key, so that vote sent
/// it. A voter who votes again after finishing is not notified of again.
async fn already_due(
    client: &impl GenericClient,
    contract: &dyn Contract,
    vote: &Vote,
    event: &VoterEvent,
    required: &[Uuid],
    key: &str,
) -> Result<bool> {
    let Some(previous) = previous_vote(client, vote).await? else {
        return Ok(false);
    };
    // As the previous vote left the voter, before this one.
    let before = previous.event(
        event.username.clone(),
        all_ballots_cast(client, vote, required, true).await?,
    );
    match contract.notification_key(&before).await {
        Ok(earlier) => Ok(earlier.as_deref() == Some(key)),
        Err(err) if err.is::<Refused>() => Ok(false),
        Err(err) => Err(err),
    }
}

/// The voter's last valid vote before `vote` in the election event.
async fn previous_vote(client: &impl GenericClient, vote: &Vote) -> Result<Option<Vote>> {
    let row = client
        .query_opt(
            "SELECT id, election_id, area_id, created_at \
             FROM sequent_backend.cast_vote AS vote \
             WHERE vote.tenant_id = $1 AND vote.election_event_id = $2 \
               AND vote.voter_id_string = $3 AND vote.status = $4 \
               AND vote.election_id IS NOT NULL AND vote.area_id IS NOT NULL \
               AND (vote.created_at, vote.id) < ($5::timestamptz, $6::uuid) \
             ORDER BY vote.created_at DESC, vote.id DESC LIMIT 1",
            &[
                &vote.tenant_id,
                &vote.election_event_id,
                &vote.voter_id,
                &vote.status,
                &vote.created_at,
                &vote.id,
            ],
        )
        .await
        .context("Error reading the voter's previous vote")?;
    row.map(|row| {
        Ok(Vote {
            id: row.try_get(0)?,
            election_id: row.try_get(1)?,
            area_id: row.try_get(2)?,
            created_at: row.try_get(3)?,
            notification: None,
            ..vote.clone()
        })
    })
    .transpose()
}

fn backoff(attempt: u32, requested: Option<Duration>) -> Duration {
    retry_delay(attempt, requested, rand::random::<f64>())
}

async fn send(http: &reqwest::Client, request: Request) -> Result<Response> {
    let method = reqwest::Method::from_bytes(request.method.as_bytes())
        .map_err(|_| anyhow!("The contract asked for an invalid HTTP method"))?;
    let mut builder = http
        .request(method, &request.url)
        .timeout(request.timeout.min(MAX_REQUEST_TIMEOUT))
        .body(request.body);
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    // The URL is the election event's own configuration and may carry a
    // secret path, so errors are reported without it.
    let mut response = builder.send().await.map_err(|err| err.without_url())?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_string())))
        .collect();
    let mut body = Vec::new();
    while body.len() < RESPONSE_BODY_LIMIT {
        match response.chunk().await.map_err(|err| err.without_url())? {
            Some(chunk) => body.extend_from_slice(&chunk),
            None => break,
        }
    }
    body.truncate(RESPONSE_BODY_LIMIT);
    Ok(Response {
        status,
        headers,
        body,
    })
}
