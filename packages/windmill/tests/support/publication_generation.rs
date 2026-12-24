// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Generating a publication from the event's rows to the files voters read,
//! as the task does it: the ballots in the fixture database, their files in a
//! local stand-in for S3, and its progress in the task's row.

use super::{export, fixture, run, Ids, Tenant};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::OnceCell;
use uuid::Uuid;
use windmill::postgres::ballot_publication::update_ballot_publication;
use windmill::postgres::tasks_execution::get_task_by_id;
use windmill::services::ballot_styles::ballot_style::update_election_event_ballot_styles;
use windmill::services::ballot_styles::publication_files::{
    load_voter_files, presign_voter_files, publication_snapshot,
};
use windmill::services::task_progress::TaskProgressReporter;

const AREAS: u32 = 3;
const ELECTIONS: u32 = 2;
const DEMO_KEY: &str = "publication-generation-demo-key";

/// Object bodies by path, `/<bucket>/<key>`.
type Objects = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// Keeps what is uploaded, and like S3 refuses to replace an object when the
/// upload asks for that.
async fn serve(socket: TcpStream, objects: Objects) -> Option<()> {
    let mut socket = BufReader::new(socket);
    loop {
        let mut line = String::new();
        if socket.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let mut words = line.split_whitespace();
        let (method, uri) = (words.next()?.to_owned(), words.next()?.to_owned());
        let path = uri.split('?').next()?.to_owned();
        let (mut length, mut only_new) = (0, false);
        loop {
            let mut header = String::new();
            socket.read_line(&mut header).await.ok()?;
            let Some((name, value)) = header.trim_end().split_once(':') else {
                break;
            };
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().ok()?,
                "if-none-match" => only_new = true,
                _ => {}
            }
        }
        let mut body = vec![0; length];
        socket.read_exact(&mut body).await.ok()?;
        let (status, answer) = {
            let mut objects = objects.lock().unwrap();
            match (method.as_str(), objects.get(&path)) {
                ("PUT", Some(_)) if only_new => (412, Vec::new()),
                ("PUT", _) => {
                    objects.insert(path, body);
                    (200, Vec::new())
                }
                ("GET", Some(object)) => (200, object.clone()),
                _ => (404, Vec::new()),
            }
        };
        let head = format!(
            "HTTP/1.1 {status} Fake\r\ncontent-length: {}\r\n\r\n",
            answer.len()
        );
        let socket = socket.get_mut();
        socket.write_all(head.as_bytes()).await.ok()?;
        socket.write_all(&answer).await.ok()?;
    }
}

/// The stand-in the process-wide S3 clients connect to. `fixture` starts it
/// before any test reads the environment.
pub(super) async fn object_store() -> &'static Objects {
    static OBJECTS: OnceCell<Objects> = OnceCell::const_new();
    OBJECTS
        .get_or_init(|| async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            for (name, value) in [
                ("AWS_REGION", "us-east-1"),
                ("AWS_S3_ACCESS_KEY", "access"),
                ("AWS_S3_ACCESS_SECRET", "secret"),
                ("AWS_S3_PRIVATE_URI", endpoint.as_str()),
                ("AWS_S3_PUBLIC_URI", "http://voters.example.com"),
                ("AWS_S3_BUCKET", "private"),
                ("AWS_S3_PUBLIC_BUCKET", "public"),
                ("DEMO_PUBLIC_KEY", DEMO_KEY),
            ] {
                std::env::set_var(name, value);
            }
            let objects = Objects::default();
            let stored = objects.clone();
            tokio::spawn(async move {
                while let Ok((socket, _)) = listener.accept().await {
                    tokio::spawn(serve(socket, stored.clone()));
                }
            });
            objects
        })
        .await
}

/// An event whose elections each have a contest of two candidates in every
/// area, and a publication of them that is not generated yet.
struct Event {
    ids: Ids,
    tenant: Tenant,
}

impl Event {
    fn id(&self) -> String {
        self.ids.id(2)
    }
    fn publication(&self) -> String {
        self.ids.id(3)
    }
    fn election(&self, index: u32) -> String {
        self.ids.id(10 + index)
    }
    fn area(&self, index: u32) -> String {
        self.ids.id(20 + index)
    }

    async fn new(ids: Ids) -> Event {
        let tenant = Tenant::new(ids.id(1)).await;
        let event = Event { ids, tenant };
        let db = fixture().await.get().await.unwrap();
        let (tenant_id, event_id) = (&event.tenant.0, event.id());
        db.execute(
            "INSERT INTO sequent_backend.election_event
                 (id, tenant_id, encryption_protocol, presentation)
             VALUES ($1::text::uuid, $2::text::uuid, 'RSA256', $3)",
            &[
                &event_id,
                tenant_id,
                &json!({"i18n": {"en": {"name": "Generated event"}}}),
            ],
        )
        .await
        .unwrap();
        for area in 0..AREAS {
            db.execute(
                "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
                 VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4)",
                &[
                    &event.area(area),
                    tenant_id,
                    &event_id,
                    &format!("Area {area}"),
                ],
            )
            .await
            .unwrap();
        }
        for election in 0..ELECTIONS {
            let contest = event.ids.id(30 + election);
            db.execute(
                "INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, presentation)
                 VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4)",
                &[
                    &event.election(election),
                    tenant_id,
                    &event_id,
                    &json!({"i18n": {"en": {"name": format!("Election {election}")}}}),
                ],
            )
            .await
            .unwrap();
            db.execute(
                "INSERT INTO sequent_backend.contest
                     (id, tenant_id, election_event_id, election_id, presentation, min_votes,
                      max_votes, winning_candidates_num, voting_type, counting_algorithm,
                      is_encrypted, is_active)
                 VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4::text::uuid, $5,
                         0, 1, 1, 'non-preferential', 'plurality-at-large', true, true)",
                &[
                    &contest,
                    tenant_id,
                    &event_id,
                    &event.election(election),
                    &json!({"i18n": {"en": {"name": format!("Contest {election}")}}}),
                ],
            )
            .await
            .unwrap();
            for candidate in 0..2 {
                db.execute(
                    "INSERT INTO sequent_backend.candidate
                         (id, tenant_id, election_event_id, contest_id, presentation)
                     VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4::text::uuid, $5)",
                    &[
                        &event.ids.id(40 + 2 * election + candidate),
                        tenant_id,
                        &event_id,
                        &contest,
                        &json!({"i18n": {"en": {"name": format!("Candidate {candidate}")}}}),
                    ],
                )
                .await
                .unwrap();
            }
            for area in 0..AREAS {
                db.execute(
                    "INSERT INTO sequent_backend.area_contest
                         (tenant_id, election_event_id, area_id, contest_id)
                     VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4::text::uuid)",
                    &[tenant_id, &event_id, &event.area(area), &contest],
                )
                .await
                .unwrap();
            }
        }
        let elections: Vec<Uuid> = (0..ELECTIONS)
            .map(|election| event.election(election).parse().unwrap())
            .collect();
        db.execute(
            "INSERT INTO sequent_backend.ballot_publication
                 (id, tenant_id, election_event_id, election_ids, is_generated)
             VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4, false)",
            &[&event.publication(), tenant_id, &event_id, &elections],
        )
        .await
        .unwrap();
        event
    }

    /// Generates the publication, reporting to a task of its own, and returns
    /// the outcome with the task.
    async fn generate(&self) -> (anyhow::Result<()>, String) {
        let task = export(&self.tenant, &self.id()).await;
        let progress = TaskProgressReporter::new(&task);
        let outcome = update_election_event_ballot_styles(
            &self.tenant.0,
            &self.id(),
            &self.publication(),
            &progress,
        )
        .await;
        progress.finish().await;
        (outcome, task.id)
    }

    /// Paths of this event's objects.
    async fn objects(&self) -> BTreeMap<String, Value> {
        object_store()
            .await
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path.contains(&self.id()))
            .map(|(path, body)| (path.clone(), serde_json::from_slice(body).unwrap()))
            .collect()
    }
}

async fn log_lines(task: &str) -> Vec<String> {
    let logs = get_task_by_id(task).await.unwrap().logs.unwrap();
    logs.as_array()
        .unwrap()
        .iter()
        .map(|log| log["log_text"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_publication_is_generated_with_its_files_and_progress() {
    run(async {
        let event = Event::new(Ids(line!())).await;
        let (tenant, event_id, publication) = (&event.tenant.0, event.id(), event.publication());

        let (outcome, task) = event.generate().await;
        outcome.unwrap();

        // One ballot for each election in each area.
        let mut db = fixture().await.get().await.unwrap();
        let styles = db
            .query(
                "SELECT election_id::text, area_id::text, id::text, ballot_eml
                 FROM sequent_backend.ballot_style
                 WHERE ballot_publication_id = $1::text::uuid ORDER BY 1, 2",
                &[&publication],
            )
            .await
            .unwrap();
        let expected: Vec<(String, String)> = (0..ELECTIONS)
            .flat_map(|election| (0..AREAS).map(move |area| (election, area)))
            .map(|(election, area)| (event.election(election), event.area(area)))
            .collect();
        let stored: Vec<(String, String)> =
            styles.iter().map(|row| (row.get(0), row.get(1))).collect();
        assert_eq!(stored, expected);
        for row in &styles {
            let eml: Value = serde_json::from_str(row.get(3)).unwrap();
            assert_eq!(eml["election_id"], row.get::<_, &str>(0));
            assert_eq!(eml["area_id"], row.get::<_, &str>(1));
            assert_eq!(
                (
                    &eml["public_key"]["public_key"],
                    &eml["public_key"]["is_demo"]
                ),
                (&json!(DEMO_KEY), &json!(true))
            );
            assert_eq!(
                eml["contests"][0]["candidates"].as_array().unwrap().len(),
                2
            );
        }

        // The publication names the folder that holds every file.
        let row = db
            .query_one(
                "SELECT is_generated, annotations FROM sequent_backend.ballot_publication
                 WHERE id = $1::text::uuid",
                &[&publication],
            )
            .await
            .unwrap();
        assert!(row.get::<_, bool>(0));
        let annotations: Value = row.get(1);
        let objects = event.objects().await;
        let (private, public): (Vec<&String>, Vec<&String>) = objects
            .keys()
            .partition(|path| path.starts_with("/private/"));
        // The event, its elections, and each ballot with its summary.
        assert_eq!(private.len() as u32, 1 + ELECTIONS + 2 * ELECTIONS * AREAS);
        let [login] = public.as_slice() else {
            panic!("expected only the login configuration: {public:?}");
        };
        assert!(login.starts_with("/public/"), "{login}");
        assert_eq!(objects[*login]["election_event_id"], event_id);
        assert!(annotations.as_object().unwrap().values().any(|root| {
            root.as_str().is_some_and(|root| {
                private
                    .iter()
                    .all(|path| path.starts_with(&format!("/private/{root}/")))
            })
        }));

        // The task counted those files and says what it did.
        let progress = get_task_by_id(&task).await.unwrap().progress.unwrap();
        assert_eq!(progress.percentage, Some(100));
        assert_eq!(progress.done, Some(private.len() as u64));
        assert_eq!(progress.total, progress.done);
        assert_eq!(
            log_lines(&task).await,
            [
                "Started",
                "Building ballots for 3 areas",
                "Built 6 ballots",
                "Uploading 15 ballot files",
            ]
        );

        // The files read back as the rows they were written from.
        let tx = db.transaction().await.unwrap();
        let snapshot = publication_snapshot(&tx, tenant, &event_id, &publication)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.event["id"], event_id);
        let mut elections: Vec<&str> = snapshot
            .elections
            .iter()
            .map(|election| election["id"].as_str().unwrap())
            .collect();
        elections.sort_unstable();
        assert_eq!(elections, [event.election(0), event.election(1)]);

        // Until it is published voters get none of them; then only the ones
        // of their area and elections, at the address voters reach.
        let allowed = [event.election(1)];
        let none = load_voter_files(&tx, tenant, &event_id, &event.area(2), &allowed)
            .await
            .unwrap();
        assert_eq!(presign_voter_files(none).await.unwrap()["files"], json!([]));
        update_ballot_publication(
            &tx,
            tenant,
            &event_id,
            &publication,
            true,
            Some(chrono::Local::now()),
        )
        .await
        .unwrap();
        let files = load_voter_files(&tx, tenant, &event_id, &event.area(2), &allowed)
            .await
            .unwrap();
        let files = presign_voter_files(files).await.unwrap();
        let [file] = files["files"].as_array().unwrap().as_slice() else {
            panic!("expected one ballot: {files}");
        };
        assert_eq!(file["election_id"], event.election(1));
        assert_eq!(file["id"], styles.last().unwrap().get::<_, &str>(2));
        for (_, url) in file["urls"].as_object().unwrap() {
            let path = url
                .as_str()
                .unwrap()
                .strip_prefix("http://voters.example.com")
                .and_then(|url| url.split('?').next())
                .unwrap();
            assert!(objects.contains_key(path), "{path}");
        }
        tx.rollback().await.unwrap();

        // A task that is delivered again changes nothing.
        let (repeated, _) = event.generate().await;
        repeated.unwrap();
        assert_eq!(event.objects().await, objects);
    })
}

#[test]
fn a_generation_that_was_interrupted_is_not_resumed() {
    run(async {
        let event = Event::new(Ids(line!())).await;
        let db = fixture().await.get().await.unwrap();
        db.execute(
            "INSERT INTO sequent_backend.ballot_style
                 (tenant_id, election_event_id, election_id, area_id, ballot_publication_id)
             VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4::text::uuid, $5::text::uuid)",
            &[
                &event.tenant.0,
                &event.id(),
                &event.election(0),
                &event.area(0),
                &event.publication(),
            ],
        )
        .await
        .unwrap();

        let (outcome, task) = event.generate().await;

        assert_eq!(
            outcome.unwrap_err().to_string(),
            "Previous ballot generation did not complete; generate a new publication"
        );
        assert!(event.objects().await.is_empty());
        assert_eq!(log_lines(&task).await, ["Started"]);
        assert_eq!(get_task_by_id(&task).await.unwrap().progress, None);
        // The lease is released, so another generation doesn't wait for it.
        let leases: i64 = db
            .query_one(
                "SELECT count(*) FROM sequent_backend.lock WHERE key LIKE '%' || $1",
                &[&event.publication()],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(leases, 0);
    })
}
