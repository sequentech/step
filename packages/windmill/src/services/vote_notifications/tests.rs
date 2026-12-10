// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Vote notifications against a real PostgreSQL and a mock endpoint, with
//! synthetic data: settings in an election event's annotation, keys in the
//! secrets, delivery, retries and reconciliation, with the example plugin
//! (`packages/plugins/vote_notification_example`) as the contract. Run with
//! `CAST_VOTE_TEST_DATABASE_URL=… VOTE_NOTIFICATIONS_TEST_PLUGIN_WASM=…
//! cargo test -p windmill --lib
//! services::vote_notifications::tests -- --include-ignored
//! --test-threads=1`. The tests share the notification table, so they must
//! not run in parallel.

use super::delivery::{http_client, Deliverer};
use super::keys::{generate_and_store, secret_name, KeyAlgorithm, KeyConfig, PublicKey};
use super::reconcile::reconcile;
use super::settings::{self, ANNOTATION};
use super::store::{self, AttemptDetail, AttemptResult, Status, Store};
use crate::services::plugins_manager::plugin_manager::init_plugin_manager_with;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use deadpool_postgres::Pool;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

const MASTER_SECRET: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const DAY: u64 = 86_400;
/// The name of the example plugin, and so of its contract.
pub(crate) const EXAMPLE_PLUGIN: &str = "vote-notification-example";
/// Seconds a notification signed by the example plugin is valid for.
const SIGNATURE_LIFETIME_SECS: i64 = 300;

/// Loads the built example plugin into the plugins manager, in place of the
/// plugins of the buckets.
pub(crate) async fn load_example_plugin() {
    let path = std::env::var("VOTE_NOTIFICATIONS_TEST_PLUGIN_WASM")
        .expect("the path of the built example plugin");
    let wasm = std::fs::read(&path).expect("the built example plugin");
    init_plugin_manager_with(vec![(path, wasm)]).await.unwrap();
}

struct Received {
    head: String,
    body: String,
}

/// An HTTP endpoint that answers from a script, then with `202 accepted`.
struct MockEndpoint {
    url: String,
    received: Arc<Mutex<Vec<Received>>>,
}

impl MockEndpoint {
    async fn start(script: &[(u16, &'static str)]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = Self {
            url: format!("http://{}/notifications", listener.local_addr().unwrap()),
            received: Arc::default(),
        };
        let received = endpoint.received.clone();
        let mut script: VecDeque<(u16, &'static str)> = script.iter().copied().collect();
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
    pool: Pool,
    client: deadpool_postgres::Client,
    tenant: Uuid,
    event: Uuid,
    public_keys: Vec<PublicKey>,
}

fn key(kid: &str, active_from: DateTime<Utc>) -> KeyConfig {
    KeyConfig {
        kid: kid.to_string(),
        alg: KeyAlgorithm::ES256,
        active_from,
    }
}

fn one_key() -> Vec<KeyConfig> {
    vec![key("key-1", Utc::now() - ChronoDuration::hours(1))]
}

impl Fixture {
    /// A clean notification table and an election event whose annotation
    /// sends to `url`, with `keys` generated and stored in the secrets.
    async fn new(url: &str, keys: Vec<KeyConfig>, retry_window_secs: u64) -> Self {
        load_example_plugin().await;
        std::env::set_var("SECRETS_BACKEND", "EnvVarMasterSecret");
        std::env::set_var("MASTER_SECRET", MASTER_SECRET);
        let mut config = deadpool_postgres::Config::new();
        config.url = Some(
            std::env::var("CAST_VOTE_TEST_DATABASE_URL").expect("the disposable test database"),
        );
        let pool = config
            .create_pool(
                Some(deadpool_postgres::Runtime::Tokio1),
                tokio_postgres::NoTls,
            )
            .unwrap();
        let mut client = pool.get().await.unwrap();
        client
            .execute("DELETE FROM sequent_backend.notification_outbox", &[])
            .await
            .unwrap();
        let (tenant, event) = (Uuid::new_v4(), Uuid::new_v4());
        let transaction = client.transaction().await.unwrap();
        let mut public_keys = Vec::new();
        for key in &keys {
            public_keys.push(
                generate_and_store(&transaction, &tenant, &event, key)
                    .await
                    .unwrap(),
            );
        }
        transaction.commit().await.unwrap();
        let fixture = Self {
            pool,
            client,
            tenant,
            event,
            public_keys,
        };
        let settings = json!({
            "retry_window_secs": retry_window_secs,
            "keys": keys,
            "plugin": EXAMPLE_PLUGIN,
            "config": {"endpoint": url, "issuer": "voting", "audience": "receiver"},
        });
        fixture
            .client
            .execute(
                "INSERT INTO sequent_backend.election_event \
                 (id, tenant_id, encryption_protocol, annotations) \
                 VALUES ($1, $2, 'synthetic', $3)",
                &[
                    &event,
                    &tenant,
                    &json!({ ANNOTATION: settings.to_string() }),
                ],
            )
            .await
            .unwrap();
        fixture
    }

    /// Stores the notification of `voter`, as the relay does for a voter who
    /// cast all their ballots. Returns whether it was new.
    async fn notify(&self, voter: &str) -> bool {
        let settings = settings::load(&self.client, &self.tenant, &self.event)
            .await
            .unwrap()
            .unwrap();
        let event = json!({
            "event_id": Uuid::new_v4(),
            "type": "vote_cast",
            "tenant_id": self.tenant,
            "election_event_id": self.event,
            "election_id": Uuid::new_v4(),
            "voter_id": voter,
            "username": format!("username-of-{voter}"),
            "cast_at": Utc::now(),
            "all_ballots_cast": true,
        });
        store::insert(
            &self.client,
            EXAMPLE_PLUGIN,
            &self.tenant,
            &self.event,
            voter,
            &event,
            settings.retry_window(),
        )
        .await
        .unwrap()
    }

    fn store(&self) -> Store {
        Store::new(self.pool.clone())
    }

    fn deliverer(&self) -> Deliverer {
        Deliverer {
            pool: self.pool.clone(),
            http: http_client().unwrap(),
            batch: 10,
            concurrency: 4,
        }
    }

    async fn pending(&self) -> i64 {
        self.client
            .query_one(
                "SELECT count(*) FROM sequent_backend.notification_outbox \
                 WHERE status = 'pending'",
                &[],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// Runs delivery until nothing is pending, for at most twenty seconds.
    async fn deliver_all(&self) {
        let deliverer = self.deliverer();
        for _ in 0..200 {
            deliverer.run_once().await.unwrap();
            if self.pending().await == 0 {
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
                &[&EXAMPLE_PLUGIN, &self.event, &voter],
            )
            .await
            .unwrap();
        (row.get(0), row.get(1), row.get(2), row.get(3))
    }

    async fn last_error(&self, voter: &str) -> String {
        self.client
            .query_one(
                "SELECT last_error FROM sequent_backend.notification_outbox WHERE key = $1",
                &[&voter],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn set_annotations(&self, annotations: Value) {
        self.client
            .execute(
                "UPDATE sequent_backend.election_event SET annotations = $2 WHERE id = $1",
                &[&self.event, &annotations],
            )
            .await
            .unwrap();
    }
}

fn verified_claims(jws: &str, key: &PublicKey) -> Value {
    verified(jws, key, Validation::new(Algorithm::ES256))
}

/// A reconciliation is a record, not a request: it has no expiry.
fn verified_reconciliation(jws: &str, key: &PublicKey) -> Value {
    let mut validation = Validation::new(Algorithm::ES256);
    validation.set_required_spec_claims(&["iss", "aud"]);
    validation.validate_exp = false;
    verified(jws, key, validation)
}

fn verified(jws: &str, key: &PublicKey, mut validation: Validation) -> Value {
    validation.set_audience(&["receiver"]);
    decode::<Value>(
        jws,
        &DecodingKey::from_ec_pem(key.pem.as_bytes()).unwrap(),
        &validation,
    )
    .unwrap()
    .claims
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_notification_is_signed_posted_and_delivered_once_per_voter() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    assert!(fixture.notify("voter-1").await);
    // A second vote that completes the same voter, as a revote or two votes
    // committed together produce.
    assert!(!fixture.notify("voter-1").await);
    assert!(fixture.notify("voter-2").await);
    fixture.deliver_all().await;
    assert_eq!(fixture.deliverer().run_once().await.unwrap(), 0);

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
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 2);
    let mut voters = Vec::new();
    for jws in &bodies {
        let header = decode_header(jws).unwrap();
        assert_eq!(header.kid.as_deref(), Some("key-1"));
        assert_eq!(header.typ.as_deref(), Some("JWT"));
        let claims = verified_claims(jws, &fixture.public_keys[0]);
        assert_eq!(claims["iss"], json!("voting"));
        assert_eq!(claims["jti"], claims["notification_id"]);
        assert_eq!(claims["election_event_id"], json!(fixture.event));
        assert_eq!(
            claims["realm"],
            json!(format!("tenant-{}-event-{}", fixture.tenant, fixture.event))
        );
        assert_eq!(
            claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
            SIGNATURE_LIFETIME_SECS
        );
        voters.push(claims["voter_id"].as_str().unwrap().to_string());
    }
    voters.sort();
    assert_eq!(voters, ["username-of-voter-1", "username-of-voter-2"]);
    let head = endpoint.received.lock().unwrap()[0].head.clone();
    assert!(head.starts_with("POST /notifications HTTP/1.1"));
    assert!(head
        .to_lowercase()
        .contains("content-type: application/jose"));
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn temporary_answers_are_retried_and_a_refusal_is_final() {
    let endpoint = MockEndpoint::start(&[
        (503, ""),
        (401, r#"{"code":"bad_signature"}"#),
        (200, r#"{"code":"duplicate_notification"}"#),
        (422, r#"{"code":"unknown_voter"}"#),
    ])
    .await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    fixture.notify("voter-1").await;
    fixture.deliver_all().await;
    assert_eq!(
        fixture.row("voter-1").await,
        (
            "delivered".to_string(),
            3,
            Some(200),
            Some("duplicate_notification".to_string())
        )
    );
    // Every attempt is signed again and names the same notification.
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 3);
    let ids: Vec<Value> = bodies
        .iter()
        .map(|jws| verified_claims(jws, &fixture.public_keys[0])["jti"].clone())
        .collect();
    assert!(ids.iter().all(|id| id == &ids[0]));

    fixture.notify("voter-2").await;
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
    assert_eq!(endpoint.bodies().len(), 4);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn an_attempt_that_never_reported_back_is_made_again() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.notify("voter-1").await;

    // A worker that stops after claiming: the attempt is counted, nothing is
    // sent and nothing is recorded.
    let claimed = fixture
        .store()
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
#[ignore = "requires the disposable database fixture"]
async fn an_unreported_attempt_is_not_repeated_after_the_window() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.notify("voter-1").await;
    // A second notification that was never attempted keeps its first attempt.
    fixture.notify("voter-2").await;
    let claimed = fixture
        .store()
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
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_late_report_of_a_settled_notification_is_not_recorded() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.notify("voter-1").await;
    let first = fixture
        .store()
        .claim(10, Duration::from_millis(100))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    // A second attempt, after the first one's lease, delivers it.
    fixture.deliver_all().await;

    let late = fixture
        .store()
        .record(
            &first[0].id,
            first[0].attempts,
            &AttemptResult::Failed,
            &AttemptDetail::default(),
        )
        .await
        .unwrap();
    assert_eq!(late, None);
    assert_eq!(fixture.row("voter-1").await.0, "delivered");
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_late_report_does_not_change_what_a_later_attempt_claimed() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.notify("voter-1").await;
    let store = fixture.store();
    let first = store.claim(10, Duration::from_millis(100)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    // A second attempt claims it after the first one's lease, and is out.
    let second = store.claim(10, Duration::from_secs(60)).await.unwrap();
    assert_eq!((first[0].attempts, second[0].attempts), (1, 2));

    // The first attempt's retry or failure, reported now, changes nothing:
    // the notification stays claimed by the second attempt.
    for result in [AttemptResult::Retry(Duration::ZERO), AttemptResult::Failed] {
        let late = store
            .record(
                &first[0].id,
                first[0].attempts,
                &result,
                &AttemptDetail::default(),
            )
            .await
            .unwrap();
        assert_eq!(late, None);
    }
    assert_eq!(fixture.row("voter-1").await.0, "pending");
    assert!(store
        .claim(10, Duration::from_secs(60))
        .await
        .unwrap()
        .is_empty());

    // Its delivery is recorded: the receiver has the notification.
    let late = store
        .record(
            &first[0].id,
            first[0].attempts,
            &AttemptResult::Delivered,
            &AttemptDetail::default(),
        )
        .await
        .unwrap();
    assert_eq!(late, Some(Status::Delivered));
    assert_eq!(fixture.row("voter-1").await.0, "delivered");
    // And the second attempt's own report finds it settled.
    let superseded = store
        .record(
            &second[0].id,
            second[0].attempts,
            &AttemptResult::Failed,
            &AttemptDetail::default(),
        )
        .await
        .unwrap();
    assert_eq!(superseded, None);
    assert_eq!(fixture.row("voter-1").await.0, "delivered");
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn an_unreachable_endpoint_is_retried_until_the_window_ends() {
    // Nothing listens on the port of a listener that was dropped.
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", unused.local_addr().unwrap());
    drop(unused);

    let fixture = Fixture::new(&url, one_key(), DAY).await;
    fixture.notify("voter-1").await;
    assert_eq!(fixture.deliverer().run_once().await.unwrap(), 1);
    let (status, attempts, http_status, _) = fixture.row("voter-1").await;
    assert_eq!(
        (status.as_str(), attempts, http_status),
        ("pending", 1, None)
    );
    let error = fixture.last_error("voter-1").await;
    assert!(!error.contains("127.0.0.1"), "the URL is logged: {error}");

    // With no window left, the first failed attempt expires the notification.
    let expiring = Fixture::new(&url, one_key(), 0).await;
    expiring.notify("voter-2").await;
    expiring.deliver_all().await;
    assert_eq!(expiring.row("voter-2").await.0, "expired");
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_new_key_signs_from_its_active_from() {
    let endpoint = MockEndpoint::start(&[]).await;
    let mut keys = one_key();
    keys.push(key(
        "key-2",
        Utc::now() + ChronoDuration::milliseconds(1500),
    ));
    let fixture = Fixture::new(&endpoint.url, keys, DAY).await;
    // Both public keys can be handed over before the second one signs.
    assert_eq!(fixture.public_keys.len(), 2);

    fixture.notify("voter-1").await;
    fixture.deliver_all().await;
    tokio::time::sleep(Duration::from_millis(1600)).await;
    fixture.notify("voter-2").await;
    fixture.deliver_all().await;

    let kids: Vec<String> = endpoint
        .bodies()
        .iter()
        .map(|jws| decode_header(jws).unwrap().kid.unwrap())
        .collect();
    assert_eq!(kids, ["key-1", "key-2"]);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn election_events_sign_with_their_own_keys_through_the_one_plugin() {
    let endpoints = [
        MockEndpoint::start(&[]).await,
        MockEndpoint::start(&[]).await,
    ];
    // Two election events with the same plugin and a key of the same name.
    let first = Fixture::new(&endpoints[0].url, one_key(), DAY).await;
    let second = Fixture::new(&endpoints[1].url, one_key(), DAY).await;
    for voter in 0..8 {
        first.notify(&format!("first-{voter}")).await;
        second.notify(&format!("second-{voter}")).await;
    }
    // One delivery run takes both events' notifications, several at a time.
    first.deliverer().run_once().await.unwrap();
    first.deliver_all().await;

    let decodes = |jws: &str, key: &PublicKey| {
        let mut validation = Validation::new(Algorithm::ES256);
        validation.set_audience(&["receiver"]);
        decode::<Value>(
            jws,
            &DecodingKey::from_ec_pem(key.pem.as_bytes()).unwrap(),
            &validation,
        )
        .is_ok()
    };
    for (endpoint, own, other) in [
        (&endpoints[0], &first, &second),
        (&endpoints[1], &second, &first),
    ] {
        let bodies = endpoint.bodies();
        assert_eq!(bodies.len(), 8);
        for jws in &bodies {
            let claims = verified_claims(jws, &own.public_keys[0]);
            assert_eq!(claims["election_event_id"], json!(own.event));
            assert!(!decodes(jws, &other.public_keys[0]));
        }
    }
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_notification_waits_while_its_settings_or_its_key_are_missing() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.notify("voter-1").await;
    let annotations: Value = fixture
        .client
        .query_one(
            "SELECT annotations FROM sequent_backend.election_event WHERE id = $1",
            &[&fixture.event],
        )
        .await
        .unwrap()
        .get(0);

    // The settings name a key that is not in the secrets.
    let mut settings: Value =
        serde_json::from_str(annotations[ANNOTATION].as_str().unwrap()).unwrap();
    settings["keys"][0]["kid"] = json!("key-missing");
    fixture
        .set_annotations(json!({ ANNOTATION: settings.to_string() }))
        .await;
    assert_eq!(fixture.deliverer().run_once().await.unwrap(), 1);
    assert_eq!(
        fixture.row("voter-1").await,
        ("pending".to_string(), 1, None, None)
    );
    assert!(fixture.last_error("voter-1").await.contains("key-missing"));
    assert!(endpoint.bodies().is_empty());

    // Once the settings are right again, the next attempt delivers it.
    fixture.set_annotations(annotations).await;
    fixture
        .client
        .execute(
            "UPDATE sequent_backend.notification_outbox SET next_attempt_at = now()",
            &[],
        )
        .await
        .unwrap();
    fixture.deliver_all().await;
    assert_eq!(fixture.row("voter-1").await.0, "delivered");
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_key_is_stored_encrypted_and_never_replaced() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let stored: Vec<u8> = fixture
        .client
        .query_one(
            "SELECT value FROM sequent_backend.secret WHERE key = $1",
            &[&secret_name(&fixture.tenant, &fixture.event, "key-1")],
        )
        .await
        .unwrap()
        .get(0);
    let marker = b"PRIVATE KEY";
    assert!(!stored.windows(marker.len()).any(|window| window == marker));

    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    assert!(
        generate_and_store(&transaction, &fixture.tenant, &fixture.event, &one_key()[0])
            .await
            .is_err()
    );
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn the_reconciliation_lists_what_is_on_record_whatever_its_status() {
    let endpoint = MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#)]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    // The first is refused, one is delivered and one is still waiting.
    for voter in ["voter-1", "voter-2"] {
        fixture.notify(voter).await;
        fixture.deliver_all().await;
    }
    fixture.notify("voter-3").await;

    let document = reconcile(&fixture.pool, &fixture.tenant, &fixture.event)
        .await
        .unwrap();
    let claims = verified_reconciliation(
        &String::from_utf8(document).unwrap(),
        &fixture.public_keys[0],
    );
    assert_eq!(claims["total_voters"], json!(3));
    assert_eq!(claims["election_event_id"], json!(fixture.event));
    let voters: Vec<&str> = claims["votes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|vote| vote["voter_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        voters,
        [
            "username-of-voter-1",
            "username-of-voter-2",
            "username-of-voter-3"
        ]
    );
    // An election event without settings has no reconciliation.
    assert!(reconcile(&fixture.pool, &fixture.tenant, &Uuid::new_v4())
        .await
        .is_err());
}
