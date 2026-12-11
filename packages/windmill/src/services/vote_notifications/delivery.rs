// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sends the stored notifications. A notification is claimed for a lease,
//! sent outside any transaction and then settled; if the worker stops in
//! between, the notification is due again when the lease ends.

use crate::services::vote_notifications::backoff::{retry_delay, MAX_DELAY};
use crate::services::vote_notifications::contract::{
    contract_for, Contract, Outcome, Request, Response, Signer,
};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::settings;
use crate::services::vote_notifications::store::{
    AttemptDetail, AttemptResult, Claimed, Status, Store,
};
use crate::services::voter_event_outbox::VoterEvent;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Pool;
use futures::StreamExt;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use tracing::{error, info, warn};
use uuid::Uuid;

/// How long a claimed notification is hidden from other claims. Longer than
/// the longest request, so an attempt in progress is never repeated.
pub const LEASE: Duration = Duration::from_secs(120);
/// Longest a request may wait for its response, whatever the contract asks.
pub const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// The part of a response body the contract gets.
pub const RESPONSE_BODY_LIMIT: usize = 64 * 1024;
/// Notifications claimed at once.
pub const BATCH: i64 = 64;
/// Requests in flight at once.
pub const CONCURRENCY: usize = 16;
/// The outcome logged for a notification whose retry window ended.
const OUTCOME_EXPIRED: &str = "expired";

/// The HTTP client notifications are sent with. Redirects are not followed:
/// a signed notification goes to the configured endpoint only.
pub fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("Error creating the HTTP client")
}

/// What an election event's notifications are sent with.
struct Bound {
    contract: Arc<dyn Contract>,
    keys: Arc<dyn Signer>,
}

struct Attempt {
    result: AttemptResult,
    detail: AttemptDetail,
    /// The outcome the attempt is logged with.
    outcome: &'static str,
}

impl Attempt {
    fn retry(claimed: &Claimed, outcome: &'static str, error: String) -> Self {
        Self {
            result: AttemptResult::Retry(backoff(claimed, None)),
            detail: AttemptDetail {
                error: Some(error),
                ..Default::default()
            },
            outcome,
        }
    }
}

fn backoff(claimed: &Claimed, requested: Option<Duration>) -> Duration {
    let attempts = u32::try_from(claimed.attempts).unwrap_or(u32::MAX);
    retry_delay(attempts, requested, rand::random::<f64>())
}

pub struct Deliverer {
    pub pool: Pool,
    pub http: reqwest::Client,
    pub batch: i64,
    pub concurrency: usize,
}

impl Deliverer {
    pub fn new(pool: Pool) -> Result<Self> {
        Ok(Self {
            pool,
            http: http_client()?,
            batch: BATCH,
            concurrency: CONCURRENCY,
        })
    }

    fn store(&self) -> Store {
        Store::new(self.pool.clone())
    }

    /// Claims the notifications that are due and attempts each once. Returns
    /// how many it attempted.
    pub async fn run_once(&self) -> Result<usize> {
        let store = self.store();
        let expired = store.expire_overdue().await?;
        if expired > 0 {
            warn!(
                expired,
                "Notifications expired with their last attempt unreported"
            );
        }
        let claimed = store.claim(self.batch, LEASE).await?;
        let attempted = claimed.len();
        // Settings and keys are read once per election event and run, so a
        // change to either is picked up by the next run.
        let mut bound: HashMap<Uuid, Result<Arc<Bound>, String>> = HashMap::new();
        for notification in &claimed {
            if !bound.contains_key(&notification.election_event_id) {
                let binding = self
                    .bind(&notification.tenant_id, &notification.election_event_id)
                    .await
                    .map(Arc::new)
                    .map_err(|err| format!("{err:#}"));
                bound.insert(notification.election_event_id, binding);
            }
        }
        let (store, bound) = (&store, &bound);
        futures::stream::iter(claimed)
            .for_each_concurrent(self.concurrency, |claimed| async move {
                let attempt = match bound.get(&claimed.election_event_id) {
                    Some(Ok(bound)) => self.attempt(bound, &claimed).await,
                    // The settings or a key may come back before the next
                    // attempt.
                    Some(Err(error)) => Attempt {
                        result: AttemptResult::Retry(MAX_DELAY),
                        detail: AttemptDetail {
                            error: Some(error.clone()),
                            ..Default::default()
                        },
                        outcome: "unbound",
                    },
                    None => return,
                };
                settle(store, &claimed, attempt).await;
            })
            .await;
        Ok(attempted)
    }

    /// Attempts what is due until a run finds less than a full batch or
    /// `budget` is spent. Returns how many attempts it made.
    pub async fn run_for(&self, budget: Duration) -> Result<usize> {
        let deadline = Instant::now() + budget;
        let mut attempted = 0;
        loop {
            let run = self.run_once().await?;
            attempted += run;
            if i64::try_from(run).unwrap_or(i64::MAX) < self.batch || Instant::now() >= deadline {
                return Ok(attempted);
            }
        }
    }

    async fn bind(&self, tenant_id: &Uuid, election_event_id: &Uuid) -> Result<Bound> {
        let mut client = self.pool.get().await.context("Error getting DB pool")?;
        let transaction = client.transaction().await?;
        let settings = settings::load(&transaction, tenant_id, election_event_id)
            .await?
            .ok_or_else(|| anyhow!("The election event has no vote notification settings"))?;
        Ok(Bound {
            contract: contract_for(&settings).await?,
            keys: Arc::new(
                KeyRing::load(&transaction, tenant_id, election_event_id, &settings.keys).await?,
            ),
        })
    }

    async fn attempt(&self, bound: &Bound, claimed: &Claimed) -> Attempt {
        let request = match build_request(bound, claimed).await {
            Ok(request) => request,
            Err(err) => return Attempt::retry(claimed, "build_error", format!("{err:#}")),
        };
        let response = match send(&self.http, request).await {
            Ok(response) => response,
            Err(err) => return Attempt::retry(claimed, "network_error", format!("{err:#}")),
        };
        let http_status = Some(response.status);
        match bound.contract.classify_response(&response).await {
            Ok(Outcome::Delivered(code)) => Attempt {
                result: AttemptResult::Delivered,
                detail: AttemptDetail {
                    http_status,
                    code,
                    error: None,
                },
                outcome: "delivered",
            },
            Ok(Outcome::Failed(code)) => Attempt {
                result: AttemptResult::Failed,
                detail: AttemptDetail {
                    http_status,
                    code,
                    error: None,
                },
                outcome: "failed",
            },
            Ok(Outcome::Retry(requested)) => Attempt {
                result: AttemptResult::Retry(backoff(claimed, requested)),
                detail: AttemptDetail {
                    http_status,
                    ..Default::default()
                },
                outcome: "retry",
            },
            Err(err) => {
                let mut attempt = Attempt::retry(claimed, "classify_error", format!("{err:#}"));
                attempt.detail.http_status = http_status;
                attempt
            }
        }
    }
}

async fn settle(store: &Store, claimed: &Claimed, attempt: Attempt) {
    let status = match store
        .record(
            &claimed.id,
            claimed.attempts,
            &attempt.result,
            &attempt.detail,
        )
        .await
    {
        Ok(Some(status)) => status,
        Ok(None) => {
            // Logged by the attempt that settled it.
            info!(notification_id = %claimed.id, contract = claimed.contract,
                attempt = claimed.attempts, "Delivery attempt superseded by a later one");
            return;
        }
        Err(err) => {
            // The lease ends and the notification is attempted again.
            error!(notification_id = %claimed.id, error = %format!("{err:#}"),
                "Error recording a delivery attempt");
            return;
        }
    };
    let outcome = if status == Status::Expired {
        OUTCOME_EXPIRED
    } else {
        attempt.outcome
    };
    // Neither the request nor the voter is logged.
    info!(
        notification_id = %claimed.id,
        election_event_id = %claimed.election_event_id,
        contract = claimed.contract,
        attempt = claimed.attempts,
        http_status = attempt.detail.http_status,
        code = attempt.detail.code,
        error = attempt.detail.error,
        outcome,
        "Delivery attempt"
    );
}

async fn build_request(bound: &Bound, claimed: &Claimed) -> Result<Request> {
    let event: VoterEvent = serde_json::from_value(claimed.event.clone())
        .context("Error reading the notification's voter event")?;
    bound
        .contract
        .build_request(&claimed.id, &event, &bound.keys)
        .await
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
