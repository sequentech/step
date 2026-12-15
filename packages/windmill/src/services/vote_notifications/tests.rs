// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Vote notifications against a real PostgreSQL and a mock endpoint, with
//! synthetic data: settings in a tenant's settings, keys in the secrets, synthetic votes with their markers, the attempts of the
//! notification task, the review's scan and the reconciliation. Run with
//! `CAST_VOTE_TEST_DATABASE_URL=… cargo test -p windmill --lib
//! services::vote_notifications -- --include-ignored --test-threads=1`. The database has no foreign keys
//! enforced: the votes name areas that have no row.

use super::backoff::{BASE_DELAY, MAX_DELAY};
use super::keys::{secret_name, store, testing, KeyAlgorithm, KeyConfig, PublicKey};
use super::marker::{take_overdue, Marker, Status, MARKER_ANNOTATION, OVERDUE_AFTER};
use super::notify::{http_client, notification_id, notify_vote_cast, Notified, VoteCast};
use super::reconcile::{notifications, reconcile_votes, valid_votes};
use super::settings::{self, SETTINGS_KEY};
use super::webhook::SIGNATURE_LIFETIME_SECS;
use crate::services::cast_votes::CastVoteStatus;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use deadpool_postgres::Pool;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

const MASTER_SECRET: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
pub(super) const DAY: u64 = 86_400;
/// What the mock endpoint's `429` asks to wait.
const RETRY_AFTER_SECS: u64 = 7;
struct Received {
    head: String,
    body: String,
}

/// An HTTP endpoint that answers from a script, then with `202 accepted`.
/// A `429` asks to be sent again after [`RETRY_AFTER_SECS`].
pub(super) struct MockEndpoint {
    pub(super) url: String,
    received: Arc<Mutex<Vec<Received>>>,
}

impl MockEndpoint {
    pub(super) async fn start(script: &[(u16, &'static str)]) -> Self {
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
                let retry_after = if status == 429 {
                    format!("Retry-After: {RETRY_AFTER_SECS}\r\n")
                } else {
                    String::new()
                };
                let response = format!(
                    "HTTP/1.1 {status} Scripted\r\nContent-Type: application/json\r\n\
                     {retry_after}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        endpoint
    }

    pub(super) fn bodies(&self) -> Vec<String> {
        self.received
            .lock()
            .unwrap()
            .iter()
            .map(|received| received.body.clone())
            .collect()
    }
}

/// An election event of a tenant with vote notifications, one area and one
/// election published for it.
pub(super) struct Fixture {
    pub(super) pool: Pool,
    pub(super) client: deadpool_postgres::Client,
    pub(super) tenant: Uuid,
    pub(super) event: Uuid,
    pub(super) area: Uuid,
    pub(super) election: Uuid,
    pub(super) public_keys: Vec<PublicKey>,
}

fn key(kid: &str, active_from: DateTime<Utc>) -> KeyConfig {
    KeyConfig {
        kid: kid.to_string(),
        alg: KeyAlgorithm::RS256,
        active_from,
    }
}

pub(super) fn one_key() -> Vec<KeyConfig> {
    vec![key("key-1", Utc::now() - ChronoDuration::hours(1))]
}

pub(super) fn username_of(voter: &str) -> String {
    format!("username-of-{voter}")
}

impl Fixture {
    /// An election event of a new tenant whose settings send to `url`, with
    /// `keys` generated and imported into the secrets.
    pub(super) async fn new(url: &str, keys: Vec<KeyConfig>, retry_window_secs: u64) -> Self {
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
        let tenant = Uuid::new_v4();
        let transaction = client.transaction().await.unwrap();
        let mut public_keys = Vec::new();
        for key in &keys {
            public_keys.push(
                store(&transaction, &tenant, key, &testing::private_key(key.alg))
                    .await
                    .unwrap(),
            );
        }
        let settings = json!({
            "retry_window_secs": retry_window_secs,
            "keys": keys,
            "webhook": {"endpoint": url, "issuer": "voting", "audience": "receiver"},
        });
        transaction
            .execute(
                "INSERT INTO sequent_backend.tenant (id, settings) VALUES ($1, $2)",
                &[&tenant, &json!({ SETTINGS_KEY: settings })],
            )
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        Self::with_event(pool, client, tenant, public_keys).await
    }

    /// Another election event of the fixture's tenant, with its own area and
    /// election.
    pub(super) async fn another_event(&self) -> Self {
        let client = self.pool.get().await.unwrap();
        Self::with_event(
            self.pool.clone(),
            client,
            self.tenant,
            self.public_keys.clone(),
        )
        .await
    }

    async fn with_event(
        pool: Pool,
        client: deadpool_postgres::Client,
        tenant: Uuid,
        public_keys: Vec<PublicKey>,
    ) -> Self {
        let fixture = Self {
            pool,
            client,
            tenant,
            event: Uuid::new_v4(),
            area: Uuid::new_v4(),
            election: Uuid::new_v4(),
            public_keys,
        };
        fixture
            .client
            .execute(
                "INSERT INTO sequent_backend.election_event \
                 (id, tenant_id, encryption_protocol) VALUES ($1, $2, 'synthetic')",
                &[&fixture.event, &fixture.tenant],
            )
            .await
            .unwrap();
        fixture.open_election(fixture.election).await;
        fixture
            .publish(true, &[(fixture.election, fixture.area)])
            .await;
        fixture
    }

    /// The row of an election, which lets its voters vote again.
    async fn open_election(&self, election: Uuid) {
        self.client
            .execute(
                r#"INSERT INTO sequent_backend.election
                    (id, tenant_id, election_event_id, num_allowed_revotes, status)
                VALUES ($1, $2, $3, 10, '{"voting_status":"OPEN"}')"#,
                &[&election, &self.tenant, &self.event],
            )
            .await
            .unwrap();
    }

    /// A ballot publication with one ballot style for each
    /// `(election, area)`.
    pub(super) async fn publish(&self, published: bool, styles: &[(Uuid, Uuid)]) {
        let publication: Uuid = self
            .client
            .query_one(
                "INSERT INTO sequent_backend.ballot_publication \
                 (tenant_id, election_event_id, is_generated, published_at) \
                 VALUES ($1, $2, true, CASE WHEN $3 THEN now() END) RETURNING id",
                &[&self.tenant, &self.event, &published],
            )
            .await
            .unwrap()
            .get(0);
        for (election, area) in styles {
            self.client
                .execute(
                    "INSERT INTO sequent_backend.ballot_style \
                     (tenant_id, election_event_id, election_id, area_id, \
                      ballot_publication_id) VALUES ($1, $2, $3, $4, $5)",
                    &[&self.tenant, &self.event, election, area, &publication],
                )
                .await
                .unwrap();
        }
    }

    /// Another election published for the fixture's area.
    pub(super) async fn add_election(&self) -> Uuid {
        let election = Uuid::new_v4();
        self.open_election(election).await;
        self.publish(true, &[(election, self.area)]).await;
        election
    }

    /// Stores a vote of `voter` in `election` with `status`, as the cast
    /// vote path leaves it, and returns its ID.
    pub(super) async fn vote_as(
        &self,
        voter: &str,
        election: Uuid,
        status: CastVoteStatus,
    ) -> Uuid {
        self.vote_with(voter, election, status, None).await
    }

    /// A vote with its pending marker, cast in a session authorized for
    /// `authorized` elections.
    pub(super) async fn vote_with(
        &self,
        voter: &str,
        election: Uuid,
        status: CastVoteStatus,
        authorized: Option<&[String]>,
    ) -> Uuid {
        self.client
            .query_one(
                "INSERT INTO sequent_backend.cast_vote \
                 (tenant_id, election_event_id, election_id, area_id, voter_id_string, \
                  status, created_at, annotations) \
                 VALUES ($1, $2, $3, $4, $5, $6, clock_timestamp(), $7) RETURNING id",
                &[
                    &self.tenant,
                    &self.event,
                    &election,
                    &self.area,
                    &voter,
                    &status.to_string(),
                    &json!({ "ip": "203.0.113.1", MARKER_ANNOTATION: Marker::pending(authorized) }),
                ],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// The marker of a vote.
    pub(super) async fn marker(&self, vote: Uuid) -> Option<Marker> {
        let annotations: Option<Value> = self
            .client
            .query_opt(
                "SELECT annotations FROM sequent_backend.cast_vote WHERE id = $1",
                &[&vote],
            )
            .await
            .unwrap()?
            .get(0);
        Marker::of(annotations.as_ref())
    }

    /// Replaces the marker of a vote, or takes it away.
    pub(super) async fn set_marker(&self, vote: Uuid, marker: Option<&Marker>) {
        let statement = match marker {
            Some(_) => {
                "UPDATE sequent_backend.cast_vote \
                 SET annotations = jsonb_set(annotations, ARRAY[$2::text], $3::jsonb) \
                 WHERE id = $1"
            }
            None => {
                "UPDATE sequent_backend.cast_vote \
                 SET annotations = annotations - $2::text WHERE id = $1 AND $3::jsonb IS NULL"
            }
        };
        self.client
            .execute(
                statement,
                &[&vote, &MARKER_ANNOTATION, &marker.map(|m| json!(m))],
            )
            .await
            .unwrap();
    }

    /// Leaves the marker of a vote as its casting did: what a task that
    /// stopped before writing its outcome leaves.
    pub(super) async fn reopen(&self, vote: Uuid) {
        self.set_marker(vote, Some(&Marker::pending(None))).await;
    }

    /// Makes the pending marker of a vote count `attempts`.
    async fn set_attempts(&self, vote: Uuid, attempts: u32) {
        let marker = Marker {
            attempts,
            ..Marker::pending(None)
        };
        self.set_marker(vote, Some(&marker)).await;
    }

    /// A valid vote of `voter` in `election`.
    pub(super) async fn vote(&self, voter: &str, election: Uuid) -> Uuid {
        self.vote_as(voter, election, CastVoteStatus::Valid).await
    }

    pub(super) async fn set_status(&self, vote: Uuid, status: CastVoteStatus) {
        self.client
            .execute(
                "UPDATE sequent_backend.cast_vote SET status = $2 WHERE id = $1",
                &[&vote, &status.to_string()],
            )
            .await
            .unwrap();
    }

    /// Moves the time a vote was cast into the past.
    async fn age(&self, vote: Uuid, secs: f64) {
        self.client
            .execute(
                "UPDATE sequent_backend.cast_vote \
                 SET created_at = created_at - make_interval(secs => $2) WHERE id = $1",
                &[&vote, &secs],
            )
            .await
            .unwrap();
    }

    /// What the task of the vote carries: the attempts its marker counts.
    pub(super) async fn cast(&self, vote: Uuid, voter: &str) -> VoteCast {
        VoteCast {
            tenant_id: self.tenant,
            election_event_id: self.event,
            cast_vote_id: vote,
            username: Some(username_of(voter)),
            attempts: self.marker(vote).await.map_or(0, |marker| marker.attempts),
        }
    }

    /// One attempt of the task of the vote, as the chain of tasks makes it.
    pub(super) async fn notify(&self, vote: Uuid, voter: &str) -> Notified {
        self.notify_cast(&self.cast(vote, voter).await).await
    }

    pub(super) async fn notify_cast(&self, cast: &VoteCast) -> Notified {
        notify_vote_cast(&self.pool, &http_client().unwrap(), cast).await
    }

    /// The ID of the notification of `voter`, whom the webhook keys
    /// notifications by.
    fn notification_id(&self, voter: &str) -> String {
        notification_id(&self.event, voter).to_string()
    }

    /// The settings of the fixture's tenant.
    async fn tenant_settings(&self) -> Value {
        self.client
            .query_one(
                "SELECT settings FROM sequent_backend.tenant WHERE id = $1",
                &[&self.tenant],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn set_tenant_settings(&self, settings: Value) {
        self.client
            .execute(
                "UPDATE sequent_backend.tenant SET settings = $2 WHERE id = $1",
                &[&self.tenant, &settings],
            )
            .await
            .unwrap();
    }

    /// Changes the vote notification settings of the tenant.
    async fn change_settings(&self, change: impl FnOnce(&mut Value)) {
        let mut tenant_settings = self.tenant_settings().await;
        change(&mut tenant_settings[SETTINGS_KEY]);
        self.set_tenant_settings(tenant_settings).await;
    }
}

/// A delay of the backoff after `attempt` attempts: its jitter takes up to
/// half of it away.
fn is_backoff(outcome: &Notified, attempt: u32) -> bool {
    let full = BASE_DELAY
        .checked_mul(1 << (attempt - 1))
        .unwrap()
        .min(MAX_DELAY);
    matches!(outcome, Notified::Retry(delay) if *delay <= full && *delay >= full / 2)
}

fn verified_claims(jws: &str, key: &PublicKey) -> Value {
    verified(jws, key, Validation::new(Algorithm::RS256))
}

/// A reconciliation is a record, not a request: it has no expiry.
fn verified_reconciliation(jws: &str, key: &PublicKey) -> Value {
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_required_spec_claims(&["iss", "aud"]);
    validation.validate_exp = false;
    verified(jws, key, validation)
}

fn verified(jws: &str, key: &PublicKey, mut validation: Validation) -> Value {
    validation.set_audience(&["receiver"]);
    decode::<Value>(
        jws,
        &DecodingKey::from_rsa_pem(key.pem.as_bytes()).unwrap(),
        &validation,
    )
    .unwrap()
    .claims
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_notification_is_signed_posted_and_delivered_with_a_stable_id() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let first = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify(first, "voter-1").await, Notified::Delivered);
    // The same task run again after a worker stopped before writing its
    // outcome: sent again, as the same notification.
    fixture.reopen(first).await;
    assert_eq!(fixture.notify(first, "voter-1").await, Notified::Delivered);
    let second = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify(second, "voter-2").await, Notified::Delivered);

    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 3);
    let mut notified = Vec::new();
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
        notified.push((
            claims["voter_id"].as_str().unwrap().to_string(),
            claims["jti"].as_str().unwrap().to_string(),
        ));
    }
    assert_eq!(
        notified,
        [
            (username_of("voter-1"), fixture.notification_id("voter-1")),
            (username_of("voter-1"), fixture.notification_id("voter-1")),
            (username_of("voter-2"), fixture.notification_id("voter-2")),
        ]
    );
    assert_ne!(
        fixture.notification_id("voter-1"),
        fixture.notification_id("voter-2")
    );
    // The time of the vote, not of the attempt.
    let cast_at: DateTime<Utc> = fixture
        .client
        .query_one(
            "SELECT created_at FROM sequent_backend.cast_vote WHERE id = $1",
            &[&first],
        )
        .await
        .unwrap()
        .get(0);
    let voted_at = verified_claims(&bodies[0], &fixture.public_keys[0])["voted_at"]
        .as_str()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap();
    assert_eq!(voted_at.timestamp_millis(), cast_at.timestamp_millis());
    let head = endpoint.received.lock().unwrap()[0].head.clone();
    assert!(head.starts_with("POST /notifications HTTP/1.1"));
    assert!(head
        .to_lowercase()
        .contains("content-type: application/jose"));
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_voter_is_notified_of_by_the_vote_that_finishes_and_not_by_a_revote() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;

    // One election of two: nothing is due, and nothing is sent.
    let partial = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(
        fixture.notify(partial, "voter-1").await,
        Notified::Nothing("no_notification")
    );
    // Another voter's vote in the other election finishes nobody.
    let other = fixture.vote("voter-2", second).await;
    assert_eq!(
        fixture.notify(other, "voter-2").await,
        Notified::Nothing("no_notification")
    );
    assert!(endpoint.bodies().is_empty());

    let finishing = fixture.vote("voter-1", second).await;
    assert_eq!(
        fixture.notify(finishing, "voter-1").await,
        Notified::Delivered
    );
    // A revote in either election finds the notification already due.
    for election in [second, fixture.election] {
        let revote = fixture.vote("voter-1", election).await;
        assert_eq!(
            fixture.notify(revote, "voter-1").await,
            Notified::Nothing("duplicate")
        );
    }
    assert_eq!(endpoint.bodies().len(), 1);

    // Votes whose tasks were lost are all sent late, in any order: only the
    // one that finished the voter notifies.
    let first = fixture.vote("voter-3", fixture.election).await;
    let last = fixture.vote("voter-3", second).await;
    let revote = fixture.vote("voter-3", fixture.election).await;
    for vote in [revote, first] {
        assert_eq!(
            fixture.notify(vote, "voter-3").await,
            Notified::Nothing("duplicate")
        );
    }
    assert_eq!(fixture.notify(last, "voter-3").await, Notified::Delivered);
    assert_eq!(endpoint.bodies().len(), 2);

    // The finishing vote's task ran before an earlier vote was committed
    // and gave nothing: the earlier vote notifies in its place.
    let early = fixture.vote("voter-5", fixture.election).await;
    let late = fixture.vote("voter-5", second).await;
    fixture
        .set_marker(
            late,
            Some(&Marker::pending(None).settled(Status::NotDue, Some("no_notification"))),
        )
        .await;
    assert_eq!(fixture.notify(early, "voter-5").await, Notified::Delivered);
    assert_eq!(endpoint.bodies().len(), 3);

    // A voter the receiver cannot be told about is refused.
    let http = http_client().unwrap();
    let finishing = fixture.vote("voter-4", fixture.election).await;
    let last = fixture.vote("voter-4", second).await;
    for vote in [finishing, last] {
        let mut cast = fixture.cast(vote, "voter-4").await;
        cast.username = None;
        assert_eq!(
            notify_vote_cast(&fixture.pool, &http, &cast).await,
            Notified::Nothing("refused")
        );
    }
    assert_eq!(endpoint.bodies().len(), 3);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_vote_in_progress_is_waited_for_until_the_window_ends() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), 3600).await;

    let vote = fixture
        .vote_as("voter-1", fixture.election, CastVoteStatus::InProgress)
        .await;
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 1));
    fixture.set_attempts(vote, 3).await;
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 4));
    assert!(endpoint.bodies().is_empty());
    // Once it is confirmed, the next attempt sends its notification.
    fixture.set_status(vote, CastVoteStatus::Valid).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);

    // One that is never confirmed is given up when its window ends.
    let unconfirmed = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::InProgress)
        .await;
    fixture.age(unconfirmed, 3601.0).await;
    assert_eq!(
        fixture.notify(unconfirmed, "voter-2").await,
        Notified::Expired
    );
    // A discarded vote, and one that is not there, have no notification.
    let discarded = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::Discarded)
        .await;
    assert_eq!(
        fixture.notify(discarded, "voter-2").await,
        Notified::Nothing("vote_not_valid")
    );
    assert_eq!(
        fixture.notify(Uuid::new_v4(), "voter-2").await,
        Notified::Nothing("no_vote")
    );
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn temporary_answers_are_retried_and_a_refusal_is_final() {
    let endpoint = MockEndpoint::start(&[
        (503, ""),
        (429, ""),
        (401, r#"{"code":"bad_signature"}"#),
        (200, r#"{"code":"duplicate_notification"}"#),
        (422, r#"{"code":"unknown_voter"}"#),
    ])
    .await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let vote = fixture.vote("voter-1", fixture.election).await;
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 1));
    // The delay the endpoint asks for replaces the backoff.
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Retry(Duration::from_secs(RETRY_AFTER_SECS))
    );
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 3));
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);
    // Every attempt names the same notification.
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 4);
    for jws in &bodies {
        assert_eq!(
            verified_claims(jws, &fixture.public_keys[0])["jti"],
            json!(fixture.notification_id("voter-1"))
        );
    }

    let refused = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify(refused, "voter-2").await, Notified::Failed);
    assert_eq!(endpoint.bodies().len(), 5);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn an_unreachable_endpoint_is_retried_until_the_window_ends() {
    // Nothing listens on the port of a listener that was dropped.
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", unused.local_addr().unwrap());
    drop(unused);

    let fixture = Fixture::new(&url, one_key(), 3600).await;
    let vote = fixture.vote("voter-1", fixture.election).await;
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 1));
    // The longest wait between two attempts.
    fixture.set_attempts(vote, 29).await;
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 30));
    let Notified::Retry(longest) = fixture.notify(vote, "voter-1").await else {
        panic!("not retried");
    };
    assert!(longest <= MAX_DELAY);

    // The window is counted from the vote. A retry that would come after it
    // is not made: the attempt is the last.
    fixture.age(vote, 3590.0).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Expired);
    // And after the window nothing is sent at all, also for a vote the
    // review sends late.
    let endpoint = MockEndpoint::start(&[]).await;
    fixture
        .change_settings(|settings| settings["webhook"]["endpoint"] = json!(endpoint.url))
        .await;
    fixture.reopen(vote).await;
    fixture.age(vote, 20.0).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Expired);
    assert!(endpoint.bodies().is_empty());

    // With no window, the first attempt finds the notification expired.
    let expiring = Fixture::new(&endpoint.url, one_key(), 0).await;
    let vote = expiring.vote("voter-2", expiring.election).await;
    assert_eq!(expiring.notify(vote, "voter-2").await, Notified::Expired);
    assert!(endpoint.bodies().is_empty());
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

    let vote = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let vote = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify(vote, "voter-2").await, Notified::Delivered);

    let kids: Vec<String> = endpoint
        .bodies()
        .iter()
        .map(|jws| decode_header(jws).unwrap().kid.unwrap())
        .collect();
    assert_eq!(kids, ["key-1", "key-2"]);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn tenants_sign_with_their_own_keys() {
    let endpoints = [
        MockEndpoint::start(&[]).await,
        MockEndpoint::start(&[]).await,
    ];
    // Two tenants with a key of the same name.
    let first = Fixture::new(&endpoints[0].url, one_key(), DAY).await;
    let second = Fixture::new(&endpoints[1].url, one_key(), DAY).await;
    let mut attempts = Vec::new();
    for voter in 0..8 {
        for fixture in [&first, &second] {
            let name = format!("voter-{voter}");
            let vote = fixture.vote(&name, fixture.election).await;
            attempts.push(async move { fixture.notify(vote, &name).await });
        }
    }
    // The tasks of both tenants run at once.
    for outcome in futures::future::join_all(attempts).await {
        assert_eq!(outcome, Notified::Delivered);
    }

    let decodes = |jws: &str, key: &PublicKey| {
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&["receiver"]);
        decode::<Value>(
            jws,
            &DecodingKey::from_rsa_pem(key.pem.as_bytes()).unwrap(),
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
            let realm = claims["realm"].as_str().unwrap();
            assert!(realm.contains(&own.tenant.to_string()));
            assert_eq!(claims["election_event_id"], json!(own.event));
            assert!(!decodes(jws, &other.public_keys[0]));
        }
    }
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn the_election_events_of_a_tenant_share_its_settings_and_keys() {
    let endpoint = MockEndpoint::start(&[]).await;
    let first = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = first.another_event().await;
    for fixture in [&first, &second] {
        let vote = fixture.vote("voter-0", fixture.election).await;
        assert_eq!(fixture.notify(vote, "voter-0").await, Notified::Delivered);
    }

    // Both go to the tenant's endpoint, signed with its key, each with the
    // election event of its vote.
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 2);
    for (jws, fixture) in bodies.iter().zip([&first, &second]) {
        let claims = verified_claims(jws, &first.public_keys[0]);
        assert_eq!(claims["election_event_id"], json!(fixture.event));
        assert_eq!(claims["jti"], json!(fixture.notification_id("voter-0")));
    }
    // The same voter of another election event is another notification.
    assert_ne!(
        first.notification_id("voter-0"),
        second.notification_id("voter-0")
    );
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn the_settings_are_read_from_the_tenant() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let enabled = |tenant: Uuid| {
        let client = &fixture.client;
        async move { settings::is_enabled(client, &tenant).await.unwrap() }
    };
    assert!(enabled(fixture.tenant).await);
    assert!(settings::load(&fixture.client, &fixture.tenant)
        .await
        .unwrap()
        .is_some());
    // A tenant that does not exist has none.
    assert!(!enabled(Uuid::new_v4()).await);
    assert!(settings::load(&fixture.client, &Uuid::new_v4())
        .await
        .unwrap()
        .is_none());

    // The settings can be JSON in a string.
    let tenant_settings = fixture.tenant_settings().await;
    fixture
        .set_tenant_settings(json!({
            SETTINGS_KEY: tenant_settings[SETTINGS_KEY].to_string(),
            "other": "x",
        }))
        .await;
    let read = settings::load(&fixture.client, &fixture.tenant)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.webhook.audience, "receiver");
    // Settings that cannot be read still enable vote notifications, so that
    // no vote goes without its marker while they are being corrected.
    fixture
        .set_tenant_settings(json!({ SETTINGS_KEY: "not json" }))
        .await;
    assert!(enabled(fixture.tenant).await);
    assert!(settings::load(&fixture.client, &fixture.tenant)
        .await
        .is_err());
    // Without the key, or without any settings, they are off.
    fixture.set_tenant_settings(json!({"other": "x"})).await;
    assert!(!enabled(fixture.tenant).await);
    fixture
        .client
        .execute(
            "UPDATE sequent_backend.tenant SET settings = NULL WHERE id = $1",
            &[&fixture.tenant],
        )
        .await
        .unwrap();
    assert!(!enabled(fixture.tenant).await);
    assert!(settings::load(&fixture.client, &fixture.tenant)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_notification_waits_while_its_settings_or_its_key_are_missing() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let vote = fixture.vote("voter-1", fixture.election).await;
    let tenant_settings = fixture.tenant_settings().await;

    // The settings name a key that is not in the secrets.
    fixture
        .change_settings(|settings| settings["keys"][0]["kid"] = json!("key-missing"))
        .await;
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Retry(MAX_DELAY)
    );
    // They have no webhook.
    fixture.set_tenant_settings(tenant_settings.clone()).await;
    fixture
        .change_settings(|settings| {
            settings.as_object_mut().unwrap().remove("webhook");
        })
        .await;
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Retry(MAX_DELAY)
    );
    // They cannot be read.
    fixture
        .set_tenant_settings(json!({ SETTINGS_KEY: "{not json" }))
        .await;
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Retry(MAX_DELAY)
    );
    assert!(endpoint.bodies().is_empty());

    // Once the settings are right again, the next attempt delivers it.
    fixture.set_tenant_settings(tenant_settings).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);
    assert_eq!(endpoint.bodies().len(), 1);

    // A tenant whose settings were removed has no notifications.
    let later = fixture.vote("voter-2", fixture.election).await;
    fixture.set_tenant_settings(json!({})).await;
    assert_eq!(
        fixture.notify(later, "voter-2").await,
        Notified::Nothing("no_settings")
    );
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_key_is_stored_encrypted_and_never_replaced() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let stored: Vec<u8> = fixture
        .client
        .query_one(
            "SELECT value FROM sequent_backend.secret WHERE key = $1",
            &[&secret_name(&fixture.tenant, "key-1")],
        )
        .await
        .unwrap()
        .get(0);
    let marker = b"PRIVATE KEY";
    assert!(!stored.windows(marker.len()).any(|window| window == marker));

    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    let key = &one_key()[0];
    assert!(store(
        &transaction,
        &fixture.tenant,
        key,
        &testing::private_key(key.alg)
    )
    .await
    .is_err());
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn the_reconciliation_lists_every_voter_who_finished_whatever_became_of_the_notification() {
    let endpoint = MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#)]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;
    let finish = |voter: &'static str| {
        let fixture = &fixture;
        async move {
            fixture.vote(voter, fixture.election).await;
            fixture.vote(voter, second).await
        }
    };
    // The first is refused and the second delivered. The third revotes
    // after finishing; no task of theirs ever ran. The fourth has one
    // election left, and the fifth has no username.
    let refused = finish("voter-1").await;
    assert_eq!(fixture.notify(refused, "voter-1").await, Notified::Failed);
    let delivered = finish("voter-2").await;
    assert_eq!(
        fixture.notify(delivered, "voter-2").await,
        Notified::Delivered
    );
    let unsent = finish("voter-3").await;
    fixture.vote("voter-3", fixture.election).await;
    fixture.vote("voter-4", second).await;
    finish("voter-5").await;
    // A vote that is not valid finishes nobody.
    fixture.vote("voter-6", fixture.election).await;
    fixture
        .vote_as("voter-6", second, CastVoteStatus::InProgress)
        .await;

    let votes = valid_votes(&fixture.client, &fixture.tenant, &fixture.event)
        .await
        .unwrap();
    assert_eq!(votes.len(), 11);
    let usernames: HashMap<String, String> =
        ["voter-1", "voter-2", "voter-3", "voter-4", "voter-6"]
            .iter()
            .map(|voter| (voter.to_string(), username_of(voter)))
            .collect();
    let document = reconcile_votes(
        &fixture.pool,
        &fixture.tenant,
        &fixture.event,
        votes.clone(),
        &usernames,
    )
    .await
    .unwrap();
    let claims = verified_reconciliation(
        &String::from_utf8(document).unwrap(),
        &fixture.public_keys[0],
    );
    assert_eq!(claims["total_voters"], json!(3));
    assert_eq!(claims["election_event_id"], json!(fixture.event));
    let listed: Vec<(&str, &str)> = claims["votes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|vote| {
            (
                vote["voter_id"].as_str().unwrap(),
                vote["notification_id"].as_str().unwrap(),
            )
        })
        .collect();
    let expected: Vec<(String, String)> = ["voter-1", "voter-2", "voter-3"]
        .iter()
        .map(|voter| (username_of(voter), fixture.notification_id(voter)))
        .collect();
    assert_eq!(
        listed,
        expected
            .iter()
            .map(|(voter, id)| (voter.as_str(), id.as_str()))
            .collect::<Vec<_>>()
    );
    // The IDs are the ones the notifications carried.
    let sent: Vec<Value> = endpoint
        .bodies()
        .iter()
        .map(|jws| verified_claims(jws, &fixture.public_keys[0])["jti"].clone())
        .collect();
    assert_eq!(sent, [json!(expected[0].1), json!(expected[1].1)]);
    // Each voter is listed at the time of the vote that finished them.
    let finished_at: DateTime<Utc> = fixture
        .client
        .query_one(
            "SELECT created_at FROM sequent_backend.cast_vote WHERE id = $1",
            &[&unsent],
        )
        .await
        .unwrap()
        .get(0);
    let voted_at = claims["votes"][2]["voted_at"]
        .as_str()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap();
    assert_eq!(voted_at.timestamp_millis(), finished_at.timestamp_millis());

    // A tenant without settings has no reconciliation.
    assert!(reconcile_votes(
        &fixture.pool,
        &Uuid::new_v4(),
        &fixture.event,
        Vec::new(),
        &usernames
    )
    .await
    .is_err());
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn the_reconciliation_counts_the_elections_a_voter_was_authorized_for() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let second = fixture.add_election().await;
    // A session authorized for one of the area's two elections finishes with
    // its vote there. One whose elections are not known has one left.
    let scoped = [fixture.election.to_string().to_uppercase()];
    let finished = fixture
        .vote_with(
            "scoped",
            fixture.election,
            CastVoteStatus::Valid,
            Some(&scoped),
        )
        .await;
    fixture.vote("unscoped", fixture.election).await;
    // Votes from before the election event had vote notifications have no
    // marker: their voter has all the area's elections to vote in.
    let early = fixture.vote("early", fixture.election).await;
    fixture.set_marker(early, None).await;
    let early = fixture.vote("early", second).await;
    fixture.set_marker(early, None).await;

    let votes = valid_votes(&fixture.client, &fixture.tenant, &fixture.event)
        .await
        .unwrap();
    let usernames: HashMap<String, String> = ["scoped", "unscoped", "early"]
        .iter()
        .map(|voter| (voter.to_string(), username_of(voter)))
        .collect();
    let listed = notifications(&fixture.client, votes, &usernames)
        .await
        .unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|notification| (notification.username.clone(), notification.id.to_string()))
            .collect::<Vec<_>>(),
        [
            (username_of("scoped"), fixture.notification_id("scoped")),
            (username_of("early"), fixture.notification_id("early")),
        ]
    );
    let voted_at = |vote: Uuid| {
        let fixture = &fixture;
        async move {
            fixture
                .client
                .query_one(
                    "SELECT created_at FROM sequent_backend.cast_vote WHERE id = $1",
                    &[&vote],
                )
                .await
                .unwrap()
                .get::<_, DateTime<Utc>>(0)
        }
    };
    assert_eq!(listed[0].voted_at, voted_at(finished).await);
    assert_eq!(listed[1].voted_at, voted_at(early).await);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn the_outcome_of_an_attempt_is_written_in_the_marker() {
    let endpoint = MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#)]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let refused = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.marker(refused).await, Some(Marker::pending(None)));
    assert_eq!(fixture.notify(refused, "voter-1").await, Notified::Failed);
    let marker = fixture.marker(refused).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::Failed, 1));
    assert!(marker.updated_at.is_some());
    assert_eq!((marker.next_attempt_at, marker.reason), (None, None));

    // The elections of the session stay in the marker.
    let authorized = [fixture.election.to_string()];
    let delivered = fixture
        .vote_with(
            "voter-2",
            fixture.election,
            CastVoteStatus::Valid,
            Some(&authorized),
        )
        .await;
    assert_eq!(
        fixture.notify(delivered, "voter-2").await,
        Notified::Delivered
    );
    let marker = fixture.marker(delivered).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::Delivered, 1));
    assert_eq!(
        marker.authorized_election_ids.as_deref(),
        Some(&authorized[..])
    );

    // A vote that gives no notification says why.
    let revote = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(
        fixture.notify(revote, "voter-2").await,
        Notified::Nothing("duplicate")
    );
    let marker = fixture.marker(revote).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::NotDue, 1));
    assert_eq!(marker.reason.as_deref(), Some("duplicate"));

    let expired = fixture.vote("voter-3", fixture.election).await;
    fixture.age(expired, DAY as f64 + 1.0).await;
    assert_eq!(fixture.notify(expired, "voter-3").await, Notified::Expired);
    let marker = fixture.marker(expired).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::Expired, 1));

    // The vote's other annotations are as they were.
    let ip: Option<String> = fixture
        .client
        .query_one(
            "SELECT annotations->>'ip' FROM sequent_backend.cast_vote WHERE id = $1",
            &[&delivered],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(ip.as_deref(), Some("203.0.113.1"));
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_retry_postpones_the_marker_and_only_the_task_of_its_count_goes_on() {
    let endpoint = MockEndpoint::start(&[(503, "")]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let vote = fixture.vote("voter-1", fixture.election).await;
    let first = fixture.cast(vote, "voter-1").await;
    assert_eq!(first.attempts, 0);
    let before = Utc::now();
    let Notified::Retry(delay) = fixture.notify_cast(&first).await else {
        panic!("not retried");
    };
    let marker = fixture.marker(vote).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::Pending, 1));
    let next = marker.next_attempt_at.unwrap();
    assert!(next >= before + delay && next <= Utc::now() + delay);

    // The same task again, as a broker that delivers it twice leaves it:
    // the vote has moved on, and nothing is sent.
    assert_eq!(
        fixture.notify_cast(&first).await,
        Notified::Nothing("superseded")
    );
    assert_eq!(fixture.marker(vote).await.unwrap(), marker);
    assert_eq!(endpoint.bodies().len(), 1);

    // The task sent for the retry carries the new count.
    let second = fixture.cast(vote, "voter-1").await;
    assert_eq!(second.attempts, 1);
    assert_eq!(fixture.notify_cast(&second).await, Notified::Delivered);
    let settled = fixture.marker(vote).await.unwrap();
    assert_eq!((settled.status, settled.attempts), (Status::Delivered, 2));
    assert_eq!(settled.next_attempt_at, None);
    assert_eq!(endpoint.bodies().len(), 2);

    // Once the marker is settled no task sends anything, whatever its count.
    for cast in [
        &first,
        &second,
        &VoteCast {
            attempts: 2,
            ..second.clone()
        },
    ] {
        assert_eq!(
            fixture.notify_cast(cast).await,
            Notified::Nothing("settled")
        );
    }
    assert_eq!(fixture.marker(vote).await.unwrap(), settled);

    // A vote without a marker is not of the notifications.
    let unmarked = fixture.vote("voter-2", fixture.election).await;
    fixture.set_marker(unmarked, None).await;
    assert_eq!(
        fixture.notify(unmarked, "voter-2").await,
        Notified::Nothing("no_marker")
    );
    assert_eq!(fixture.marker(unmarked).await, None);
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn the_review_takes_the_pending_votes_that_are_overdue() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let overdue = OVERDUE_AFTER.as_secs_f64() + 20.0;
    let overdue_ago = Utc::now() - ChronoDuration::seconds(overdue as i64);
    let mut voters = 0;
    let mut vote = || {
        voters += 1;
        let fixture = &fixture;
        let voter = format!("voter-{voters}");
        async move { fixture.vote(&voter, fixture.election).await }
    };

    // Its task was never run: it is due from its casting.
    let never = vote().await;
    fixture.age(never, overdue).await;
    // Cast a moment ago: its task is on its way.
    let fresh = vote().await;
    // Waiting for a retry that is still to come.
    let waiting = vote().await;
    fixture.age(waiting, overdue).await;
    let pending = Marker::pending(None);
    fixture
        .set_marker(
            waiting,
            Some(&pending.postponed(Utc::now() + ChronoDuration::seconds(60))),
        )
        .await;
    // The task of its retry was lost.
    let lost = vote().await;
    let postponed = Marker {
        attempts: 3,
        next_attempt_at: Some(overdue_ago),
        ..pending.clone()
    };
    fixture.set_marker(lost, Some(&postponed)).await;
    // Settled, and without a marker.
    let settled = vote().await;
    fixture.age(settled, overdue).await;
    fixture
        .set_marker(settled, Some(&pending.settled(Status::Delivered, None)))
        .await;
    let unmarked = vote().await;
    fixture.age(unmarked, overdue).await;
    fixture.set_marker(unmarked, None).await;

    // Other election events' votes in the database may be overdue too.
    let take = || async {
        let mut taken: Vec<(Uuid, u32)> = take_overdue(&fixture.client, 100_000)
            .await
            .unwrap()
            .into_iter()
            .filter(|vote| vote.election_event_id == fixture.event)
            .inspect(|vote| assert_eq!(vote.tenant_id, fixture.tenant))
            .map(|vote| (vote.cast_vote_id, vote.attempts))
            .collect();
        taken.sort();
        taken
    };
    let mut expected = vec![(never, 0), (lost, 3)];
    expected.sort();
    assert_eq!(take().await, expected);
    // Taken, they are due now, and are not overdue again for a while.
    assert!(take().await.is_empty());
    for (vote, attempts) in [(never, 0), (lost, 3)] {
        let marker = fixture.marker(vote).await.unwrap();
        assert_eq!(
            (marker.status, marker.attempts),
            (Status::Pending, attempts)
        );
        let due = marker.next_attempt_at.unwrap();
        assert!(due > overdue_ago && due <= Utc::now());
    }
    for vote in [fresh, waiting, settled] {
        assert!(fixture.marker(vote).await.unwrap().next_attempt_at != Some(overdue_ago));
    }
    assert_eq!(fixture.marker(fresh).await, Some(pending));

    // The task the review sends carries the attempts it took, and goes on.
    assert_eq!(fixture.notify(never, "voter-1").await, Notified::Delivered);
    assert_eq!(fixture.notify(lost, "voter-4").await, Notified::Delivered);
    assert_eq!(fixture.marker(lost).await.unwrap().attempts, 4);

    // No more than the limit are taken at once.
    for _ in 0..2 {
        let more = vote().await;
        fixture.age(more, overdue).await;
    }
    assert_eq!(take_overdue(&fixture.client, 1).await.unwrap().len(), 1);
}
