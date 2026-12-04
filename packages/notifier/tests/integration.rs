// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The notifier against real PostgreSQL and RabbitMQ services and a mock
//! endpoint, with a native plugin and synthetic data. Run with
//! `NOTIFIER_TEST_DATABASE_URL=… NOTIFIER_TEST_AMQP_URL=… cargo test -p
//! notifier --test integration -- --include-ignored --test-threads=1`. The
//! tests share the notification table, so they must not run in parallel.

use anyhow::{anyhow, Result};
use chrono::{Duration as ChronoDuration, Utc};
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use lapin::options::{BasicPublishOptions, QueueDeclareOptions, QueueDeleteOptions};
use lapin::types::FieldTable;
use lapin::{BasicProperties, Connection, ConnectionProperties};
use notifier::consumer;
use notifier::delivery::{http_client, Deliverer};
use notifier::keys::{testing, KeyAlgorithm, KeyRing, PublicKey};
use notifier::metrics::{self, Metrics};
use notifier::plugin::{NotifierPlugin, Outcome, Refused, Request, Response, Signer};
use notifier::reconcile::reconcile;
use notifier::registry::{Bound, Registry};
use notifier::store::{AttemptDetail, AttemptResult, Status, Store};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use uuid::Uuid;

const PLUGIN: &str = "test-plugin";
/// Calls of the test plugin on events that ask it to stall.
static STALLED_CALLS: Mutex<u64> = Mutex::new(0);
const IGNORED: &str = "requires PostgreSQL and RabbitMQ";
const UP: &str =
    include_str!("../../../hasura/migrations/backend-db/1796200000001_notification_outbox/up.sql");

/// Notifies once per voter, when the voter has cast all their ballots, with
/// a signed body. Reads the endpoint's `code` and retries what the script of
/// a test marks as temporary.
struct TestPlugin;

impl NotifierPlugin for TestPlugin {
    fn name(&self) -> &str {
        PLUGIN
    }

    fn notification_key(&self, event: &str, _config: &str) -> Result<Option<String>> {
        let event: Value = serde_json::from_str(event)?;
        if event["poison"] == json!(true) {
            return Err(Refused {
                plugin: PLUGIN.to_string(),
                reason: "cannot read the event".to_string(),
            }
            .into());
        }
        // The first `stall` calls on the event do not finish.
        if let Some(stall) = event["stall"].as_u64() {
            let mut calls = STALLED_CALLS.lock().unwrap();
            *calls += 1;
            if *calls <= stall {
                return Err(anyhow!("the call was interrupted"));
            }
        }
        Ok(event["all_ballots_cast"]
            .as_bool()
            .unwrap_or(false)
            .then(|| event["voter_id"].as_str().unwrap_or_default().to_string()))
    }

    fn build_request(
        &self,
        notification_id: &str,
        event: &str,
        config: &str,
        signer: Arc<dyn Signer>,
    ) -> Result<Request> {
        let event: Value = serde_json::from_str(event)?;
        let config: Value = serde_json::from_str(config)?;
        let claims = json!({"jti": notification_id, "voter_id": event["username"]});
        Ok(Request {
            method: "POST".to_string(),
            url: config["url"].as_str().unwrap_or_default().to_string(),
            headers: vec![("Content-Type".to_string(), "application/jose".to_string())],
            body: signer
                .jws_sign(&claims.to_string(), Some("JWT"))?
                .into_bytes(),
            timeout_ms: 2_000,
        })
    }

    fn classify_response(&self, response: Response) -> Result<Outcome> {
        let code = serde_json::from_slice::<Value>(&response.body)
            .ok()
            .and_then(|body| body["code"].as_str().map(str::to_string));
        Ok(match (response.status, code.as_deref()) {
            (200..=299, _) => Outcome::Delivered(code),
            (401, Some("bad_signature")) | (429, _) => Outcome::Retry(Some(0)),
            (500..=599, _) => Outcome::Retry(None),
            _ => Outcome::Failed(code),
        })
    }

    fn build_reconciliation(
        &self,
        notifications: &str,
        _config: &str,
        signer: Arc<dyn Signer>,
    ) -> Result<Vec<u8>> {
        let notifications: Vec<Value> = serde_json::from_str(notifications)?;
        let delivered: Vec<&Value> = notifications
            .iter()
            .filter(|notification| notification["status"] == json!("delivered"))
            .collect();
        let claims = json!({"total": delivered.len(), "votes": delivered});
        Ok(signer.jws_sign(&claims.to_string(), None)?.into_bytes())
    }
}

struct Received {
    head: String,
    body: String,
}

/// An HTTP endpoint that answers from a script, then with `202 accepted`.
struct MockEndpoint {
    url: String,
    received: Arc<Mutex<Vec<Received>>>,
    script: Arc<Mutex<VecDeque<(u16, &'static str)>>>,
}

impl MockEndpoint {
    async fn start(script: &[(u16, &'static str)]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = Self {
            url: format!("http://{}/notifications", listener.local_addr().unwrap()),
            received: Arc::default(),
            script: Arc::new(Mutex::new(script.iter().copied().collect())),
        };
        let (received, script) = (endpoint.received.clone(), endpoint.script.clone());
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut data = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    let read = stream.read(&mut chunk).await.unwrap();
                    data.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&data).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let length = head
                        .lines()
                        .find_map(|line| {
                            line.to_lowercase()
                                .strip_prefix("content-length:")
                                .map(|value| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= length || read == 0 {
                        break (head.to_string(), body.to_string());
                    }
                };
                received.lock().unwrap().push(Received { head, body });
                let (status, body) = script
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or((202, r#"{"code":"accepted"}"#));
                let response = format!(
                    "HTTP/1.1 {status} Scripted\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        endpoint
    }

    fn bodies(&self) -> Vec<String> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .map(|received| received.body.clone())
            .collect()
    }
}

struct Fixture {
    store: Store,
    client: deadpool_postgres::Client,
    tenant: Uuid,
    event: Uuid,
    keys: Arc<KeyRing>,
    registry: Arc<Registry>,
    metrics: Arc<Metrics>,
}

impl Fixture {
    /// A clean notification table and one election event bound to the test
    /// plugin, sending to `url` with `keys`.
    async fn new(url: &str, keys: KeyRing, retry_window: Duration) -> Self {
        let database_url = std::env::var("NOTIFIER_TEST_DATABASE_URL").expect(IGNORED);
        let mut config = deadpool_postgres::Config::new();
        config.url = Some(database_url);
        let pool = config
            .create_pool(
                Some(deadpool_postgres::Runtime::Tokio1),
                tokio_postgres::NoTls,
            )
            .unwrap();
        let client = pool.get().await.unwrap();
        client
            .batch_execute("CREATE SCHEMA IF NOT EXISTS sequent_backend")
            .await
            .unwrap();
        let exists: bool = client
            .query_one(
                "SELECT to_regclass('sequent_backend.notification_outbox') IS NOT NULL",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        if !exists {
            client.batch_execute(UP).await.unwrap();
        }
        client
            .execute("DELETE FROM sequent_backend.notification_outbox", &[])
            .await
            .unwrap();
        let event = Uuid::new_v4();
        let keys = Arc::new(keys);
        let mut registry = Registry::default();
        registry.bind(
            &[event],
            Bound {
                plugin: Arc::new(TestPlugin),
                config: json!({ "url": url }).to_string(),
                keys: keys.clone(),
                retry_window,
            },
        );
        Self {
            store: Store::new(pool),
            client,
            tenant: Uuid::new_v4(),
            event,
            keys,
            registry: Arc::new(registry),
            metrics: Arc::default(),
        }
    }

    fn voter_event(&self, voter: &str, all_ballots_cast: bool) -> Value {
        json!({
            "event_id": Uuid::new_v4(),
            "type": "vote_cast",
            "tenant_id": self.tenant,
            "election_event_id": self.event,
            "election_id": Uuid::new_v4(),
            "voter_id": voter,
            "username": format!("username-of-{voter}"),
            "cast_at": Utc::now(),
            "all_ballots_cast": all_ballots_cast,
        })
    }

    async fn handle(&self, event: &Value) -> consumer::Handled {
        consumer::handle_event(
            event.to_string().as_bytes(),
            &self.registry,
            &self.store,
            &self.metrics,
        )
        .await
        .unwrap()
    }

    fn deliverer(&self) -> Deliverer {
        Deliverer {
            store: self.store.clone(),
            registry: self.registry.clone(),
            metrics: self.metrics.clone(),
            http: http_client().unwrap(),
            batch: 10,
            concurrency: 4,
        }
    }

    /// Runs delivery until nothing is pending, for at most ten seconds.
    async fn deliver_all(&self) {
        let deliverer = self.deliverer();
        for _ in 0..100 {
            deliverer.run_once().await.unwrap();
            if self.store.backlog().await.unwrap().pending == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("notifications are still pending");
    }

    /// Status, attempts, last HTTP status and last code of a voter's
    /// notification.
    async fn row(&self, voter: &str) -> (String, i32, Option<i32>, Option<String>) {
        let row = self
            .client
            .query_one(
                "SELECT status, attempts, last_http_status, last_code \
                 FROM sequent_backend.notification_outbox \
                 WHERE plugin = $1 AND election_event_id = $2 AND key = $3",
                &[&PLUGIN, &self.event, &voter],
            )
            .await
            .unwrap();
        (row.get(0), row.get(1), row.get(2), row.get(3))
    }

    async fn count(&self) -> i64 {
        self.client
            .query_one(
                "SELECT count(*) FROM sequent_backend.notification_outbox",
                &[],
            )
            .await
            .unwrap()
            .get(0)
    }
}

fn one_key() -> KeyRing {
    let mut keys = KeyRing::default();
    keys.add(
        "key-1",
        KeyAlgorithm::ES256,
        Utc::now() - ChronoDuration::hours(1),
        &testing::generate(KeyAlgorithm::ES256),
    )
    .unwrap();
    keys
}

fn verified_claims(jws: &str, key: &PublicKey) -> Value {
    let mut validation = Validation::new(Algorithm::ES256);
    validation.required_spec_claims.clear();
    validation.validate_exp = false;
    validation.validate_aud = false;
    decode::<Value>(
        jws,
        &DecodingKey::from_ec_pem(key.pem.as_bytes()).unwrap(),
        &validation,
    )
    .unwrap()
    .claims
}

const DAY: Duration = Duration::from_secs(86_400);

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn voter_events_from_the_queue_are_delivered_once_per_key() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let amqp_url = std::env::var("NOTIFIER_TEST_AMQP_URL").expect(IGNORED);
    let queue = format!("notifier_test_{}", Uuid::new_v4());
    let connection = Connection::connect(&amqp_url, ConnectionProperties::default())
        .await
        .unwrap();
    let channel = connection.create_channel().await.unwrap();
    channel
        .queue_declare(
            &queue,
            QueueDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await
        .unwrap();
    let mut poison = fixture.voter_event("voter-poison", true);
    poison["poison"] = json!(true);
    let other_event = json!({
        "tenant_id": fixture.tenant, "election_event_id": Uuid::new_v4(),
        "voter_id": "voter-elsewhere", "all_ballots_cast": true,
    });
    let messages = [
        fixture.voter_event("voter-1", false).to_string(),
        "not a voter event".to_string(),
        poison.to_string(),
        other_event.to_string(),
        fixture.voter_event("voter-1", true).to_string(),
        // A second vote that completes the same voter, as a revote or two
        // votes committed together produce.
        fixture.voter_event("voter-1", true).to_string(),
        fixture.voter_event("voter-2", true).to_string(),
    ];
    for message in &messages {
        channel
            .basic_publish(
                "",
                &queue,
                BasicPublishOptions::default(),
                message.as_bytes(),
                BasicProperties::default().with_delivery_mode(2),
            )
            .await
            .unwrap()
            .await
            .unwrap();
    }

    let wake = Arc::new(Notify::new());
    let consuming = tokio::spawn({
        let (registry, store, metrics) = (
            fixture.registry.clone(),
            fixture.store.clone(),
            fixture.metrics.clone(),
        );
        let (amqp_url, queue, wake) = (amqp_url.clone(), queue.clone(), wake.clone());
        async move { consumer::run(&amqp_url, &queue, 5, registry, store, metrics, wake).await }
    });
    let deliverer = fixture.deliverer();
    let delivering = tokio::spawn(async move { deliverer.run(wake).await });
    for _ in 0..100 {
        if endpoint.bodies().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Time for a third request, which must not come.
    tokio::time::sleep(Duration::from_millis(500)).await;
    consuming.abort();
    delivering.abort();

    assert_eq!(fixture.count().await, 2);
    assert_eq!(
        fixture.row("voter-1").await,
        (
            "delivered".to_string(),
            1,
            Some(202),
            Some("accepted".to_string())
        )
    );
    assert_eq!(fixture.row("voter-2").await.0, "delivered");
    let public = &fixture.keys.public_keys()[0];
    let mut voters: Vec<Value> = endpoint
        .bodies()
        .iter()
        .map(|jws| {
            assert_eq!(decode_header(jws).unwrap().kid.as_deref(), Some("key-1"));
            verified_claims(jws, public)["voter_id"].clone()
        })
        .collect();
    voters.sort_by_key(|voter| voter.to_string());
    assert_eq!(
        voters,
        [json!("username-of-voter-1"), json!("username-of-voter-2")]
    );
    let head = endpoint.received.lock().unwrap()[0].head.clone();
    assert!(head.starts_with("POST /notifications HTTP/1.1"));
    assert!(head
        .to_lowercase()
        .contains("content-type: application/jose"));

    // Every message was settled: the queue is empty.
    let left = channel
        .queue_delete(&queue, QueueDeleteOptions::default())
        .await
        .unwrap();
    assert_eq!(left, 0);
    let text = fixture.metrics.render(None);
    assert!(text.contains("notifier_events_consumed_total 6"));
    assert!(text.contains("notifier_events_rejected_total 1"));
    assert!(text.contains(r#"notifier_notifications_created_total{plugin="test-plugin"} 2"#));
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn temporary_answers_are_retried_and_a_refusal_is_final() {
    let endpoint = MockEndpoint::start(&[
        (503, ""),
        (401, r#"{"code":"bad_signature"}"#),
        (429, ""),
        (200, r#"{"code":"duplicate_notification"}"#),
        (422, r#"{"code":"unknown_voter"}"#),
    ])
    .await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    assert_eq!(
        fixture.handle(&fixture.voter_event("voter-1", true)).await,
        consumer::Handled::Stored(1)
    );
    fixture.deliver_all().await;
    assert_eq!(
        fixture.row("voter-1").await,
        (
            "delivered".to_string(),
            4,
            Some(200),
            Some("duplicate_notification".to_string())
        )
    );
    // Every attempt is signed again and names the same notification.
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 4);
    let public = &fixture.keys.public_keys()[0];
    let ids: Vec<Value> = bodies
        .iter()
        .map(|jws| verified_claims(jws, public)["jti"].clone())
        .collect();
    assert!(ids.iter().all(|id| id == &ids[0]));
    assert_ne!(bodies[0], bodies[1]);

    fixture.handle(&fixture.voter_event("voter-2", true)).await;
    fixture.deliver_all().await;
    assert_eq!(
        fixture.row("voter-2").await,
        (
            "failed".to_string(),
            1,
            Some(422),
            Some("unknown_voter".to_string())
        )
    );
    // A final failure is not sent again.
    assert_eq!(fixture.deliverer().run_once().await.unwrap(), 0);
    assert_eq!(endpoint.bodies().len(), 5);
    let text = fixture.metrics.render(None);
    for outcome in ["delivered", "retry", "failed"] {
        assert!(text.contains(&format!(r#"plugin="test-plugin",outcome="{outcome}""#)));
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn an_attempt_that_never_reported_back_is_made_again() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.handle(&fixture.voter_event("voter-1", true)).await;

    // A notifier that stops after claiming: the attempt is counted, nothing
    // is sent and nothing is recorded.
    let claimed = fixture
        .store
        .claim(10, Duration::from_millis(300))
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    // Within the lease no other claim takes it.
    assert_eq!(fixture.deliverer().run_once().await.unwrap(), 0);
    assert_eq!(fixture.row("voter-1").await.0, "pending");

    tokio::time::sleep(Duration::from_millis(400)).await;
    fixture.deliver_all().await;
    assert_eq!(
        fixture.row("voter-1").await,
        (
            "delivered".to_string(),
            2,
            Some(202),
            Some("accepted".to_string())
        )
    );
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn an_unreported_attempt_is_not_repeated_after_the_window() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.handle(&fixture.voter_event("voter-1", true)).await;
    // A second notification that was never attempted keeps its first attempt.
    fixture.handle(&fixture.voter_event("voter-2", true)).await;
    let claimed = fixture
        .store
        .claim(1, Duration::from_millis(100))
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    // The window of both ends while the first attempt is out.
    fixture
        .client
        .execute(
            "UPDATE sequent_backend.notification_outbox SET expires_at = now()",
            &[],
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;

    fixture.deliver_all().await;
    let attempted = claimed[0].event["voter_id"].as_str().unwrap();
    let other = if attempted == "voter-1" {
        "voter-2"
    } else {
        "voter-1"
    };
    assert_eq!(fixture.row(attempted).await.0, "expired");
    assert_eq!(fixture.row(attempted).await.1, 1);
    assert_eq!(fixture.row(other).await.0, "delivered");
    assert_eq!(endpoint.bodies().len(), 1);
    assert!(fixture
        .metrics
        .render(None)
        .contains(r#"outcome="expired"} 1"#));
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn a_late_report_of_a_settled_notification_is_not_recorded() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.handle(&fixture.voter_event("voter-1", true)).await;
    let first = fixture
        .store
        .claim(10, Duration::from_millis(100))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    // A second attempt, after the first one's lease, delivers it.
    fixture.deliver_all().await;

    let late = fixture
        .store
        .record(
            &first[0].id,
            &AttemptResult::Failed,
            &AttemptDetail::default(),
        )
        .await
        .unwrap();
    assert_eq!(late, None);
    assert_eq!(fixture.row("voter-1").await.0, "delivered");
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn a_plugin_call_that_does_not_finish_is_made_again_a_limited_number_of_times() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let calls = || *STALLED_CALLS.lock().unwrap();
    let stalled = |voter: &str, stall: u64| {
        let mut event = fixture.voter_event(voter, true);
        event["stall"] = json!(stall);
        event
    };

    // Two calls do not finish; the third does, and the notification is stored.
    *STALLED_CALLS.lock().unwrap() = 0;
    assert_eq!(
        fixture.handle(&stalled("voter-1", 2)).await,
        consumer::Handled::Stored(1)
    );
    assert_eq!(calls(), 3);

    // A call that never finishes is given up after its attempts, in one
    // handling of the message: nothing is counted between deliveries.
    *STALLED_CALLS.lock().unwrap() = 0;
    assert_eq!(
        fixture.handle(&stalled("voter-2", u64::MAX)).await,
        consumer::Handled::Stored(0)
    );
    assert_eq!(calls(), u64::from(consumer::MAX_PLUGIN_ATTEMPTS));

    // A plugin that refuses the event is asked once.
    let mut refused = fixture.voter_event("voter-3", true);
    refused["poison"] = json!(true);
    assert_eq!(fixture.handle(&refused).await, consumer::Handled::Stored(0));
    assert_eq!(fixture.count().await, 1);
    assert!(fixture
        .metrics
        .render(None)
        .contains(r#"outcome="plugin_error"} 2"#));
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn a_database_error_returns_the_event_without_asking_less_of_the_plugin() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let mut event = fixture.voter_event("voter-1", true);
    event["stall"] = json!(u64::from(consumer::MAX_PLUGIN_ATTEMPTS) - 1);
    let handle = |event: Value| {
        let (registry, store, metrics) = (
            fixture.registry.clone(),
            fixture.store.clone(),
            fixture.metrics.clone(),
        );
        async move {
            consumer::handle_event(event.to_string().as_bytes(), &registry, &store, &metrics).await
        }
    };

    // The table is away: storing fails, and the message must come back.
    fixture
        .client
        .batch_execute(
            "ALTER TABLE sequent_backend.notification_outbox RENAME TO notification_outbox_away",
        )
        .await
        .unwrap();
    let mut failures = 0;
    for _ in 0..4 {
        failures += usize::from(handle(fixture.voter_event("voter-1", true)).await.is_err());
    }
    fixture
        .client
        .batch_execute(
            "ALTER TABLE sequent_backend.notification_outbox_away RENAME TO notification_outbox",
        )
        .await
        .unwrap();
    assert_eq!(failures, 4);

    // Earlier failures took nothing from the plugin's attempts: its calls
    // stall up to the last one allowed, and the notification is stored.
    *STALLED_CALLS.lock().unwrap() = 0;
    assert_eq!(handle(event).await.unwrap(), consumer::Handled::Stored(1));
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn an_unreachable_endpoint_is_retried_until_the_window_ends() {
    // Nothing listens on the port of a listener that was dropped.
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", unused.local_addr().unwrap());
    drop(unused);

    let fixture = Fixture::new(&url, one_key(), DAY).await;
    fixture.handle(&fixture.voter_event("voter-1", true)).await;
    assert_eq!(fixture.deliverer().run_once().await.unwrap(), 1);
    let (status, attempts, http_status, _) = fixture.row("voter-1").await;
    assert_eq!(
        (status.as_str(), attempts, http_status),
        ("pending", 1, None)
    );
    let error: String = fixture
        .client
        .query_one(
            "SELECT last_error FROM sequent_backend.notification_outbox WHERE key = 'voter-1'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(!error.contains("127.0.0.1"), "the URL is logged: {error}");

    // With no window left, the first failed attempt expires the notification.
    let expiring = Fixture::new(&url, one_key(), Duration::ZERO).await;
    expiring
        .handle(&expiring.voter_event("voter-2", true))
        .await;
    expiring.deliver_all().await;
    assert_eq!(expiring.row("voter-2").await.0, Status::Expired.to_string());
    assert!(expiring
        .metrics
        .render(None)
        .contains(r#"outcome="expired""#));
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn a_new_key_signs_from_its_active_from() {
    let endpoint = MockEndpoint::start(&[]).await;
    let mut keys = one_key();
    keys.add(
        "key-2",
        KeyAlgorithm::ES256,
        Utc::now() + ChronoDuration::milliseconds(1500),
        &testing::generate(KeyAlgorithm::ES256),
    )
    .unwrap();
    let fixture = Fixture::new(&endpoint.url, keys, DAY).await;
    // Both public keys can be handed over before the second one signs.
    assert_eq!(fixture.keys.public_keys().len(), 2);

    fixture.handle(&fixture.voter_event("voter-1", true)).await;
    fixture.deliver_all().await;
    tokio::time::sleep(Duration::from_millis(1600)).await;
    fixture.handle(&fixture.voter_event("voter-2", true)).await;
    fixture.deliver_all().await;

    let kids: Vec<String> = endpoint
        .bodies()
        .iter()
        .map(|jws| decode_header(jws).unwrap().kid.unwrap())
        .collect();
    assert_eq!(kids, ["key-1", "key-2"]);
}

#[tokio::test]
#[ignore = "requires PostgreSQL and RabbitMQ"]
async fn reconciliation_and_metrics_report_what_is_on_record() {
    let endpoint = MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#)]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    // The first is refused, two are delivered and one is still waiting.
    for voter in ["voter-1", "voter-2", "voter-3"] {
        fixture.handle(&fixture.voter_event(voter, true)).await;
        fixture.deliver_all().await;
    }
    fixture.handle(&fixture.voter_event("voter-4", true)).await;

    let document = reconcile(&fixture.store, &fixture.registry, PLUGIN, &fixture.event)
        .await
        .unwrap();
    let claims = verified_claims(
        &String::from_utf8(document).unwrap(),
        &fixture.keys.public_keys()[0],
    );
    assert_eq!(claims["total"], json!(2));
    assert_eq!(claims["votes"][0]["key"], json!("voter-2"));
    assert!(claims["votes"][0]["delivered_at"].is_string());
    assert!(
        reconcile(&fixture.store, &fixture.registry, "other", &fixture.event)
            .await
            .is_err()
    );

    let address: SocketAddr = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap()
    };
    let serving = tokio::spawn(metrics::serve(
        address,
        fixture.metrics.clone(),
        fixture.store.clone(),
    ));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let text = reqwest::get(format!("http://{address}/metrics"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    serving.abort();
    assert!(text.contains("notifier_pending_notifications 1"));
    assert!(text.contains("notifier_delivery_seconds_count 2"));
}
