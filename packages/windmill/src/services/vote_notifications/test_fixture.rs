// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The fixture of the vote notification tests against a real PostgreSQL and
//! a mock endpoint, with synthetic data only: settings in a tenant's
//! settings, keys in the secrets and synthetic votes with their markers. Run
//! the tests with `CAST_VOTE_TEST_DATABASE_URL=… cargo test -p windmill --lib
//! services::vote_notifications -- --include-ignored --test-threads=1`. The
//! database has no foreign keys enforced: the votes name areas that have no
//! row.

use super::backoff::{BASE_DELAY, MAX_DELAY};
use super::event::Vote;
use super::keys::{store, testing, KeyAlgorithm, KeyConfig, PublicKey};
use super::marker::{Marker, Overdue, MARKER_ANNOTATION, OVERDUE_AFTER};
use super::notify::{http_client, notification_id, notify_vote, Notified, VoteCast};
use super::reconcile::notifications;
use super::settings::{self, Settings, SETTINGS_KEY};
use super::webhook::Notification;
use crate::postgres::cast_vote::{
    get_valid_cast_votes_for_notification, take_overdue_cast_vote_notifications,
};
use crate::services::cast_votes::CastVoteStatus;
use crate::services::database::test_database_pool;
use crate::services::vault::ENV_LOCK;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use deadpool_postgres::Pool;
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use sequent_core::types::vote_notification::{
    TenantVoteNotificationPolicy, VoteNotificationPolicy, VoteNotificationRevotePolicy,
    VOTE_NOTIFICATION_POLICY_KEY, VOTE_NOTIFICATION_REVOTE_POLICY_KEY,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

const MASTER_SECRET: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
pub(super) const DAY: u64 = 86_400;
/// What the mock endpoint's `429` asks to wait.
pub(super) const RETRY_AFTER_SECS: u64 = 7;
pub(super) struct Received {
    pub(super) head: String,
    body: String,
}

/// An HTTP endpoint that answers from a script, then with `202 accepted`.
/// A `429` asks to be sent again after [`RETRY_AFTER_SECS`].
pub(super) struct MockEndpoint {
    pub(super) url: String,
    pub(super) received: Arc<Mutex<Vec<Received>>>,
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

pub(super) fn key(kid: &str, active_from: DateTime<Utc>) -> KeyConfig {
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
        {
            let _env_lock = ENV_LOCK.lock().await;
            std::env::set_var("SECRETS_BACKEND", "EnvVarMasterSecret");
            std::env::set_var("MASTER_SECRET", MASTER_SECRET);
        }
        let pool = test_database_pool();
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
            "policy": TenantVoteNotificationPolicy::Enabled,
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
                 (id, tenant_id, encryption_protocol, presentation) \
                 VALUES ($1, $2, 'synthetic', $3)",
                &[
                    &fixture.event,
                    &fixture.tenant,
                    &json!({ VOTE_NOTIFICATION_POLICY_KEY: VoteNotificationPolicy::AllBallotsCast }),
                ],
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
    pub(super) async fn set_attempts(&self, vote: Uuid, attempts: u32) {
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
    pub(super) async fn age(&self, vote: Uuid, secs: f64) {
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
        notify_vote(&self.pool, &http_client().unwrap(), cast).await
    }

    /// The ID of the notification of `voter`, whom the webhook keys
    /// notifications by.
    pub(super) fn notification_id(&self, voter: &str) -> String {
        notification_id(&self.event, voter, None, None).to_string()
    }

    /// The ID of the notification of `voter` in `election`, of the vote
    /// `again` when it is one cast after they had been notified of.
    pub(super) fn election_notification_id(
        &self,
        voter: &str,
        election: Option<Uuid>,
        again: Option<Uuid>,
    ) -> String {
        notification_id(&self.event, voter, election.as_ref(), again.as_ref()).to_string()
    }

    /// The settings of the fixture's tenant.
    pub(super) async fn tenant_settings(&self) -> Value {
        self.client
            .query_one(
                "SELECT settings FROM sequent_backend.tenant WHERE id = $1",
                &[&self.tenant],
            )
            .await
            .unwrap()
            .get(0)
    }

    pub(super) async fn set_tenant_settings(&self, settings: Value) {
        self.client
            .execute(
                "UPDATE sequent_backend.tenant SET settings = $2 WHERE id = $1",
                &[&self.tenant, &settings],
            )
            .await
            .unwrap();
    }

    /// Changes the vote notification settings of the tenant.
    pub(super) async fn change_settings(&self, change: impl FnOnce(&mut Value)) {
        let mut tenant_settings = self.tenant_settings().await;
        change(&mut tenant_settings[SETTINGS_KEY]);
        self.set_tenant_settings(tenant_settings).await;
    }

    /// Whether `tenant` enables vote notifications, read in a transaction
    /// of its own.
    pub(super) async fn is_enabled(&self, tenant: &Uuid) -> bool {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let enabled = settings::tenant_is_enabled(&transaction, tenant)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        enabled
    }

    /// Sets the vote notification policy of the fixture's election event.
    pub(super) async fn set_event_policy(&self, policy: VoteNotificationPolicy) {
        self.set_event_policies(policy, VoteNotificationRevotePolicy::default())
            .await;
    }

    pub(super) async fn set_event_policies(
        &self,
        policy: VoteNotificationPolicy,
        revote: VoteNotificationRevotePolicy,
    ) {
        self.client
            .execute(
                "UPDATE sequent_backend.election_event SET presentation = $2 WHERE id = $1",
                &[
                    &self.event,
                    &json!({
                        VOTE_NOTIFICATION_POLICY_KEY: policy,
                        VOTE_NOTIFICATION_REVOTE_POLICY_KEY: revote,
                    }),
                ],
            )
            .await
            .unwrap();
    }

    /// The settings of `tenant`, read in a transaction of its own.
    pub(super) async fn settings(&self, tenant: &Uuid) -> anyhow::Result<Option<Settings>> {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let settings = settings::load(&transaction, tenant).await;
        transaction.commit().await.unwrap();
        settings
    }

    /// The valid votes of the fixture's election event, oldest first.
    pub(super) async fn valid_votes(&self) -> Vec<Vote> {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let votes = get_valid_cast_votes_for_notification(&transaction, &self.tenant, &self.event)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        votes
    }

    /// The notifications the reconciliation lists for `votes`.
    pub(super) async fn notifications(
        &self,
        votes: Vec<Vote>,
        usernames: &HashMap<String, String>,
    ) -> Vec<Notification> {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let policies = settings::event_policies(&transaction, &self.tenant, &self.event)
            .await
            .unwrap();
        let notifications = notifications(&transaction, votes, usernames, &policies)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        notifications
    }

    /// What one scan of the review takes: up to `limit` overdue votes.
    pub(super) async fn take_overdue(&self, limit: i64) -> Vec<Overdue> {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let overdue = take_overdue_cast_vote_notifications(&transaction, OVERDUE_AFTER, limit)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        overdue
    }
}

/// A delay of the backoff after `attempt` attempts: its jitter takes up to
/// half of it away.
pub(super) fn is_backoff(outcome: &Notified, attempt: u32) -> bool {
    let full = BASE_DELAY
        .checked_mul(1 << (attempt - 1))
        .unwrap()
        .min(MAX_DELAY);
    matches!(outcome, Notified::Retry(delay) if *delay <= full && *delay >= full / 2)
}

pub(super) fn verified_claims(jws: &str, key: &PublicKey) -> Value {
    verified(jws, key, Validation::new(Algorithm::RS256))
}

/// A reconciliation is a record, not a request: it has no expiry.
pub(super) fn verified_reconciliation(jws: &str, key: &PublicKey) -> Value {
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
