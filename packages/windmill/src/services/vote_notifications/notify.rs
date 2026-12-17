// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sends the notification of an accepted vote and writes how it went in the
//! vote's [`marker`](crate::services::vote_notifications::marker).

use crate::postgres::cast_vote::{
    compare_and_set_cast_vote_notification_marker, get_cast_vote_for_notification,
};
use crate::services::vote_notifications::backoff::{retry_delay, MAX_DELAY};
use crate::services::vote_notifications::event::{notification_due, Due, Vote};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::marker::{Marker, Status};
use crate::services::vote_notifications::settings::{
    self, EventPolicies, DEFAULT_RETRY_WINDOW_SECS,
};
use crate::services::vote_notifications::webhook::{
    classify, notification_claims, Notification, Outcome, Response, WebhookConfig,
    JWS_CONTENT_TYPE, JWT_TYPE, NAME, REQUEST_TIMEOUT,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use reqwest::header::{CONTENT_TYPE, RETRY_AFTER};
use sequent_core::types::vote_notification::VoteNotificationPolicy;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::time::Duration;
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

/// Why a vote cast while notifications were on gives none once the tenant
/// or the election event has turned them off.
pub(crate) const DISABLED: &str = "disabled";

/// The part of a response body that is read.
const RESPONSE_BODY_LIMIT: usize = 64 * 1024;

/// The HTTP client notifications are sent with. Redirects are not followed:
/// a signed notification goes to the configured endpoint only.
pub(crate) fn http_client() -> Result<reqwest::Client> {
    client_builder()
        .build()
        .context("Error creating the HTTP client")
}

fn client_builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
}

/// The HTTP client for a tenant's endpoint: the shared one, or, when the
/// settings trust certificates of their own, one that trusts them too.
pub(super) fn endpoint_client<'a>(
    shared: &'a reqwest::Client,
    webhook: &WebhookConfig,
) -> Result<Cow<'a, reqwest::Client>> {
    let certificates = webhook.trusted_certificates()?;
    if certificates.is_empty() {
        return Ok(Cow::Borrowed(shared));
    }
    let client = certificates
        .into_iter()
        .fold(client_builder(), |builder, certificate| {
            builder.add_root_certificate(certificate)
        })
        .build()
        .context("Error creating the HTTP client")?;
    Ok(Cow::Owned(client))
}

/// The ID of a voter's notification in an election event: of the election
/// too, when each election is notified of on its own, and of the vote, when
/// the voter had been notified of already. It is made of them, so every
/// attempt, a vote sent twice and the reconciliation all give the same
/// notification the same ID.
pub(super) fn notification_id(
    election_event_id: &Uuid,
    voter_id: &str,
    election_id: Option<&Uuid>,
    cast_vote_id: Option<&Uuid>,
) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(b"vote-notification\0");
    hash.update(election_event_id.as_bytes());
    hash.update(NAME.as_bytes());
    hash.update(b"\0");
    hash.update(voter_id.as_bytes());
    if let Some(election_id) = election_id {
        hash.update(b"\0election\0");
        hash.update(election_id.as_bytes());
    }
    if let Some(cast_vote_id) = cast_vote_id {
        hash.update(b"\0vote\0");
        hash.update(cast_vote_id.as_bytes());
    }
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.finalize()[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// The election a notification of `vote` names: its own, when each election
/// is notified of on its own.
pub(super) fn notified_election(vote: &Vote, policies: &EventPolicies) -> Option<Uuid> {
    (policies.notify == VoteNotificationPolicy::EachElection).then_some(vote.election_id)
}

/// The ID of the notification `vote` gives.
pub(super) fn notification_id_of(vote: &Vote, policies: &EventPolicies, due: Due) -> Uuid {
    notification_id(
        &vote.election_event_id,
        &vote.voter_id,
        notified_election(vote, policies).as_ref(),
        (due == Due::Again).then_some(&vote.id),
    )
}

/// The vote a notification may be due for, as the task carries it.
#[derive(Debug, Clone)]
pub(crate) struct VoteCast {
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
pub(crate) enum Notified {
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
    /// What the election event notifies of, once its policies are read.
    policy: Option<VoteNotificationPolicy>,
    /// The election the notification names, when it names one.
    election_id: Option<Uuid>,
    http_status: Option<u16>,
    code: Option<String>,
    error: Option<String>,
}

/// Notifies of the vote if the policies of its election event say so: reads
/// from the committed votes whether it is the one that finishes its voter,
/// or their first in its election, and sends the request once. The outcome is written in the vote's marker. A
/// vote that is not valid yet, settings or keys that cannot be read and an
/// answer that asks for it give [`Notified::Retry`] until the retry window,
/// counted from the vote, ends.
#[instrument(skip_all)]
pub(crate) async fn notify_vote(pool: &Pool, http: &reqwest::Client, cast: &VoteCast) -> Notified {
    let attempt = cast.attempts.saturating_add(1);
    let mut detail = Detail::default();
    let outcome = match attempt_once(pool, http, cast, attempt, &mut detail).await {
        Ok(outcome) => outcome,
        // The database, the settings or the key: they may come back.
        Err(err) => {
            detail.error = Some(format!("{err:#}"));
            match (&detail.marker, detail.window_ends) {
                (Some(_), Some(window_ends)) => retry_until(window_ends, MAX_DELAY),
                (Some(_), None) => Notified::Retry(MAX_DELAY),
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
    let policy = detail.policy.map(|policy| policy.to_string());
    let election = detail.election_id.map(|id| id.to_string());
    macro_rules! log {
        ($level:ident) => {
            $level!(
                cast_vote_id = %cast.cast_vote_id,
                election_event_id = %cast.election_event_id,
                notification_id = notification,
                policy,
                election_id = election,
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
#[instrument(skip_all, err)]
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
    let mut client = pool.get().await.context("Error getting DB pool")?;
    let transaction = client.transaction().await?;
    let written = compare_and_set_cast_vote_notification_marker(
        &transaction,
        &cast.tenant_id,
        &cast.election_event_id,
        &cast.cast_vote_id,
        marker.attempts,
        &next,
    )
    .await?;
    transaction.commit().await?;
    Ok(written)
}

// No `err`: the error of settings that cannot be read can quote them.
#[instrument(skip_all)]
async fn attempt_once(
    pool: &Pool,
    http: &reqwest::Client,
    cast: &VoteCast,
    attempt: u32,
    detail: &mut Detail,
) -> Result<Notified> {
    // The connection goes back before the request is sent.
    let (settings, keys, notification, window_ends) = {
        let mut client = pool.get().await.context("Error getting DB pool")?;
        let transaction = client.transaction().await?;
        let Some(vote) = get_cast_vote_for_notification(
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
        let Some(settings) = settings::load(&transaction, &cast.tenant_id).await? else {
            return Ok(Notified::Nothing("no_settings"));
        };
        let window_ends = vote.created_at + settings.retry_window();
        detail.window_ends = Some(window_ends);
        // Turned off since the vote was cast: its notification is not sent,
        // and turning them on again does not send it.
        let policies =
            settings::event_policies(&transaction, &cast.tenant_id, &cast.election_event_id)
                .await?;
        detail.policy = Some(policies.notify);
        if !settings.is_enabled() || !policies.is_enabled() {
            return Ok(Notified::Nothing(DISABLED));
        }
        if vote.is_in_progress() {
            // Its confirmation is still to come.
            return Ok(retry_until(window_ends, backoff(attempt, None)));
        }
        if !vote.is_valid() {
            return Ok(Notified::Nothing("vote_not_valid"));
        }
        let authorized = marker.authorized_election_ids.as_deref();
        let due = notification_due(&transaction, &vote, &policies, authorized).await?;
        if due == Due::Nothing {
            return Ok(Notified::Nothing("no_notification"));
        }
        // The receiver knows the voter by their username, so a voter
        // without one cannot be notified of.
        let Some(username) = cast.username.clone().filter(|name| !name.is_empty()) else {
            detail.error = Some("The voter has no username".to_string());
            return Ok(Notified::Nothing("refused"));
        };
        let id = notification_id_of(&vote, &policies, due);
        detail.notification_id = Some(id);
        detail.election_id = notified_election(&vote, &policies);
        // Another vote of the voter is the one notified of, and it sends
        // the notification: a voter who votes again is not notified of
        // again unless the election event says so, and neither is one whose
        // earlier votes are sent late.
        if !due.notifies() {
            return Ok(Notified::Nothing("duplicate"));
        }
        if Utc::now() >= window_ends {
            return Ok(Notified::Expired);
        }
        let keys = KeyRing::load(&transaction, &cast.tenant_id, &settings.keys).await?;
        let notification = Notification {
            id,
            username,
            election_id: notified_election(&vote, &policies),
            voted_at: vote.created_at,
        };
        (settings, keys, notification, window_ends)
    };
    // Signed again for every attempt.
    let claims = notification_claims(
        &cast.tenant_id,
        &cast.election_event_id,
        &notification,
        &settings.webhook,
        Utc::now(),
    );
    let jws = match keys.jws_sign(&claims.to_string(), Some(JWT_TYPE)) {
        Ok(jws) => jws,
        Err(err) => {
            detail.error = Some(format!("build_error: {err:#}"));
            return Ok(retry_until(window_ends, backoff(attempt, None)));
        }
    };
    let http = match endpoint_client(http, &settings.webhook) {
        Ok(http) => http,
        Err(err) => {
            detail.error = Some(format!("build_error: {err:#}"));
            return Ok(retry_until(window_ends, backoff(attempt, None)));
        }
    };
    let response = match send(&http, &settings.webhook.endpoint, jws).await {
        Ok(response) => response,
        Err(err) => {
            detail.error = Some(format!("network_error: {err:#}"));
            return Ok(retry_until(window_ends, backoff(attempt, None)));
        }
    };
    detail.http_status = Some(response.status);
    Ok(match classify(&response, &settings.webhook) {
        Outcome::Delivered(code) => {
            detail.code = code;
            Notified::Delivered
        }
        Outcome::Failed(code) => {
            detail.code = code;
            Notified::Failed
        }
        Outcome::Retry(requested) => retry_until(window_ends, backoff(attempt, requested)),
    })
}

/// A retry after `delay`, unless it would come after the retry window.
fn retry_until(window_ends: DateTime<Utc>, delay: Duration) -> Notified {
    if Utc::now() + delay >= window_ends {
        Notified::Expired
    } else {
        Notified::Retry(delay)
    }
}

fn backoff(attempt: u32, requested: Option<Duration>) -> Duration {
    retry_delay(attempt, requested, rand::random::<f64>())
}

#[instrument(skip_all, err)]
pub(super) async fn send(http: &reqwest::Client, endpoint: &str, jws: String) -> Result<Response> {
    // The URL is the tenant's own configuration and may carry a
    // secret path, so errors are reported without it.
    let mut response = http
        .post(endpoint)
        .timeout(REQUEST_TIMEOUT)
        .header(CONTENT_TYPE, JWS_CONTENT_TYPE)
        .body(jws)
        .send()
        .await
        .map_err(|err| err.without_url())?;
    let status = response.status().as_u16();
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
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
        retry_after,
        body,
    })
}
