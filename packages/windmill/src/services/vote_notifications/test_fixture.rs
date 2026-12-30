// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The fixture of the vote notification tests against a real PostgreSQL and
//! a mock endpoint, with synthetic data only: the settings of a tenant, keys
//! in the secrets and synthetic votes with their notification state. Run the
//! tests with `CAST_VOTE_TEST_DATABASE_URL=… cargo test -p windmill --lib
//! services::vote_notifications -- --include-ignored --test-threads=1`. The
//! database has no foreign keys enforced: the votes name areas that have no
//! row.

use super::backoff::{BASE_DELAY, MAX_DELAY};
use super::event::{notification_id, Areas, Vote};
use super::keys::{store, testing, KeyAlgorithm, KeyConfig, PublicKey};
use super::notify::{http_client, notify_voter, Notified, Voter};
use super::receivers::{Receivers, RECEIVERS_ENV};
use super::reconcile::notifications;
use super::settings::{self, Settings};
use super::status::{self, State, Status, GRACE};
use super::webhook::Notification;
use crate::postgres::cast_vote::{
    get_due_vote_notification_voters, get_valid_cast_votes_for_notification,
    get_voter_votes_for_notification, DueVoter,
};
use crate::services::cast_votes::CastVoteStatus;
use crate::services::database::test_database_pool;
use crate::services::vault::ENV_LOCK;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use deadpool_postgres::{GenericClient, Pool, Runtime};
use futures::future::join_all;
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use sequent_core::ballot::VotingStatusChannel;
use sequent_core::types::vote_notification::{
    TenantVoteNotificationPolicy, VoteNotificationPolicy, VoteNotificationRevotePolicy,
    VOTE_NOTIFICATION_POLICY_KEY, VOTE_NOTIFICATION_REVOTE_POLICY_KEY,
};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::sleep;
use uuid::Uuid;

const MASTER_SECRET: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
pub(super) const DAY: u64 = 86_400;
/// The policies an election event can notify with.
pub(super) const POLICIES: [(VoteNotificationPolicy, VoteNotificationRevotePolicy); 4] = [
    (
        VoteNotificationPolicy::AllBallotsCast,
        VoteNotificationRevotePolicy::FirstVote,
    ),
    (
        VoteNotificationPolicy::AllBallotsCast,
        VoteNotificationRevotePolicy::EveryVote,
    ),
    (
        VoteNotificationPolicy::EachElection,
        VoteNotificationRevotePolicy::FirstVote,
    ),
    (
        VoteNotificationPolicy::EachElection,
        VoteNotificationRevotePolicy::EveryVote,
    ),
];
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
                let request = loop {
                    let read = stream.read(&mut chunk).await.unwrap();
                    if read == 0 {
                        break None;
                    }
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
                    if body.len() >= length {
                        break Some((head.to_string(), body.to_string()));
                    }
                };
                let Some((head, body)) = request else {
                    continue;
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

/// A pool of a database that takes connections and never answers, as when its
/// host is lost, with what keeps it listening.
pub(super) async fn silent_database() -> (TcpListener, Pool) {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = deadpool_postgres::Config::new();
    config.url = Some(format!(
        "postgres://postgres@{}/silent",
        silent.local_addr().unwrap()
    ));
    let pool = config
        .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
        .unwrap();
    (silent, pool)
}

/// An election event of a tenant with vote notifications, open online, that
/// notifies of voters who cast all their ballots, with one area and one open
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
            // The mock endpoints are on this host.
            std::env::set_var(RECEIVERS_ENV, Receivers::Any.to_string());
        }
        let pool = test_database_pool();
        let mut client = pool.get().await.unwrap();
        let tenant = Uuid::new_v4();
        let transaction = client.transaction().await.unwrap();
        let mut public_keys = Vec::new();
        for key in &keys {
            let private_key = testing::private_key(key.alg);
            let stored = store(&transaction, &tenant, key, &private_key).await;
            public_keys.extend(stored.unwrap());
        }
        let settings = json!({
            "policy": TenantVoteNotificationPolicy::Enabled,
            "retry_window_secs": retry_window_secs,
            "keys": keys,
            "webhook": {"endpoint": url, "issuer": "voting", "audience": "receiver"},
        });
        transaction
            .execute(
                "INSERT INTO sequent_backend.tenant (id, slug, vote_notification_settings) \
                 VALUES ($1, $2, $3)",
                &[&tenant, &tenant.to_string(), &settings],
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
                 (id, tenant_id, encryption_protocol, status, presentation) \
                 VALUES ($1, $2, 'synthetic', '{\"voting_status\":\"OPEN\"}', $3)",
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
    pub(super) async fn open_election(&self, election: Uuid) {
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
    /// `(election, area)`, published before any vote or not at all.
    pub(super) async fn publish(&self, published: bool, styles: &[(Uuid, Uuid)]) {
        let published_at = published.then(|| Utc::now() - ChronoDuration::days(30));
        self.publish_at(published_at, styles).await;
    }

    /// Publishes these ballot styles now, in place of the ones of the
    /// election event.
    pub(super) async fn publish_again(&self, styles: &[(Uuid, Uuid)]) {
        for table in ["ballot_style", "ballot_publication"] {
            self.client
                .execute(
                    &format!(
                        "UPDATE sequent_backend.{table} SET deleted_at = now() \
                         WHERE election_event_id = $1 AND deleted_at IS NULL"
                    ),
                    &[&self.event],
                )
                .await
                .unwrap();
        }
        self.publish_at(Some(Utc::now()), styles).await;
    }

    async fn publish_at(&self, published_at: Option<DateTime<Utc>>, styles: &[(Uuid, Uuid)]) {
        let publication: Uuid = self
            .client
            .query_one(
                "INSERT INTO sequent_backend.ballot_publication \
                 (tenant_id, election_event_id, is_generated, published_at) \
                 VALUES ($1, $2, true, $3) RETURNING id",
                &[&self.tenant, &self.event, &published_at],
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

    /// Sets the status of an election, as the admin portal writes it.
    pub(super) async fn set_election_status(&self, election: Uuid, status: Value) {
        self.client
            .execute(
                "UPDATE sequent_backend.election SET status = $2 WHERE id = $1",
                &[&election, &status],
            )
            .await
            .unwrap();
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

    /// A vote with a pending notification, cast online in a session
    /// authorized for `authorized` elections.
    pub(super) async fn vote_with(
        &self,
        voter: &str,
        election: Uuid,
        status: CastVoteStatus,
        authorized: Option<&[String]>,
    ) -> Uuid {
        self.insert_vote(
            &self.client,
            voter,
            election,
            status,
            VotingStatusChannel::ONLINE,
            authorized,
        )
        .await
    }

    /// A vote inserted through `client`, which can be in a transaction that
    /// is not committed yet. Its `created_at` is the time of the insert.
    pub(super) async fn insert_vote(
        &self,
        client: &impl GenericClient,
        voter: &str,
        election: Uuid,
        status: CastVoteStatus,
        channel: VotingStatusChannel,
        authorized: Option<&[String]>,
    ) -> Uuid {
        let annotations = json!({
            "ip": "203.0.113.1",
            "voting_channel": channel,
            status::ANNOTATION: status::annotation(authorized),
        });
        client
            .query_one(
                "INSERT INTO sequent_backend.cast_vote \
                 (tenant_id, election_event_id, election_id, area_id, voter_id_string, \
                  status, created_at, annotations, notification_status) \
                 VALUES ($1, $2, $3, $4, $5, $6, clock_timestamp(), \
                  jsonb_strip_nulls($7), $8) RETURNING id",
                &[
                    &self.tenant,
                    &self.event,
                    &election,
                    &self.area,
                    &voter,
                    &status.to_string(),
                    &annotations,
                    &Status::Pending.to_string(),
                ],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// A valid vote of `voter` in `election`.
    pub(super) async fn vote(&self, voter: &str, election: Uuid) -> Uuid {
        self.vote_as(voter, election, CastVoteStatus::Valid).await
    }

    /// The notification state of a vote.
    pub(super) async fn state(&self, vote: Uuid) -> State {
        self.state_in(&self.client, vote).await
    }

    /// The notification state of a vote, read through `client`.
    pub(super) async fn state_in(&self, client: &impl GenericClient, vote: Uuid) -> State {
        let row = client
            .query_one(
                "SELECT notification_status, notification_next_attempt_at, notification_id \
                 FROM sequent_backend.cast_vote WHERE id = $1",
                &[&vote],
            )
            .await
            .unwrap();
        let status: Option<String> = row.get(0);
        State {
            status: status.map(|status| status.parse().unwrap()),
            next_attempt_at: row.get(1),
            id: row.get(2),
        }
    }

    /// The notification status of a vote.
    pub(super) async fn status(&self, vote: Uuid) -> Option<Status> {
        self.state(vote).await.status
    }

    /// Sets the notification state of a vote.
    pub(super) async fn set_state(&self, vote: Uuid, state: &State) {
        self.set_state_in(&self.client, vote, state).await;
    }

    /// Sets the notification state of a vote through `client`.
    pub(super) async fn set_state_in(
        &self,
        client: &impl GenericClient,
        vote: Uuid,
        state: &State,
    ) {
        client
            .execute(
                "UPDATE sequent_backend.cast_vote \
                 SET notification_status = $2, notification_next_attempt_at = $3, \
                     notification_id = $4 \
                 WHERE id = $1",
                &[
                    &vote,
                    &state.status.map(|status| status.to_string()),
                    &state.next_attempt_at,
                    &state.id,
                ],
            )
            .await
            .unwrap();
    }

    /// Sets what the annotations of a vote say of its notification.
    pub(super) async fn annotate(&self, vote: Uuid, annotation: &Value) {
        self.client
            .execute(
                "UPDATE sequent_backend.cast_vote \
                 SET annotations = jsonb_set(annotations, ARRAY[$2], $3) WHERE id = $1",
                &[&vote, &status::ANNOTATION, annotation],
            )
            .await
            .unwrap();
    }

    /// Returns once the connection of the backend `pid` waits for a lock.
    pub(super) async fn wait_until_blocked(&self, pid: i32) {
        let is_blocked = "SELECT cardinality(pg_blocking_pids($1)) > 0";
        while !self
            .client
            .query_one(is_blocked, &[&pid])
            .await
            .unwrap()
            .get::<_, bool>(0)
        {
            sleep(Duration::from_millis(10)).await;
        }
    }

    /// Leaves a vote pending, not decided on: as its casting left it.
    pub(super) async fn reopen(&self, vote: Uuid) {
        let undecided = State {
            status: Some(Status::Pending),
            ..State::default()
        };
        self.set_state(vote, &undecided).await;
    }

    /// Brings the next attempt of a pending vote to now, as the time passing
    /// would.
    pub(super) async fn come_due(&self, vote: Uuid) {
        self.client
            .execute(
                "UPDATE sequent_backend.cast_vote \
                 SET notification_next_attempt_at = now() - interval '1 second' \
                 WHERE id = $1 AND notification_next_attempt_at IS NOT NULL",
                &[&vote],
            )
            .await
            .unwrap();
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

    /// Moves the time every vote was cast into the past.
    pub(super) async fn age_all(&self, secs: f64) {
        self.client
            .execute(
                "UPDATE sequent_backend.cast_vote \
                 SET created_at = created_at - make_interval(secs => $2) \
                 WHERE election_event_id = $1",
                &[&self.event, &secs],
            )
            .await
            .unwrap();
    }

    /// When a vote was cast.
    pub(super) async fn cast_at(&self, vote: Uuid) -> DateTime<Utc> {
        self.client
            .query_one(
                "SELECT created_at FROM sequent_backend.cast_vote WHERE id = $1",
                &[&vote],
            )
            .await
            .unwrap()
            .get(0)
    }

    pub(super) fn voter(&self, voter: &str) -> Voter {
        Voter {
            tenant_id: self.tenant,
            election_event_id: self.event,
            voter_id: voter.to_string(),
        }
    }

    /// One decision of the task of `voter`, with their username.
    pub(super) async fn notify(&self, voter: &str) -> Notified {
        self.notify_as(voter, Some(&username_of(voter))).await
    }

    pub(super) async fn notify_as(&self, voter: &str, username: Option<&str>) -> Notified {
        notify_voter(
            &self.pool,
            &http_client().unwrap(),
            &self.voter(voter),
            username,
        )
        .await
    }

    /// Brings the pending votes to their next attempt and decides on their
    /// voters, once for each vote and all at the same time. Returns whether
    /// there was any.
    pub(super) async fn review(&self) -> bool {
        let voters: Vec<String> = self
            .client
            .query(
                "UPDATE sequent_backend.cast_vote \
                 SET notification_next_attempt_at = now() - interval '1 second' \
                 WHERE election_event_id = $1 AND notification_status = 'pending' \
                 RETURNING voter_id_string",
                &[&self.event],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
        for voters in voters.chunks(200) {
            join_all(voters.iter().map(|voter| self.notify(voter))).await;
        }
        !voters.is_empty()
    }

    /// Reviews the votes until none is pending.
    pub(super) async fn review_until_settled(&self) {
        for _ in 0..20 {
            if !self.review().await {
                return;
            }
        }
        panic!("Some votes are still pending");
    }

    /// The vote that finished `voter`, from their valid votes.
    pub(super) async fn completion(&self, voter: &str) -> Option<Uuid> {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let votes =
            get_voter_votes_for_notification(&transaction, &self.tenant, &self.event, voter)
                .await
                .unwrap();
        let valid: Vec<&Vote> = votes.iter().filter(|vote| vote.is_valid()).collect();
        let completion = Areas::default()
            .completion(&transaction, &valid)
            .await
            .unwrap()
            .map(|vote| vote.id);
        transaction.commit().await.unwrap();
        completion
    }

    /// The ID of the notification of `voter` having cast all their ballots.
    pub(super) fn notification_id(&self, voter: &str) -> Uuid {
        notification_id(&self.event, voter, None, None)
    }

    /// The ID of the notification of `voter` in `election`, of the vote
    /// `again` when it is one cast after they had been notified of.
    pub(super) fn election_notification_id(
        &self,
        voter: &str,
        election: Option<Uuid>,
        again: Option<Uuid>,
    ) -> Uuid {
        notification_id(&self.event, voter, election.as_ref(), again.as_ref())
    }

    /// The claims of every request `endpoint` got, in the order it got them.
    pub(super) fn claims(&self, endpoint: &MockEndpoint) -> Vec<Value> {
        endpoint
            .bodies()
            .iter()
            .map(|jws| verified_claims(jws, &self.public_keys[0]))
            .collect()
    }

    /// The IDs of the notifications that `endpoint` accepted, answering from
    /// `script`, in order.
    pub(super) fn accepted(&self, endpoint: &MockEndpoint, script: &[(u16, &str)]) -> Vec<String> {
        let mut accepted: Vec<String> = self
            .claims(endpoint)
            .iter()
            .enumerate()
            .filter(|(n, _)| script.get(*n).is_none_or(|(status, _)| *status == 202))
            .map(|(_, claims)| claims["notification_id"].as_str().unwrap().to_string())
            .collect();
        accepted.sort();
        accepted
    }

    /// The IDs of the notifications that the reconciliation lists, in order.
    pub(super) async fn given(&self, usernames: &HashMap<String, String>) -> Vec<String> {
        let mut given: Vec<String> = self
            .notifications(self.valid_votes().await, usernames)
            .await
            .iter()
            .map(|notification| notification.id.to_string())
            .collect();
        given.sort();
        given
    }

    /// The settings of the fixture's tenant, as they are stored.
    pub(super) async fn stored_settings(&self) -> Value {
        self.client
            .query_one(
                "SELECT vote_notification_settings FROM sequent_backend.tenant WHERE id = $1",
                &[&self.tenant],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// Stores settings that nothing checks.
    pub(super) async fn store_settings(&self, settings: Option<Value>) {
        self.client
            .execute(
                "UPDATE sequent_backend.tenant SET vote_notification_settings = $2 WHERE id = $1",
                &[&self.tenant, &settings],
            )
            .await
            .unwrap();
    }

    pub(super) async fn change_settings(&self, change: impl FnOnce(&mut Value)) {
        let mut settings = self.stored_settings().await;
        change(&mut settings);
        self.store_settings(Some(settings)).await;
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

    /// Deletes the votes, for those that would come first in other tests.
    pub(super) async fn delete_votes(&self) {
        self.client
            .execute(
                "DELETE FROM sequent_backend.cast_vote WHERE election_event_id = $1",
                &[&self.event],
            )
            .await
            .unwrap();
    }

    /// What one review finds: up to `limit` voters with a due vote, of the
    /// fixture's election event.
    pub(super) async fn due(&self, limit: i64) -> Vec<String> {
        let mut voters: Vec<String> = self
            .due_anywhere(limit)
            .await
            .into_iter()
            .filter(|voter| voter.election_event_id == self.event)
            .inspect(|voter: &DueVoter| assert_eq!(voter.tenant_id, self.tenant))
            .map(|voter| voter.voter_id)
            .collect();
        voters.sort();
        voters
    }

    /// The voters with a due vote that one review finds, of any election
    /// event, when it lists up to `limit`.
    pub(super) async fn due_anywhere(&self, limit: i64) -> Vec<DueVoter> {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let due = get_due_vote_notification_voters(&transaction, GRACE, limit)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        due
    }
}

/// A delay of the backoff for a notification `age` old: its jitter takes up
/// to half of it away.
pub(super) fn is_backoff(outcome: &Notified, age: Duration) -> bool {
    let full = age.clamp(BASE_DELAY, MAX_DELAY);
    let shortest = (full / 2).max(BASE_DELAY);
    // The age grows a little while the attempt runs.
    let longest = (full + Duration::from_secs(2)).min(MAX_DELAY);
    matches!(outcome, Notified::Retry(delay) if *delay >= shortest && *delay <= longest)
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
