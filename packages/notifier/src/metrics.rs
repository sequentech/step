// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The notifier's Prometheus metrics, served as text on `/metrics`.

use crate::store::{Backlog, Store};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tracing::warn;

/// Upper bounds, in seconds, of the delivery time histogram.
const DELIVERY_BUCKETS: [f64; 9] = [1.0, 2.0, 5.0, 15.0, 60.0, 300.0, 1800.0, 7200.0, 86400.0];
const REQUEST_HEAD_LIMIT: usize = 8192;
/// Longest a client has to send its request.
const REQUEST_HEAD_TIMEOUT: Duration = Duration::from_secs(5);
/// Requests served at once. Further connections wait to be accepted.
const MAX_CONNECTIONS: usize = 16;
/// Pause after a connection could not be accepted.
const ACCEPT_ERROR_PAUSE: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Histogram {
    buckets: [u64; DELIVERY_BUCKETS.len()],
    count: u64,
    sum: f64,
}

#[derive(Default)]
pub struct Metrics {
    events_consumed: AtomicU64,
    events_rejected: AtomicU64,
    /// By plugin.
    notifications_created: Mutex<BTreeMap<String, u64>>,
    /// By plugin and outcome.
    attempts: Mutex<BTreeMap<(String, String), u64>>,
    delivery_seconds: Mutex<Histogram>,
}

impl Metrics {
    pub fn event_consumed(&self) {
        self.events_consumed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn event_rejected(&self) {
        self.events_rejected.fetch_add(1, Ordering::Relaxed);
    }

    pub fn notification_created(&self, plugin: &str) {
        if let Ok(mut created) = self.notifications_created.lock() {
            *created.entry(plugin.to_string()).or_default() += 1;
        }
    }

    pub fn attempt(&self, plugin: &str, outcome: &str) {
        if let Ok(mut attempts) = self.attempts.lock() {
            *attempts
                .entry((plugin.to_string(), outcome.to_string()))
                .or_default() += 1;
        }
    }

    /// Time from storing a notification to its delivery.
    pub fn delivered_after(&self, seconds: f64) {
        if let Ok(mut histogram) = self.delivery_seconds.lock() {
            for (bucket, bound) in histogram.buckets.iter_mut().zip(DELIVERY_BUCKETS) {
                if seconds <= bound {
                    *bucket += 1;
                }
            }
            histogram.count += 1;
            histogram.sum += seconds;
        }
    }

    pub fn render(&self, backlog: Option<Backlog>) -> String {
        let mut out = String::new();
        let mut counter = |name: &str, help: &str, value: u64| {
            let _ = writeln!(
                out,
                "# HELP {name} {help}\n# TYPE {name} counter\n{name} {value}"
            );
        };
        counter(
            "notifier_events_consumed_total",
            "Voter events taken from the queue.",
            self.events_consumed.load(Ordering::Relaxed),
        );
        counter(
            "notifier_events_rejected_total",
            "Voter events dropped because they could not be read.",
            self.events_rejected.load(Ordering::Relaxed),
        );
        let _ = writeln!(
            out,
            "# HELP notifier_notifications_created_total Notifications stored.\n\
             # TYPE notifier_notifications_created_total counter"
        );
        if let Ok(created) = self.notifications_created.lock() {
            for (plugin, value) in created.iter() {
                let _ = writeln!(
                    out,
                    "notifier_notifications_created_total{{plugin=\"{}\"}} {value}",
                    label(plugin)
                );
            }
        }
        let _ = writeln!(
            out,
            "# HELP notifier_delivery_attempts_total Delivery attempts by outcome.\n\
             # TYPE notifier_delivery_attempts_total counter"
        );
        if let Ok(attempts) = self.attempts.lock() {
            for ((plugin, outcome), value) in attempts.iter() {
                let _ = writeln!(
                    out,
                    "notifier_delivery_attempts_total{{plugin=\"{}\",outcome=\"{}\"}} {value}",
                    label(plugin),
                    label(outcome)
                );
            }
        }
        let name = "notifier_delivery_seconds";
        let _ = writeln!(
            out,
            "# HELP {name} Time from storing a notification to its delivery.\n\
             # TYPE {name} histogram"
        );
        if let Ok(histogram) = self.delivery_seconds.lock() {
            for (bucket, bound) in histogram.buckets.iter().zip(DELIVERY_BUCKETS) {
                let _ = writeln!(out, "{name}_bucket{{le=\"{bound}\"}} {bucket}");
            }
            let _ = writeln!(
                out,
                "{name}_bucket{{le=\"+Inf\"}} {}\n{name}_sum {}\n{name}_count {}",
                histogram.count, histogram.sum, histogram.count
            );
        }
        if let Some(backlog) = backlog {
            let _ = writeln!(
                out,
                "# HELP notifier_pending_notifications Notifications waiting for delivery.\n\
                 # TYPE notifier_pending_notifications gauge\n\
                 notifier_pending_notifications {}\n\
                 # HELP notifier_oldest_pending_seconds Age of the oldest waiting notification.\n\
                 # TYPE notifier_oldest_pending_seconds gauge\n\
                 notifier_oldest_pending_seconds {}",
                backlog.pending, backlog.oldest_pending_secs
            );
        }
        out
    }
}

fn label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Reads a request up to the end of its head.
async fn read_head(stream: &mut TcpStream) -> Option<()> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") && head.len() < REQUEST_HEAD_LIMIT {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(read) => head.extend_from_slice(&chunk[..read]),
        }
    }
    Some(())
}

async fn respond(mut stream: TcpStream, metrics: &Metrics, store: &Store) {
    // A client that connects and sends nothing must not hold its place.
    if !matches!(
        tokio::time::timeout(REQUEST_HEAD_TIMEOUT, read_head(&mut stream)).await,
        Ok(Some(()))
    ) {
        return;
    }
    let backlog = match store.backlog().await {
        Ok(backlog) => Some(backlog),
        Err(err) => {
            warn!(error = ?err, "Error reading the backlog for the metrics");
            None
        }
    };
    let body = metrics.render(backlog);
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; version=0.0.4\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
}

/// Serves the metrics to every request, whatever its path, until the task is
/// dropped. At most [`MAX_CONNECTIONS`] requests are served at once, and a
/// connection that cannot be accepted is logged: the metrics must not stop
/// the delivery they report on.
pub async fn serve(address: SocketAddr, metrics: Arc<Metrics>, store: Store) -> Result<()> {
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("Error listening on {address}"))?;
    let connections = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let permit = connections
            .clone()
            .acquire_owned()
            .await
            .context("The metrics connection limit was closed")?;
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(err) => {
                warn!(error = ?err, "Error accepting a metrics connection");
                tokio::time::sleep(ACCEPT_ERROR_PAUSE).await;
                continue;
            }
        };
        let metrics = metrics.clone();
        let store = store.clone();
        tokio::spawn(async move {
            respond(stream, &metrics, &store).await;
            drop(permit);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_counters_labels_histogram_and_backlog() {
        let metrics = Metrics::default();
        metrics.event_consumed();
        metrics.event_consumed();
        metrics.event_rejected();
        metrics.notification_created("a\"b");
        metrics.attempt("p", "delivered");
        metrics.attempt("p", "delivered");
        metrics.attempt("p", "retry");
        metrics.delivered_after(1.5);
        metrics.delivered_after(100_000.0);
        let text = metrics.render(Some(Backlog {
            pending: 3,
            oldest_pending_secs: 12.5,
        }));
        for line in [
            "notifier_events_consumed_total 2",
            "notifier_events_rejected_total 1",
            r#"notifier_notifications_created_total{plugin="a\"b"} 1"#,
            r#"notifier_delivery_attempts_total{plugin="p",outcome="delivered"} 2"#,
            r#"notifier_delivery_attempts_total{plugin="p",outcome="retry"} 1"#,
            r#"notifier_delivery_seconds_bucket{le="1"} 0"#,
            r#"notifier_delivery_seconds_bucket{le="2"} 1"#,
            r#"notifier_delivery_seconds_bucket{le="+Inf"} 2"#,
            "notifier_delivery_seconds_count 2",
            "notifier_pending_notifications 3",
            "notifier_oldest_pending_seconds 12.5",
        ] {
            assert!(text.lines().any(|found| found == line), "missing {line}");
        }
        assert!(!metrics
            .render(None)
            .contains("notifier_pending_notifications"));
    }
}
