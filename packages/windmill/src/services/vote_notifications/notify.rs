// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sends the notifications a voter's votes give, and writes how each went in
//! the state of the vote that carries it ([`status`](super::status)).
//!
//! One decision per voter at a time: under a lock of the voter held until
//! its transaction ends, the decision reads all the voter's votes, pairs the
//! notifications they give with the votes that carry them
//! ([`carriers`](super::carriers)), settles the votes that carry none and
//! claims the first carrier. The claim moves the carrier's next attempt
//! [`CLAIM`] ahead, so that no lock is held during the request and other
//! decisions leave the carrier alone meanwhile. The outcome is written on the
//! carrier as long as the claim is still the one it took. A voter with more
//! notifications to be sent is then decided on again.

use crate::postgres::cast_vote::{get_voter_votes_for_notification, set_vote_notification_state};
use crate::services::vote_notifications::backoff::{retry_delay, MAX_DELAY};
use crate::services::vote_notifications::carriers::{carriers, Carriers};
use crate::services::vote_notifications::event::{Areas, Vote};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::receivers::Receivers;
use crate::services::vote_notifications::settings::{self, EventPolicies, Settings};
use crate::services::vote_notifications::slots::{with_connection, Slots};
use crate::services::vote_notifications::status::{State, Status, CLAIM};
use crate::services::vote_notifications::webhook::{
    classify, notification_claims, Notification, Outcome, Response, WebhookConfig,
    JWS_CONTENT_TYPE, JWT_TYPE, REQUEST_TIMEOUT,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use dashmap::DashMap;
use deadpool_postgres::{Client, Pool, Transaction};
use reqwest::header::{CONTENT_TYPE, RETRY_AFTER};
use reqwest::StatusCode;
use sequent_core::types::vote_notification::VoteNotificationPolicy;
use std::sync::LazyLock;
use std::time::Duration;
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

/// The part of a response body that is read.
const RESPONSE_BODY_LIMIT: usize = 64 * 1024;

/// Nothing is sent: the voter's notifications are being sent, or are to be
/// sent again later.
const WAITING: &str = "waiting";
/// Another decision took the carrier.
const SUPERSEDED: &str = "superseded";

/// The HTTP client notifications are sent with. It connects only to the
/// endpoints the deployment allows. Redirects are not followed: a signed
/// notification goes to the configured endpoint only.
pub(crate) fn http_client() -> Result<reqwest::Client> {
    client_builder()
        .build()
        .context("Error creating the HTTP client")
}

fn client_builder() -> reqwest::ClientBuilder {
    Receivers::allowed()
        .limit(reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()))
}

/// The HTTP client for a tenant's endpoint: the shared one, or, when the
/// settings trust certificates of their own, one that trusts them too.
///
/// The clients are kept, by the certificates they trust: a new one reads all
/// the public certificate authorities, which takes longer than the rest of
/// an attempt, and opens a connection of its own.
pub(super) fn endpoint_client(
    shared: &reqwest::Client,
    webhook: &WebhookConfig,
) -> Result<reqwest::Client> {
    static CLIENTS: LazyLock<DashMap<String, reqwest::Client>> = LazyLock::new(DashMap::new);
    let Some(pem) = &webhook.trusted_certificates else {
        return Ok(shared.clone());
    };
    if let Some(client) = CLIENTS.get(pem) {
        return Ok(client.clone());
    }
    let client = webhook
        .trusted_certificates()?
        .into_iter()
        .fold(client_builder(), |builder, certificate| {
            builder.add_root_certificate(certificate)
        })
        .build()
        .context("Error creating the HTTP client")?;
    CLIENTS.insert(pem.clone(), client.clone());
    Ok(client)
}

/// A voter whose votes may give a notification.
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

impl Notified {
    /// Whether the notification will not be attempted again.
    fn is_final(&self) -> bool {
        matches!(
            self,
            Notified::Delivered | Notified::Failed | Notified::Expired
        )
    }
}

/// What an attempt is logged with. Neither the request nor the voter is.
#[derive(Default)]
struct Detail {
    policy: Option<VoteNotificationPolicy>,
    carrier: Option<Uuid>,
    notification_id: Option<Uuid>,
    election_id: Option<Uuid>,
    http_status: Option<u16>,
    code: Option<String>,
    error: Option<String>,
    /// Whether the voter has more notifications to be sent now.
    more: bool,
}

/// A notification the decision claimed a carrier for.
struct Claimed {
    carrier: Uuid,
    /// The carrier's state as the claim wrote it.
    claim: State,
    settings: Settings,
    keys: KeyRing,
    notification: Notification,
    /// When the notification could first be sent.
    since: DateTime<Utc>,
    window_ends: DateTime<Utc>,
}

enum Decision {
    Done(Notified),
    Send(Claimed),
}

/// Decides which notifications of `voter` are to be sent now, sends each
/// once and writes its outcome on the vote that carries it. The receiver
/// knows the voter by `username`; without one the notification fails.
///
/// The notifications are sent one after the other, until one has to be sent
/// again: the endpoint may be down, and the review sends the ones left.
/// Returns how the last decision ended.
#[instrument(skip_all)]
pub(crate) async fn notify_voter(
    pool: &Pool,
    http: &reqwest::Client,
    voter: &Voter,
    username: Option<&str>,
) -> Notified {
    loop {
        let mut detail = Detail::default();
        let outcome = match attempt(pool, http, voter, username, &mut detail).await {
            Ok(outcome) => outcome,
            Err(err) => {
                detail.error = Some(format!("{err:#}"));
                Notified::Unknown
            }
        };
        log_attempt(voter, &outcome, &detail);
        if !(detail.more && outcome.is_final()) {
            return outcome;
        }
    }
}

fn log_attempt(voter: &Voter, outcome: &Notified, detail: &Detail) {
    let label = match outcome {
        Notified::Nothing(reason) => reason,
        Notified::Delivered => "delivered",
        Notified::Failed => "failed",
        Notified::Expired => "expired",
        Notified::Retry(_) => "retry",
        Notified::Unknown => "unknown",
    };
    let retry_in_secs = match outcome {
        Notified::Retry(delay) => Some(delay.as_secs()),
        _ => None,
    };
    let policy = detail.policy.map(|policy| policy.to_string());
    let carrier = detail.carrier.map(|id| id.to_string());
    let notification = detail.notification_id.map(|id| id.to_string());
    let election = detail.election_id.map(|id| id.to_string());
    macro_rules! log {
        ($level:ident) => {
            $level!(
                election_event_id = %voter.election_event_id,
                policy,
                cast_vote_id = carrier,
                notification_id = notification,
                election_id = election,
                http_status = detail.http_status,
                code = detail.code,
                error = detail.error,
                retry_in_secs,
                outcome = label,
                "Vote notification attempt"
            )
        };
    }
    match outcome {
        Notified::Failed | Notified::Expired => log!(error),
        Notified::Retry(_) | Notified::Unknown => log!(warn),
        Notified::Nothing(_) | Notified::Delivered => log!(info),
    }
}

async fn attempt(
    pool: &Pool,
    http: &reqwest::Client,
    voter: &Voter,
    username: Option<&str>,
    detail: &mut Detail,
) -> Result<Notified> {
    let decision = with_connection(pool, async |client| {
        decide(client, voter, username, detail).await
    });
    let claimed = match decision.await? {
        Decision::Done(outcome) => return Ok(outcome),
        Decision::Send(claimed) => claimed,
    };
    let outcome = send_claimed(http, voter, &claimed, detail).await;
    let id = claimed.claim.id;
    let state = match &outcome {
        Notified::Delivered => State::settled(Status::Delivered, id),
        Notified::Retry(delay) => State::pending(id, Utc::now() + *delay),
        Notified::Expired => State::settled(Status::Expired, id),
        _ => State::settled(Status::Failed, id),
    };
    let written = with_connection(pool, async |client| {
        let transaction = state_transaction(client).await?;
        let written =
            set_vote_notification_state(&transaction, &claimed.carrier, &claimed.claim, &state)
                .await?;
        transaction.commit().await?;
        Ok(written)
    })
    .await?;
    // Another decision took the carrier after the claim ran out.
    Ok(if written {
        outcome
    } else {
        Notified::Nothing(SUPERSEDED)
    })
}

/// A transaction that writes notification states. Its commit does not wait
/// for the disk, which the commits of the votes need. States lost because
/// the database stopped before it wrote them are decided on again, and their
/// notifications sent again with the same IDs.
pub(super) async fn state_transaction(client: &mut Client) -> Result<Transaction<'_>> {
    let transaction = client.transaction().await?;
    transaction
        .batch_execute("SET LOCAL synchronous_commit = off")
        .await?;
    Ok(transaction)
}

/// The voter's lock, held until the end of the transaction. A decision that
/// waits more than a few seconds for it gives up and leaves the voter to the
/// review.
pub(super) async fn lock_voter(transaction: &Transaction<'_>, voter: &Voter) -> Result<()> {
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

/// Writes the notification state of a vote, as long as it is still as it was
/// read.
async fn set_state(transaction: &Transaction<'_>, vote: &Vote, state: &State) -> Result<bool> {
    set_vote_notification_state(transaction, &vote.id, &vote.notification, state).await
}

/// The delay before the next attempt for something `since` old.
fn backoff(since: DateTime<Utc>, requested: Option<Duration>) -> Duration {
    let age = (Utc::now() - since).to_std().unwrap_or_default();
    retry_delay(age, requested, rand::random::<f64>())
}

/// Reads the voter's votes under their lock and decides: nothing to send, or
/// a notification with its carrier claimed.
async fn decide(
    client: &mut Client,
    voter: &Voter,
    username: Option<&str>,
    detail: &mut Detail,
) -> Result<Decision> {
    let transaction = state_transaction(client).await?;
    lock_voter(&transaction, voter).await?;
    let votes = get_voter_votes_for_notification(
        &transaction,
        &voter.tenant_id,
        &voter.election_event_id,
        &voter.voter_id,
    )
    .await?;
    let now = Utc::now();
    let (held, open): (Vec<&Vote>, Vec<&Vote>) = votes
        .iter()
        .filter(|vote| vote.notification.is_pending())
        .partition(|vote| vote.notification.is_held(now));
    if open.is_empty() {
        let reason = if held.is_empty() {
            "nothing_pending"
        } else {
            WAITING
        };
        return Ok(Decision::Done(Notified::Nothing(reason)));
    }
    let policies =
        settings::event_policies(&transaction, &voter.tenant_id, &voter.election_event_id).await?;
    detail.policy = Some(policies.notify);
    let settings = if policies.is_enabled() {
        settings::load_enabled(&transaction, &voter.tenant_id).await
    } else {
        Ok(None)
    };
    let decision = match settings {
        Ok(Some(settings)) => {
            decide_with(
                &transaction,
                voter,
                username,
                &votes,
                &policies,
                settings,
                detail,
            )
            .await?
        }
        // Turned off since the votes were cast: they are left as the ones
        // cast while notifications are off, of which the discarded ones cannot
        // be sent again. When one of these carried a notification, the valid
        // votes settled with none are left so too: one of them can give it now.
        Ok(None) => {
            let discarded_carrier = open
                .iter()
                .any(|vote| vote.notification.id.is_some() && !vote.is_valid());
            let settled_with_none = votes.iter().filter(|vote| {
                discarded_carrier
                    && vote.is_valid()
                    && vote.notification.status == Some(Status::NotDue)
            });
            for vote in open.iter().copied().chain(settled_with_none) {
                set_state(&transaction, vote, &State::default()).await?;
            }
            Decision::Done(Notified::Nothing("disabled"))
        }
        // They may be corrected: decide again later. The error is logged
        // without its causes, which can quote the settings.
        Err(err) => {
            detail.error = Some(err.to_string());
            for vote in &open {
                let state = State::pending(vote.notification.id, now + MAX_DELAY);
                set_state(&transaction, vote, &state).await?;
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
    policies: &EventPolicies,
    settings: Settings,
    detail: &mut Detail,
) -> Result<Decision> {
    let valid: Vec<&Vote> = votes.iter().filter(|vote| vote.is_valid()).collect();
    let given = Areas::default()
        .given(transaction, policies, &valid)
        .await?;
    let now = Utc::now();
    let Carriers {
        due,
        unconfirmed,
        given_up,
        not_due,
    } = carriers(votes, &given, settings.retry_window(), now);
    for vote in &not_due {
        set_state(transaction, vote, &State::settled(Status::NotDue, None)).await?;
    }
    for vote in &given_up {
        set_state(transaction, vote, &State::settled(Status::Expired, None)).await?;
    }
    for vote in unconfirmed
        .iter()
        .filter(|vote| vote.notification.is_due(now))
    {
        let state = State::pending(None, now + backoff(vote.since(), None));
        set_state(transaction, vote, &state).await?;
    }
    let Some(((carrier, first), others)) = due.split_first() else {
        if let Some(vote) = given_up.first() {
            detail.carrier = Some(vote.id);
            detail.error = Some("The vote was not confirmed within the retry window".to_string());
            return Ok(Decision::Done(Notified::Expired));
        }
        let reason = if !unconfirmed.is_empty() {
            "waiting_for_confirmation"
        } else if votes.iter().any(|vote| vote.notification.is_held(now)) {
            WAITING
        } else if given.is_empty() {
            "no_notification"
        } else {
            "already_notified"
        };
        return Ok(Decision::Done(Notified::Nothing(reason)));
    };
    for (vote, given) in others {
        if vote.notification.id != Some(given.id) {
            set_state(transaction, vote, &State::pending(Some(given.id), now)).await?;
        }
    }
    detail.more = !others.is_empty();
    detail.carrier = Some(carrier.id);
    detail.notification_id = Some(first.id);
    detail.election_id = first.election_id;

    // The window starts when the notification could first be sent: with the
    // vote that gives it or the one that carries it, a later one when the
    // first was cast while notifications were off. It starts again when the
    // voter's votes are left pending again, whichever of them carries it.
    let since = votes
        .iter()
        .filter_map(|vote| vote.requested_at)
        .fold(first.voted_at.max(carrier.created_at), Ord::max);
    let window_ends = since + settings.retry_window();
    if now >= window_ends {
        let state = State::settled(Status::Expired, Some(first.id));
        set_state(transaction, carrier, &state).await?;
        return Ok(Decision::Done(Notified::Expired));
    }
    let Some(username) = username.filter(|name| !name.is_empty()) else {
        detail.error = Some("The voter has no username".to_string());
        let state = State::settled(Status::Failed, Some(first.id));
        set_state(transaction, carrier, &state).await?;
        return Ok(Decision::Done(Notified::Failed));
    };
    let keys = KeyRing::load(transaction, &voter.tenant_id, &settings.keys).await;
    let claim = State::pending(Some(first.id), Utc::now() + CLAIM);
    if !set_state(transaction, carrier, &claim).await? {
        return Ok(Decision::Done(Notified::Nothing(SUPERSEDED)));
    }
    Ok(Decision::Send(Claimed {
        carrier: carrier.id,
        claim,
        settings,
        keys,
        notification: Notification {
            id: first.id,
            username: username.to_string(),
            election_id: first.election_id,
            voted_at: first.voted_at,
        },
        since,
        window_ends,
    }))
}

/// Signs and sends the claimed notification once.
async fn send_claimed(
    http: &reqwest::Client,
    voter: &Voter,
    claimed: &Claimed,
    detail: &mut Detail,
) -> Notified {
    let retry = |requested| {
        let delay = backoff(claimed.since, requested);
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
    let outcome = match send(&http, &claimed.settings.webhook.endpoint, jws).await {
        Ok(response) => {
            detail.http_status = Some(response.status);
            classify(&response, &claimed.settings.webhook)
        }
        Err(err) => {
            detail.error = Some(format!("network_error: {err:#}"));
            Outcome::Retry(None)
        }
    };
    let slots = Slots::of(&voter.tenant_id);
    match outcome {
        Outcome::Delivered(code) => {
            slots.record_success();
            detail.code = code;
            Notified::Delivered
        }
        Outcome::Failed(code) => {
            slots.record_success();
            detail.code = code;
            Notified::Failed
        }
        Outcome::Retry(requested) => {
            slots.record_failure();
            retry(requested)
        }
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
    let status = response.status();
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let mut body = Vec::new();
    while body.len() < RESPONSE_BODY_LIMIT {
        match response.chunk().await {
            Ok(Some(chunk)) => body.extend_from_slice(&chunk),
            Ok(None) => break,
            // Whether a `401` is to be sent again depends on its body; what
            // any other answer means, only on its status.
            Err(err) if status == StatusCode::UNAUTHORIZED => return Err(err.without_url().into()),
            Err(_) => break,
        }
    }
    body.truncate(RESPONSE_BODY_LIMIT);
    Ok(Response {
        status: status.as_u16(),
        retry_after,
        body,
    })
}
