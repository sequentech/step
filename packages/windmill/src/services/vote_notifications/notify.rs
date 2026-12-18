// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sends a voter's notification once they have cast all their ballots, and
//! writes how it went in the state of the vote that carries it
//! ([`status`](super::status)).
//!
//! One decision per voter at a time: under a lock of the voter held until
//! its transaction ends, the decision reads all the voter's votes and either
//! clears the pending state of their votes or claims one pending vote, the
//! carrier, for the notification. The claim moves the carrier's next attempt
//! [`CLAIM`] ahead, so that no lock is held during the request and other
//! decisions leave the carrier alone meanwhile. The outcome is written on the
//! carrier as long as the claim is still the one it took.

use crate::postgres::cast_vote::{get_voter_votes_for_notification, set_vote_notification_state};
use crate::services::vote_notifications::backoff::{retry_delay, MAX_DELAY};
use crate::services::vote_notifications::event::{Areas, Completion, Vote};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::settings::{self, Settings};
use crate::services::vote_notifications::status::{Status, CLAIM};
use crate::services::vote_notifications::webhook::{
    classify, notification_claims, Notification, Outcome, Response, WebhookConfig,
    JWS_CONTENT_TYPE, JWT_TYPE, NAME, REQUEST_TIMEOUT,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::{Pool, Transaction};
use reqwest::header::{CONTENT_TYPE, RETRY_AFTER};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::time::Duration;
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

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

/// The ID of a voter's notification in an election event. It is made of
/// them, so every attempt, a vote sent twice and the reconciliation all give
/// the same notification the same ID.
pub(super) fn notification_id(election_event_id: &Uuid, voter_id: &str) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(b"vote-notification\0");
    hash.update(election_event_id.as_bytes());
    hash.update(NAME.as_bytes());
    hash.update(b"\0");
    hash.update(voter_id.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.finalize()[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// A voter whose notification may be due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Voter {
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub voter_id: String,
}

/// How a decision ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Notified {
    /// No request was sent.
    Nothing(&'static str),
    Delivered,
    /// Refused for good by the endpoint, or the voter has no username.
    Failed,
    /// Not delivered within the retry window.
    Expired,
    /// Not delivered yet: the review sends it again after this long.
    Retry(Duration),
    /// The votes could not be read or written. They are as they were, and
    /// the review decides again.
    Unknown,
}

/// What an attempt is logged with. Neither the request nor the voter is.
#[derive(Default)]
struct Detail {
    carrier: Option<Uuid>,
    notification_id: Option<Uuid>,
    http_status: Option<u16>,
    code: Option<String>,
    error: Option<String>,
}

/// A notification the decision claimed a carrier for.
struct Claimed {
    carrier: Uuid,
    /// The carrier's next attempt as the claim wrote it.
    claimed_until: DateTime<Utc>,
    settings: Settings,
    keys: KeyRing,
    notification: Notification,
    window_ends: DateTime<Utc>,
}

enum Decision {
    Done(Notified),
    Send(Claimed),
}

/// Decides whether `voter` is to be notified of now and, if so, sends the
/// request once and writes the outcome on the vote that carries it. The
/// receiver knows the voter by `username`; without one the notification
/// fails.
#[instrument(skip_all)]
pub(crate) async fn notify_voter(
    pool: &Pool,
    http: &reqwest::Client,
    voter: &Voter,
    username: Option<&str>,
) -> Notified {
    let mut detail = Detail::default();
    let outcome = match attempt(pool, http, voter, username, &mut detail).await {
        Ok(outcome) => outcome,
        Err(err) => {
            detail.error = Some(format!("{err:#}"));
            Notified::Unknown
        }
    };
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
    let carrier = detail.carrier.map(|id| id.to_string());
    let notification = detail.notification_id.map(|id| id.to_string());
    macro_rules! log {
        ($level:ident) => {
            $level!(
                election_event_id = %voter.election_event_id,
                cast_vote_id = carrier,
                notification_id = notification,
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
        Notified::Nothing(_) | Notified::Delivered => log!(info),
    }
    outcome
}

// No `err`: the error of settings that cannot be read can quote them.
async fn attempt(
    pool: &Pool,
    http: &reqwest::Client,
    voter: &Voter,
    username: Option<&str>,
    detail: &mut Detail,
) -> Result<Notified> {
    let claimed = match decide(pool, voter, username, detail).await? {
        Decision::Done(outcome) => return Ok(outcome),
        Decision::Send(claimed) => claimed,
    };
    let outcome = send_claimed(http, voter, &claimed, detail).await;
    let (status, next_attempt_at) = match &outcome {
        Notified::Delivered => (Status::Delivered, None),
        Notified::Retry(delay) => (Status::Pending, Some(Utc::now() + *delay)),
        _ => (Status::Failed, None),
    };
    let mut client = pool.get().await.context("Error getting DB pool")?;
    let transaction = client.transaction().await?;
    let written = set_vote_notification_state(
        &transaction,
        &voter.tenant_id,
        &voter.election_event_id,
        &claimed.carrier,
        Some(claimed.claimed_until),
        Some(status),
        next_attempt_at,
    )
    .await?;
    transaction.commit().await?;
    // Another decision took the carrier after the claim ran out.
    Ok(if written {
        outcome
    } else {
        Notified::Nothing("superseded")
    })
}

/// The voter's lock, held until the end of the transaction. A decision that
/// waits more than a few seconds for it gives up and leaves the voter to the
/// review.
async fn lock_voter(transaction: &Transaction<'_>, voter: &Voter) -> Result<()> {
    transaction
        .batch_execute("SET LOCAL lock_timeout = '5s'")
        .await?;
    let key = format!(
        "vote_notification:{}:{}:{}",
        voter.tenant_id, voter.election_event_id, voter.voter_id
    );
    transaction
        .execute(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
            &[&key],
        )
        .await
        .context("Error taking the voter's lock")?;
    Ok(())
}

/// Writes the notification state of a pending vote, as long as it is still
/// as it was read.
async fn set_state(
    transaction: &Transaction<'_>,
    vote: &Vote,
    status: Option<Status>,
    next_attempt_at: Option<DateTime<Utc>>,
) -> Result<bool> {
    set_vote_notification_state(
        transaction,
        &vote.tenant_id,
        &vote.election_event_id,
        &vote.id,
        vote.next_attempt_at,
        status,
        next_attempt_at,
    )
    .await
}

/// Clears the pending state of `votes`: they carry no notification.
async fn clear(transaction: &Transaction<'_>, votes: &[&Vote]) -> Result<()> {
    for vote in votes {
        set_state(transaction, vote, None, None).await?;
    }
    Ok(())
}

/// The delay before the next attempt for something `since` old.
fn backoff(since: DateTime<Utc>, requested: Option<Duration>) -> Duration {
    let age = (Utc::now() - since).to_std().unwrap_or_default();
    retry_delay(age, requested, rand::random::<f64>())
}

/// The vote that carries the voter's notification: the pending vote whose
/// next attempt is set, which is being sent or is to be sent again, or else
/// the newest pending valid vote, or else the newest pending vote.
fn carrier<'a>(pending: &[&'a Vote]) -> &'a Vote {
    pending
        .iter()
        .find(|vote| vote.next_attempt_at.is_some())
        .or_else(|| pending.iter().rev().find(|vote| vote.is_valid()))
        .or_else(|| pending.last())
        .copied()
        .expect("a voter with a pending vote")
}

/// Reads the voter's votes under their lock and decides: nothing to send, or
/// a notification with the carrier claimed for it.
async fn decide(
    pool: &Pool,
    voter: &Voter,
    username: Option<&str>,
    detail: &mut Detail,
) -> Result<Decision> {
    let mut client = pool.get().await.context("Error getting DB pool")?;
    let transaction = client.transaction().await?;
    lock_voter(&transaction, voter).await?;
    let votes = get_voter_votes_for_notification(
        &transaction,
        &voter.tenant_id,
        &voter.election_event_id,
        &voter.voter_id,
    )
    .await?;
    let pending: Vec<&Vote> = votes.iter().filter(|vote| vote.is_pending()).collect();
    if pending.is_empty() {
        return Ok(Decision::Done(Notified::Nothing("nothing_pending")));
    }
    let decision = match settings::load(&transaction, &voter.tenant_id).await {
        Ok(Some(settings)) => {
            decide_with(
                &transaction,
                voter,
                username,
                &votes,
                &pending,
                settings,
                detail,
            )
            .await?
        }
        Ok(None) => {
            clear(&transaction, &pending).await?;
            Decision::Done(Notified::Nothing("no_settings"))
        }
        // They may be corrected: decide again later.
        Err(err) => {
            detail.error = Some(format!("{err:#}"));
            let next_attempt_at = Utc::now() + MAX_DELAY;
            for vote in &pending {
                set_state(
                    &transaction,
                    vote,
                    Some(Status::Pending),
                    Some(next_attempt_at),
                )
                .await?;
            }
            Decision::Done(Notified::Retry(MAX_DELAY))
        }
    };
    transaction.commit().await?;
    Ok(decision)
}

async fn decide_with(
    transaction: &Transaction<'_>,
    voter: &Voter,
    username: Option<&str>,
    votes: &[Vote],
    pending: &[&Vote],
    settings: Settings,
    detail: &mut Detail,
) -> Result<Decision> {
    let now = Utc::now();
    if votes.iter().any(|vote| {
        matches!(
            vote.notification,
            Some(Status::Delivered) | Some(Status::Failed)
        )
    }) {
        clear(transaction, pending).await?;
        return Ok(Decision::Done(Notified::Nothing("already_notified")));
    }
    let valid: Vec<&Vote> = votes.iter().filter(|vote| vote.is_valid()).collect();
    let Some(Completion { voted_at, .. }) =
        Areas::default().completion(transaction, &valid).await?
    else {
        return not_finished(transaction, pending, &settings, now).await;
    };
    let carrier = carrier(pending);
    detail.carrier = Some(carrier.id);
    let others: Vec<&Vote> = pending
        .iter()
        .copied()
        .filter(|vote| vote.id != carrier.id)
        .collect();
    clear(transaction, &others).await?;
    if carrier.next_attempt_at.is_some_and(|at| at > now) {
        return Ok(Decision::Done(Notified::Nothing("not_due")));
    }
    let id = notification_id(&voter.election_event_id, &voter.voter_id);
    detail.notification_id = Some(id);
    let window_ends = voted_at + settings.retry_window();
    if now >= window_ends {
        set_state(transaction, carrier, Some(Status::Failed), None).await?;
        return Ok(Decision::Done(Notified::Expired));
    }
    let Some(username) = username.filter(|name| !name.is_empty()) else {
        detail.error = Some("The voter has no username".to_string());
        set_state(transaction, carrier, Some(Status::Failed), None).await?;
        return Ok(Decision::Done(Notified::Failed));
    };
    let keys = KeyRing::load(transaction, &voter.tenant_id, &settings.keys).await;
    let claimed_until = now + CLAIM;
    if !set_state(
        transaction,
        carrier,
        Some(Status::Pending),
        Some(claimed_until),
    )
    .await?
    {
        return Ok(Decision::Done(Notified::Nothing("superseded")));
    }
    Ok(Decision::Send(Claimed {
        carrier: carrier.id,
        claimed_until,
        settings,
        keys,
        notification: Notification {
            id,
            username: username.to_string(),
            voted_at,
        },
        window_ends,
    }))
}

/// The voter has ballots left. A vote whose confirmation is still to come
/// may finish them: it stays pending and is looked at again after the
/// backoff, until the retry window counted from it ends. The other votes
/// carry no notification.
async fn not_finished(
    transaction: &Transaction<'_>,
    pending: &[&Vote],
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<Decision> {
    let mut waiting = false;
    for vote in pending {
        if vote.is_in_progress() && now < vote.created_at + settings.retry_window() {
            waiting = true;
            if vote.next_attempt_at.map_or(true, |at| at <= now) {
                let next_attempt_at = now + backoff(vote.created_at, None);
                set_state(
                    transaction,
                    vote,
                    Some(Status::Pending),
                    Some(next_attempt_at),
                )
                .await?;
            }
        } else {
            set_state(transaction, vote, None, None).await?;
        }
    }
    Ok(Decision::Done(Notified::Nothing(if waiting {
        "waiting_for_confirmation"
    } else {
        "not_finished"
    })))
}

/// Signs and sends the claimed notification once.
async fn send_claimed(
    http: &reqwest::Client,
    voter: &Voter,
    claimed: &Claimed,
    detail: &mut Detail,
) -> Notified {
    let retry = |requested| {
        let delay = backoff(claimed.notification.voted_at, requested);
        if Utc::now() + delay >= claimed.window_ends {
            Notified::Expired
        } else {
            Notified::Retry(delay)
        }
    };
    // Signed again for every attempt.
    let claims = notification_claims(
        &voter.tenant_id,
        &voter.election_event_id,
        &claimed.notification,
        &claimed.settings.webhook,
        Utc::now(),
    );
    let jws = match claimed.keys.jws_sign(&claims.to_string(), Some(JWT_TYPE)) {
        Ok(jws) => jws,
        Err(err) => {
            detail.error = Some(format!("build_error: {err:#}"));
            return retry(None);
        }
    };
    let http = match endpoint_client(http, &claimed.settings.webhook) {
        Ok(http) => http,
        Err(err) => {
            detail.error = Some(format!("build_error: {err:#}"));
            return retry(None);
        }
    };
    let response = match send(&http, &claimed.settings.webhook.endpoint, jws).await {
        Ok(response) => response,
        Err(err) => {
            detail.error = Some(format!("network_error: {err:#}"));
            return retry(None);
        }
    };
    detail.http_status = Some(response.status);
    match classify(&response, &claimed.settings.webhook) {
        Outcome::Delivered(code) => {
            detail.code = code;
            Notified::Delivered
        }
        Outcome::Failed(code) => {
            detail.code = code;
            Notified::Failed
        }
        Outcome::Retry(requested) => retry(requested),
    }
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
