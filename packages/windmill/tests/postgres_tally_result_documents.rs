// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! What a tally stores of its results, from velvet's folder to the tables:
//! each results row lists exactly the reports in its folder, stored with the
//! bytes the tally wrote and recorded as the tally's files; the archives hold
//! the whole folder; and a report that needs signatures leaves no unsigned
//! rendering anywhere.
//!
//! The object storage is a local HTTP server that keeps what it receives. The
//! tests share one runtime, because the process has one storage client and
//! one pool per database, whose connections end with the runtime that opened
//! them.

#![recursion_limit = "256"]

#[path = "support/event_database.rs"]
mod event_database;
#[path = "support/schema.rs"]
mod schema;

use anyhow::Context;
use deadpool_postgres::Pool;
use electoral_log::ports::ElectoralLogStore;
use electoral_log::LogQuery;
use event_database::{run, EventDatabase};
use flate2::read::GzDecoder;
use rusqlite::Connection;
use sequent_core::ballot::TallyReportsPolicy;
use sequent_core::election_config::manifest::ConfigurationStamp;
use sequent_core::signing::{RequesterSigning, SigningAction, SigningRequirement, SigningRule};
use sequent_core::types::ceremonies::TallyType;
use sequent_core::types::hasura::core::TallySessionExecution;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::OnceCell;
use uuid::Uuid;
use velvet::cli::{state::State, test_all::generate_ballots, CliRun};
use velvet::config::generate_reports::PipeConfigGenerateReports;
use velvet::fixtures::TestFixture;
use velvet::pipes::generate_db::PipeConfigGenerateDatabase;
use velvet::pipes::pipe_name::PipeName;
use walkdir::WalkDir;
use windmill::postgres::area::get_event_areas;
use windmill::postgres::signing::upsert_signing_rule;
use windmill::services::ceremonies::results::populate_results_tables;
use windmill::services::consolidation::sealing::openssl_enc_decrypt;
use windmill::services::electoral_log_board::create_protocol_manager_keys;
use windmill::services::reports::generation::seal_tally_outputs;
use windmill::services::reports_vault::get_report_secret_key;
use windmill::services::vault;

const BUCKET: &str = "private";
/// The slug in the names of the boards that [`EventDatabase`] creates.
const ENVIRONMENT: &str = "sealtest";
const PASSWORD: &str = "a password of these tests";

const ELECTIONS: u32 = 2;
const CONTESTS: u32 = 2;
const AREAS: u32 = 3;
/// `generate_ballots` casts this many in every area but the second.
const BALLOTS: u32 = 20;

const REPORTS_FOLDER: &str = "output/velvet-generate-reports";
const DATABASE: &str = "output/velvet-generate-database/results.db";
const MANIFEST: &str = "report-manifest.json";
const ARCHIVE: &str = "tally.tar.gz";

/// The keys of a results row's documents, and the file of its folder that
/// each one names.
const REPORT_FILES: [(&str, &str); 5] = [
    ("json", "report.json"),
    ("html", "report.html"),
    ("pdf", "report.pdf"),
    ("all_areas_json", "all_areas/all_areas_results.json"),
    ("all_areas_html", "all_areas/all_areas_results.html"),
];

/// The object storage: what was uploaded to it, by path.
#[derive(Default)]
struct Storage {
    objects: Mutex<BTreeMap<String, Vec<u8>>>,
    /// The files of a tenant that it refuses, by name.
    refused: Mutex<Vec<(Uuid, &'static str)>>,
}

impl Storage {
    fn refuse(&self, tenant: Uuid, name: &'static str) {
        self.refused.lock().unwrap().push((tenant, name));
    }

    /// Keeps an upload, unless it is refused. Returns the answer's status.
    fn put(&self, path: String, content: Vec<u8>) -> &'static str {
        let refused = self.refused.lock().unwrap().iter().any(|(tenant, name)| {
            path.contains(&tenant.to_string()) && path.ends_with(&format!("/{name}"))
        });
        if refused {
            return "403 Forbidden";
        }
        self.objects.lock().unwrap().insert(path, content);
        "200 OK"
    }

    /// The stored documents of an event, by id and file name.
    fn documents(&self, tenant: Uuid, event: Uuid) -> Stored {
        let prefix = format!("/{BUCKET}/tenant-{tenant}/event-{event}/document-");
        self.objects
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(path, content)| {
                let (id, name) = path.strip_prefix(&prefix)?.split_once('/')?;
                let key = (Uuid::parse_str(id).unwrap(), name.to_string());
                Some((key, content.clone()))
            })
            .collect()
    }
}

type Stored = BTreeMap<(Uuid, String), Vec<u8>>;

async fn serve(listener: TcpListener, storage: Arc<Storage>) {
    while let Ok((socket, _)) = listener.accept().await {
        let storage = Arc::clone(&storage);
        tokio::spawn(async move {
            let mut socket = BufReader::new(socket);
            while let Some((path, content)) = read_upload(&mut socket).await {
                let status = storage.put(path, content);
                let answer = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n");
                if socket.write_all(answer.as_bytes()).await.is_err() {
                    return;
                }
            }
        });
    }
}

/// The path and the content of a connection's next upload.
async fn read_upload(socket: &mut BufReader<TcpStream>) -> Option<(String, Vec<u8>)> {
    let mut request = String::new();
    socket.read_line(&mut request).await.ok()?;
    let target = request.split_whitespace().nth(1)?;
    let path = target.split('?').next()?.to_string();
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        socket.read_line(&mut header).await.ok()?;
        let Some((name, value)) = header.trim_end().split_once(':') else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_string());
    }
    let mut body = vec![0; headers.get("content-length")?.parse().ok()?];
    socket.read_exact(&mut body).await.ok()?;
    let content = match headers.get("x-amz-decoded-content-length") {
        Some(_) => unchunked(&body),
        None => body,
    };
    Some((path, content))
}

/// The content of an `aws-chunked` body: chunks up to an empty one, each
/// after a line with its size in hexadecimal.
fn unchunked(mut body: &[u8]) -> Vec<u8> {
    const END: &[u8] = b"\r\n";
    let mut content = vec![];
    loop {
        let line = body.windows(END.len()).position(|bytes| bytes == END);
        let line = line.expect("the size of a chunk");
        let size = std::str::from_utf8(&body[..line]).unwrap();
        let size = usize::from_str_radix(size.split(';').next().unwrap(), 16).unwrap();
        if size == 0 {
            return content;
        }
        let chunk = &body[line + END.len()..];
        content.extend_from_slice(&chunk[..size]);
        body = &chunk[size + END.len()..];
    }
}

/// The storage and the migrated database, once the process is set to use
/// them. Every test starts here, so none reads the environment while it
/// changes.
async fn services() -> (&'static Storage, &'static Pool) {
    static SERVICES: OnceCell<(Arc<Storage>, Pool)> = OnceCell::const_new();
    let (storage, pool) = SERVICES
        .get_or_init(|| async {
            let pool = schema::pool().await;
            let client = pool.get().await.unwrap();
            let database = client.query_one("SELECT current_database()", &[]).await;
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            for (name, value) in [
                // The log admits an entry through the process's own pool.
                ("HASURA_DB__DBNAME", database.unwrap().get(0)),
                ("AWS_S3_PRIVATE_URI", endpoint),
                ("AWS_S3_BUCKET", BUCKET.to_string()),
                ("AWS_S3_ACCESS_KEY", "tests".to_string()),
                ("AWS_S3_ACCESS_SECRET", "tests".to_string()),
                ("AWS_REGION", "us-east-1".to_string()),
                ("ENV_SLUG", ENVIRONMENT.to_string()),
                ("MASTER_SECRET", "5a".repeat(32)),
                // No renderer: a held report stays held without a PDF.
                ("DOC_RENDERER_BACKEND", "none".to_string()),
            ] {
                std::env::set_var(name, value);
            }
            let storage = Arc::new(Storage::default());
            tokio::spawn(serve(listener, Arc::clone(&storage)));
            (storage, pool)
        })
        .await;
    (storage, pool)
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn id(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().unwrap()).unwrap()
}

/// The files below `folder`, by their path from it.
fn files(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    WalkDir::new(folder)
        .into_iter()
        .map(Result::unwrap)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| {
            let path = entry.path().strip_prefix(folder).unwrap();
            let content = fs::read(entry.path()).unwrap();
            (path.to_str().unwrap().to_string(), content)
        })
        .collect()
}

/// The files of a `.tar.gz`, by path.
fn unpack(archive: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = tar::Archive::new(GzDecoder::new(archive));
    let mut files = BTreeMap::new();
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        if entry.header().entry_type().is_file() {
            let path = entry.path().unwrap().to_str().unwrap().to_string();
            let mut content = vec![];
            entry.read_to_end(&mut content).unwrap();
            assert_eq!(files.insert(path.clone(), content), None, "{path} twice");
        }
    }
    files
}

/// Whether the file at `path` renders a report of the tally.
fn is_rendering(path: &str) -> bool {
    path.starts_with(REPORTS_FOLDER) && (path.ends_with(".html") || path.ends_with(".pdf"))
}

fn area_name(area: Uuid) -> String {
    format!("Area {}", area.simple())
}

/// An election of the event, with its areas and contests.
struct Election {
    id: Uuid,
    areas: Vec<Uuid>,
    /// Each contest with its candidates.
    contests: Vec<(Uuid, Vec<Uuid>)>,
}

/// Turns the generated elections into elections of one event, as a tally
/// has them: of the same tenant, with areas that have names and candidates
/// with ids of their own. Returns the tenant, the event and the elections.
fn one_event(configs: &Path) -> (Uuid, Uuid, Vec<Election>) {
    let mut folders: Vec<PathBuf> = fs::read_dir(configs)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    folders.sort();
    let first = read_json(&folders[0].join("election-config.json"));
    let tenant = first["tenant_id"].as_str().unwrap();
    let mut elections = vec![];
    for folder in &folders {
        let election = read_json(&folder.join("election-config.json"));
        let own_tenant = election["tenant_id"].as_str().unwrap();
        let mut contests = vec![];
        for entry in WalkDir::new(folder).into_iter().map(Result::unwrap) {
            if !entry.file_type().is_file() {
                continue;
            }
            let text = fs::read_to_string(entry.path()).unwrap();
            let mut config: Value =
                serde_json::from_str(&text.replace(own_tenant, tenant)).unwrap();
            if entry.path().ends_with("area-config.json") {
                config["name"] = json!(area_name(id(&config["id"])));
            }
            if entry.path().ends_with("contest-config.json") {
                let contest = id(&config["id"]);
                let mut candidates = vec![];
                for candidate in config["candidates"].as_array_mut().unwrap() {
                    // In the order of the ids they replace, which is the
                    // order the ballots are encoded in.
                    let (index, node) = (candidates.len(), contest.as_fields().3);
                    let suffix = u64::from_be_bytes(*node) & 0xffff_ffff_ffff;
                    let own = format!("{index:08}-0000-4000-8000-{suffix:012x}");
                    candidate["id"] = json!(own);
                    candidates.push(id(&candidate["id"]));
                }
                contests.push((contest, candidates));
            }
            fs::write(entry.path(), config.to_string()).unwrap();
        }
        let areas = election["areas"].as_array().unwrap();
        elections.push(Election {
            id: id(&election["id"]),
            areas: areas.iter().map(|area| id(&area["id"])).collect(),
            contests,
        });
    }
    (
        id(&first["tenant_id"]),
        id(&first["election_event_id"]),
        elections,
    )
}

/// What a results row is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct RowOf {
    election: Uuid,
    contest: Option<Uuid>,
    area: Option<Uuid>,
}

impl RowOf {
    /// The folder of the row's reports.
    fn folder(&self, tally: &Path) -> PathBuf {
        let mut folder = tally
            .join(REPORTS_FOLDER)
            .join(format!("election__{}", self.election));
        if let Some(contest) = self.contest {
            folder.push(format!("contest__{contest}"));
        }
        if let Some(area) = self.area {
            folder.push(format!("area__{area}"));
        }
        folder
    }
}

/// The documents a row lists, by key, or `None` when it has no list.
type Listed = Option<BTreeMap<String, Uuid>>;
type Rows = BTreeMap<RowOf, Listed>;

fn listed(documents: Option<String>) -> Listed {
    let documents: BTreeMap<String, Option<Uuid>> = serde_json::from_str(&documents?).unwrap();
    Some(
        documents
            .into_iter()
            .filter_map(|(key, id)| Some((key, id?)))
            .collect(),
    )
}

fn row_of(election: String, contest: Option<String>, area: Option<String>) -> RowOf {
    let id = |id: String| Uuid::parse_str(&id).unwrap();
    RowOf {
        election: id(election),
        contest: contest.map(id),
        area: area.map(id),
    }
}

/// Reads the documents of the results rows, in PostgreSQL (in `schema`) and
/// in SQLite.
fn rows_query(schema: &str) -> String {
    [
        "results_election",
        "results_contest",
        "results_area_contest",
        "results_election_area",
    ]
    .map(|table| {
        let column = |name: &str, is_there: bool| match is_there {
            true => format!("CAST({name} AS text)"),
            false => "CAST(NULL AS text)".to_string(),
        };
        format!(
            "SELECT CAST(election_id AS text), {}, {}, CAST(documents AS text)
             FROM {schema}{table} WHERE CAST(results_event_id AS text) = $1",
            column("contest_id", table.contains("contest")),
            column("area_id", table.contains("area")),
        )
    })
    .join(" UNION ALL ")
}

/// The rows of a results database, and the documents of its results event.
fn sqlite_rows(content: &[u8], results: Uuid) -> (Rows, Listed) {
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), content).unwrap();
    let database = Connection::open(file.path()).unwrap();
    let mut statement = database.prepare(&rows_query("")).unwrap();
    let rows = statement
        .query_map([results.to_string()], |row| {
            let row_of = row_of(row.get(0)?, row.get(1)?, row.get(2)?);
            Ok((row_of, listed(row.get(3)?)))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let archives = database
        .query_row(
            "SELECT documents FROM results_event WHERE id = $1",
            [results.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    (rows, listed(archives))
}

/// An event with its ballots, and a tally of them.
struct Tally {
    storage: &'static Storage,
    pool: &'static Pool,
    log: EventDatabase,
    /// Its folder is deleted with it.
    fixture: TestFixture,
    tenant: Uuid,
    event: Uuid,
    session: Uuid,
    elections: Vec<Election>,
    policy: TallyReportsPolicy,
}

/// What a tally stored.
struct Saved {
    results: Uuid,
    rows: Rows,
    archives: BTreeMap<String, Uuid>,
    sqlite: Uuid,
    stored: Stored,
}

impl Saved {
    fn content(&self, document: Uuid) -> &[u8] {
        let mut files = self.stored.iter().filter(|((id, _), _)| *id == document);
        match (files.next(), files.next()) {
            (Some((_, content)), None) => content,
            _ => panic!("document {document} isn't stored once"),
        }
    }

    /// The files of the archive that the results event lists as `key`.
    fn archive(&self, key: &str) -> BTreeMap<String, Vec<u8>> {
        unpack(self.content(self.archives[key]))
    }
}

impl Tally {
    async fn new(policy: TallyReportsPolicy) -> Tally {
        let (storage, pool) = services().await;
        let fixture = TestFixture::new().unwrap();
        generate_ballots(&fixture, ELECTIONS, CONTESTS, AREAS, BALLOTS).unwrap();
        let (tenant, event, elections) = one_event(&fixture.input_dir_configs);
        let log = EventDatabase::create(tenant, event).await;
        let tally = Tally {
            storage,
            pool,
            log,
            fixture,
            tenant,
            event,
            session: Uuid::new_v4(),
            elections,
            policy,
        };
        tally.insert().await;
        tally
    }

    /// Inserts the event and the tally's session.
    async fn insert(&self) {
        let (tenant, event) = (self.tenant, self.event);
        let mut client = self.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let mut rows = format!(
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ('{tenant}', '{tenant}');
             INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
             VALUES ('{event}', '{tenant}', 'RSA256');"
        );
        for election in &self.elections {
            let election_id = election.id;
            rows += &format!(
                "INSERT INTO sequent_backend.election (id, tenant_id, election_event_id)
                 VALUES ('{election_id}', '{tenant}', '{event}');"
            );
            for area in &election.areas {
                rows += &format!(
                    "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
                     VALUES ('{area}', '{tenant}', '{event}', '{}');",
                    area_name(*area)
                );
            }
            for (contest, candidates) in &election.contests {
                rows += &format!(
                    "INSERT INTO sequent_backend.contest
                         (id, tenant_id, election_event_id, election_id)
                     VALUES ('{contest}', '{tenant}', '{event}', '{election_id}');"
                );
                for candidate in candidates {
                    rows += &format!(
                        "INSERT INTO sequent_backend.candidate
                             (id, tenant_id, election_event_id, contest_id)
                         VALUES ('{candidate}', '{tenant}', '{event}', '{contest}');"
                    );
                }
            }
        }
        let (session, keys_ceremony) = (self.session, Uuid::new_v4());
        rows += &format!(
            "INSERT INTO sequent_backend.keys_ceremony
                 (id, tenant_id, election_event_id, trustee_ids, threshold)
             VALUES ('{keys_ceremony}', '{tenant}', '{event}', '{{}}', 1);
             INSERT INTO sequent_backend.tally_session
                 (id, tenant_id, election_event_id, keys_ceremony_id, threshold, annotations)
             VALUES ('{session}', '{tenant}', '{event}', '{keys_ceremony}', 1,
                 '{{\"executer_username\": \"operator\"}}');"
        );
        tx.batch_execute(&rows).await.unwrap();
        create_protocol_manager_keys(
            &tx,
            &tenant.to_string(),
            &event.to_string(),
            &self.log.board,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    /// The folder that the tally works in.
    fn folder(&self) -> PathBuf {
        self.fixture.root_dir.join("tests")
    }

    /// Counts the ballots and renders the reports, for an event imported
    /// from a signed configuration when it has a `configuration`.
    async fn count(&self, configuration: Option<ConfigurationStamp>) -> State {
        let folder = self.folder();
        let mut cli = CliRun {
            stage: "main".into(),
            pipe_id: "decode-ballots".into(),
            config: self.fixture.config_path.clone(),
            input_dir: folder.join("input-dir"),
            output_dir: folder.join("output"),
        };
        let mut config = cli.validate().unwrap();
        let pipeline = &mut config.stages.stages_def.get_mut("main").unwrap().pipeline;
        pipeline.retain(|pipe| pipe.pipe != PipeName::BallotImages);
        for pipe in pipeline {
            pipe.config = match pipe.pipe {
                PipeName::GenerateReports => serde_json::to_value(PipeConfigGenerateReports {
                    system_template: "<html>{{{rendered_user_template}}}</html>".into(),
                    report_content_template: Some(
                        "{{#each reports}}<p>{{contest.id}} {{area.id}} \
                         {{contest_result.total_votes}}</p>{{/each}}"
                            .into(),
                    ),
                    tally_type: TallyType::ELECTORAL_RESULTS,
                    tally_reports_policy: Some(self.policy.clone()),
                    configuration: configuration.clone(),
                    ..Default::default()
                })
                .ok(),
                PipeName::GenerateDatabase => serde_json::to_value(PipeConfigGenerateDatabase {
                    include_decoded_ballots: false,
                    tenant_id: self.tenant.to_string(),
                    election_event_id: self.event.to_string(),
                    database_filename: "results.db".into(),
                })
                .ok(),
                _ => pipe.config.take(),
            };
        }
        cli.config = folder.join("velvet-config.json");
        fs::write(&cli.config, serde_json::to_vec(&config).unwrap()).unwrap();
        tokio::task::spawn_blocking(move || {
            let mut state = State::new(&cli, &config).unwrap();
            while state.get_next().is_some() {
                state.exec_next().unwrap();
            }
            state
        })
        .await
        .unwrap()
    }

    /// Saves the results in a transaction, which is rolled back when that
    /// fails.
    async fn save(&self, state: State) -> anyhow::Result<Saved> {
        let (tenant, event) = (self.tenant.to_string(), self.event.to_string());
        let session = self.session.to_string();
        let mut client = self.pool.get().await?;
        let tx = client.transaction().await?;
        let areas = get_event_areas(&tx, &tenant, &event).await?;
        let previous_execution = TallySessionExecution {
            id: Uuid::new_v4().to_string(),
            tenant_id: tenant.clone(),
            election_event_id: event.clone(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            current_message_id: 0,
            tally_session_id: session.clone(),
            session_ids: None,
            status: None,
            results_event_id: None,
            documents: None,
            run_reason: None,
        };
        let (results, documents) = populate_results_tables(
            &tx,
            &self.folder(),
            Some(state),
            &tenant,
            &event,
            &session,
            Some(vec![1]),
            previous_execution,
            &areas,
            "en",
            TallyType::ELECTORAL_RESULTS,
            false,
            false,
            true,
            self.policy.clone(),
        )
        .await?;
        tx.commit().await?;
        let results = Uuid::parse_str(&results.context("no results event")?)?;
        let sqlite = documents.and_then(|documents| documents.sqlite);
        let rows = client
            .query(&rows_query("sequent_backend."), &[&results.to_string()])
            .await?
            .into_iter()
            .map(|row| {
                let row_of = row_of(row.get(0), row.get(1), row.get(2));
                (row_of, listed(row.get(3)))
            })
            .collect();
        let archives = client
            .query_one(
                "SELECT CAST(documents AS text) FROM sequent_backend.results_event WHERE id = $1",
                &[&results],
            )
            .await?
            .get(0);
        Ok(Saved {
            results,
            rows,
            archives: listed(archives).context("the results event lists no archives")?,
            sqlite: Uuid::parse_str(&sqlite.context("no results database")?)?,
            stored: self.storage.documents(self.tenant, self.event),
        })
    }

    /// The rows that the results of this event have.
    fn expected_rows(&self) -> BTreeSet<RowOf> {
        let mut rows = BTreeSet::new();
        for Election {
            id,
            areas,
            contests,
        } in &self.elections
        {
            let contests: Vec<Option<Uuid>> = contests.iter().map(|(id, _)| Some(*id)).collect();
            for contest in contests.into_iter().chain([None]) {
                for area in areas.iter().copied().map(Some).chain([None]) {
                    rows.insert(RowOf {
                        election: *id,
                        contest,
                        area,
                    });
                }
            }
        }
        rows
    }

    /// Checks that each row lists exactly the reports in its folder, that
    /// `read` gets from what is stored of each the bytes the tally wrote,
    /// that nothing else is stored but the archives and the results
    /// database, and that all of it is recorded as the tally's, as the
    /// database that is stored has it too.
    async fn check(&self, saved: &Saved, read: impl Fn(&[u8]) -> Vec<u8>) {
        assert_eq!(
            saved.rows.keys().copied().collect::<BTreeSet<_>>(),
            self.expected_rows()
        );
        // What each document must be recorded as: its key and its election.
        let mut recorded: BTreeMap<Uuid, (String, Option<Uuid>)> = BTreeMap::new();
        for (row, documents) in &saved.rows {
            let documents = documents.clone().unwrap_or_default();
            let folder = row.folder(&self.folder());
            let written: BTreeMap<&str, &str> = REPORT_FILES
                .into_iter()
                .filter(|(_, file)| folder.join(file).is_file())
                .collect();
            assert_eq!(
                documents.keys().map(String::as_str).collect::<Vec<_>>(),
                written.keys().copied().collect::<Vec<_>>(),
                "{row:?}"
            );
            for (key, document) in documents {
                let file = folder.join(written[key.as_str()]);
                let name = file.file_name().unwrap().to_str().unwrap().to_string();
                let stored = &saved.stored[&(document, name)];
                assert_eq!(read(stored), fs::read(&file).unwrap(), "{}", file.display());
                assert_eq!(recorded.insert(document, (key, Some(row.election))), None);
            }
        }
        for (key, document) in &saved.archives {
            recorded.insert(*document, (key.clone(), None));
        }
        assert_eq!(
            saved.archives.keys().collect::<Vec<_>>(),
            ["tar_gz", "tar_gz_original"]
        );
        recorded.insert(saved.sqlite, ("sqlite".to_string(), None));
        assert_eq!(
            saved.stored.keys().map(|(id, _)| id).collect::<Vec<_>>(),
            recorded.keys().collect::<Vec<_>>()
        );

        let client = self.pool.get().await.unwrap();
        let rows = client
            .query(
                "SELECT document_id, kind, election_id
                 FROM sequent_backend.tally_document_provenance WHERE results_event_id = $1",
                &[&saved.results],
            )
            .await
            .unwrap();
        let provenance: BTreeMap<Uuid, (String, Option<Uuid>)> = rows
            .iter()
            .map(|row| (row.get(0), (row.get(1), row.get(2))))
            .collect();
        assert_eq!(provenance, recorded);

        let rows = client
            .query(
                "SELECT id, name, size FROM sequent_backend.document
                 WHERE election_event_id = $1",
                &[&self.event],
            )
            .await
            .unwrap();
        let sizes: BTreeMap<(Uuid, String), i64> = rows
            .iter()
            .map(|row| ((row.get(0), row.get(1)), row.get(2)))
            .collect();
        let stored_sizes = saved
            .stored
            .iter()
            .map(|(key, content)| {
                // An archive's size is the one before its encryption.
                let size = match key.1.as_str() {
                    ARCHIVE => read(content).len(),
                    _ => content.len(),
                };
                (key.clone(), size as i64)
            })
            .collect();
        assert_eq!(sizes, stored_sizes);

        let (rows, archives) = sqlite_rows(saved.content(saved.sqlite), saved.results);
        assert_eq!(rows, saved.rows);
        assert_eq!(archives.as_ref(), Some(&saved.archives));
    }

    /// The annotations of a document.
    async fn annotations(&self, document: Uuid) -> Option<Value> {
        let client = self.pool.get().await.unwrap();
        client
            .query_one(
                "SELECT annotations FROM sequent_backend.document WHERE id = $1",
                &[&document],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn logged(&self) -> i64 {
        self.log
            .store
            .count(&self.log.board, &LogQuery::default())
            .await
            .unwrap()
    }

    async fn end(self) {
        self.log.drop().await;
    }
}

fn configuration() -> ConfigurationStamp {
    ConfigurationStamp {
        external_id: "event".into(),
        revision: 3,
        manifest_sha256: "ab".repeat(32),
        template_sha256: "cd".repeat(32),
    }
}

/// A path of the renamed archive as the tally's folder has it: each folder
/// without its name, which must have one.
fn unnamed(path: &str) -> String {
    let folder = |folder: &str| match (folder.split_once("__"), folder.rsplit_once("__")) {
        (Some((kind, named)), Some((_, id))) if Uuid::parse_str(id).is_ok() => {
            assert!(named.len() > id.len(), "{path} has a folder without a name");
            format!("{kind}__{id}")
        }
        _ => folder.to_string(),
    };
    path.split('/').map(folder).collect::<Vec<_>>().join("/")
}

#[test]
fn every_report_is_stored_and_recorded_and_the_archives_hold_the_tallys_folder() {
    run(async {
        let tally = Tally::new(TallyReportsPolicy::ALL).await;
        let state = tally.count(Some(configuration())).await;
        let database = fs::read(tally.folder().join(DATABASE)).unwrap();
        let saved = tally.save(state).await.unwrap();
        tally.check(&saved, <[u8]>::to_vec).await;
        for (row, documents) in &saved.rows {
            let documents = documents.as_ref().unwrap();
            assert!(documents.contains_key("html"), "{row:?} has no report");
            // Each document says which hash manifest lists it.
            let manifest = read_json(&row.folder(&tally.folder()).join(MANIFEST));
            let annotations = tally.annotations(documents["json"]).await.unwrap();
            assert_eq!(annotations["report_manifest"], manifest, "{row:?}");
        }

        // The archives are of the folder as the tally left it: the results
        // database lists its documents only after that.
        let mut folder = files(&tally.folder());
        folder.insert(DATABASE.to_string(), database);
        let original = saved.archive("tar_gz_original");
        assert_eq!(
            original.keys().collect::<Vec<_>>(),
            folder.keys().collect::<Vec<_>>()
        );
        assert!(original == folder, "the archive has other content");

        // The renamed one has the same files. Its hash manifests are its
        // own: sealing the reports again finds nothing to change.
        let renamed = saved.archive("tar_gz");
        let same: BTreeMap<String, &Vec<u8>> = renamed
            .iter()
            .map(|(path, content)| (unnamed(path), content))
            .collect();
        assert_eq!(
            same.keys().collect::<Vec<_>>(),
            original.keys().collect::<Vec<_>>()
        );
        for (path, content) in same.iter().filter(|(path, _)| !path.ends_with(MANIFEST)) {
            assert!(*content == &original[path], "{path} has other content");
        }
        let extracted = tempfile::tempdir().unwrap();
        for (path, content) in &renamed {
            let path = extracted.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        let sealed = seal_tally_outputs(extracted.path()).unwrap();
        assert_eq!(sealed.len(), 1, "one tally, one set of reports");
        assert!(files(extracted.path()) == renamed, "its manifests changed");
        // The log has the manifests of both archives.
        assert_eq!(tally.logged().await, 2);

        let client = tally.pool.get().await.unwrap();
        let votes: Vec<i32> = client
            .query(
                "SELECT total_votes FROM sequent_backend.results_contest
                 WHERE results_event_id = $1",
                &[&saved.results],
            )
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
        let cast = ((AREAS - 1) * BALLOTS) as i32;
        assert_eq!(votes, vec![cast; (ELECTIONS * CONTESTS) as usize]);
        tally.end().await;
    });
}

#[test]
fn without_area_reports_the_areas_keep_their_rows_and_list_no_documents() {
    run(async {
        let tally = Tally::new(TallyReportsPolicy::NO_AREA_REPORTS).await;
        let state = tally.count(None).await;
        let saved = tally.save(state).await.unwrap();
        tally.check(&saved, <[u8]>::to_vec).await;
        for (row, documents) in &saved.rows {
            let expects_reports = row.area.is_none();
            assert_eq!(documents.is_some(), expects_reports, "{row:?}");
        }
        let client = tally.pool.get().await.unwrap();
        let areas = client
            .query(
                "SELECT area_id, name FROM sequent_backend.results_election_area
                 WHERE results_event_id = $1",
                &[&saved.results],
            )
            .await
            .unwrap();
        for area in &areas {
            assert_eq!(
                area.get::<_, String>("name"),
                area_name(area.get("area_id"))
            );
        }
        assert_eq!(areas.len(), (ELECTIONS * AREAS) as usize);
        // Without a signed configuration there are no hash manifests.
        assert_eq!(tally.logged().await, 0);
        tally.end().await;
    });
}

#[test]
fn a_report_that_needs_signatures_leaves_no_unsigned_rendering() {
    run(async {
        let tally = Tally::new(TallyReportsPolicy::ALL).await;
        let mut client = tally.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let rule = SigningRule {
            action: SigningAction::GenerateElectionReturns,
            requirement: SigningRequirement::Required,
            signatures: 2,
            requester_signing: RequesterSigning::NotAllowed,
            expires_minutes: None,
            revision: 0,
        };
        upsert_signing_rule(&tx, tally.tenant, tally.event, &rule, 0, "manager", None)
            .await
            .unwrap()
            .unwrap();
        tx.commit().await.unwrap();

        let state = tally.count(Some(configuration())).await;
        let renderings: Vec<Vec<u8>> = files(&tally.folder())
            .into_iter()
            .filter(|(path, _)| is_rendering(path))
            .map(|(_, content)| content)
            .collect();
        assert!(!renderings.is_empty());
        let saved = tally.save(state).await.unwrap();
        tally.check(&saved, <[u8]>::to_vec).await;
        for (row, documents) in &saved.rows {
            let keys: Vec<&String> = documents.as_ref().unwrap().keys().collect();
            assert!(!keys.is_empty(), "{row:?} has no results");
            assert!(keys.iter().all(|key| key.ends_with("json")), "{row:?}");
        }
        for ((_, name), content) in &saved.stored {
            assert!(!renderings.contains(content), "{name} is a rendering");
        }
        for key in ["tar_gz", "tar_gz_original"] {
            for (path, content) in saved.archive(key) {
                assert!(!is_rendering(&path), "{key} has {path}");
                assert!(!renderings.contains(&content), "{key} has {path}");
            }
        }
        tally.end().await;
    });
}

#[test]
fn a_tally_whose_report_has_a_password_stores_its_reports_and_archives_encrypted() {
    run(async {
        let tally = Tally::new(TallyReportsPolicy::ALL).await;
        let (tenant, event) = (tally.tenant.to_string(), tally.event.to_string());
        let mut client = tally.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let report: Uuid = tx
            .query_one(
                "INSERT INTO sequent_backend.report
                     (tenant_id, election_event_id, election_id, report_type, encryption_policy)
                 VALUES ($1, $2, $3, 'ELECTORAL_RESULTS', 'configured_password')
                 RETURNING id",
                &[&tally.tenant, &tally.event, &tally.elections[0].id],
            )
            .await
            .unwrap()
            .get(0);
        let key = get_report_secret_key(&tenant, &event, Some(report.to_string()));
        vault::save_secret(&tx, &tenant, Some(&event), &key, PASSWORD)
            .await
            .unwrap();
        tx.commit().await.unwrap();

        let decrypted = |content: &[u8]| {
            assert!(content.starts_with(b"Salted__"));
            openssl_enc_decrypt(PASSWORD.as_bytes(), content).unwrap()
        };
        let state = tally.count(None).await;
        let saved = tally.save(state).await.unwrap();
        tally.check(&saved, decrypted).await;
        for key in ["tar_gz", "tar_gz_original"] {
            let archive = unpack(&decrypted(saved.content(saved.archives[key])));
            assert!(archive.contains_key(DATABASE), "{key}");
        }
        tally.end().await;
    });
}

#[test]
fn a_tally_with_a_refused_upload_fails_and_keeps_no_results() {
    run(async {
        let tally = Tally::new(TallyReportsPolicy::ALL).await;
        let state = tally.count(None).await;
        tally.storage.refuse(tally.tenant, "report.html");
        let error = tally
            .save(state)
            .await
            .err()
            .expect("the upload is refused");
        assert!(format!("{error:?}").contains("report.html"), "{error:?}");
        let client = tally.pool.get().await.unwrap();
        for table in ["results_event", "document", "tally_document_provenance"] {
            let rows: i64 = client
                .query_one(
                    &format!(
                        "SELECT count(*) FROM sequent_backend.{table}
                         WHERE election_event_id = $1"
                    ),
                    &[&tally.event],
                )
                .await
                .unwrap()
                .get(0);
            assert_eq!(rows, 0, "{table}");
        }
        tally.end().await;
    });
}
