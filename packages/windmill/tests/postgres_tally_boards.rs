// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The tally boards of a session, against a private migrated Hasura database,
//! the event's own electoral-log database and a board service in memory: what
//! each contest area puts on its boards, how it compares with what earlier
//! sessions posted, and the runs of the tally task that record, publish and
//! read the boards.
//!
//! Needs `HASURA_DB__*` and `ELECTORAL_LOG_PG_*` (the stack's
//! `.devcontainer/.env`, or the PostgreSQL service of the CI jobs) and sets
//! its own `MASTER_SECRET`. The extraction opens connections of its own, so
//! the tests commit their rows, each under a tenant of its own.

#![recursion_limit = "256"]

#[path = "support/board_service.rs"]
mod board_service;
#[path = "support/event_database.rs"]
mod event_database;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/statement_proxy.rs"]
mod statement_proxy;

use async_trait::async_trait;
use board_service::BoardService;
use chrono::Utc;
use deadpool_postgres::{Pool, Transaction};
use electoral_log::adapters::ballot_box::{AcceptOutcome, BallotStatus};
use electoral_log::adapters::postgres::PostgresStore;
use electoral_log::signer::SharedSigner;
use event_database::{run, EventDatabase, Vote};
use protocol_board::{
    encode_manager_key, generate_manager, parse_manager_key, BallotCiphertext, BoardManager,
    BoardName, Committee, DkgBoard, HashHex, Quorum, RawTrusteeRecord, SignedBallots, TallyView,
    TrusteeSecrets,
};
use sequent_core::ballot::{
    BallotBoxSealPolicy, BallotBoxSealRecordPolicy, BatchAnonymityPolicy, ContestEncryptionPolicy,
    DelegatedVotingPolicy, ElectionStatus, VotingStatus, VotingStatusChannel, WeightedVotingPolicy,
    TYPES_VERSION,
};
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::hasura::core::{ElectionEvent, ProtocolBoard, TallySessionContest};
use sequent_core::types::keycloak::{
    AREA_ID_ATTR_NAME, AUTHORIZED_ELECTION_IDS_NAME, VOTE_WEIGHT_ATTR_NAME,
};
use serde_json::{json, Value};
use statement_proxy::Statements;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::time::Duration;
use tokio::sync::{Mutex, MutexGuard, OnceCell};
use uuid::Uuid;
use voting_crypto::ballot::encrypt_payload;
use voting_crypto::signing::SigningKey;
use voting_crypto::{Context as _, RistrettoCtx};
use windmill::postgres::ballot_box_seal::{
    insert_pending, list_for_elections, BallotBoxSeal, ClosedBy, NewPendingSeal,
};
use windmill::postgres::protocol_board::{
    get_dkg_board_by_keys_ceremony, get_other_sessions_with_tally_boards,
    get_tally_boards_by_batches, get_tally_boards_by_session, insert_tally_boards, NewTallyBoard,
};
use windmill::postgres::tally_session::get_tally_session_by_id;
use windmill::postgres::tally_session_contest::{
    get_tally_session_contests, insert_tally_session_contests,
    update_tally_session_contests_annotations, NewTallySessionContest,
};
use windmill::postgres::trusted_write;
use windmill::services::ballot_box_seal::publish::{publish_box, PublishOutcome};
use windmill::services::ballot_box_seal::seal::{computed_ballot_id, seal_box, SealOutcome};
use windmill::services::ballot_box_seal::{Census, ProductionSealEnvironment, SealEnvironment};
use windmill::services::celery_app::set_worker_threads;
use windmill::services::ceremonies::tally_boards::{
    extract_tally_boards, ExtractedContestArea, SignedContestArea, TallyBoardSigner,
};
use windmill::services::database::{get_hasura_pool, get_keycloak_pool};
use windmill::services::electoral_log_board::{create_protocol_manager_keys, get_event_store};
use windmill::services::protocol_board::{
    load_tally_boards, read_and_publish_tally_boards, save_manager_key, RecordedTallyBoard,
};
use windmill::tasks::execute_tally_session::execute_tally_session_wrapped;

/// The batches a contest area owns, so what the next one starts at.
const BATCHES_PER_AREA: i64 = 20;
const TRUSTEES: [&str; 3] = ["alice", "bob", "carol"];
const THRESHOLD: usize = 2;

/// The ballots of a contest area, by batch offset.
type AreaBatches = Vec<(u32, Vec<BallotCiphertext>)>;

struct Fixture {
    pool: Pool,
    boards: BoardService,
    /// What windmill's own pools send, not what the tests send.
    statements: Statements,
}

async fn current_database(pool: &Pool) -> String {
    pool.get()
        .await
        .unwrap()
        .query_one("SELECT current_database()", &[])
        .await
        .unwrap()
        .get(0)
}

/// The `HASURA_DB__*` and `KEYCLOAK_DB__*` variables.
fn pool_settings() -> Vec<(String, OsString)> {
    std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value)))
        .filter(|(key, _)| key.starts_with("HASURA_DB__") || key.starts_with("KEYCLOAK_DB__"))
        .collect()
}

/// The migrated database, which windmill's process-wide pools also use, with
/// the tables of Keycloak a voter's census reads, and the board service.
/// Every test calls this before anything else, because it sets the
/// environment the services read.
async fn fixture() -> &'static Fixture {
    static FIXTURE: OnceCell<Fixture> = OnceCell::const_new();
    FIXTURE
        .get_or_init(|| async {
            let boards = BoardService::start();
            for (name, value) in [
                ("MASTER_SECRET", "5a".repeat(32)),
                ("WBRAID_B4_URL", boards.base_url.clone()),
                // Where the tally task reads the report templates.
                ("AWS_S3_PRIVATE_URI", boards.base_url.clone()),
                ("AWS_S3_PUBLIC_BUCKET", "public".to_string()),
                ("PUBLIC_ASSETS_PATH", "public-assets".to_string()),
            ] {
                std::env::set_var(name, value);
            }
            let pool = schema::pool().await;
            let database = current_database(&pool).await;
            let host = std::env::var("HASURA_DB__HOST").unwrap();
            let port = std::env::var("HASURA_DB__PORT").unwrap().parse().unwrap();
            let (proxy_port, statements, _) = statement_proxy::start(host, port).await;
            let saved = pool_settings();
            for (key, _) in &saved {
                std::env::remove_var(key);
            }
            for (key, value) in &saved {
                if let Some(setting) = key.strip_prefix("HASURA_DB__") {
                    std::env::set_var(key, value);
                    std::env::set_var(format!("KEYCLOAK_DB__{setting}"), value);
                }
            }
            for prefix in ["HASURA_DB__", "KEYCLOAK_DB__"] {
                std::env::set_var(format!("{prefix}HOST"), "127.0.0.1");
                std::env::set_var(format!("{prefix}PORT"), proxy_port.to_string());
                std::env::set_var(format!("{prefix}DBNAME"), &database);
            }
            let (hasura, keycloak) = (get_hasura_pool().await, get_keycloak_pool().await);
            for (key, _) in pool_settings() {
                std::env::remove_var(key);
            }
            for (key, value) in &saved {
                std::env::set_var(key, value);
            }
            assert_eq!(current_database(&hasura).await, database);
            assert_eq!(current_database(&keycloak).await, database);
            pool.get()
                .await
                .unwrap()
                .batch_execute(
                    "CREATE TABLE realm (id text PRIMARY KEY, name text NOT NULL);
                     CREATE TABLE user_entity (
                         id text PRIMARY KEY, realm_id text NOT NULL, username text NOT NULL,
                         enabled boolean NOT NULL, service_account_client_link text
                     );
                     CREATE TABLE user_attribute (
                         user_id text NOT NULL, name text NOT NULL, value text
                     );",
                )
                .await
                .unwrap();
            Fixture {
                pool,
                boards,
                statements,
            }
        })
        .await
}

fn ciphertext(contest: Uuid) -> BallotCiphertext {
    let joint_key = RistrettoCtx::random_element();
    let (ciphertext, _) = encrypt_payload(7, &joint_key, &[1; 30]).unwrap();
    BallotCiphertext::new(vec![contest.to_string()], ciphertext)
}

fn ciphertexts(contest: Uuid, count: usize) -> Vec<BallotCiphertext> {
    (0..count).map(|_| ciphertext(contest)).collect()
}

/// `N` areas with one batch each: area `n` with `n` ballots.
fn growing_areas<const N: usize>(contest: Uuid) -> [AreaBatches; N] {
    std::array::from_fn(|size| vec![(0, ciphertexts(contest, size))])
}

/// `N` areas without ballots.
fn empty_areas<const N: usize>() -> [AreaBatches; N] {
    std::array::from_fn(|_| vec![(0, vec![])])
}

/// What seals the ballot boxes: the services' own signing key and log, with a
/// census of the test's own and nowhere to upload the records.
struct Sealing {
    /// The eligible voters of each area, by its id.
    census: HashMap<String, Census>,
}

#[async_trait]
impl SealEnvironment for Sealing {
    async fn event_store(&self, election_event_id: &str) -> anyhow::Result<PostgresStore> {
        get_event_store(election_event_id).await
    }

    async fn request_sequencer(&self, _: &str) -> anyhow::Result<()> {
        Ok(())
    }

    fn sequencer_wait(&self) -> Duration {
        Duration::ZERO
    }

    async fn signing_key(
        &self,
        transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        board: &str,
    ) -> anyhow::Result<SharedSigner> {
        ProductionSealEnvironment
            .signing_key(transaction, tenant_id, election_event_id, board)
            .await
    }

    async fn census(&self, _: &ElectionEvent, area_id: &str, _: &str) -> anyhow::Result<Census> {
        Ok(self.census[area_id].clone())
    }

    async fn upload_record(
        &self,
        _: &Transaction<'_>,
        _: &str,
        _: &str,
        _: &str,
        _: &[u8],
        document_id: Uuid,
        _: BallotBoxSealRecordPolicy,
    ) -> anyhow::Result<Uuid> {
        Ok(document_id)
    }
}

/// An election of one contest over some areas, with its voters, its ballot
/// box and a finished keys ceremony.
struct World {
    fixture: &'static Fixture,
    /// The number of worker threads, the statements and the connections the
    /// fixture counts are those of the whole process.
    _one_at_a_time: MutexGuard<'static, ()>,
    tenant: Uuid,
    event: Uuid,
    election: Uuid,
    contest: Uuid,
    areas: Vec<Uuid>,
    keys_ceremony: Uuid,
    dkg_row: Uuid,
    dkg: DkgBoard,
    manager: BoardManager,
    database: EventDatabase,
    log_key: SigningKey,
}

impl World {
    /// An event whose tally counts the ballot boxes as they are.
    async fn new(areas: usize) -> World {
        World::with_seal_policy(areas, BallotBoxSealPolicy::DO_NOT_SEAL).await
    }

    async fn with_seal_policy(areas: usize, seal_policy: BallotBoxSealPolicy) -> World {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::const_new(());
        let one_at_a_time = ONE_AT_A_TIME.lock().await;
        set_worker_threads(1);
        let fixture = fixture().await;
        let (tenant, event, keys_ceremony) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let committee = Committee::new(&TRUSTEES.map(|name| {
            let public = TrusteeSecrets::generate().public_keys().unwrap();
            RawTrusteeRecord {
                name: name.into(),
                signing_public_key: Some(public.signing_public_key),
                share_encryption_public_key: Some(public.share_encryption_public_key),
            }
        }))
        .unwrap();
        let manager = generate_manager();
        let dkg = DkgBoard::new(&keys_ceremony, &manager, &committee, THRESHOLD).unwrap();
        let w = World {
            fixture,
            _one_at_a_time: one_at_a_time,
            tenant,
            event,
            election: Uuid::new_v4(),
            contest: Uuid::new_v4(),
            areas: (0..areas).map(|_| Uuid::new_v4()).collect(),
            keys_ceremony,
            dkg_row: Uuid::new_v4(),
            dkg,
            manager,
            database: EventDatabase::create(tenant, event).await,
            log_key: SigningKey::generate().unwrap(),
        };
        let mut client = fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        w.insert(&tx, seal_policy).await;
        tx.commit().await.unwrap();
        w
    }

    /// The names the keys ceremony lists, in the order of the board's
    /// configuration.
    fn committee_names() -> Vec<String> {
        TRUSTEES.map(str::to_string).to_vec()
    }

    /// Any hash will do for the joint key's: nobody derives it here.
    fn public_key_hash(&self) -> HashHex {
        self.dkg.configuration.hash().clone()
    }

    async fn insert(&self, tx: &Transaction<'_>, seal_policy: BallotBoxSealPolicy) {
        tx.execute(
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
            &[&self.tenant, &self.tenant.to_string()],
        )
        .await
        .unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.election_event
                 (id, tenant_id, encryption_protocol, status, presentation, bulletin_board_reference)
             VALUES ($1, $2, 'RSA256', $3, $4, $5)",
            &[
                &self.event,
                &self.tenant,
                &json!({"is_published": true}),
                &json!({"ballot_box_seal_policy": seal_policy}),
                &json!({"id": 1, "database_name": self.database.board, "is_archived": false}),
            ],
        )
        .await
        .unwrap();
        create_protocol_manager_keys(
            tx,
            &self.tenant.to_string(),
            &self.event.to_string(),
            &self.database.board,
        )
        .await
        .unwrap();
        let trustees: Vec<Uuid> = TRUSTEES.iter().map(|_| Uuid::new_v4()).collect();
        for (id, name) in trustees.iter().zip(TRUSTEES) {
            tx.execute(
                "INSERT INTO sequent_backend.trustee (id, tenant_id, name) VALUES ($1, $2, $3)",
                &[id, &self.tenant, &name],
            )
            .await
            .unwrap();
        }
        let status = json!({
            "public_key": "joint-key",
            "public_key_hash": self.public_key_hash().as_str(),
            "logs": [],
            "trustees": TRUSTEES.map(|name| json!({"name": name, "status": "CUSTODY_CONFIRMED"})),
        });
        tx.execute(
            "INSERT INTO sequent_backend.keys_ceremony
                 (id, tenant_id, election_event_id, trustee_ids, threshold, status, execution_status)
             VALUES ($1, $2, $3, $4, $5, $6, 'SUCCESS')",
            &[
                &self.keys_ceremony,
                &self.tenant,
                &self.event,
                &trustees,
                &(THRESHOLD as i32),
                &status,
            ],
        )
        .await
        .unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.protocol_board
                 (id, tenant_id, election_event_id, keys_ceremony_id, name, manager_message)
             VALUES ($1, $2, $3, $4, $5, $6)",
            &[
                &self.dkg_row,
                &self.tenant,
                &self.event,
                &self.keys_ceremony,
                &self.dkg.name.as_str(),
                &self.dkg.configuration.to_bytes(),
            ],
        )
        .await
        .unwrap();
        save_manager_key(
            tx,
            &self.tenant.to_string(),
            &self.event.to_string(),
            &self.dkg.name,
            &self.manager,
        )
        .await
        .unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.election
                 (id, tenant_id, election_event_id, keys_ceremony_id, presentation)
             VALUES ($1, $2, $3, $4, $5)",
            &[
                &self.election,
                &self.tenant,
                &self.event,
                &self.keys_ceremony,
                &json!({"i18n": {"en": {"name": "Mayor"}}}),
            ],
        )
        .await
        .unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
             VALUES ($1, $2, $3, $4)",
            &[&self.contest, &self.tenant, &self.event, &self.election],
        )
        .await
        .unwrap();
        for (index, area) in self.areas.iter().enumerate() {
            tx.execute(
                "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
                 VALUES ($1, $2, $3, $4)",
                &[area, &self.tenant, &self.event, &format!("Area {index}")],
            )
            .await
            .unwrap();
        }
        tx.execute(
            "INSERT INTO realm VALUES ($1, $2)",
            &[
                &self.realm(),
                &get_event_realm(&self.tenant.to_string(), &self.event.to_string()),
            ],
        )
        .await
        .unwrap();
    }

    fn realm(&self) -> String {
        format!("realm-{}", self.event)
    }

    /// Registers a voter of area `area`, with `weight` if they have one.
    async fn register(&self, area: usize, voter: &str, weight: Option<u64>) {
        let client = self.fixture.pool.get().await.unwrap();
        let id = self.voter_id(voter);
        client
            .execute(
                "INSERT INTO user_entity VALUES ($1, $2, $1, true, NULL)",
                &[&id, &self.realm()],
            )
            .await
            .unwrap();
        let mut attributes = vec![
            (AREA_ID_ATTR_NAME, self.areas[area].to_string()),
            (AUTHORIZED_ELECTION_IDS_NAME, self.election.to_string()),
        ];
        attributes.extend(weight.map(|weight| (VOTE_WEIGHT_ATTR_NAME, weight.to_string())));
        for (name, value) in attributes {
            client
                .execute(
                    "INSERT INTO user_attribute VALUES ($1, $2, $3)",
                    &[&id, &name, &value],
                )
                .await
                .unwrap();
        }
    }

    fn voter_id(&self, voter: &str) -> String {
        format!("{voter}-{}", self.event)
    }

    /// Casts the ballot of a voter of area `area`.
    async fn cast(
        &self,
        area: usize,
        voter: &str,
        ballot: &BallotCiphertext,
        status: BallotStatus,
    ) {
        let content = json!({
            "version": TYPES_VERSION,
            "issue_date": "2026-01-01",
            "contests": [ballot.encode()],
            "config": "style",
            "ballot_style_hash": "style-hash",
        })
        .to_string();
        let outcome = self
            .database
            .try_cast(
                &Vote {
                    election: self.election,
                    area: self.areas[area],
                    voter: &self.voter_id(voter),
                    content: &content,
                    ballot_id: &computed_ballot_id(&content, event_database::FORMAT).unwrap(),
                    channel: "ONLINE",
                },
                status,
            )
            .await;
        assert!(matches!(outcome, AcceptOutcome::Accepted { .. }));
    }

    /// Registers `voters` in area `area`, each casting the ballot they come
    /// with, and appends the ballots to the electoral log.
    async fn vote(&self, area: usize, voters: &[(&str, &BallotCiphertext)]) {
        for (voter, ballot) in voters {
            self.register(area, voter, None).await;
            self.cast(area, voter, ballot, BallotStatus::Valid).await;
        }
        self.sequence().await;
    }

    async fn sequence(&self) {
        self.database.sequence(&self.log_key).await;
    }

    /// Closes the voting, seals the ballot box of every area for its `eligible`
    /// voters and publishes the seals. Returns the hash of each area's seal.
    async fn seal(&self, eligible: &[&[&str]]) -> Vec<String> {
        let mut client = self.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let mut status = ElectionStatus::default();
        status.set_status_by_channel(VotingStatusChannel::ONLINE, VotingStatus::CLOSED);
        trusted_write(&tx).await.unwrap();
        tx.execute(
            "UPDATE sequent_backend.election SET status = $1, voting_channels = $2 WHERE id = $3",
            &[
                &serde_json::to_value(&status).unwrap(),
                &json!({"online": true}),
                &self.election,
            ],
        )
        .await
        .unwrap();
        let now = Utc::now();
        let boxes: Vec<NewPendingSeal> = self
            .areas
            .iter()
            .map(|area| NewPendingSeal {
                tenant_id: self.tenant,
                election_event_id: self.event,
                election_id: self.election,
                area_id: *area,
                closed_at: now,
                grace_deadline: now,
                close_request_id: None,
                closed_by: ClosedBy::Scheduled,
            })
            .collect();
        insert_pending(&tx, &boxes).await.unwrap();
        tx.commit().await.unwrap();

        let environment = Sealing {
            census: self
                .areas
                .iter()
                .zip(eligible)
                .map(|(area, voters)| {
                    let census = voters.iter().map(|voter| (self.voter_id(voter), 1));
                    (area.to_string(), census.collect())
                })
                .collect(),
        };
        for seal in self.seals().await {
            assert_eq!(
                seal_box(&mut client, &environment, &seal.id).await.unwrap(),
                SealOutcome::Sealed
            );
            assert_eq!(
                publish_box(&mut client, &environment, &seal.id)
                    .await
                    .unwrap(),
                PublishOutcome::Published
            );
        }
        let seals = self.seals().await;
        self.areas
            .iter()
            .map(|area| {
                let seal = seals.iter().find(|seal| seal.area_id == *area).unwrap();
                seal.seal_hash.clone().unwrap()
            })
            .collect()
    }

    /// The seals of the election's ballot boxes.
    async fn seals(&self) -> Vec<BallotBoxSeal> {
        let mut client = self.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        list_for_elections(&tx, &self.tenant, &self.event, &[self.election])
            .await
            .unwrap()
    }

    /// A tally session of every area of the election, one contest area each,
    /// whose first batch is `first_batch`.
    async fn session(&self, first_batch: i64, configuration: Value) -> Session {
        let id = Uuid::new_v4();
        let mut client = self.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.tally_session
                 (id, tenant_id, election_event_id, election_ids, keys_ceremony_id, threshold,
                  tally_type, execution_status, configuration, annotations)
             VALUES ($1, $2, $3, $4, $5, $6, 'ELECTORAL_RESULTS', 'IN_PROGRESS', $7, $8)",
            &[
                &id,
                &self.tenant,
                &self.event,
                &vec![self.election],
                &self.keys_ceremony,
                &(THRESHOLD as i32),
                &configuration,
                &json!({"executer_username": "admin"}),
            ],
        )
        .await
        .unwrap();
        let (tenant, event) = (self.tenant.to_string(), self.event.to_string());
        let (election, contest) = (self.election.to_string(), self.contest.to_string());
        let areas: Vec<String> = self.areas.iter().map(Uuid::to_string).collect();
        let new_contests: Vec<NewTallySessionContest<'_>> = areas
            .iter()
            .zip((first_batch..).step_by(BATCHES_PER_AREA as usize))
            .map(|(area_id, session_id)| NewTallySessionContest {
                election_id: &election,
                area_id,
                contest_id: Some(&contest),
                session_id,
            })
            .collect();
        insert_tally_session_contests(&tx, &tenant, &event, &id.to_string(), &new_contests)
            .await
            .unwrap();
        let mut contests = get_tally_session_contests(&tx, &tenant, &event, &id.to_string())
            .await
            .unwrap();
        contests.sort_by_key(|contest| contest.session_id);
        let status = json!({
            "stop_date": null,
            "logs": [],
            "trustees": TRUSTEES.map(|name| json!({"name": name, "status": "CUSTODY_CONFIRMED"})),
            "elections_status": [
                {"election_id": self.election.to_string(), "status": "WAITING", "progress": 0.0}
            ],
        });
        tx.execute(
            "INSERT INTO sequent_backend.tally_session_execution
                 (tenant_id, election_event_id, current_message_id, tally_session_id, status)
             VALUES ($1, $2, 0, $3, $4)",
            &[&self.tenant, &self.event, &id, &status],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        Session { id, contests }
    }

    /// What `session` would put on its boards.
    async fn extract(
        &self,
        session: &Session,
        weighted: WeightedVotingPolicy,
        anonymity: BatchAnonymityPolicy,
    ) -> anyhow::Result<Vec<ExtractedContestArea>> {
        let mut client = self.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let (tenant, event) = (self.tenant.to_string(), self.event.to_string());
        let tally_session = get_tally_session_by_id(&tx, &tenant, &event, &session.id.to_string())
            .await
            .unwrap();
        extract_tally_boards(
            &tx,
            &tenant,
            &event,
            session.contests.clone(),
            &tally_session,
            ContestEncryptionPolicy::SINGLE_CONTEST,
            DelegatedVotingPolicy::DISABLED,
            weighted,
            anonymity,
            Ok,
        )
        .await
    }

    /// The boards of `session` for the ballots of each of its contest areas,
    /// as its extraction signs them.
    fn sign(&self, session: &Session, areas: &[AreaBatches]) -> Vec<SignedContestArea> {
        let committee = Self::committee_names();
        let manager = encode_manager_key(&self.manager).unwrap();
        let signer = TallyBoardSigner {
            tally_session_id: session.id,
            dkg: self.dkg.clone(),
            public_key_hash: self.public_key_hash(),
            quorum: Quorum::of_names(&self.dkg, &committee, &committee[..THRESHOLD]).unwrap(),
            manager: parse_manager_key(&manager).unwrap(),
        };
        session
            .contests
            .iter()
            .zip(areas)
            .map(|(contest, batches)| {
                let mask: u32 = batches.iter().map(|(offset, _)| 1 << offset).sum();
                signer
                    .sign(ExtractedContestArea {
                        contest: TallySessionContest {
                            annotations: Some(json!({
                                "elegible_voters": 0, "ballots_without_voter": 0,
                                "casted_ballots": 0, "weight_bit_mask": mask,
                            })),
                            ..contest.clone()
                        },
                        batches: batches
                            .iter()
                            .map(|(offset, ballots)| {
                                let batch = i64::from(contest.session_id) + i64::from(*offset);
                                (batch, ballots.clone())
                            })
                            .collect(),
                    })
                    .unwrap()
            })
            .collect()
    }

    /// Signs and records the boards of `session`, as its extraction does.
    /// Returns them by batch.
    async fn record_boards(&self, session: &Session, areas: &[AreaBatches]) -> Vec<NewTallyBoard> {
        let (contests, boards): (Vec<_>, Vec<_>) = self
            .sign(session, areas)
            .into_iter()
            .map(|area| (area.contest, area.boards))
            .unzip();
        let boards = boards.concat();
        let mut client = self.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let parent = self.parent(&tx).await;
        insert_tally_boards(&tx, &parent, &session.id.to_string(), &boards)
            .await
            .unwrap();
        update_tally_session_contests_annotations(&tx, &contests)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        boards
    }

    /// The row of the DKG board.
    async fn parent(&self, tx: &Transaction<'_>) -> ProtocolBoard {
        get_dkg_board_by_keys_ceremony(
            tx,
            &self.tenant.to_string(),
            &self.event.to_string(),
            &self.keys_ceremony.to_string(),
        )
        .await
        .unwrap()
        .unwrap()
    }

    /// The boards `session` has recorded, as the tally task loads them.
    async fn load(&self, session: &Session) -> Vec<RecordedTallyBoard> {
        let (tenant, event, id) = self.ids(session);
        let mut client = self.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        load_tally_boards(&tx, &tenant, &event, &id, &self.dkg.configuration)
            .await
            .unwrap()
    }

    /// The ids of the tenant, the event and `session`.
    fn ids(&self, session: &Session) -> (String, String, String) {
        (
            self.tenant.to_string(),
            self.event.to_string(),
            session.id.to_string(),
        )
    }

    /// Puts the message of `board` on the board service.
    fn publish(&self, board: &NewTallyBoard) {
        self.fixture
            .boards
            .post(board.name.as_str(), board.manager_message.clone());
    }

    /// Puts the configuration of the keys ceremony on the board service.
    fn publish_parent(&self) {
        self.fixture
            .boards
            .post(self.dkg.name.as_str(), self.dkg.configuration.to_bytes());
    }

    /// One run of the tally task, committed as the task commits it.
    async fn tally(&self, session: &Session) -> windmill::types::error::Result<()> {
        let mut client = self.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        execute_tally_session_wrapped(
            self.tenant.to_string(),
            self.event.to_string(),
            session.id.to_string(),
            &tx,
            Some("ELECTORAL_RESULTS".to_string()),
            Some(vec![self.election.to_string()]),
            false,
        )
        .await?;
        tx.commit().await.unwrap();
        Ok(())
    }

    /// The statuses the session has recorded, oldest first.
    async fn statuses(&self, session: &Session) -> Vec<Value> {
        self.fixture
            .pool
            .get()
            .await
            .unwrap()
            .query(
                "SELECT status FROM sequent_backend.tally_session_execution
                 WHERE tally_session_id = $1 ORDER BY created_at",
                &[&session.id],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect()
    }

    async fn finish(self) {
        self.database.drop().await;
    }
}

struct Session {
    id: Uuid,
    contests: Vec<TallySessionContest>,
}

/// The batches of an extracted area, by number, with the ballots it was
/// expected to have.
fn assert_batches(area: &ExtractedContestArea, expected: &[(i64, &[BallotCiphertext])]) {
    let batches: Vec<(i64, &[BallotCiphertext])> = area
        .batches
        .iter()
        .map(|(batch, ballots)| (*batch, ballots.as_slice()))
        .collect();
    assert_eq!(batches, expected);
}

/// The phase of every board of a status, by the board's name.
fn phases(status: &Value) -> BTreeMap<String, String> {
    status["boards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|board| {
            let text = |field: &str| board[field].as_str().unwrap().to_string();
            (text("name"), text("phase"))
        })
        .collect()
}

#[test]
fn every_contest_area_is_extracted_in_the_order_of_the_session() {
    run(async {
        const AREAS: usize = 7;
        let w = World::new(AREAS).await;
        set_worker_threads(3);
        // Area `n` has `n % 4` voters who vote and one who does not.
        let mut expected = Vec::new();
        for area in 0..AREAS {
            let ballots = ciphertexts(w.contest, area % 4);
            for (index, ballot) in ballots.iter().enumerate() {
                w.vote(area, &[(&format!("voter-{area}-{index}"), ballot)])
                    .await;
            }
            w.register(area, &format!("voter-{area}-x"), None).await;
            expected.push(ballots);
        }
        // In area 1, a ballot of somebody who is no longer in the census. In
        // area 2, a voter who votes again.
        w.cast(1, "stranger", &ciphertext(w.contest), BallotStatus::Valid)
            .await;
        let again = ciphertext(w.contest);
        w.cast(2, "voter-2-1", &again, BallotStatus::Valid).await;
        expected[2][1] = again;
        w.sequence().await;

        let session = w.session(5, json!({})).await;
        let extracted = w
            .extract(
                &session,
                WeightedVotingPolicy::default(),
                BatchAnonymityPolicy::WARN,
            )
            .await
            .unwrap();

        assert_eq!(extracted.len(), AREAS);
        for (index, area) in extracted.iter().enumerate() {
            let batch = 5 + BATCHES_PER_AREA * index as i64;
            assert_batches(area, &[(batch, &expected[index])]);
            let voters = expected[index].len() as u64;
            let strangers = u64::from(index == 1);
            let cast = voters + strangers;
            let mut channels = json!({});
            if cast > 0 {
                channels["ONLINE"] = cast.into();
            }
            assert_eq!(
                area.contest,
                TallySessionContest {
                    annotations: Some(json!({
                        "elegible_voters": voters + 1,
                        "ballots_without_voter": strangers,
                        "casted_ballots": cast,
                        "votes_by_channel": channels,
                    })),
                    ..session.contests[index].clone()
                }
            );
        }
        w.finish().await;
    });
}

#[test]
fn a_weighted_vote_goes_to_the_batch_of_each_bit_of_its_weight() {
    run(async {
        let w = World::new(2).await;
        set_worker_threads(2);
        let ballots = ciphertexts(w.contest, 3);
        for ((voter, weight), ballot) in [("a", 1), ("b", 5), ("c", 4)].iter().zip(&ballots) {
            w.register(0, voter, Some(*weight)).await;
            w.cast(0, voter, ballot, BallotStatus::Valid).await;
        }
        w.sequence().await;
        w.register(1, "d", Some(3)).await;
        let session = w.session(1, json!({})).await;

        let extracted = w
            .extract(
                &session,
                WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING,
                BatchAnonymityPolicy::WARN,
            )
            .await
            .unwrap();

        assert_batches(
            &extracted[0],
            &[
                (1, &[ballots[0].clone(), ballots[1].clone()]),
                (3, &[ballots[1].clone(), ballots[2].clone()]),
            ],
        );
        // An area without ballots keeps one empty batch to wait for.
        assert_batches(&extracted[1], &[(1 + BATCHES_PER_AREA, &[])]);
        let masks: Vec<_> = extracted
            .iter()
            .map(|area| area.contest.annotations.as_ref().unwrap()["weight_bit_mask"].clone())
            .collect();
        assert_eq!(masks, [json!(0b101), json!(1)]);
        w.finish().await;
    });
}

/// The error names the first area with an unresolved vote, in the order of the
/// session, however many areas are read at once.
#[test]
fn an_unresolved_vote_stops_the_extraction() {
    run(async {
        let w = World::new(5).await;
        for area in [1, 3] {
            let voter = format!("voter-{area}");
            w.register(area, &voter, None).await;
            w.cast(area, &voter, &ciphertext(w.contest), BallotStatus::Pending)
                .await;
        }
        let session = w.session(1, json!({})).await;

        for threads in [1, 5] {
            set_worker_threads(threads);
            let error = w
                .extract(
                    &session,
                    WeightedVotingPolicy::default(),
                    BatchAnonymityPolicy::WARN,
                )
                .await
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "Refusing to extract ballots for election {} area {}: \
                     1 cast vote(s) have an unresolved Datafix outcome",
                    w.election, w.areas[1]
                )
            );
        }
        w.finish().await;
    });
}

/// What an event does with its ballot boxes unless it says otherwise. The seal
/// says who is eligible: the census of the moment isn't asked.
#[test]
fn a_sealed_ballot_box_is_extracted_from_its_seal() {
    run(async {
        let w = World::with_seal_policy(3, BallotBoxSealPolicy::SEAL_AT_CLOSE).await;
        let ballots = ciphertexts(w.contest, 4);
        w.vote(
            1,
            &[
                ("ada", &ballots[0]),
                ("ben", &ballots[1]),
                ("stranger", &ballots[2]),
            ],
        )
        .await;
        w.vote(2, &[("eva", &ballots[3])]).await;
        let seals = w
            .seal(&[&["zoe"], &["ada", "ben", "cai", "dan"], &["eva"]])
            .await;
        let session = w.session(1, json!({})).await;
        let encoded = |ballots: &[BallotCiphertext]| -> BTreeSet<String> {
            ballots.iter().map(BallotCiphertext::encode).collect()
        };
        // For each area, its batch and ballots, and its counts: eligible
        // voters, ballots cast, and those cast by nobody in the census.
        let expected = [
            (1, encoded(&[]), [1, 0, 0]),
            (21, encoded(&ballots[..2]), [4, 3, 1]),
            (41, encoded(&ballots[3..]), [1, 1, 0]),
        ];

        for threads in [1, 3] {
            set_worker_threads(threads);
            let areas = w
                .extract(
                    &session,
                    WeightedVotingPolicy::default(),
                    BatchAnonymityPolicy::WARN,
                )
                .await
                .unwrap();
            assert_eq!(areas.len(), expected.len());
            for (area, ((batch, ballots, counts), seal)) in
                areas.iter().zip(expected.iter().zip(&seals))
            {
                let [(extracted_batch, extracted)] = area.batches.as_slice() else {
                    panic!("one batch per area");
                };
                assert_eq!(extracted_batch, batch);
                assert_eq!(encoded(extracted), *ballots);
                assert_eq!(extracted.len(), ballots.len());
                let annotations = area.contest.annotations.as_ref().unwrap();
                assert_eq!(annotations["ballot_box_seal_hash"], json!(seal));
                assert_eq!(
                    ["elegible_voters", "casted_ballots", "ballots_without_voter"]
                        .map(|count| annotations[count].clone()),
                    counts.map(|count| json!(count))
                );
            }
        }
        w.finish().await;
    });
}

/// An event that seals its ballot boxes at the close only counts sealed ones.
#[test]
fn a_ballot_box_without_its_seal_stops_the_extraction() {
    run(async {
        let w = World::with_seal_policy(3, BallotBoxSealPolicy::SEAL_AT_CLOSE).await;
        w.vote(1, &[("voter", &ciphertext(w.contest))]).await;
        let session = w.session(1, json!({})).await;

        for threads in [1, 3] {
            set_worker_threads(threads);
            let error = w
                .extract(
                    &session,
                    WeightedVotingPolicy::default(),
                    BatchAnonymityPolicy::WARN,
                )
                .await
                .unwrap_err();
            assert_eq!(error.to_string(), "The ballot box of Area 0 has no seal");
        }
        w.finish().await;
    });
}

#[test]
fn delegated_and_weighted_votes_together_are_refused() {
    run(async {
        let w = World::new(1).await;
        let session = w.session(1, json!({})).await;
        let mut client = w.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let (tenant, event) = (w.tenant.to_string(), w.event.to_string());
        let tally_session = get_tally_session_by_id(&tx, &tenant, &event, &session.id.to_string())
            .await
            .unwrap();
        let error = extract_tally_boards(
            &tx,
            &tenant,
            &event,
            session.contests.clone(),
            &tally_session,
            ContestEncryptionPolicy::SINGLE_CONTEST,
            DelegatedVotingPolicy::ENABLED,
            WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING,
            BatchAnonymityPolicy::WARN,
            Ok,
        )
        .await
        .unwrap_err();
        assert!(error
            .to_string()
            .starts_with("Delegated voting and voter-weighted voting cannot both be enabled"));
        drop(tx);
        w.finish().await;
    });
}

/// What another session posted for the same contest area must be what this one
/// is about to post, under the policy that refuses a difference: comparing the
/// two would tell the votes that changed.
#[test]
fn an_area_is_compared_with_what_earlier_sessions_posted_for_it() {
    run(async {
        // Enough voters for a batch to keep each vote among others.
        const VOTERS: usize = 5;
        let w = World::new(3).await;
        set_worker_threads(2);
        let mut ballots = Vec::new();
        for area in 0..3 {
            let cast = ciphertexts(w.contest, VOTERS);
            for (index, ballot) in cast.iter().enumerate() {
                w.vote(area, &[(&format!("voter-{area}-{index}"), ballot)])
                    .await;
            }
            ballots.push(cast);
        }
        let all = |ballots: &[Vec<BallotCiphertext>]| -> Vec<AreaBatches> {
            ballots.iter().map(|area| vec![(0, area.clone())]).collect()
        };
        let extract = |session: &Session| {
            let session = Session {
                id: session.id,
                contests: session.contests.clone(),
            };
            let w = &w;
            async move {
                w.extract(
                    &session,
                    WeightedVotingPolicy::default(),
                    BatchAnonymityPolicy::REFUSE,
                )
                .await
            }
        };

        let same = w.session(1, json!({})).await;
        for board in w.record_boards(&same, &all(&ballots)).await {
            w.publish(&board);
        }
        // An initialization report posts empty batches, which reveal nothing.
        let empty = w.session(101, json!({})).await;
        for board in w.record_boards(&empty, &empty_areas::<3>()).await {
            w.publish(&board);
        }
        let session = w.session(201, json!({})).await;
        assert_eq!(extract(&session).await.unwrap().len(), 3);

        // A session whose ballots of the last area are others, and that has not
        // posted them yet: they are on no board anyone can read.
        let mut other_ballots = ballots.clone();
        other_ballots[2][0] = ciphertext(w.contest);
        let different = w.session(301, json!({})).await;
        let boards = w.record_boards(&different, &all(&other_ballots)).await;
        assert_eq!(extract(&session).await.unwrap().len(), 3);

        w.publish(&boards[2]);
        let error = extract(&session).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "Refusing to extract the ballots of election {} area {} under the refuse batch \
                 anonymity policy: batch offset 0 differs from the ballots tally session {} \
                 already posted for the same election, area and contest",
                w.election, w.areas[2], different.id
            )
        );

        // Whether a board carries its message can't be told during an outage.
        w.fixture.boards.stop_serving(boards[0].name.as_str());
        assert!(extract(&session).await.is_err());
        w.fixture.boards.serve_again(boards[0].name.as_str());
        w.finish().await;
    });
}

/// What an earlier session recorded is only read for the areas it is compared
/// with.
#[test]
fn an_unreadable_area_of_an_earlier_session_matters_to_the_same_area_only() {
    run(async {
        let w = World::new(2).await;
        let earlier = w.session(1, json!({})).await;
        for board in w.record_boards(&earlier, &empty_areas::<2>()).await {
            w.publish(&board);
        }
        w.fixture
            .pool
            .get()
            .await
            .unwrap()
            .execute(
                "UPDATE sequent_backend.tally_session_contest
                 SET annotations = '{\"weight_bit_mask\": \"all\"}'
                 WHERE id = $1::text::uuid",
                &[&earlier.contests[1].id],
            )
            .await
            .unwrap();
        let session = w.session(101, json!({})).await;
        let extract = |areas: std::ops::Range<usize>| {
            let session = Session {
                id: session.id,
                contests: session.contests[areas].to_vec(),
            };
            let w = &w;
            async move {
                w.extract(
                    &session,
                    WeightedVotingPolicy::default(),
                    BatchAnonymityPolicy::WARN,
                )
                .await
            }
        };

        assert_eq!(extract(0..1).await.unwrap().len(), 1);
        let error = extract(0..2).await.unwrap_err().to_string();
        assert!(
            error.starts_with(&format!(
                "Could not read annotations for tally session contest {}",
                earlier.contests[1].id
            )),
            "{error}"
        );
        w.finish().await;
    });
}

/// Comparing with earlier sessions takes a number of statements that grows
/// with the contest areas of this one, and the boards it reads share their
/// connections.
#[test]
fn the_contest_areas_of_an_earlier_session_are_read_together() {
    run(async {
        const AREAS: usize = 12;
        const EARLIER_SESSIONS: usize = 2;
        let w = World::new(AREAS).await;
        for first_batch in [1, 1_001] {
            let earlier = w.session(first_batch, json!({})).await;
            for board in w.record_boards(&earlier, &empty_areas::<AREAS>()).await {
                w.publish(&board);
            }
        }
        let session = w.session(2_001, json!({})).await;

        let connections = w.fixture.boards.connections();
        w.fixture.statements.start();
        w.extract(
            &session,
            WeightedVotingPolicy::default(),
            BatchAnonymityPolicy::WARN,
        )
        .await
        .unwrap();
        let statements = w.fixture.statements.finish();
        let connections = w.fixture.boards.connections() - connections;

        let reading = |table: &str, of_a_session: &str| -> Vec<&String> {
            statements
                .iter()
                .filter(|sql| sql.contains(table) && sql.contains(of_a_session))
                .collect()
        };
        let contest_areas = reading(
            "sequent_backend.tally_session_contest",
            "tally_session_id = $3",
        );
        assert_eq!(contest_areas.len(), EARLIER_SESSIONS);
        let boards = reading("sequent_backend.protocol_board", "tally_session_id = $3");
        assert_eq!(boards.len(), AREAS * EARLIER_SESSIONS);
        assert!(boards.iter().all(|sql| sql.contains("batch = ANY")));
        assert!((1..AREAS).contains(&connections), "{connections}");
        w.finish().await;
    });
}

#[test]
fn boards_are_recorded_as_they_were_signed() {
    run(async {
        let w = World::new(3).await;
        let session = w.session(1, json!({})).await;
        let (tenant, event, id) = w.ids(&session);
        let areas = [
            vec![(0, ciphertexts(w.contest, 2))],
            vec![(0, vec![])],
            vec![
                (0, ciphertexts(w.contest, 1)),
                (1, ciphertexts(w.contest, 3)),
            ],
        ];
        let boards: Vec<NewTallyBoard> = w
            .sign(&session, &areas)
            .into_iter()
            .flat_map(|area| area.boards)
            .collect();
        let mut client = w.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let parent = w.parent(&tx).await;

        insert_tally_boards(&tx, &parent, &id, &[]).await.unwrap();
        assert_eq!(
            get_tally_boards_by_session(&tx, &tenant, &event, &id)
                .await
                .unwrap(),
            []
        );

        // They are read by batch, whatever the order they are recorded in.
        let mut unordered = boards.clone();
        unordered.rotate_left(1);
        insert_tally_boards(&tx, &parent, &id, &unordered)
            .await
            .unwrap();

        let rows = get_tally_boards_by_session(&tx, &tenant, &event, &id)
            .await
            .unwrap();
        assert_eq!(
            rows.iter().map(|row| row.batch).collect::<Vec<_>>(),
            [Some(1), Some(21), Some(41), Some(42)]
        );
        for (row, board) in rows.iter().zip(&boards) {
            assert_eq!(
                *row,
                ProtocolBoard {
                    id: board.id.to_string(),
                    tenant_id: tenant.clone(),
                    election_event_id: event.clone(),
                    parent_id: Some(w.dkg_row.to_string()),
                    keys_ceremony_id: w.keys_ceremony.to_string(),
                    name: board.name.to_string(),
                    manager_message: board.manager_message.clone(),
                    created_at: row.created_at,
                    tally_session_id: Some(id.clone()),
                    batch: Some(board.batch),
                }
            );
        }
        drop(tx);
        w.finish().await;
    });
}

#[test]
fn boards_the_database_refuses_are_an_error() {
    run(async {
        let w = World::new(1).await;
        let session = w.session(1, json!({})).await;
        let id = session.id.to_string();
        let board = w
            .sign(&session, &empty_areas::<1>())
            .remove(0)
            .boards
            .remove(0);
        let mut client = w.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let parent = w.parent(&tx).await;

        let unnumbered = NewTallyBoard {
            batch: i64::from(i32::MAX) + 1,
            ..board.clone()
        };
        let error = insert_tally_boards(&tx, &parent, &id, &[unnumbered])
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("board {} has a batch number out of range", board.name)
        );

        let same_batch = NewTallyBoard {
            id: Uuid::new_v4(),
            ..board.clone()
        };
        let error = insert_tally_boards(&tx, &parent, &id, &[board.clone(), same_batch])
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "couldn't record 2 tally boards, the first of them {}",
                board.name
            )
        );
        assert!(format!("{error:?}").contains("duplicate key"), "{error:?}");
        drop(tx);
        w.finish().await;
    });
}

#[test]
fn only_the_boards_of_the_batches_asked_for_are_read() {
    run(async {
        let w = World::new(3).await;
        let session = w.session(1, json!({})).await;
        w.record_boards(&session, &empty_areas::<3>()).await;
        // Another session has a board for each of the same batches.
        let other = w.session(1, json!({})).await;
        w.record_boards(&other, &empty_areas::<3>()).await;
        let (tenant, event, id) = w.ids(&session);
        let mut client = w.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let all = get_tally_boards_by_session(&tx, &tenant, &event, &id)
            .await
            .unwrap();
        assert_eq!(all.len(), 3);

        // Batch 2 has no board.
        assert_eq!(
            get_tally_boards_by_batches(&tx, &tenant, &event, &id, &[41, 2, 1])
                .await
                .unwrap(),
            [all[0].clone(), all[2].clone()]
        );
        assert_eq!(
            get_tally_boards_by_batches(&tx, &tenant, &event, &id, &[])
                .await
                .unwrap(),
            []
        );
        let error = get_tally_boards_by_batches(&tx, &tenant, &event, &id, &[1, i64::MAX])
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("batch {} of tally session {id} is out of range", i64::MAX)
        );
        drop(tx);
        w.finish().await;
    });
}

#[test]
fn the_other_sessions_with_boards_are_listed_oldest_first() {
    run(async {
        let w = World::new(1).await;
        let first = w.session(1, json!({})).await;
        w.record_boards(&first, &empty_areas::<1>()).await;
        let without_boards = w.session(21, json!({})).await;
        let second = w.session(41, json!({})).await;
        w.record_boards(&second, &empty_areas::<1>()).await;
        let (tenant, event, _) = w.ids(&first);
        let mut client = w.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let (one, two) = (first.id.to_string(), second.id.to_string());

        for (session, others) in [
            (&first, vec![two.clone()]),
            (&second, vec![one.clone()]),
            (&without_boards, vec![one, two]),
        ] {
            let listed =
                get_other_sessions_with_tally_boards(&tx, &tenant, &event, &session.id.to_string())
                    .await
                    .unwrap();
            assert_eq!(listed, others);
        }
        let of_another_event = get_other_sessions_with_tally_boards(
            &tx,
            &tenant,
            &Uuid::new_v4().to_string(),
            &Uuid::new_v4().to_string(),
        )
        .await
        .unwrap();
        assert!(of_another_event.is_empty());
        drop(tx);
        w.finish().await;
    });
}

#[test]
fn recorded_boards_are_loaded_by_batch() {
    run(async {
        let w = World::new(4).await;
        let session = w.session(1, json!({})).await;
        let boards = w
            .record_boards(&session, &growing_areas::<4>(w.contest))
            .await;

        let loaded: Vec<_> = w
            .load(&session)
            .await
            .into_iter()
            .map(|board| (board.batch, board.name, board.ballots.to_bytes()))
            .collect();
        let recorded: Vec<_> = boards
            .iter()
            .map(|board| {
                (
                    board.batch,
                    board.name.clone(),
                    board.manager_message.clone(),
                )
            })
            .collect();
        assert_eq!(loaded, recorded);

        // The error names the first of the boards that can't be read.
        let (tenant, event, id) = w.ids(&session);
        let mut client = w.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        tx.execute(
            "UPDATE sequent_backend.protocol_board SET manager_message = 'garbled'
             WHERE id = ANY($1)",
            &[&vec![boards[1].id, boards[2].id]],
        )
        .await
        .unwrap();
        let error = load_tally_boards(&tx, &tenant, &event, &id, &w.dkg.configuration)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "board {} stores an unreadable Ballots message",
                boards[1].name
            )
        );
        drop(tx);
        w.finish().await;
    });
}

/// The views come in the order of the boards, whichever is read first.
#[test]
fn a_board_without_its_message_gets_it() {
    run(async {
        const AREAS: usize = 9;
        let w = World::new(AREAS).await;
        w.publish_parent();
        let session = w.session(1, json!({})).await;
        let boards = w
            .record_boards(&session, &growing_areas::<AREAS>(w.contest))
            .await;
        let loaded = w.load(&session).await;
        w.publish(&boards[2]);
        w.publish(&boards[7]);

        let views = read_and_publish_tally_boards(&w.dkg, &loaded)
            .await
            .unwrap();
        let expected = (0..AREAS)
            .map(|index| match index {
                2 | 7 => TallyView::BallotsPosted,
                _ => TallyView::BallotsPending,
            })
            .collect();
        assert_eq!(views, Some(expected));
        for board in &boards {
            assert_eq!(
                w.fixture.boards.messages(board.name.as_str()),
                std::slice::from_ref(&board.manager_message)
            );
        }

        assert_eq!(
            read_and_publish_tally_boards(&w.dkg, &loaded)
                .await
                .unwrap(),
            Some(vec![TallyView::BallotsPosted; AREAS])
        );
        assert_eq!(
            read_and_publish_tally_boards(&w.dkg, &[]).await.unwrap(),
            Some(vec![])
        );
        w.finish().await;
    });
}

/// Nothing is concluded from a reading that misses a board.
#[test]
fn a_board_out_of_reach_is_an_outage_of_the_reading() {
    run(async {
        let w = World::new(3).await;
        w.publish_parent();
        let session = w.session(1, json!({})).await;
        let boards = w.record_boards(&session, &empty_areas::<3>()).await;
        let loaded = w.load(&session).await;
        let board = boards[1].name.as_str();

        w.fixture.boards.stop_serving(board);
        assert_eq!(
            read_and_publish_tally_boards(&w.dkg, &loaded)
                .await
                .unwrap(),
            None
        );
        w.fixture.boards.serve_again(board);

        w.fixture.boards.stop_posting(board);
        assert_eq!(
            read_and_publish_tally_boards(&w.dkg, &loaded)
                .await
                .unwrap(),
            None
        );
        assert!(w.fixture.boards.messages(board).is_empty());
        w.finish().await;
    });
}

/// A client keeps its connections to itself: with one per board there would
/// be at least as many connections as boards.
#[test]
fn the_boards_of_a_reading_share_their_connections() {
    run(async {
        const AREAS: usize = 40;
        let w = World::new(AREAS).await;
        w.publish_parent();
        let session = w.session(1, json!({})).await;
        w.record_boards(&session, &empty_areas::<AREAS>()).await;
        let loaded = w.load(&session).await;

        let connections = w.fixture.boards.connections();
        let views = read_and_publish_tally_boards(&w.dkg, &loaded)
            .await
            .unwrap();
        let connections = w.fixture.boards.connections() - connections;

        assert_eq!(views, Some(vec![TallyView::BallotsPending; AREAS]));
        assert!((1..AREAS).contains(&connections), "{connections}");
        w.finish().await;
    });
}

/// The run that records the boards publishes nothing; the next one posts what
/// the rows store and nothing else.
#[test]
fn the_tally_records_its_boards_before_it_publishes_them() {
    run(async {
        const AREAS: usize = 4;
        let w = World::new(AREAS).await;
        set_worker_threads(2);
        let mut ballots = Vec::new();
        for area in 0..AREAS {
            let cast = ciphertexts(w.contest, area);
            for (index, ballot) in cast.iter().enumerate() {
                w.vote(area, &[(&format!("voter-{area}-{index}"), ballot)])
                    .await;
            }
            ballots.push(cast);
        }
        let session = w.session(1, json!({})).await;
        let (tenant, event) = (w.tenant.to_string(), w.event.to_string());

        w.tally(&session).await.unwrap();

        let mut client = w.fixture.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let rows = get_tally_boards_by_session(&tx, &tenant, &event, &session.id.to_string())
            .await
            .unwrap();
        assert_eq!(rows.len(), AREAS);
        let mut quorums = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let batch = 1 + BATCHES_PER_AREA * index as i64;
            assert_eq!(row.batch, Some(batch));
            assert_eq!(
                row.name,
                BoardName::for_tally(&session.id, batch).to_string()
            );
            assert_eq!(row.parent_id, Some(w.dkg_row.to_string()));
            assert_eq!(row.keys_ceremony_id, w.keys_ceremony.to_string());
            let message = SignedBallots::parse(&row.manager_message, &w.dkg.configuration).unwrap();
            assert_eq!(message.board_row_id().unwrap().to_string(), row.id);
            assert_eq!(
                message.ciphertexts().unwrap(),
                ballots[index]
                    .iter()
                    .map(|ballot| ballot.ciphertext.clone())
                    .collect::<Vec<_>>()
            );
            quorums.push(message.quorum_names(&World::committee_names()).unwrap());
            assert!(w.fixture.boards.messages(&row.name).is_empty());
        }
        quorums.dedup();
        assert_eq!(quorums.len(), 1, "one quorum for the whole session");

        let contests = get_tally_session_contests(&tx, &tenant, &event, &session.id.to_string())
            .await
            .unwrap();
        for contest in &contests {
            let index = ((i64::from(contest.session_id) - 1) / BATCHES_PER_AREA) as u64;
            let annotations = contest.annotations.as_ref().unwrap();
            assert_eq!(annotations["casted_ballots"], json!(index));
            assert_eq!(annotations["elegible_voters"], json!(index));
        }
        let recorded = get_tally_session_by_id(&tx, &tenant, &event, &session.id.to_string())
            .await
            .unwrap();
        assert_eq!(
            recorded.annotations.unwrap()["election_electorates"],
            json!(json!({ w.election.to_string(): 6 }).to_string())
        );
        let statuses = w.statuses(&session).await;
        let last = statuses.last().unwrap();
        assert_eq!(last["quorum"], json!(quorums[0]));
        assert_eq!(
            phases(last),
            rows.iter()
                .map(|row| (row.name.clone(), "BALLOTS_PENDING".to_string()))
                .collect()
        );
        drop(tx);

        w.publish_parent();
        w.tally(&session).await.unwrap();
        for row in &rows {
            assert_eq!(
                w.fixture.boards.messages(&row.name),
                std::slice::from_ref(&row.manager_message)
            );
        }

        // Nothing else is posted once a board carries its message.
        w.tally(&session).await.unwrap();
        for row in &rows {
            assert_eq!(w.fixture.boards.messages(&row.name).len(), 1);
        }
        // One status for the boards, one for the quorum and one for the only
        // reading that found something new, after the one the session starts
        // with.
        let statuses = w.statuses(&session).await;
        assert_eq!(statuses.len(), 4);
        assert_eq!(
            phases(&statuses[3]),
            rows.iter()
                .map(|row| (row.name.clone(), "BALLOTS_POSTED".to_string()))
                .collect()
        );
        w.finish().await;
    });
}
