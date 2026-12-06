// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sends the stored notifications. A notification is claimed for a lease,
//! sent outside any transaction and then settled; if the notifier stops in
//! between, the notification is due again when the lease ends.

use crate::backoff::{retry_delay, MAX_DELAY};
use crate::metrics::Metrics;
use crate::plugin::{Outcome, Request, Response};
use crate::registry::{Bound, Registry};
use crate::store::{AttemptDetail, AttemptResult, Claimed, Status, Store};
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use futures::StreamExt;
use rand::Rng;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tracing::{error, info, warn};

/// How long a claimed notification is hidden from other claims. Longer than
/// the longest request, so an attempt in progress is never repeated.
pub const LEASE: Duration = Duration::from_secs(120);
/// Longest a request may wait for its response, whatever the plugin asks.
pub const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// The part of a response body the plugin gets.
pub const RESPONSE_BODY_LIMIT: usize = 64 * 1024;
/// Longest delivery sleeps when nothing is due and nothing wakes it.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// The metric label of a notification whose retry window ended.
const OUTCOME_EXPIRED: &str = "expired";

pub struct Deliverer {
    pub store: Store,
    pub registry: Arc<Registry>,
    pub metrics: Arc<Metrics>,
    pub http: reqwest::Client,
    /// Notifications claimed at once.
    pub batch: i64,
    /// Requests in flight at once.
    pub concurrency: usize,
}

/// The HTTP client notifications are sent with. Redirects are not followed:
/// a signed notification goes to the configured endpoint only.
pub fn http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("Error creating the HTTP client")
}

struct Attempt {
    result: AttemptResult,
    detail: AttemptDetail,
    /// The metric's outcome label.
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
    retry_delay(attempts, requested, rand::thread_rng().gen::<f64>())
}

impl Deliverer {
    /// Claims the notifications that are due and attempts each once. Returns
    /// how many it attempted.
    pub async fn run_once(&self) -> Result<usize> {
        for plugin in self.store.expire_overdue().await? {
            self.metrics.attempt(&plugin, OUTCOME_EXPIRED);
            warn!(
                plugin,
                "A notification expired with its last attempt unreported"
            );
        }
        let claimed = self.store.claim(self.batch, LEASE).await?;
        let attempted = claimed.len();
        futures::stream::iter(claimed)
            .for_each_concurrent(self.concurrency, |claimed| async move {
                let attempt = self.attempt(&claimed).await;
                self.settle(&claimed, attempt).await;
            })
            .await;
        Ok(attempted)
    }

    /// Delivers until an error reading the database.
    pub async fn run(&self, wake: Arc<Notify>) -> Result<()> {
        loop {
            if self.run_once().await? == 0 {
                let _ = tokio::time::timeout(POLL_INTERVAL, wake.notified()).await;
            }
        }
    }

    async fn attempt(&self, claimed: &Claimed) -> Attempt {
        let Some(bound) = self
            .registry
            .binding(&claimed.plugin, &claimed.election_event_id)
        else {
            // The binding may come back with the next configuration.
            return Attempt {
                result: AttemptResult::Retry(MAX_DELAY),
                detail: AttemptDetail {
                    error: Some("The plugin is not enabled for the election event".to_string()),
                    ..Default::default()
                },
                outcome: "unbound",
            };
        };
        let request = match build_request(bound, claimed).await {
            Ok(request) => request,
            Err(err) => return Attempt::retry(claimed, "build_error", format!("{err:#}")),
        };
        let response = match send(&self.http, request).await {
            Ok(response) => response,
            Err(err) => return Attempt::retry(claimed, "network_error", format!("{err:#}")),
        };
        let http_status = Some(response.status);
        let plugin = bound.plugin.clone();
        let outcome = tokio::task::spawn_blocking(move || plugin.classify_response(response))
            .await
            .map_err(|err| anyhow!("The plugin call was interrupted: {err}"))
            .and_then(|outcome| outcome);
        match outcome {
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
            Ok(Outcome::Retry(seconds)) => Attempt {
                result: AttemptResult::Retry(backoff(
                    claimed,
                    seconds.map(|seconds| Duration::from_secs(seconds.into())),
                )),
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

    async fn settle(&self, claimed: &Claimed, attempt: Attempt) {
        let status = match self
            .store
            .record(&claimed.id, &attempt.result, &attempt.detail)
            .await
        {
            Ok(Some(status)) => status,
            Ok(None) => {
                // Counted and logged by the attempt that settled it.
                info!(notification_id = %claimed.id, plugin = claimed.plugin,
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
        self.metrics.attempt(&claimed.plugin, outcome);
        if status == Status::Delivered {
            let elapsed = Utc::now() - claimed.created_at;
            self.metrics
                .delivered_after(elapsed.num_milliseconds() as f64 / 1000.0);
        }
        // Neither the request nor the voter is logged.
        info!(
            notification_id = %claimed.id,
            plugin = claimed.plugin,
            attempt = claimed.attempts,
            http_status = attempt.detail.http_status,
            code = attempt.detail.code,
            error = attempt.detail.error,
            outcome,
            "Delivery attempt"
        );
    }
}

async fn build_request(bound: &Arc<Bound>, claimed: &Claimed) -> Result<Request> {
    let bound = bound.clone();
    let (id, event) = (claimed.id.to_string(), claimed.event.to_string());
    tokio::task::spawn_blocking(move || {
        bound
            .plugin
            .build_request(&id, &event, &bound.config, bound.keys.clone())
    })
    .await
    .context("The plugin call was interrupted")?
}

async fn send(http: &reqwest::Client, request: Request) -> Result<Response> {
    let method = reqwest::Method::from_bytes(request.method.as_bytes())
        .map_err(|_| anyhow!("The plugin asked for an invalid HTTP method"))?;
    let timeout = Duration::from_millis(request.timeout_ms.into()).min(MAX_REQUEST_TIMEOUT);
    let mut builder = http
        .request(method, &request.url)
        .timeout(timeout)
        .body(request.body);
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    // The URL is the binding's own configuration and may carry a secret
    // path, so errors are reported without it.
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
