// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Initialization at the event's scope (VOTE-LIFECYCLE §9) against the
//! migrated schema: what a completed initialization report records per Post
//! and per country, and the opening gate that reads it. Each test writes its
//! own rows in a transaction and rolls back.

#![recursion_limit = "256"]

#[path = "support/schema.rs"]
mod schema;

use deadpool_postgres::Transaction;
use sequent_core::ballot::ElectionEventStatus;
use sequent_core::election_config::ReportType;
use sequent_core::signing::SigningAction;
use sequent_core::types::ceremonies::{
    TallyCeremonyStatus, TallyExecutionStatus, TallyRunReason, TallyType,
};
use serde_json::json;
use std::time::Duration;
use tokio::sync::oneshot;
use uuid::Uuid;
use windmill::adapters::tally_execution::{PgTallyExecution, TallyExecutionLogs};
use windmill::domain::tally_execution::ExecutionConclusion;
use windmill::ports::tally_execution::{ExecutionLedger, ExecutionRecord, ExecutionScope};
use windmill::postgres::election::get_elections;
use windmill::postgres::election_event::{get_election_event_by_id, update_election_event_status};
use windmill::postgres::election_initialization::list_election_initializations;
use windmill::postgres::signing_report_release::{insert_tally_hold, set_result_pdf, TallyHoldRow};
use windmill::services::ceremonies::tally_execution::persist_execution_with;
use windmill::services::election_event_status::{get_election_event_status, TransitionRefusal};
use windmill::services::initialization_record::{
    record_released_initialization, stage_initialization_log, store_initialization,
    InitializationRecord, INITIALIZATION_AREA_IDS_ANNOTATION,
};
use windmill::services::initialization_scope::initialization_refusals;
use windmill::types::error::{Error, Result};

/// How long a test waits for another connection to act.
const WAIT: Duration = Duration::from_secs(10);

/// One event with Post `p1` (countries `a` and `b`) and Post `p2` (country
/// `c`), both requiring their initialization report.
#[derive(Clone, Copy)]
struct World {
    tenant: Uuid,
    event: Uuid,
    p1: Uuid,
    p2: Uuid,
    a: Uuid,
    b: Uuid,
    c: Uuid,
}

/// The tally's ledger, except that completing the session does nothing: it
/// posts to the electoral log, which needs the event's board, and locks
/// neither the event nor a Post.
struct Ledger<'a>(PgTallyExecution<'a>);

impl ExecutionLedger for Ledger<'_> {
    async fn insert(&self, scope: &ExecutionScope, record: ExecutionRecord) -> Result<()> {
        self.0.insert(scope, record).await
    }
    async fn await_input(&self, scope: &ExecutionScope) -> Result<()> {
        self.0.await_input(scope).await
    }
    async fn complete(&self, _scope: &ExecutionScope) -> Result<()> {
        Ok(())
    }
    async fn refresh_event_status(&self, scope: &ExecutionScope) -> Result<()> {
        self.0.refresh_event_status(scope).await
    }
    async fn mark_initialization(&self, scope: &ExecutionScope, election_id: &str) -> Result<()> {
        self.0.mark_initialization(scope, election_id).await
    }
}

async fn execute(
    tx: &Transaction<'_>,
    sql: &str,
    params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) {
    tx.execute(sql, params).await.unwrap();
}

impl World {
    async fn new(tx: &Transaction<'_>, scope: &str) -> World {
        windmill::postgres::trusted_write(tx).await.unwrap();
        let world = World {
            tenant: Uuid::new_v4(),
            event: Uuid::new_v4(),
            p1: Uuid::new_v4(),
            p2: Uuid::new_v4(),
            a: Uuid::new_v4(),
            b: Uuid::new_v4(),
            c: Uuid::new_v4(),
        };
        execute(
            tx,
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
            &[&world.tenant, &world.tenant.to_string()],
        )
        .await;
        let presentation = json!({
            "lifecycle_policies": { "initialization_scope": scope },
        });
        let board = json!({ "id": 1, "database_name": "board", "is_archived": false });
        execute(
            tx,
            "INSERT INTO sequent_backend.election_event
                 (id, tenant_id, encryption_protocol, presentation, bulletin_board_reference)
             VALUES ($1, $2, 'RSA256', $3, $4)",
            &[&world.event, &world.tenant, &presentation, &board],
        )
        .await;
        execute(
            tx,
            "INSERT INTO sequent_backend.ballot_publication (id, tenant_id, election_event_id)
             VALUES ($1, $2, $3)",
            &[&world.event, &world.tenant, &world.event],
        )
        .await;
        for (post, name, areas) in [
            (
                world.p1,
                "Dubai PCG",
                vec![(world.a, "United Arab Emirates"), (world.b, "Oman")],
            ),
            (world.p2, "Madrid", vec![(world.c, "Spain")]),
        ] {
            let presentation = json!({
                "initialization_report_policy": "required",
                "i18n": { "en": { "name": name } },
            });
            execute(
                tx,
                "INSERT INTO sequent_backend.election
                     (id, tenant_id, election_event_id, presentation)
                 VALUES ($1, $2, $3, $4)",
                &[&post, &world.tenant, &world.event, &presentation],
            )
            .await;
            let contest = Uuid::new_v4();
            execute(
                tx,
                "INSERT INTO sequent_backend.contest
                     (id, tenant_id, election_event_id, election_id)
                 VALUES ($1, $2, $3, $4)",
                &[&contest, &world.tenant, &world.event, &post],
            )
            .await;
            for (area, area_name) in areas {
                execute(
                    tx,
                    "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
                     VALUES ($1, $2, $3, $4)",
                    &[&area, &world.tenant, &world.event, &area_name],
                )
                .await;
                execute(
                    tx,
                    "INSERT INTO sequent_backend.area_contest
                         (id, tenant_id, election_event_id, area_id, contest_id)
                     VALUES ($1, $2, $3, $4, $5)",
                    &[
                        &Uuid::new_v4(),
                        &world.tenant,
                        &world.event,
                        &area,
                        &contest,
                    ],
                )
                .await;
                world.ballot_style(tx, post, area).await;
            }
        }
        world
    }

    /// Voters of `post` vote in `area`.
    async fn ballot_style(&self, tx: &Transaction<'_>, post: Uuid, area: Uuid) {
        execute(
            tx,
            "INSERT INTO sequent_backend.ballot_style
                 (tenant_id, election_event_id, election_id, area_id, ballot_publication_id)
             VALUES ($1, $2, $3, $4, $5)",
            &[&self.tenant, &self.event, &post, &area, &self.event],
        )
        .await;
    }

    /// A completed initialization report tally of `post` covering `areas`,
    /// area-filtered when `filtered`, whose results carry `hash`.
    async fn report(
        &self,
        tx: &Transaction<'_>,
        post: Uuid,
        areas: &[Uuid],
        filtered: bool,
        hash: &str,
    ) -> (Uuid, Uuid) {
        let session = self.session(tx, post, areas, filtered).await;
        let (results, document) = self.results(tx, post, hash).await;
        execute(
            tx,
            "INSERT INTO sequent_backend.tally_session_execution
                 (id, tenant_id, election_event_id, tally_session_id, current_message_id,
                  results_event_id)
             VALUES ($1, $2, $3, $4, 1, $5)",
            &[
                &Uuid::new_v4(),
                &self.tenant,
                &self.event,
                &session,
                &results,
            ],
        )
        .await;
        (session, document)
    }

    /// An initialization report tally of `post` covering `areas`,
    /// area-filtered when `filtered`, before it has results.
    async fn session(
        &self,
        tx: &Transaction<'_>,
        post: Uuid,
        areas: &[Uuid],
        filtered: bool,
    ) -> Uuid {
        let session = Uuid::new_v4();
        let keys = Uuid::new_v4();
        execute(
            tx,
            "INSERT INTO sequent_backend.keys_ceremony
                 (id, tenant_id, election_event_id, trustee_ids, threshold)
             VALUES ($1, $2, $3, '{}', 2)",
            &[&keys, &self.tenant, &self.event],
        )
        .await;
        let mut annotations = json!({
            "executer_username": "sbei.dubai",
            "executer_user_id": "user-1",
        });
        if filtered {
            annotations[INITIALIZATION_AREA_IDS_ANNOTATION] = json!(areas);
        }
        execute(
            tx,
            "INSERT INTO sequent_backend.tally_session
                 (id, tenant_id, election_event_id, keys_ceremony_id, threshold, election_ids,
                  area_ids, annotations, tally_type)
             VALUES ($1, $2, $3, $4, 2, $5, $6, $7, 'INITIALIZATION_REPORT')",
            &[
                &session,
                &self.tenant,
                &self.event,
                &keys,
                &vec![post],
                &areas.to_vec(),
                &annotations,
            ],
        )
        .await;
        windmill::postgres::election_initialization::insert_initialization_report_coverage(
            tx,
            self.tenant,
            self.event,
            session,
            &[(
                post.to_string(),
                areas.iter().map(|id| id.to_string()).collect(),
            )]
            .into_iter()
            .collect(),
        )
        .await
        .unwrap();
        session
    }

    /// Results of `post` whose report carries `hash`: the results event and
    /// the report's document.
    async fn results(&self, tx: &Transaction<'_>, post: Uuid, hash: &str) -> (Uuid, Uuid) {
        let results = Uuid::new_v4();
        execute(
            tx,
            "INSERT INTO sequent_backend.results_event (id, tenant_id, election_event_id)
             VALUES ($1, $2, $3)",
            &[&results, &self.tenant, &self.event],
        )
        .await;
        let document = Uuid::new_v4();
        execute(
            tx,
            "INSERT INTO sequent_backend.results_election
                 (id, tenant_id, election_event_id, results_event_id, election_id,
                  total_voters_percent, annotations, documents)
             VALUES ($1, $2, $3, $4, $5, 0, $6, $7)",
            &[
                &Uuid::new_v4(),
                &self.tenant,
                &self.event,
                &results,
                &post,
                &json!({ "results_hash": hash }),
                &json!({ "pdf": document.to_string() }),
            ],
        )
        .await;
        (results, document)
    }

    /// Completes `session`'s report of `post`, whose results are `results`,
    /// as its tally does.
    async fn complete(
        &self,
        tx: &Transaction<'_>,
        session: Uuid,
        results: Uuid,
        post: Uuid,
    ) -> Result<()> {
        persist_execution_with(
            &Ledger(PgTallyExecution { transaction: tx }),
            &TallyExecutionLogs,
            &ExecutionScope {
                tenant_id: self.tenant.to_string(),
                election_event_id: self.event.to_string(),
                tally_session_id: session.to_string(),
            },
            ExecutionRecord {
                current_message_id: 1,
                status: TallyCeremonyStatus::default(),
                results_event_id: Some(results.to_string()),
                session_ids: None,
                documents: None,
                run_reason: TallyRunReason::NORMAL,
            },
            ExecutionConclusion::Completed,
            TallyType::INITIALIZATION_REPORT,
            vec![post.to_string()],
        )
        .await
    }

    /// A run of `session` whose new results carry the report of `post` with
    /// `hash` and a PDF. The results' id and the PDF's.
    async fn run(
        &self,
        tx: &Transaction<'_>,
        session: Uuid,
        post: Uuid,
        hash: &str,
    ) -> (Uuid, Uuid) {
        let (results, document) = self.results(tx, post, hash).await;
        self.execution(tx, session, Some(results)).await;
        (results, document)
    }

    /// A new execution of `session`, with `results` or none, timed as the
    /// worker times them, so it is the newest even in this transaction.
    async fn execution(&self, tx: &Transaction<'_>, session: Uuid, results: Option<Uuid>) {
        execute(
            tx,
            "INSERT INTO sequent_backend.tally_session_execution
                 (id, tenant_id, election_event_id, tally_session_id, current_message_id,
                  results_event_id, created_at)
             VALUES ($1, $2, $3, $4, 1, $5, clock_timestamp())",
            &[
                &Uuid::new_v4(),
                &self.tenant,
                &self.event,
                &session,
                &results,
            ],
        )
        .await;
    }

    /// Sets `session` to `status`, completed or not, as its tally or a
    /// recount leaves it.
    async fn set_status(&self, tx: &Transaction<'_>, session: Uuid, status: TallyExecutionStatus) {
        execute(
            tx,
            "UPDATE sequent_backend.tally_session
             SET execution_status = $2, is_execution_completed = $3
             WHERE id = $1",
            &[
                &session,
                &status.to_string(),
                &(status == TallyExecutionStatus::SUCCESS),
            ],
        )
        .await;
    }

    /// Makes the report of `post` in `session`'s newest results the one a tally
    /// leaves when its rule needs signatures: the hash of its JSON results
    /// stays, its only document is that JSON, and it is held for the signed
    /// PDF. The results' id.
    async fn hold(&self, tx: &Transaction<'_>, session: Uuid, post: Uuid) -> Uuid {
        let results: Uuid = tx
            .query_one(
                "SELECT results_event_id FROM sequent_backend.tally_session_execution
                 WHERE tally_session_id = $1 AND results_event_id IS NOT NULL
                 ORDER BY created_at DESC
                 LIMIT 1",
                &[&session],
            )
            .await
            .unwrap()
            .get(0);
        execute(
            tx,
            "UPDATE sequent_backend.results_election SET documents = $3
             WHERE results_event_id = $1 AND election_id = $2",
            &[
                &results,
                &post,
                &json!({ "json": Uuid::new_v4().to_string() }),
            ],
        )
        .await;
        insert_tally_hold(
            tx,
            &TallyHoldRow {
                id: Uuid::new_v4(),
                tenant_id: self.tenant,
                election_event_id: self.event,
                results_event_id: results,
                action: SigningAction::GenerateReports.to_string(),
                report_type: ReportType::INITIALIZATION_REPORT.to_string(),
                election_id: post,
                area_id: None,
                file_name: "report.pdf".into(),
                base_document_id: Uuid::new_v4(),
                base_sha256: "base-sha256".into(),
                requested_by: "user-1".into(),
                requested_by_username: "sbei.dubai".into(),
                request_id: None,
                error: None,
            },
        )
        .await
        .unwrap();
        results
    }

    async fn store(&self, tx: &Transaction<'_>, session: Uuid, post: Uuid) {
        store_initialization(
            tx,
            &self.tenant.to_string(),
            &self.event.to_string(),
            &session.to_string(),
            &post.to_string(),
        )
        .await
        .unwrap();
    }

    async fn initialized(&self, tx: &Transaction<'_>, post: Uuid) -> bool {
        tx.query_one(
            "SELECT COALESCE(initialization_report_generated, false)
             FROM sequent_backend.election WHERE id = $1",
            &[&post],
        )
        .await
        .unwrap()
        .get(0)
    }

    async fn refusals(&self, tx: &Transaction<'_>) -> Vec<(String, &'static str)> {
        let event = get_election_event_by_id(tx, &self.tenant.to_string(), &self.event.to_string())
            .await
            .unwrap();
        let elections = get_elections(tx, &self.tenant.to_string(), &self.event.to_string())
            .await
            .unwrap();
        initialization_refusals(tx, &event, &elections)
            .await
            .unwrap()
            .into_iter()
            .map(|(id, refusal)| (id, refusal.code()))
            .collect()
    }

    fn name(&self, post: Uuid) -> String {
        post.to_string()
    }
}

#[tokio::test]
async fn a_post_report_records_each_country_with_its_hash_and_document() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    let (session, document) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;

    world.store(&tx, session, world.p1).await;

    let rows = list_election_initializations(&tx, world.tenant, world.event)
        .await
        .unwrap();
    let mut areas: Vec<Option<Uuid>> = rows.iter().map(|row| row.area_id).collect();
    areas.sort();
    let mut expected = vec![Some(world.a), Some(world.b)];
    expected.sort();
    assert_eq!(areas, expected);
    for row in &rows {
        assert_eq!(row.election_id, world.p1);
        assert_eq!(row.tally_session_id, session);
        assert_eq!(row.report_hash.as_deref(), Some("hash-1"));
        assert_eq!(row.document_id, Some(document));
        assert_eq!(row.created_by_username.as_deref(), Some("sbei.dubai"));
    }
    assert!(world.initialized(&tx, world.p1).await);
    assert!(!world.initialized(&tx, world.p2).await);
}

#[tokio::test]
async fn country_reports_initialize_the_post_with_its_last_country() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post-and-country").await;

    let (first, first_document) = world
        .report(&tx, world.p1, &[world.a], true, "hash-a")
        .await;
    world.store(&tx, first, world.p1).await;
    assert!(!world.initialized(&tx, world.p1).await);

    let (second, second_document) = world
        .report(&tx, world.p1, &[world.b], true, "hash-b")
        .await;
    world.store(&tx, second, world.p1).await;
    assert!(world.initialized(&tx, world.p1).await);

    // One dated row and report per country.
    let rows = list_election_initializations(&tx, world.tenant, world.event)
        .await
        .unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| (row.area_id, row.report_hash.clone(), row.document_id))
            .collect::<Vec<_>>(),
        vec![
            (
                Some(world.a),
                Some("hash-a".to_string()),
                Some(first_document)
            ),
            (
                Some(world.b),
                Some("hash-b".to_string()),
                Some(second_document)
            ),
        ]
    );
    assert!(rows[0].created_at <= rows[1].created_at);
}

#[tokio::test]
async fn the_gate_reads_the_recorded_countries_and_posts() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();

    // Post and country: p1 waits for Oman after the UAE report.
    let world = World::new(&tx, "post-and-country").await;
    assert_eq!(
        world.refusals(&tx).await,
        sorted(vec![
            (world.name(world.p1), "initialization-report-required"),
            (world.name(world.p2), "initialization-report-required"),
        ])
    );
    let (session, _) = world
        .report(&tx, world.p1, &[world.a], true, "hash-a")
        .await;
    world.store(&tx, session, world.p1).await;
    assert_eq!(
        world.refusals(&tx).await,
        sorted(vec![
            (world.name(world.p1), "initialization-report-required"),
            (world.name(world.p2), "initialization-report-required"),
        ])
    );
    let (session, _) = world
        .report(&tx, world.p1, &[world.b], true, "hash-b")
        .await;
    world.store(&tx, session, world.p1).await;
    assert_eq!(
        world.refusals(&tx).await,
        vec![(world.name(world.p2), "initialization-report-required")]
    );

    // Event: p1 waits for p2.
    let world = World::new(&tx, "event").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    world.store(&tx, session, world.p1).await;
    assert_eq!(
        world.refusals(&tx).await,
        sorted(vec![
            (world.name(world.p1), "event-not-initialized"),
            (world.name(world.p2), "initialization-report-required"),
        ])
    );
    let (session, _) = world
        .report(&tx, world.p2, &[world.c], false, "hash-2")
        .await;
    world.store(&tx, session, world.p2).await;
    assert_eq!(world.refusals(&tx).await, vec![]);
}

#[tokio::test]
async fn a_country_added_after_a_post_report_waits_under_post_and_country() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post-and-country").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    world.store(&tx, session, world.p1).await;
    let (session, _) = world
        .report(&tx, world.p2, &[world.c], false, "hash-2")
        .await;
    world.store(&tx, session, world.p2).await;
    assert_eq!(world.refusals(&tx).await, vec![]);

    // A new country of p1, after its report.
    let late = Uuid::new_v4();
    execute(
        &tx,
        "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
         VALUES ($1, $2, $3, 'Qatar')",
        &[&late, &world.tenant, &world.event],
    )
    .await;
    execute(
        &tx,
        "INSERT INTO sequent_backend.area_contest
             (id, tenant_id, election_event_id, area_id, contest_id)
         SELECT $1, $2, $3, $4, id FROM sequent_backend.contest WHERE election_id = $5",
        &[
            &Uuid::new_v4(),
            &world.tenant,
            &world.event,
            &late,
            &world.p1,
        ],
    )
    .await;
    world.ballot_style(&tx, world.p1, late).await;
    let event = get_election_event_by_id(&tx, &world.tenant.to_string(), &world.event.to_string())
        .await
        .unwrap();
    let elections = get_elections(&tx, &world.tenant.to_string(), &world.event.to_string())
        .await
        .unwrap();
    let refusals = initialization_refusals(&tx, &event, &elections)
        .await
        .unwrap();
    assert_eq!(
        refusals.get(&world.p1.to_string()),
        Some(&TransitionRefusal::CountriesNotInitialized {
            post: "Dubai PCG".to_string(),
            area_ids: vec![late.to_string()],
            names: vec!["Qatar".to_string()],
        })
    );
}

fn sorted(mut items: Vec<(String, &'static str)>) -> Vec<(String, &'static str)> {
    items.sort();
    items
}

/// The server process of `client`'s connection.
async fn backend_pid(client: &tokio_postgres::Client) -> i32 {
    client
        .query_one("SELECT pg_backend_pid()", &[])
        .await
        .unwrap()
        .get(0)
}

/// Returns once the server process `pid` waits for a lock, observed from
/// `observer`'s connection. Fails if `task` finishes first.
async fn until_waiting<T>(
    observer: &tokio_postgres::Client,
    pid: i32,
    task: &tokio::task::JoinHandle<T>,
) {
    loop {
        assert!(!task.is_finished(), "finished without waiting for a lock");
        let waiting: bool = observer
            .query_one("SELECT cardinality(pg_blocking_pids($1)) > 0", &[&pid])
            .await
            .unwrap()
            .get(0);
        if waiting {
            return;
        }
        tokio::task::yield_now().await;
    }
}

/// Two sessions of one Post, one country each, complete at once, each after
/// writing its results, which reference the Post: a `FOR KEY SHARE` lock on
/// its row until the tally commits. `b` completes first: it updates the
/// event's status and records `b`. `a` completes before `b` commits, so it
/// waits for `b`'s lock on the event, then records `a` and initializes the
/// Post. Neither may wait for the other's results, which made PostgreSQL
/// stop `a` as a deadlock.
#[tokio::test]
async fn two_reports_of_a_post_completing_at_once_record_one_after_the_other() {
    let pool = schema::pool().await;
    let mut setup = pool.get().await.unwrap();
    let tx = setup.transaction().await.unwrap();
    let world = World::new(&tx, "post-and-country").await;
    execute(
        &tx,
        "UPDATE sequent_backend.election_event SET status = $1 WHERE id = $2",
        &[
            &serde_json::to_value(ElectionEventStatus::default()).unwrap(),
            &world.event,
        ],
    )
    .await;
    let session_a = world.session(&tx, world.p1, &[world.a], true).await;
    let session_b = world.session(&tx, world.p1, &[world.b], true).await;
    tx.commit().await.unwrap();

    let observer = pool.get().await.unwrap();
    let mut client_a = pool.get().await.unwrap();
    let mut client_b = pool.get().await.unwrap();
    let pid_a = backend_pid(&client_a).await;
    let pid_b = backend_pid(&client_b).await;
    // If the two wait for each other, `a` is the one PostgreSQL stops, at
    // its event status update.
    client_b
        .batch_execute("SET deadlock_timeout = '1min'")
        .await
        .unwrap();

    let (written_a, results_a) = oneshot::channel();
    let (start_a, started_a) = oneshot::channel::<()>();
    let tally_a = tokio::spawn(async move {
        let tx = client_a.transaction().await.unwrap();
        let (results, _) = world.results(&tx, world.p1, "hash-a").await;
        written_a.send(()).unwrap();
        started_a.await.unwrap();
        let completion = world.complete(&tx, session_a, results, world.p1).await;
        if completion.is_ok() {
            tx.commit().await.unwrap();
        }
        completion
    });
    tokio::time::timeout(WAIT, results_a)
        .await
        .unwrap()
        .unwrap();

    let (completed_b, mut completion_b) = oneshot::channel();
    let (commit_b, committed_b) = oneshot::channel::<()>();
    let tally_b = tokio::spawn(async move {
        let tx = client_b.transaction().await.unwrap();
        let (results, _) = world.results(&tx, world.p1, "hash-b").await;
        let completion = world.complete(&tx, session_b, results, world.p1).await;
        let _ = completed_b.send(());
        committed_b.await.unwrap();
        if completion.is_ok() {
            tx.commit().await.unwrap();
        }
        completion
    });
    tokio::time::timeout(WAIT, async {
        tokio::select! {
            completed = &mut completion_b => completed.unwrap(),
            () = until_waiting(&observer, pid_b, &tally_b) => {}
        }
    })
    .await
    .expect("`b` must complete, or wait for `a`'s results");

    start_a.send(()).unwrap();
    tokio::time::timeout(WAIT, until_waiting(&observer, pid_a, &tally_a))
        .await
        .expect("`a` must wait for `b`'s lock on the event");
    commit_b.send(()).unwrap();
    let outcome_a = tokio::time::timeout(WAIT, tally_a).await.unwrap().unwrap();
    let outcome_b = tokio::time::timeout(WAIT, tally_b).await.unwrap().unwrap();
    outcome_b.expect("`b` completes");
    outcome_a.expect("`a` completes after `b`");

    let tx = setup.transaction().await.unwrap();
    let mut rows: Vec<(Option<Uuid>, Uuid, Option<String>)> =
        list_election_initializations(&tx, world.tenant, world.event)
            .await
            .unwrap()
            .into_iter()
            .map(|row| (row.area_id, row.tally_session_id, row.report_hash))
            .collect();
    rows.sort();
    let mut expected = vec![
        (Some(world.a), session_a, Some("hash-a".to_string())),
        (Some(world.b), session_b, Some("hash-b".to_string())),
    ];
    expected.sort();
    assert_eq!(rows, expected);
    assert!(world.initialized(&tx, world.p1).await);
}

/// A tally's event status update that PostgreSQL stops as a deadlock fails
/// with the server's SQLSTATE, detail, hint and context, the message the
/// tally session logs: they tell what the tally waited for.
#[tokio::test]
async fn a_deadlocked_event_status_update_keeps_the_postgres_details() {
    let pool = schema::pool().await;
    let mut setup = pool.get().await.unwrap();
    let tx = setup.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    let status = serde_json::to_value(ElectionEventStatus::default()).unwrap();
    execute(
        &tx,
        "UPDATE sequent_backend.election_event SET status = $1 WHERE id = $2",
        &[&status, &world.event],
    )
    .await;
    tx.commit().await.unwrap();

    let observer = pool.get().await.unwrap();
    let mut tally = pool.get().await.unwrap();
    let mut other = pool.get().await.unwrap();
    let pid_other = backend_pid(&other).await;
    other
        .batch_execute("SET deadlock_timeout = '1min'")
        .await
        .unwrap();
    let tally = tally.transaction().await.unwrap();
    tally
        .query_one(
            "SELECT id FROM sequent_backend.election WHERE id = $1 FOR KEY SHARE",
            &[&world.p1],
        )
        .await
        .unwrap();
    let (locked, event_locked) = oneshot::channel();
    let other = tokio::spawn(async move {
        let tx = other.transaction().await.unwrap();
        tx.query_one(
            "SELECT id FROM sequent_backend.election_event WHERE id = $1 FOR NO KEY UPDATE",
            &[&world.event],
        )
        .await
        .unwrap();
        locked.send(()).unwrap();
        tx.query_one(
            "SELECT id FROM sequent_backend.election WHERE id = $1 FOR UPDATE",
            &[&world.p1],
        )
        .await
        .map(|_| ())
    });
    tokio::time::timeout(WAIT, event_locked)
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(WAIT, until_waiting(&observer, pid_other, &other))
        .await
        .expect("the other transaction must wait for the tally's results");

    let error: Error = update_election_event_status(
        &tally,
        &world.tenant.to_string(),
        &world.event.to_string(),
        status,
    )
    .await
    .unwrap_err()
    .into();
    let message = error.full_message();
    assert!(
        message.starts_with(
            "Error running the update_election_event_status query: \
             ERROR 40P01: deadlock detected\nDETAIL: Process "
        ),
        "{message}"
    );
    assert!(
        message.contains("\nHINT: See server log for query details."),
        "{message}"
    );
    assert!(
        message.contains("\nCONTEXT: while locking tuple ")
            && message.ends_with(" in relation \"election_event\""),
        "{message}"
    );
    tokio::time::timeout(WAIT, other)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

/// A tally completing while a change of the event's status is uncommitted,
/// here the publication of its ballots, waits for it, then writes back the
/// changed status. Reading the status before locking the event wrote back
/// the one from before the change.
#[tokio::test]
async fn a_tally_writes_back_the_event_status_a_change_committed_while_it_waited() {
    let pool = schema::pool().await;
    let mut setup = pool.get().await.unwrap();
    let tx = setup.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    execute(
        &tx,
        "UPDATE sequent_backend.election_event SET status = $1 WHERE id = $2",
        &[
            &serde_json::to_value(ElectionEventStatus::default()).unwrap(),
            &world.event,
        ],
    )
    .await;
    tx.commit().await.unwrap();

    let observer = pool.get().await.unwrap();
    let mut publisher = pool.get().await.unwrap();
    let mut tally = pool.get().await.unwrap();
    let pid_tally = backend_pid(&tally).await;
    let publication = publisher.transaction().await.unwrap();
    update_election_event_status(
        &publication,
        &world.tenant.to_string(),
        &world.event.to_string(),
        serde_json::to_value(ElectionEventStatus {
            is_published: Some(true),
            ..ElectionEventStatus::default()
        })
        .unwrap(),
    )
    .await
    .unwrap();

    let refresh = tokio::spawn(async move {
        let tx = tally.transaction().await.unwrap();
        let refreshed = PgTallyExecution { transaction: &tx }
            .refresh_event_status(&ExecutionScope {
                tenant_id: world.tenant.to_string(),
                election_event_id: world.event.to_string(),
                tally_session_id: Uuid::new_v4().to_string(),
            })
            .await;
        if refreshed.is_ok() {
            tx.commit().await.unwrap();
        }
        refreshed
    });
    tokio::time::timeout(WAIT, until_waiting(&observer, pid_tally, &refresh))
        .await
        .expect("the tally must wait for the publication");
    publication.commit().await.unwrap();
    tokio::time::timeout(WAIT, refresh)
        .await
        .unwrap()
        .unwrap()
        .expect("the tally refreshes the event's status");

    let tx = setup.transaction().await.unwrap();
    let event = get_election_event_by_id(&tx, &world.tenant.to_string(), &world.event.to_string())
        .await
        .unwrap();
    assert_eq!(
        get_election_event_status(event.status)
            .unwrap()
            .is_published,
        Some(true)
    );
}

#[tokio::test]
async fn a_rerun_of_a_report_records_nothing_twice() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    world.store(&tx, session, world.p1).await;
    world.store(&tx, session, world.p1).await;
    assert_eq!(
        list_election_initializations(&tx, world.tenant, world.event)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn a_report_without_results_never_marks_initialization_complete() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    tx.execute(
        "DELETE FROM sequent_backend.results_election WHERE election_id = $1",
        &[&world.p1],
    )
    .await
    .unwrap();
    let error = store_initialization(
        &tx,
        &world.tenant.to_string(),
        &world.event.to_string(),
        &session.to_string(),
        &world.p1.to_string(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("missing its hash or document"));
    let rows = list_election_initializations(&tx, world.tenant, world.event)
        .await
        .unwrap();
    assert!(rows.is_empty());
    assert!(!world.initialized(&tx, world.p1).await);
}

/// A report held for its signatures has no document until its signed PDF
/// is released: its tally completes and the Post waits, uninitialized.
#[tokio::test]
async fn a_report_held_for_its_signatures_leaves_the_post_waiting_without_failing() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    world.hold(&tx, session, world.p1).await;
    world.store(&tx, session, world.p1).await;
    assert!(
        list_election_initializations(&tx, world.tenant, world.event)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!world.initialized(&tx, world.p1).await);
}

/// Its release records what the tally left waiting: each country with the
/// report's hash and the signed PDF, and the Post's flag, once.
#[tokio::test]
async fn the_released_signed_report_initializes_the_post_it_left_waiting() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    let results = world.hold(&tx, session, world.p1).await;
    world.store(&tx, session, world.p1).await;
    world
        .set_status(&tx, session, TallyExecutionStatus::SUCCESS)
        .await;
    let signed = Uuid::new_v4();
    set_result_pdf(
        &tx,
        world.tenant,
        world.event,
        results,
        world.p1,
        None,
        signed,
    )
    .await
    .unwrap();

    let record = record_released_initialization(&tx, world.tenant, world.event, results, world.p1)
        .await
        .unwrap();

    let Some(InitializationRecord::Recorded(rows)) = record else {
        panic!("the released report recorded nothing: {record:?}");
    };
    let mut areas: Vec<Option<Uuid>> = rows.iter().map(|row| row.area_id).collect();
    areas.sort();
    let mut expected = vec![Some(world.a), Some(world.b)];
    expected.sort();
    assert_eq!(areas, expected);
    for row in &rows {
        assert_eq!(row.tally_session_id, session);
        assert_eq!(row.results_event_id, Some(results));
        assert_eq!(row.report_hash.as_deref(), Some("hash-1"));
        assert_eq!(row.document_id, Some(signed));
    }
    assert!(world.initialized(&tx, world.p1).await);
    record_released_initialization(&tx, world.tenant, world.event, results, world.p1)
        .await
        .unwrap();
    assert_eq!(
        list_election_initializations(&tx, world.tenant, world.event)
            .await
            .unwrap()
            .len(),
        2
    );
}

/// The released report of a tally that is no initialization report, even
/// one with the Post's hash and PDF, initializes nothing.
#[tokio::test]
async fn a_released_report_of_other_results_initializes_nothing() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    let results = world.hold(&tx, session, world.p1).await;
    world
        .set_status(&tx, session, TallyExecutionStatus::SUCCESS)
        .await;
    execute(
        &tx,
        "UPDATE sequent_backend.tally_session SET tally_type = 'ELECTORAL_RESULTS'
         WHERE id = $1",
        &[&session],
    )
    .await;
    set_result_pdf(
        &tx,
        world.tenant,
        world.event,
        results,
        world.p1,
        None,
        Uuid::new_v4(),
    )
    .await
    .unwrap();

    for results in [results, Uuid::new_v4()] {
        assert_eq!(
            record_released_initialization(&tx, world.tenant, world.event, results, world.p1)
                .await
                .unwrap(),
            None
        );
    }
    assert!(
        list_election_initializations(&tx, world.tenant, world.event)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!world.initialized(&tx, world.p1).await);
}

/// Only the newest results of a completed tally prove its initialization: a
/// report released while a recount runs, or one the recount superseded,
/// initializes nothing, and the recount's own released report does.
#[tokio::test]
async fn only_the_released_report_of_the_completed_tally_initializes_the_post() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    let first = world.hold(&tx, session, world.p1).await;
    world.store(&tx, session, world.p1).await;
    world
        .set_status(&tx, session, TallyExecutionStatus::SUCCESS)
        .await;
    set_result_pdf(
        &tx,
        world.tenant,
        world.event,
        first,
        world.p1,
        None,
        Uuid::new_v4(),
    )
    .await
    .unwrap();
    world.execution(&tx, session, None).await;
    world
        .set_status(&tx, session, TallyExecutionStatus::IN_PROGRESS)
        .await;
    assert_eq!(
        record_released_initialization(&tx, world.tenant, world.event, first, world.p1)
            .await
            .unwrap(),
        None
    );

    world.run(&tx, session, world.p1, "hash-2").await;
    let second = world.hold(&tx, session, world.p1).await;
    world.store(&tx, session, world.p1).await;
    world
        .set_status(&tx, session, TallyExecutionStatus::SUCCESS)
        .await;
    assert_eq!(
        record_released_initialization(&tx, world.tenant, world.event, first, world.p1)
            .await
            .unwrap(),
        None
    );
    assert!(
        list_election_initializations(&tx, world.tenant, world.event)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!world.initialized(&tx, world.p1).await);

    let signed = Uuid::new_v4();
    set_result_pdf(
        &tx,
        world.tenant,
        world.event,
        second,
        world.p1,
        None,
        signed,
    )
    .await
    .unwrap();
    let record = record_released_initialization(&tx, world.tenant, world.event, second, world.p1)
        .await
        .unwrap();
    let Some(InitializationRecord::Recorded(rows)) = record else {
        panic!("the recount's released report recorded nothing: {record:?}");
    };
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.results_event_id, Some(second));
        assert_eq!(row.report_hash.as_deref(), Some("hash-2"));
        assert_eq!(row.document_id, Some(signed));
    }
    assert!(world.initialized(&tx, world.p1).await);
}

/// The entries go through the signing log outbox once each, after the
/// tally's commit.
#[tokio::test]
async fn each_country_is_staged_once_in_the_electoral_log_outbox() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post-and-country").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a], true, "hash-a")
        .await;
    world.store(&tx, session, world.p1).await;
    tx.commit().await.unwrap();

    let mut client = pool.get().await.unwrap();
    assert_eq!(
        stage_initialization_log(&mut client, world.tenant, world.event)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        stage_initialization_log(&mut client, world.tenant, world.event)
            .await
            .unwrap(),
        0
    );
    let initialization: Uuid = client
        .query_one(
            "SELECT id FROM sequent_backend.election_initialization WHERE election_event_id = $1",
            &[&world.event],
        )
        .await
        .unwrap()
        .get(0);
    let rows = client
        .query(
            "SELECT election_id, area_id, body->>'description', step_id
             FROM sequent_backend.signing_log_outbox
             WHERE election_event_id = $1 AND statement_kind = 'ElectionInitialized'",
            &[&world.event],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 2, "one USER and one SYSTEM entry");
    for row in &rows {
        assert_eq!(row.get::<_, Option<Uuid>>(0), Some(world.p1));
        assert_eq!(row.get::<_, Option<Uuid>>(1), Some(world.a));
        assert_eq!(row.get::<_, Uuid>(3), initialization);
        let description: String = row.get(2);
        assert!(
            description.starts_with("Initialized Post Dubai PCG, country United Arab Emirates at "),
            "{description}"
        );
        assert!(description.ends_with("with initialization report hash hash-a."));
    }
}

/// A scheduled opening row of `post` (`None`: event-wide) at `date`.
async fn scheduled(
    tx: &Transaction<'_>,
    world: &World,
    processor: &str,
    post: Option<Uuid>,
    date: &str,
) -> sequent_core::types::scheduled_event::ScheduledEvent {
    let id = Uuid::new_v4();
    execute(
        tx,
        "INSERT INTO sequent_backend.scheduled_event
             (id, tenant_id, election_event_id, event_processor, cron_config, event_payload)
         VALUES ($1, $2, $3, $4, $5, $6)",
        &[
            &id,
            &world.tenant,
            &world.event,
            &processor,
            &json!({ "scheduled_date": date }),
            &json!({ "election_id": post }),
        ],
    )
    .await;
    find(tx, world, id).await
}

async fn find(
    tx: &Transaction<'_>,
    world: &World,
    id: Uuid,
) -> sequent_core::types::scheduled_event::ScheduledEvent {
    windmill::postgres::scheduled_event::find_scheduled_event_by_id(
        tx,
        Some(world.tenant.to_string()),
        Some(world.event.to_string()),
        &id.to_string(),
    )
    .await
    .unwrap()
    .unwrap()
}

async fn opening_log(tx: &Transaction<'_>, world: &World) -> Vec<String> {
    tx.query(
        "SELECT body->>'description' FROM sequent_backend.signing_log_outbox
         WHERE election_event_id = $1 AND statement_kind = 'SigningActionExecuted'
           AND event_type = 'SYSTEM'
         ORDER BY id",
        &[&world.event],
    )
    .await
    .unwrap()
    .into_iter()
    .map(|row| row.get(0))
    .collect()
}

async fn post(
    tx: &Transaction<'_>,
    world: &World,
    id: Uuid,
) -> sequent_core::types::hasura::core::Election {
    windmill::postgres::election::get_election_by_id(
        tx,
        &world.tenant.to_string(),
        &world.event.to_string(),
        &id.to_string(),
    )
    .await
    .unwrap()
    .unwrap()
}

#[tokio::test]
async fn a_scheduled_opening_waits_for_the_countries_and_logs_it_once() {
    use windmill::services::initialization_schedule::{
        scheduled_post_opening, ScheduledPostOpening,
    };
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "post-and-country").await;
    let (session, _) = world
        .report(&tx, world.p1, &[world.a], true, "hash-a")
        .await;
    world.store(&tx, session, world.p1).await;
    // Initialized as a Post only once Oman is: mark the flag to test the scope.
    tx.execute(
        "UPDATE sequent_backend.election SET initialization_report_generated = true WHERE id = $1",
        &[&world.p1],
    )
    .await
    .unwrap();
    let start = scheduled(
        &tx,
        &world,
        "START_VOTING_PERIOD",
        Some(world.p1),
        "2028-04-08T20:00:00Z",
    )
    .await;
    let opening = |start| {
        let (tx, world) = (&tx, &world);
        async move {
            let election = post(tx, world, world.p1).await;
            let start = find(tx, world, start).await;
            scheduled_post_opening(
                tx,
                &world.tenant.to_string(),
                &world.event.to_string(),
                &election,
                &start,
            )
            .await
            .unwrap()
        }
    };
    let start_id = Uuid::parse_str(&start.id).unwrap();
    assert_eq!(opening(start_id).await, ScheduledPostOpening::Wait);
    assert_eq!(opening(start_id).await, ScheduledPostOpening::Wait);
    let log = opening_log(&tx, &world).await;
    assert_eq!(log.len(), 1, "logged once: {log:?}");
    assert!(log[0].starts_with("Scheduled opening of Post Dubai PCG waits for its initialization:"));
    assert!(log[0].contains("Not initialized yet: Oman."), "{}", log[0]);

    let (session, _) = world
        .report(&tx, world.p1, &[world.b], true, "hash-b")
        .await;
    world.store(&tx, session, world.p1).await;
    assert_eq!(opening(start_id).await, ScheduledPostOpening::Open);

    // After the Post's close, the opening doesn't run.
    scheduled(
        &tx,
        &world,
        "END_VOTING_PERIOD",
        None,
        "2000-01-01T00:00:00Z",
    )
    .await;
    assert_eq!(opening(start_id).await, ScheduledPostOpening::AfterClose);
    let log = opening_log(&tx, &world).await;
    assert_eq!(log.len(), 2);
    assert_eq!(
        log[1],
        "Scheduled opening of Post Dubai PCG not run: its voting period closed at 2000-01-01T00:00:00+00:00."
    );
}

#[tokio::test]
async fn an_event_wide_opening_keeps_waiting_for_the_posts_that_cant_open() {
    use sequent_core::ballot::VotingStatusChannel;
    use windmill::services::initialization_schedule::open_event_on_schedule;
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let world = World::new(&tx, "event").await;
    tx.execute(
        "UPDATE sequent_backend.election SET voting_channels = '{\"online\": true}'
         WHERE election_event_id = $1",
        &[&world.event],
    )
    .await
    .unwrap();
    let (session, _) = world
        .report(&tx, world.p1, &[world.a, world.b], false, "hash-1")
        .await;
    world.store(&tx, session, world.p1).await;
    let start = scheduled(
        &tx,
        &world,
        "START_VOTING_PERIOD",
        None,
        "2028-04-08T20:00:00Z",
    )
    .await;
    let id = Uuid::parse_str(&start.id).unwrap();
    let run = || {
        let (tx, world) = (&tx, &world);
        async move {
            let start = find(tx, world, id).await;
            open_event_on_schedule(
                tx,
                &world.tenant.to_string(),
                &world.event.to_string(),
                &start,
                &Some(vec![VotingStatusChannel::ONLINE]),
                &std::collections::HashSet::new(),
            )
            .await
            .unwrap()
        }
    };
    // Neither Post opens: p2 isn't initialized, so p1 waits for it.
    assert!(!run().await);
    assert!(!run().await);
    let log = opening_log(&tx, &world).await;
    assert_eq!(log.len(), 2, "one per Post, once: {log:?}");
    assert!(log
        .iter()
        .any(|entry| entry.contains("Post Dubai PCG waits")
            && entry.contains("Not initialized yet: Madrid.")));
    assert!(log.iter().any(|entry| entry.contains("Post Madrid waits")));
    let pending =
        find(&tx, &world, id).await.annotations.unwrap()["initialization_pending"].clone();
    let mut pending: Vec<String> = serde_json::from_value(pending).unwrap();
    pending.sort();
    let mut expected = vec![world.p1.to_string(), world.p2.to_string()];
    expected.sort();
    assert_eq!(pending, expected);

    // Once the event-wide close has passed, the opening stops and says so.
    scheduled(
        &tx,
        &world,
        "END_VOTING_PERIOD",
        None,
        "2000-01-01T00:00:00Z",
    )
    .await;
    assert!(run().await);
    let log = opening_log(&tx, &world).await;
    assert_eq!(log.len(), 4);
    assert!(log[2..]
        .iter()
        .all(|entry| entry.contains("not run: its voting period closed")));
}

#[tokio::test]
async fn published_country_requirements_survive_live_loosening_and_are_per_target() {
    use sequent_core::ballot::InitializationScope;
    use sequent_core::types::scheduled_outcome::LifecycleSnapshot;
    use windmill::services::scheduled_outcome::write_publication_snapshot;
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post").await;
    execute(&tx, "UPDATE sequent_backend.election SET initialization_report_generated = true WHERE election_event_id = $1", &[&w.event]).await;
    let mut signed = LifecycleSnapshot::default();
    signed.policies.initialization_scope = InitializationScope::POST_AND_COUNTRY;
    signed.initialization_countries = Some(
        [
            (w.p1.to_string(), vec![w.a.to_string(), w.b.to_string()]),
            (w.p2.to_string(), vec![w.c.to_string()]),
        ]
        .into_iter()
        .collect(),
    );
    write_publication_snapshot(&tx, w.tenant, w.event, Uuid::new_v4(), None, None, &signed)
        .await
        .unwrap();
    let event = get_election_event_by_id(&tx, &w.tenant.to_string(), &w.event.to_string())
        .await
        .unwrap();
    let elections = get_elections(&tx, &w.tenant.to_string(), &w.event.to_string())
        .await
        .unwrap();
    let blocked = initialization_refusals(&tx, &event, &elections)
        .await
        .unwrap();
    assert!(matches!(
        blocked.get(&w.p1.to_string()),
        Some(TransitionRefusal::CountriesNotInitialized { .. })
    ));
    assert!(blocked.contains_key(&w.p2.to_string()));
    write_publication_snapshot(
        &tx,
        w.tenant,
        w.event,
        Uuid::new_v4(),
        Some(w.p1),
        None,
        &LifecycleSnapshot::default(),
    )
    .await
    .unwrap();
    let blocked = initialization_refusals(&tx, &event, &elections)
        .await
        .unwrap();
    assert!(!blocked.contains_key(&w.p1.to_string()));
    assert!(blocked.contains_key(&w.p2.to_string()));
}

#[tokio::test]
async fn initialization_completion_changes_waiting_prediction_once() {
    use sequent_core::types::scheduled_outcome::ScheduledOutcomeKind;
    use windmill::services::scheduled_outcome::{recompute_predictions, scheduled_outcomes};
    use windmill::services::signing::log::Actor;
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post-and-country").await;
    let start = scheduled(
        &tx,
        &w,
        "START_VOTING_PERIOD",
        Some(w.p1),
        "2099-04-09T00:00:00Z",
    )
    .await;
    let actor = Actor {
        user_id: "operator".into(),
        username: "operator".into(),
    };
    recompute_predictions(&tx, &w.tenant.to_string(), &w.event.to_string(), &actor)
        .await
        .unwrap();
    let predicted = scheduled_outcomes(&tx, w.tenant, w.event).await.unwrap();
    assert_eq!(
        predicted
            .iter()
            .find(|row| row.scheduled_event_id == start.id)
            .unwrap()
            .explanation
            .outcome,
        ScheduledOutcomeKind::WaitingForInitialization
    );
    let (session, _) = w
        .report(&tx, w.p1, &[w.a, w.b], false, "complete-hash")
        .await;
    store_initialization(
        &tx,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &session.to_string(),
        &w.p1.to_string(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    stage_initialization_log(&mut client, w.tenant, w.event)
        .await
        .unwrap();
    let tx = client.transaction().await.unwrap();
    let predicted = scheduled_outcomes(&tx, w.tenant, w.event).await.unwrap();
    assert_eq!(
        predicted
            .iter()
            .find(|row| row.scheduled_event_id == start.id)
            .unwrap()
            .explanation
            .outcome,
        ScheduledOutcomeKind::Runs
    );
    let count: i64 = tx.query_one("SELECT count(*) FROM sequent_backend.signing_log_outbox WHERE election_event_id = $1 AND statement_kind = 'ScheduledOutcomeChanged'", &[&w.event]).await.unwrap().get(0);
    assert_eq!(count, 4); // creation USER/SYSTEM, then completion USER/SYSTEM
    let fired: i64 = tx
        .query_one(
            "SELECT count(*) FROM sequent_backend.lifecycle_fired WHERE election_event_id = $1",
            &[&w.event],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(fired, 0);
    tx.commit().await.unwrap();
    stage_initialization_log(&mut client, w.tenant, w.event)
        .await
        .unwrap();
    let after: i64 = client.query_one("SELECT count(*) FROM sequent_backend.signing_log_outbox WHERE election_event_id = $1 AND statement_kind = 'ScheduledOutcomeChanged'", &[&w.event]).await.unwrap().get(0);
    assert_eq!(after, count);
}

#[tokio::test]
async fn changing_a_live_report_policy_cannot_skip_the_published_report_requirement() {
    use sequent_core::ballot::EInitializeReportPolicy;
    use windmill::services::scheduled_outcome::{lifecycle_snapshot, write_publication_snapshot};
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post").await;
    let required = lifecycle_snapshot(&tx, w.tenant, w.event, Some(w.p1))
        .await
        .unwrap();
    assert_eq!(
        required
            .initialization_report_policies
            .get(&w.p1.to_string()),
        Some(&EInitializeReportPolicy::REQUIRED)
    );
    write_publication_snapshot(
        &tx,
        w.tenant,
        w.event,
        Uuid::new_v4(),
        Some(w.p1),
        None,
        &required,
    )
    .await
    .unwrap();
    tx.execute("UPDATE sequent_backend.election SET presentation = jsonb_set(presentation, '{initialization_report_policy}', '\"not-required\"') WHERE id = $1", &[&w.p1]).await.unwrap();
    let event = get_election_event_by_id(&tx, &w.tenant.to_string(), &w.event.to_string())
        .await
        .unwrap();
    let elections = get_elections(&tx, &w.tenant.to_string(), &w.event.to_string())
        .await
        .unwrap();
    let refusals = initialization_refusals(&tx, &event, &elections)
        .await
        .unwrap();
    assert!(matches!(
        refusals.get(&w.p1.to_string()),
        Some(TransitionRefusal::InitializationReportRequired)
    ));
    let replacement = lifecycle_snapshot(&tx, w.tenant, w.event, Some(w.p1))
        .await
        .unwrap();
    write_publication_snapshot(
        &tx,
        w.tenant,
        w.event,
        Uuid::new_v4(),
        Some(w.p1),
        None,
        &replacement,
    )
    .await
    .unwrap();
    let refusals = initialization_refusals(&tx, &event, &elections)
        .await
        .unwrap();
    assert!(!refusals.contains_key(&w.p1.to_string()));
}

#[tokio::test]
async fn missing_initialization_artifacts_never_create_evidence_or_open_the_gate() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post").await;
    let (session, _) = w.report(&tx, w.p1, &[w.a, w.b], false, "report-hash").await;
    tx.execute(
        "UPDATE sequent_backend.results_election SET documents = NULL WHERE election_id = $1",
        &[&w.p1],
    )
    .await
    .unwrap();
    let error = store_initialization(
        &tx,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &session.to_string(),
        &w.p1.to_string(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("missing its hash or document"));
    assert!(!post(&tx, &w, w.p1)
        .await
        .initialization_report_generated
        .unwrap_or(false));
    assert!(list_election_initializations(&tx, w.tenant, w.event)
        .await
        .unwrap()
        .is_empty());
    let event = get_election_event_by_id(&tx, &w.tenant.to_string(), &w.event.to_string())
        .await
        .unwrap();
    let elections = get_elections(&tx, &w.tenant.to_string(), &w.event.to_string())
        .await
        .unwrap();
    let refusal = initialization_refusals(&tx, &event, &elections)
        .await
        .unwrap();
    assert!(matches!(
        refusal.get(&w.p1.to_string()),
        Some(TransitionRefusal::InitializationReportRequired)
    ));
}

#[tokio::test]
async fn batch_preview_preserves_dispatch_identity_and_stopped_rearming() {
    use sequent_core::types::scheduled_event::{generate_manage_date_task_name, EventProcessors};
    use windmill::services::scheduled_outcome::{preview_changes, EventState, PendingChange};
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post").await;
    let dummy = scheduled(
        &tx,
        &w,
        "START_VOTING_PERIOD",
        Some(w.p1),
        "2099-01-01T00:00:00Z",
    )
    .await;
    tx.execute(
        "UPDATE sequent_backend.scheduled_event SET task_id='dummy' WHERE id=$1",
        &[&Uuid::parse_str(&dummy.id).unwrap()],
    )
    .await
    .unwrap();
    let global = scheduled(&tx, &w, "START_VOTING_PERIOD", None, "2099-01-01T00:00:00Z").await;
    let state = EventState::read(&tx, w.tenant, w.event).await.unwrap();
    let global_transition = windmill::services::scheduled_outcome::transition_of(
        &global.id,
        "START_VOTING_PERIOD",
        Some(&json!({"scheduled_date":"2099-01-01T00:00:00Z"})),
        None,
    )
    .unwrap();
    let global_row = windmill::services::scheduled_outcome::ScheduledRow {
        transition: global_transition,
        annotations: json!({}),
        written_now: false,
    };
    assert!(state.posts_of(&global_row).contains(&w.p1));
    let changes = [PendingChange::ScheduledEvent {
        id: Some("preview-new".into()),
        event_processor: "START_VOTING_PERIOD".into(),
        cron_config: Some(json!({"scheduled_date":"2099-01-02T00:00:00Z"})),
        event_payload: None,
    }];
    let (after, _, _) =
        windmill::services::scheduled_outcome::apply_change(&state, &state.live_rows, &changes[0]);
    assert!(
        after.posts_of(&global_row).contains(&w.p1),
        "An unrelated preview cannot promote a dummy task to ownership: own_rows={:?}, metadata={:?}, live_rows={:?}", after.own_rows, after.live_row_metadata, after.live_rows
    );
    let preview = preview_changes(&tx, w.tenant, w.event, &changes)
        .await
        .unwrap();
    assert!(!preview
        .iter()
        .any(|change| change.scheduled_event_id == global.id && change.election_id == Some(w.p1)));
    let task = generate_manage_date_task_name(
        &w.tenant.to_string(),
        &w.event.to_string(),
        Some(&w.p1.to_string()),
        &EventProcessors::START_VOTING_PERIOD,
    );
    tx.execute(
        "UPDATE sequent_backend.scheduled_event SET task_id=$2, stopped_at=NOW() WHERE id=$1",
        &[&Uuid::parse_str(&dummy.id).unwrap(), &task],
    )
    .await
    .unwrap();
    for (date, expected) in [
        ("2000-01-01T00:00:00Z", false),
        ("2099-01-03T00:00:00Z", true),
    ] {
        let edit = PendingChange::ScheduledEvent {
            id: Some(dummy.id.clone()),
            event_processor: "START_VOTING_PERIOD".into(),
            cron_config: Some(json!({"scheduled_date":date})),
            event_payload: Some(json!({"election_id":w.p1})),
        };
        let preview = preview_changes(&tx, w.tenant, w.event, &[edit])
            .await
            .unwrap();
        assert_eq!(
            preview
                .iter()
                .any(|change| change.scheduled_event_id == dummy.id),
            expected
        );
    }
}

#[tokio::test]
async fn late_initialization_cannot_escape_a_common_close_via_dummy_or_kiosk_rows() {
    use sequent_core::types::scheduled_event::{generate_manage_date_task_name, EventProcessors};
    use windmill::services::initialization_schedule::{
        scheduled_post_opening, ScheduledPostOpening,
    };
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post").await;
    tx.execute(
        "UPDATE sequent_backend.election SET initialization_report_generated=true WHERE id=$1",
        &[&w.p1],
    )
    .await
    .unwrap();
    let start = scheduled(
        &tx,
        &w,
        "START_VOTING_PERIOD",
        Some(w.p1),
        "2000-01-01T00:00:00Z",
    )
    .await;
    let common = scheduled(&tx, &w, "END_VOTING_PERIOD", None, "2000-01-02T00:00:00Z").await;
    tx.execute(
        "UPDATE sequent_backend.scheduled_event SET stopped_at=NOW() WHERE id=$1",
        &[&Uuid::parse_str(&common.id).unwrap()],
    )
    .await
    .unwrap();
    let own = scheduled(
        &tx,
        &w,
        "END_VOTING_PERIOD",
        Some(w.p1),
        "2099-01-01T00:00:00Z",
    )
    .await;
    let expected_task = generate_manage_date_task_name(
        &w.tenant.to_string(),
        &w.event.to_string(),
        Some(&w.p1.to_string()),
        &EventProcessors::END_VOTING_PERIOD,
    );
    for (task, channels) in [
        ("dummy".to_owned(), json!(["ONLINE"])),
        (expected_task, json!(["KIOSK"])),
    ] {
        tx.execute("UPDATE sequent_backend.scheduled_event SET task_id=$2, event_payload=event_payload || jsonb_build_object('voting_channels',$3::jsonb) WHERE id=$1", &[&Uuid::parse_str(&own.id).unwrap(), &task, &channels]).await.unwrap();
        let election = post(&tx, &w, w.p1).await;
        assert_eq!(
            scheduled_post_opening(
                &tx,
                &w.tenant.to_string(),
                &w.event.to_string(),
                &election,
                &start
            )
            .await
            .unwrap(),
            ScheduledPostOpening::AfterClose
        );
    }
}

#[tokio::test]
async fn invalid_initialization_topology_cannot_block_closing() {
    use sequent_core::types::scheduled_outcome::ScheduledOutcomeKind;
    use windmill::services::scheduled_outcome::{fire_time_state, EventState};
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post").await;
    tx.execute(
        "UPDATE sequent_backend.area SET parent_id=id WHERE id=$1",
        &[&w.a],
    )
    .await
    .unwrap();
    let error = EventState::read(&tx, w.tenant, w.event).await.unwrap_err();
    assert!(format!("{error:#}").contains("Loop detected"));
    let close = scheduled(
        &tx,
        &w,
        "END_VOTING_PERIOD",
        Some(w.p1),
        "2000-01-01T00:00:00Z",
    )
    .await;
    let (state, row) = fire_time_state(&tx, w.tenant, w.event, &close.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        state
            .explain(
                &row,
                Some(w.p1),
                windmill::services::scheduled_outcome::Moment::FireTime
            )
            .outcome,
        ScheduledOutcomeKind::Runs
    );
    assert!(EventState::read_for_closes(&tx, w.tenant, w.event)
        .await
        .is_ok());
}

#[tokio::test]
async fn retained_countries_survive_link_removal_and_incomplete_whole_post_reports() {
    use windmill::services::scheduled_outcome::{write_publication_snapshot, EventState};
    for evidence in ["complete", "legacy", "missing-post"] {
        let mut client = schema::pool().await.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let w = World::new(&tx, "post-and-country").await;
        execute(&tx, "UPDATE sequent_backend.ballot_publication SET is_generated = true, election_ids = $3 WHERE tenant_id = $1 AND id = $2", &[&w.tenant, &w.event, &vec![w.p1, w.p2]]).await;
        let mut value = serde_json::to_value(
            sequent_core::types::scheduled_outcome::LifecycleSnapshot::default(),
        )
        .unwrap();
        value["policies"]["initialization_scope"] = json!("post-and-country");
        match evidence {
            "complete" => {
                value["initialization_countries"] =
                    json!({ w.p1.to_string(): [w.a, w.b], w.p2.to_string(): [w.c] })
            }
            "missing-post" => {
                value["initialization_countries"] = json!({ w.p2.to_string(): [w.c] })
            }
            _ => {}
        }
        let snapshot = serde_json::from_value(value).unwrap();
        write_publication_snapshot(&tx, w.tenant, w.event, w.event, None, None, &snapshot)
            .await
            .unwrap();
        let (first, _) = w.report(&tx, w.p1, &[w.a], true, "first-a").await;
        w.store(&tx, first, w.p1).await;
        tx.execute(
            "SELECT set_config('sequent.trusted_write', 'off', true)",
            &[],
        )
        .await
        .unwrap();
        execute(
            &tx,
            "DELETE FROM sequent_backend.area_contest WHERE tenant_id = $1 AND area_id = $2",
            &[&w.tenant, &w.b],
        )
        .await;
        let (second, _) = w
            .report(&tx, w.p1, &[w.a], false, "whole-post-without-b")
            .await;
        w.store(&tx, second, w.p1).await;
        assert!(
            !w.initialized(&tx, w.p1).await,
            "a report omitting retained B cannot initialize the Post"
        );
        let state = EventState::read(&tx, w.tenant, w.event).await.unwrap();
        assert!(state.initialization.posts[&w.p1.to_string()]
            .areas
            .contains(&w.b.to_string()));
        assert_eq!(
            state.initialization.posts[&w.p2.to_string()].areas,
            [w.c.to_string()].into_iter().collect()
        );
        assert!(state.initialization_refusal_at(w.p1).is_some());
        let (last, _) = w.report(&tx, w.p1, &[w.b], true, "retained-b").await;
        w.store(&tx, last, w.p1).await;
        assert!(w.initialized(&tx, w.p1).await);
        let state = EventState::read(&tx, w.tenant, w.event).await.unwrap();
        assert!(state.initialization_refusal_at(w.p1).is_none());
        // A newer published target snapshot can remove B; the other Post retains C.
        let mut next = serde_json::to_value(
            sequent_core::types::scheduled_outcome::LifecycleSnapshot::default(),
        )
        .unwrap();
        next["initialization_countries"] = json!({ w.p1.to_string(): [w.a] });
        write_publication_snapshot(
            &tx,
            w.tenant,
            w.event,
            Uuid::new_v4(),
            Some(w.p1),
            None,
            &serde_json::from_value(next).unwrap(),
        )
        .await
        .unwrap();
        let state = EventState::read(&tx, w.tenant, w.event).await.unwrap();
        assert_eq!(
            state.initialization.posts[&w.p1.to_string()].areas,
            [w.a.to_string()].into_iter().collect()
        );
        assert_eq!(
            state.initialization.posts[&w.p2.to_string()].areas,
            [w.c.to_string()].into_iter().collect()
        );
    }
}

#[tokio::test]
async fn country_snapshot_captures_generated_styles_after_live_links_change() {
    use windmill::services::scheduled_outcome::{lifecycle_snapshots, snapshot_publication};
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post-and-country").await;
    execute(&tx, "UPDATE sequent_backend.ballot_publication SET is_generated = true WHERE tenant_id = $1 AND id = $2", &[&w.tenant, &w.event]).await;
    execute(
        &tx,
        "SELECT set_config('sequent.trusted_write', 'off', true)",
        &[],
    )
    .await;
    execute(
        &tx,
        "DELETE FROM sequent_backend.area_contest WHERE tenant_id = $1 AND area_id = $2",
        &[&w.tenant, &w.b],
    )
    .await;
    snapshot_publication(
        &tx,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &w.event.to_string(),
        None,
    )
    .await
    .unwrap();
    let views = lifecycle_snapshots(&tx, w.tenant, w.event).await.unwrap();
    let value = serde_json::to_value(&views[0].snapshot).unwrap();
    let countries: Vec<String> =
        serde_json::from_value(value["initialization_countries"][w.p1.to_string()].clone())
            .unwrap();
    assert_eq!(
        countries
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        [w.a.to_string(), w.b.to_string()].into_iter().collect()
    );
}

#[tokio::test]
async fn unknown_legacy_countries_do_not_waive_required_country_initialization() {
    use windmill::services::scheduled_outcome::{write_publication_snapshot, EventState};
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post").await;
    execute(&tx, "UPDATE sequent_backend.election SET initialization_report_generated = true WHERE tenant_id = $1", &[&w.tenant]).await;
    execute(
        &tx,
        "DELETE FROM sequent_backend.area_contest WHERE tenant_id = $1",
        &[&w.tenant],
    )
    .await;
    let mut snapshot = sequent_core::types::scheduled_outcome::LifecycleSnapshot::default();
    snapshot.policies.initialization_scope =
        sequent_core::ballot::InitializationScope::POST_AND_COUNTRY;
    write_publication_snapshot(
        &tx,
        w.tenant,
        w.event,
        Uuid::new_v4(),
        Some(w.p1),
        None,
        &snapshot,
    )
    .await
    .unwrap();
    assert!(EventState::read(&tx, w.tenant, w.event)
        .await
        .unwrap()
        .initialization_refusal_at(w.p1)
        .is_some());
    assert!(EventState::read_for_closes(&tx, w.tenant, w.event)
        .await
        .is_ok());
    let mut known = serde_json::to_value(&snapshot).unwrap();
    known["initialization_countries"] = json!({w.p1.to_string(): []});
    write_publication_snapshot(
        &tx,
        w.tenant,
        w.event,
        Uuid::new_v4(),
        Some(w.p1),
        None,
        &serde_json::from_value(known).unwrap(),
    )
    .await
    .unwrap();
    assert!(EventState::read(&tx, w.tenant, w.event)
        .await
        .unwrap()
        .initialization_refusal_at(w.p1)
        .is_none());
}

#[tokio::test]
async fn raw_draft_styles_do_not_prove_retained_membership_or_report_material() {
    use futures::TryStreamExt;
    use windmill::adapters::tally_ceremony::PgTallyCreationReader;
    use windmill::ports::tally_ceremony::TallyCreationReader;
    use windmill::services::scheduled_outcome::{lifecycle_snapshots, write_publication_snapshot};
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post-and-country").await;
    write_publication_snapshot(
        &tx,
        w.tenant,
        w.event,
        w.event,
        None,
        None,
        &sequent_core::types::scheduled_outcome::LifecycleSnapshot::default(),
    )
    .await
    .unwrap();
    let reader = PgTallyCreationReader::new(&tx);
    let styles: Vec<_> = reader
        .published_ballot_styles(
            &w.tenant.to_string(),
            &w.event.to_string(),
            &[w.p1.to_string()],
        )
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!(
        styles.is_empty(),
        "raw draft parent material cannot supply an initialization report"
    );
    let views = lifecycle_snapshots(&tx, w.tenant, w.event).await.unwrap();
    assert!(serde_json::to_value(&views[0].snapshot)
        .unwrap()
        .get("initialization_countries")
        .is_none());
    execute(&tx, "UPDATE sequent_backend.ballot_publication SET is_generated = true, election_ids = $3 WHERE tenant_id = $1 AND id = $2", &[&w.tenant, &w.event, &vec![w.p1, w.p2]]).await;
    let generated_only: Vec<_> = reader
        .published_ballot_styles(
            &w.tenant.to_string(),
            &w.event.to_string(),
            &[w.p1.to_string()],
        )
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!(
        generated_only.is_empty(),
        "a generated publication cannot supply an initialization report before it is published"
    );
    execute(
        &tx,
        "UPDATE sequent_backend.ballot_publication SET published_at = now() WHERE tenant_id = $1 AND id = $2",
        &[&w.tenant, &w.event],
    )
    .await;
    assert_eq!(
        reader
            .published_ballot_styles(
                &w.tenant.to_string(),
                &w.event.to_string(),
                &[w.p1.to_string()]
            )
            .await
            .unwrap()
            .try_collect::<Vec<_>>()
            .await
            .unwrap()
            .len(),
        2
    );
    let views = lifecycle_snapshots(&tx, w.tenant, w.event).await.unwrap();
    assert!(
        serde_json::to_value(&views[0].snapshot).unwrap()["initialization_countries"]
            [w.p1.to_string()]
        .as_array()
        .unwrap()
        .contains(&json!(w.b))
    );
}

#[tokio::test]
async fn completed_report_uses_frozen_post_coverage_even_if_session_areas_are_amended() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post-and-country").await;
    let (session, _) = w.report(&tx, w.p1, &[w.a], true, "only-a-executed").await;
    // Simulate a privileged session amendment; creation proof remains only p1:A.
    windmill::postgres::trusted_write(&tx).await.unwrap();
    execute(
        &tx,
        "UPDATE sequent_backend.tally_session SET election_ids = $2, area_ids = $3 WHERE id = $1",
        &[&session, &vec![w.p1, w.p2], &vec![w.a, w.b, w.c]],
    )
    .await;
    w.store(&tx, session, w.p1).await;
    assert!(
        !w.initialized(&tx, w.p1).await,
        "Post2/session area union cannot fabricate Post1 B coverage"
    );
    let rows = list_election_initializations(&tx, w.tenant, w.event)
        .await
        .unwrap();
    assert_eq!(
        rows.iter().map(|row| row.area_id).collect::<Vec<_>>(),
        vec![Some(w.a)]
    );
}

#[tokio::test]
async fn unfinished_legacy_reports_need_new_proof_but_completed_records_remain_idempotent() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post-and-country").await;
    let (old, _) = w
        .report(&tx, w.p1, &[w.a, w.b], false, "legacy-unfinished")
        .await;
    execute(
        &tx,
        "DELETE FROM sequent_backend.initialization_report_coverage WHERE tally_session_id = $1",
        &[&old],
    )
    .await;
    let error = store_initialization(
        &tx,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &old.to_string(),
        &w.p1.to_string(),
    )
    .await
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("predates immutable coverage evidence"));
    assert!(!w.initialized(&tx, w.p1).await);
    assert!(list_election_initializations(&tx, w.tenant, w.event)
        .await
        .unwrap()
        .is_empty());
    let (fresh, _) = w
        .report(&tx, w.p1, &[w.a, w.b], false, "fresh-completed")
        .await;
    w.store(&tx, fresh, w.p1).await;
    execute(
        &tx,
        "DELETE FROM sequent_backend.initialization_report_coverage WHERE tally_session_id = $1",
        &[&fresh],
    )
    .await;
    w.store(&tx, fresh, w.p1).await;
    assert!(w.initialized(&tx, w.p1).await);
    assert_eq!(
        list_election_initializations(&tx, w.tenant, w.event)
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn one_posts_report_proof_cannot_initialize_another_post() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post-and-country").await;
    let (session, _) = w.report(&tx, w.p2, &[w.c], false, "post-two-only").await;
    let error = store_initialization(
        &tx,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &session.to_string(),
        &w.p1.to_string(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("no immutable coverage of Post"));
    assert!(!w.initialized(&tx, w.p1).await);
    assert!(list_election_initializations(&tx, w.tenant, w.event)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn report_creation_inputs_are_guarded_while_progress_and_annotations_remain_editable() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let w = World::new(&tx, "post-and-country").await;
    let (session, _) = w.report(&tx, w.p1, &[w.a], true, "guarded-report").await;
    execute(
        &tx,
        "SELECT set_config('sequent.trusted_write', 'off', true)",
        &[],
    )
    .await;
    for sql in [
        "UPDATE sequent_backend.tally_session SET area_ids = '{}' WHERE id = $1",
        "UPDATE sequent_backend.tally_session SET election_ids = '{}' WHERE id = $1",
        "UPDATE sequent_backend.tally_session SET configuration = '{}' WHERE id = $1",
        "UPDATE sequent_backend.tally_session SET tally_type = 'ELECTORAL_RESULTS' WHERE id = $1",
        "UPDATE sequent_backend.tally_session SET threshold = 0 WHERE id = $1",
        "DELETE FROM sequent_backend.tally_session WHERE id = $1",
    ] {
        tx.batch_execute("SAVEPOINT guarded_selection")
            .await
            .unwrap();
        let error = tx.execute(sql, &[&session]).await.unwrap_err();
        assert_eq!(error.as_db_error().unwrap().code().code(), "42501");
        tx.batch_execute("ROLLBACK TO SAVEPOINT guarded_selection")
            .await
            .unwrap();
    }
    execute(&tx, "UPDATE sequent_backend.tally_session SET area_ids = area_ids, execution_status = 'SUCCESS', is_execution_completed = true, annotations = '{}' WHERE id = $1", &[&session]).await;
    w.store(&tx, session, w.p1).await;
    assert!(!w.initialized(&tx, w.p1).await);
}
