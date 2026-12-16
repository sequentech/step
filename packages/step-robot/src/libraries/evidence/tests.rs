// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Offline tests of the evidence capture against a fake stack, as
//! `scripts/e2e/robot/battery/common/test_evidence.py` tests the Python one.

use std::collections::HashSet;
use std::io::Write as _;

use regex::Regex;
use serde_json::{json, Value as Json};

use super::*;

const EVENT: &str = "11111111-1111-4111-8111-111111111111";
const TENANT: &str = "22222222-2222-4222-8222-222222222222";
const ELECTION: &str = "33333333-3333-4333-8333-333333333333";
const AREA_A: &str = "44444444-4444-4444-8444-44444444444a";
const AREA_B: &str = "44444444-4444-4444-8444-44444444444b";
const SESSION: &str = "55555555-5555-4555-8555-555555555555";
const RESULTS: &str = "66666666-6666-4666-8666-666666666666";
const JWT: &str = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJhZG1pbiJ9.c2lnbmF0dXJl";

fn columns(name: &str) -> Vec<&'static str> {
    match name {
        "sequent_backend_election_event" => {
            vec!["id", "tenant_id", "presentation", "annotations", "status"]
        }
        "sequent_backend_election" => vec!["id", "election_event_id", "status", "presentation"],
        "sequent_backend_contest" => vec!["id", "election_event_id", "election_id"],
        "sequent_backend_candidate" => vec!["id", "election_event_id", "contest_id"],
        "sequent_backend_area" => vec!["id", "election_event_id", "name"],
        "sequent_backend_area_contest" => vec!["id", "election_event_id", "area_id", "contest_id"],
        "sequent_backend_tally_session" => {
            vec!["id", "tenant_id", "election_event_id", "execution_status"]
        }
        "sequent_backend_tally_session_execution" => vec![
            "id",
            "tally_session_id",
            "results_event_id",
            "current_message_id",
            "documents",
        ],
        "sequent_backend_tasks_execution" => {
            vec![
                "id",
                "election_event_id",
                "name",
                "execution_status",
                "logs",
            ]
        }
        "ElectoralLogRow" => vec!["id", "statement_kind", "message", "user_id"],
        _ => vec!["id", "results_event_id", "area_id"],
    }
}

const SIGNING_KEY: &str = "signing_key = \"c3ludGhldGljIHNpZ25pbmcga2V5\"";

/// An export zip like windmill's: the event, a deflated publication file and the
/// protocol manager keys, stored so their text is visible in the bytes; with
/// `padding` zero bytes in one more member.
fn zipped(padding: usize) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    if padding > 0 {
        archive.start_file("padding.bin", stored).expect("member");
        archive.write_all(&vec![0; padding]).expect("write");
    }
    archive.start_file("export.json", stored).expect("member");
    archive
        .write_all(
            json!({"election_event": {"id": EVENT}})
                .to_string()
                .as_bytes(),
        )
        .expect("write");
    archive
        .start_file(format!("export_protocol_manager_keys-{EVENT}.csv"), stored)
        .expect("member");
    archive
        .write_all(format!("election_id,key\n,\"{SIGNING_KEY}\"\n").as_bytes())
        .expect("write");
    archive
        .start_file("publication_files/p/event.json", deflated)
        .expect("member");
    archive.write_all(b"{}").expect("write");
    archive.finish().expect("zip").into_inner()
}

struct FakeStack {
    time: f64,
    cost: f64,
    calls: Vec<String>,
    tallied: bool,
    published: bool,
    export_status: Vec<&'static str>,
    log_entries: Vec<Json>,
    documents: BTreeMap<&'static str, Vec<u8>>,
    fail: HashSet<&'static str>,
}

impl Default for FakeStack {
    fn default() -> Self {
        let documents = BTreeMap::from([
            ("tar", b"\x1f\x8b archive".to_vec()),
            ("db", b"SQLite format 3\x00".to_vec()),
            ("html", b"<html>results</html>".to_vec()),
            ("pdf", b"%PDF-1.7".to_vec()),
            ("json", b"{}".to_vec()),
            ("export", zipped(0)),
        ]);
        Self {
            time: 0.0,
            cost: 0.0,
            calls: Vec::new(),
            tallied: true,
            published: true,
            export_status: vec!["RUNNING", "SUCCESS"],
            log_entries: (0..3)
                .map(|index| {
                    json!({"id": index, "statement_kind": "KeyInsertionStart", "message": "{}",
                           "user_id": "admin"})
                })
                .collect(),
            documents,
            fail: HashSet::new(),
        }
    }
}

impl FakeStack {
    fn spend(&mut self, what: String) -> Result<(), CaptureError> {
        self.time += self.cost;
        let refused = self
            .fail
            .iter()
            .find(|pattern| what.contains(**pattern))
            .map(|pattern| CaptureError::new(format!("refused {pattern}")));
        self.calls.push(what);
        refused.map_or(Ok(()), Err)
    }

    fn rows(&mut self, table: &str, query: &str, variables: &Json) -> Vec<Json> {
        let value = ["value", "id", "event"]
            .iter()
            .find_map(|key| variables.get(*key).cloned())
            .unwrap_or(Json::Null);
        match table {
            "sequent_backend_election_event" => vec![json!({
                "id": EVENT, "tenant_id": TENANT, "status": {},
                "presentation": {"language_conf": {"enabled_language_codes": ["en", "es"],
                                                   "default_language_code": "es"}},
                "annotations": {"datafix:voterview_request": "{\"psw\":\"hunter2\"}", "kept": "yes"},
            })],
            "sequent_backend_election" => vec![
                json!({"id": ELECTION, "election_event_id": EVENT, "status": null, "presentation": {}}),
                json!({"id": "unpublished", "election_event_id": EVENT, "status": null, "presentation": {}}),
            ],
            "sequent_backend_area" => {
                vec![json!({"id": AREA_A, "election_event_id": EVENT, "name": "A"})]
            }
            "sequent_backend_ballot_publication" if self.published => {
                vec![json!({"id": "publication", "election_ids": [ELECTION]})]
            }
            "sequent_backend_ballot_style" => [AREA_B, AREA_A]
                .iter()
                .map(|area| {
                    let style = json!({"election_id": ELECTION, "election_event_id": EVENT,
                                       "contests": [], "id": "style", "area_id": area});
                    json!({"election_id": ELECTION, "area_id": area, "ballot_eml": style.to_string()})
                })
                .collect(),
            "sequent_backend_tally_session" if self.tallied => vec![json!({
                "id": SESSION, "tenant_id": TENANT, "election_event_id": EVENT,
                "execution_status": "SUCCESS"})],
            "sequent_backend_tally_session_execution" => vec![
                json!({"id": "first", "tally_session_id": SESSION, "results_event_id": null,
                       "current_message_id": 1, "documents": null}),
                json!({"id": "last", "tally_session_id": SESSION, "results_event_id": RESULTS,
                       "current_message_id": 5, "documents": {"sqlite": "db", "xlsx": null}}),
            ],
            "sequent_backend_results_event" => vec![
                json!({"documents": {"tar_gz": "tar", "html": "html", "pdf": "pdf", "json": "json"}}),
            ],
            "sequent_backend_tasks_execution" if query == TASK_STATUS => {
                let status = if self.export_status.is_empty() {
                    "SUCCESS"
                } else {
                    self.export_status.remove(0)
                };
                let mut logs = vec![json!({"log_text": "Task started"})];
                if status == "FAILED" {
                    logs.push(json!({"log_text": "Error: Failed to export election event data: no UUID\n\nStack backtrace:"}));
                }
                vec![json!({"execution_status": status, "logs": logs})]
            }
            "sequent_backend_tasks_execution" => vec![json!({
                "id": "task", "election_event_id": EVENT, "name": "IMPORT",
                "execution_status": "SUCCESS",
                "logs": [{"log_text": format!("Authorization: Bearer {JWT}")}]})],
            other if other.starts_with("sequent_backend_results_") => {
                vec![json!({"id": format!("{other}-row"), "results_event_id": value})]
            }
            _ => Vec::new(),
        }
    }
}

impl Services for FakeStack {
    fn now(&self) -> f64 {
        self.time
    }

    fn sleep(&mut self, seconds: f64) {
        self.time += seconds;
    }

    fn admin(&mut self, query: &str, variables: Json) -> Result<Json, CaptureError> {
        self.spend(query.to_string())?;
        if query.contains("__type") {
            let alias = Regex::new(r#"(t\d+): __type\(name: "([^"]+)"\)"#).expect("pattern");
            let mut data = Map::new();
            for found in alias.captures_iter(query) {
                let mut fields: Vec<Json> = columns(&found[2])
                    .into_iter()
                    .map(|name| json!({"name": name, "type": {"kind": "NON_NULL", "ofType": {"kind": "SCALAR", "ofType": null}}}))
                    .collect();
                fields
                    .push(json!({"name": "relation", "type": {"kind": "OBJECT", "ofType": null}}));
                data.insert(
                    found[1].to_string(),
                    json!({"name": &found[2], "fields": fields}),
                );
            }
            return Ok(Json::Object(data));
        }
        let table = Regex::new(r"rows: (\w+)\(")
            .expect("pattern")
            .captures(query)
            .map(|found| found[1].to_string())
            .unwrap_or_default();
        Ok(json!({"rows": self.rows(&table, query, &variables)}))
    }

    fn as_admin_user(
        &mut self,
        role: &str,
        query: &str,
        variables: Json,
    ) -> Result<Json, CaptureError> {
        self.spend(format!("{role} {query}"))?;
        if query.contains("listElectoralLog") {
            let start = variables["offset"].as_u64().unwrap_or(0) as usize;
            let limit = variables["limit"].as_u64().unwrap_or(0) as usize;
            let page: Vec<Json> = self
                .log_entries
                .iter()
                .skip(start)
                .take(limit)
                .cloned()
                .collect();
            return Ok(json!({"listElectoralLog": {"items": page,
                "total": {"aggregate": {"count": self.log_entries.len()}}}}));
        }
        if query.contains("fetchDocument") {
            let document = variables["document"].as_str().unwrap_or_default();
            return Ok(
                json!({"fetchDocument": {"url": format!("http://s3.invalid/{document}?X-Amz-Signature=x")}}),
            );
        }
        if query.contains("export_election_event") {
            assert_eq!(variables["options"]["include_voters"], json!(false));
            return Ok(json!({"export_election_event": {"document_id": "export",
                "task_execution": {"id": "export-task"}}}));
        }
        Err(CaptureError::new(format!("unexpected {query}")))
    }

    fn download(&mut self, url: &str) -> Result<Vec<u8>, CaptureError> {
        self.spend(url.to_string())?;
        let key = url
            .rsplit('/')
            .next()
            .and_then(|last| last.split('?').next())
            .unwrap_or_default();
        Ok(self.documents.get(key).cloned().unwrap_or_default())
    }
}

struct Root(tempfile::TempDir);

impl Root {
    fn new() -> Self {
        Self(tempfile::tempdir().expect("temporary directory"))
    }

    fn path(&self) -> PathBuf {
        self.0.path().join("evidence")
    }

    fn capture(&self, id: &str, status: &str, source: &str, stack: &mut FakeStack) -> Option<Json> {
        self.capture_event(id, status, source, Some(EVENT), stack)
    }

    fn capture_event(
        &self,
        id: &str,
        status: &str,
        source: &str,
        event: Option<&str>,
        stack: &mut FakeStack,
    ) -> Option<Json> {
        let name = format!("Case {id}");
        let case = Case {
            id,
            name: &name,
            status,
            source,
        };
        capture_case(Some(&self.path()), &case, event, Some(stack))
    }

    fn failed(&self) -> (Json, FakeStack) {
        let mut stack = FakeStack::default();
        let manifest = self
            .capture("s1-s1-t1", "FAIL", "/battery/tally/a.robot", &mut stack)
            .expect("captured");
        (manifest, stack)
    }

    fn read(&self, id: &str, name: &str) -> Json {
        let text = std::fs::read_to_string(self.path().join(id).join(name)).expect("readable");
        serde_json::from_str(&text).expect("JSON")
    }
}

fn names(entries: &Json) -> Vec<String> {
    entries
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["file"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn problems(manifest: &Json) -> Vec<String> {
    manifest["problems"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|problem| problem.as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn a_failed_case_captures_everything_with_the_failed_reason() {
    let root = Root::new();
    let (manifest, _) = root.failed();
    assert_eq!(manifest["reason"], "failed");
    assert_eq!(root.read("s1-s1-t1", MANIFEST), manifest);
    assert_eq!(
        names(&manifest["files"]),
        [
            "event-logs.json",
            "electoral-log.json",
            "tally-results.tar.gz",
            "tally-results.db",
            "results-report.html",
            "results-report.pdf",
            "results-report.json",
            "election-event-export.zip"
        ]
    );
    let views: Vec<(String, String)> = manifest["views"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|view| (view["kind"].to_string(), view["file"].to_string()))
        .collect();
    assert_eq!(
        views,
        [
            ("\"admin-event\"".into(), "\"admin-event.json\"".into()),
            ("\"voter-ballot\"".into(), "\"voter-preview.json\"".into()),
            ("\"admin-tally\"".into(), "\"admin-tally.json\"".into())
        ]
    );
    assert!(problems(&manifest).is_empty());
    assert_eq!(manifest["electionEventId"], EVENT);
    assert_eq!(manifest["version"], 1);
    assert!(!root.path().join("s1-s1-t1/evidence.json.tmp").exists());
    let directory = root.path().join("s1-s1-t1");
    for name in names(&manifest["files"])
        .into_iter()
        .chain(names(&manifest["views"]))
    {
        assert!(NAME.is_match(&name));
        assert!(directory.join(&name).is_file(), "{name}");
    }
}

#[test]
fn the_first_passing_case_of_a_suite_file_is_its_story_sample() {
    let root = Root::new();
    let mut stack = FakeStack::default();
    let first = root.capture("s1-s1-t1", "PASS", "/battery/tally/a.robot", &mut stack);
    let second = root.capture("s1-s1-t2", "PASS", "/battery/tally/a.robot", &mut stack);
    let other = root.capture("s1-s2-t1", "PASS", "/battery/tally/b.robot", &mut stack);
    let failed = root.capture("s1-s1-t3", "FAIL", "/battery/tally/a.robot", &mut stack);
    assert_eq!(first.expect("sample")["reason"], "story-sample");
    assert!(second.is_none());
    assert!(!root.path().join("s1-s1-t2").exists());
    assert_eq!(other.expect("sample")["reason"], "story-sample");
    assert_eq!(failed.expect("failed")["reason"], "failed");
}

#[test]
fn a_failed_case_does_not_use_up_the_suite_files_story_sample() {
    let root = Root::new();
    let mut stack = FakeStack::default();
    root.capture("s1-s1-t1", "FAIL", "a.robot", &mut stack);
    let sample = root.capture("s1-s1-t2", "PASS", "a.robot", &mut stack);
    assert_eq!(sample.expect("sample")["reason"], "story-sample");
}

#[test]
fn nothing_is_captured_without_an_event_or_for_a_skipped_case() {
    let root = Root::new();
    for (status, event) in [
        ("FAIL", None),
        ("PASS", Some("")),
        ("SKIP", Some(EVENT)),
        ("NOT RUN", Some(EVENT)),
    ] {
        let mut stack = FakeStack::default();
        assert!(root
            .capture_event("s1-s1-t1", status, "a.robot", event, &mut stack)
            .is_none());
        assert!(stack.calls.is_empty());
    }
    assert!(!root.path().join("s1-s1-t1").exists());
    let mut stack = FakeStack::default();
    let sample = root.capture("s1-s1-t9", "PASS", "a.robot", &mut stack);
    assert_eq!(sample.expect("sample")["reason"], "story-sample");
}

#[test]
fn capture_is_off_unless_the_lane_names_an_evidence_root() {
    let mut stack = FakeStack::default();
    let case = Case {
        id: "s1-t1",
        name: "Case",
        status: "FAIL",
        source: "a.robot",
    };
    assert!(capture_case(None, &case, Some(EVENT), Some(&mut stack)).is_none());
    assert!(stack.calls.is_empty());
}

#[test]
fn a_second_hook_of_the_same_case_captures_nothing() {
    let root = Root::new();
    root.failed();
    let mut stack = FakeStack::default();
    assert!(root
        .capture("s1-s1-t1", "FAIL", "/battery/tally/a.robot", &mut stack)
        .is_none());
    assert!(stack.calls.is_empty());
    let sample = root.capture("s1-s1-t2", "PASS", "x.robot", &mut stack);
    let again = root.capture("s1-s1-t2", "PASS", "x.robot", &mut stack);
    assert_eq!(sample.expect("sample")["reason"], "story-sample");
    assert!(again.is_none());
}

#[test]
fn an_unusable_test_id_is_not_a_directory() {
    let root = Root::new();
    let mut stack = FakeStack::default();
    assert!(root
        .capture("../escape", "FAIL", "a.robot", &mut stack)
        .is_none());
    assert!(stack.calls.is_empty());
}

#[test]
fn each_failed_source_is_a_problem_and_the_others_still_run() {
    let root = Root::new();
    let mut stack = FakeStack {
        fail: HashSet::from(["listElectoralLog", "export_election_event"]),
        ..FakeStack::default()
    };
    let manifest = root
        .capture("s1-t1", "FAIL", "a.robot", &mut stack)
        .expect("captured");
    assert_eq!(
        problems(&manifest),
        [
            "electoral log: refused listElectoralLog",
            "event export: refused export_election_event"
        ]
    );
    assert!(names(&manifest["views"]).contains(&"admin-tally.json".to_string()));
    assert!(names(&manifest["files"]).contains(&"results-report.html".to_string()));
}

#[test]
fn a_failed_export_task_and_a_document_that_is_no_zip_are_problems() {
    let root = Root::new();
    let mut stack = FakeStack {
        export_status: vec!["RUNNING", "FAILED"],
        ..FakeStack::default()
    };
    let manifest = root
        .capture("s1-t1", "FAIL", "a.robot", &mut stack)
        .expect("captured");
    assert_eq!(
        problems(&manifest),
        ["event export: the export task ended FAILED: Error: Failed to export election event data: no UUID"]
    );
    let mut stack = FakeStack::default();
    stack.documents.insert("export", b"not a zip".to_vec());
    let manifest = root
        .capture("s1-t2", "FAIL", "a.robot", &mut stack)
        .expect("captured");
    assert_eq!(
        problems(&manifest),
        ["event export: the exported document is not a zip archive"]
    );
}

#[test]
fn capture_keeps_to_its_time_budget() {
    // Every request takes 7 s: the 60 s run out during the tally documents. The request
    // under way finishes (the stack's own requests time out at the deadline); none starts after.
    let root = Root::new();
    let mut stack = FakeStack {
        cost: 7.0,
        ..FakeStack::default()
    };
    let manifest = root
        .capture("s1-t1", "FAIL", "a.robot", &mut stack)
        .expect("captured");
    assert!(stack.time <= CAPTURE_SECONDS + 7.0, "{}", stack.time);
    let problems = problems(&manifest);
    assert!(problems.iter().any(|p| p.contains("used up its 60 s")));
    assert!(problems
        .last()
        .is_some_and(|p| p.starts_with("event export: skipped")));
    assert!(root.path().join("s1-t1").join(MANIFEST).is_file());
}

#[test]
fn an_export_task_that_does_not_finish_in_time_is_a_problem() {
    let root = Root::new();
    let mut stack = FakeStack {
        export_status: vec!["RUNNING"; 100],
        ..FakeStack::default()
    };
    let manifest = root
        .capture("s1-t1", "FAIL", "a.robot", &mut stack)
        .expect("captured");
    assert_eq!(
        problems(&manifest),
        ["event export: the export task was still RUNNING when the capture's time ran out"]
    );
    assert!(stack.time < CAPTURE_SECONDS);
}

#[test]
fn files_over_the_size_limits_are_left_out() {
    let root = Root::new();
    let mut stack = FakeStack::default();
    stack
        .documents
        .insert("pdf", vec![b'x'; FILE_LIMIT.saturating_add(1)]);
    stack.documents.insert("db", vec![b'y'; 10_000]);
    stack.documents.insert("export", zipped(45_000));
    let directory = root.path().join("s1-t1");
    std::fs::create_dir_all(&directory).expect("directory");
    let mut capture = Capture::new(directory.clone(), &mut stack, CAPTURE_SECONDS);
    capture.test_limit = 60_000;
    collect(&mut capture, EVENT);
    let manifest = capture
        .finish("s1-t1", "Case", "failed", EVENT, Some("ovcs"))
        .expect("manifest");
    let files = names(&manifest["files"]);
    assert!(!files.contains(&"results-report.pdf".to_string()));
    assert!(files.contains(&"tally-results.db".to_string()));
    assert!(!files.contains(&"election-event-export.zip".to_string()));
    let problems = problems(&manifest);
    assert!(problems
        .iter()
        .any(|p| p.contains("results-report.pdf has") && p.contains("more than a file may have")));
    assert!(problems
        .iter()
        .any(|p| p.contains("more than the case's evidence may still hold")));
    assert!(!directory.join("results-report.pdf").exists());
}

#[test]
fn an_unwritable_root_never_fails() {
    let root = Root::new();
    std::fs::create_dir_all(root.0.path()).expect("directory");
    let blocked = root.0.path().join("blocked");
    std::fs::File::create(&blocked)
        .and_then(|mut file| file.write_all(b"a file, not a directory"))
        .expect("file");
    let case = Case {
        id: "s1-t1",
        name: "Case",
        status: "FAIL",
        source: "a.robot",
    };
    let mut stack = FakeStack::default();
    assert!(capture_case(Some(&blocked), &case, Some(EVENT), Some(&mut stack)).is_none());
}

#[test]
fn an_untallied_unpublished_event_has_only_its_event_view_logs_and_export() {
    let root = Root::new();
    let mut stack = FakeStack {
        tallied: false,
        published: false,
        ..FakeStack::default()
    };
    let manifest = root
        .capture("s1-t1", "FAIL", "a.robot", &mut stack)
        .expect("captured");
    assert_eq!(names(&manifest["views"]), ["admin-event.json"]);
    let kinds: Vec<&str> = manifest["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|file| file["kind"].as_str())
        .collect();
    assert_eq!(kinds, ["event-log", "electoral-log", "event-export"]);
    assert!(problems(&manifest).is_empty());
}

#[test]
fn a_long_electoral_log_is_read_page_by_page() {
    let root = Root::new();
    let mut stack = FakeStack {
        log_entries: (0..1203)
            .map(
                |index| json!({"id": index, "statement_kind": "K", "message": "m", "user_id": "u"}),
            )
            .collect(),
        ..FakeStack::default()
    };
    root.capture("s1-t1", "FAIL", "a.robot", &mut stack);
    let log = root.read("s1-t1", "electoral-log.json");
    assert_eq!(log["total"], 1203);
    let ids: Vec<u64> = log["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["id"].as_u64())
        .collect();
    assert_eq!(ids, (0..1203).collect::<Vec<u64>>());
}

#[test]
fn the_admin_views_have_the_contract_shape_and_table_columns() {
    let root = Root::new();
    root.failed();
    let event = root.read("s1-s1-t1", "admin-event.json");
    let keys: Vec<&String> = event.as_object().expect("object").keys().collect();
    assert_eq!(
        keys,
        [
            "version",
            "tenantId",
            "electionEvent",
            "elections",
            "contests",
            "candidates",
            "areas",
            "areaContests"
        ]
    );
    assert_eq!(
        (
            &event["version"],
            &event["tenantId"],
            &event["electionEvent"]["id"]
        ),
        (&json!(1), &json!(TENANT), &json!(EVENT))
    );
    assert!(event["electionEvent"].get("relation").is_none());
    let tally = root.read("s1-s1-t1", "admin-tally.json");
    let keys: Vec<&String> = tally.as_object().expect("object").keys().collect();
    assert_eq!(
        keys,
        [
            "version",
            "tenantId",
            "electionEventId",
            "tallySession",
            "executions",
            "results"
        ]
    );
    let results: Vec<&String> = tally["results"]
        .as_object()
        .expect("object")
        .keys()
        .collect();
    assert_eq!(
        results,
        [
            "elections",
            "contests",
            "candidates",
            "areas",
            "areaContests",
            "areaCandidates"
        ]
    );
    assert_eq!(
        tally["results"]["areaCandidates"][0]["results_event_id"],
        RESULTS
    );
    assert_eq!(names(&json!([])), Vec::<String>::new());
    let executions: Vec<&str> = tally["executions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(executions, ["first", "last"]);
}

#[test]
fn the_voter_preview_is_a_show_message_for_one_area() {
    let root = Root::new();
    root.failed();
    let message = root.read("s1-s1-t1", "voter-preview.json");
    for (key, value) in [
        ("protocol", json!("sequent.voter-preview")),
        ("version", json!(2)),
        ("type", json!("show")),
        ("screen", json!("start")),
        ("channel", json!("online")),
        ("areaId", json!(AREA_A)),
        ("electionId", json!(ELECTION)),
        ("language", json!("es")),
        ("languages", json!(["en", "es"])),
    ] {
        assert_eq!(message[key], value, "{key}");
    }
    let document = &message["document"];
    let mut keys: Vec<&String> = document.as_object().expect("object").keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "ballot_styles",
            "documents",
            "election_event",
            "elections",
            "support_materials"
        ]
    );
    assert_eq!(document["ballot_styles"][0]["area_id"], AREA_A);
    assert_eq!(document["ballot_styles"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        document["elections"],
        json!([{"id": ELECTION, "election_event_id": EVENT, "status": {"voting_status": "OPEN"},
                "presentation": {}}])
    );
    assert_eq!(document["election_event"]["id"], EVENT);
}

#[test]
fn preview_area_and_languages() {
    let styles = [
        json!({"area_id": "b"}),
        json!({"area_id": "c"}),
        json!({"area_id": "c"}),
        json!({"area_id": "a"}),
    ];
    assert_eq!(preview_area(&styles).as_deref(), Some("c"));
    assert_eq!(
        languages_of(&json!({"presentation": null})),
        ("en".to_string(), vec!["en".to_string()])
    );
    assert_eq!(
        languages_of(&json!({"presentation": {"language_conf": {"default_language_code": "fr"}}})),
        ("fr".to_string(), vec!["fr".to_string()])
    );
    assert_eq!(
        languages_of(&json!({"presentation": {"language_conf": {
            "enabled_language_codes": ["en", "es"], "default_language_code": "cat"}}})),
        ("en".to_string(), vec!["en".to_string(), "es".to_string()])
    );
}

#[test]
fn no_evidence_file_carries_a_credential() {
    let root = Root::new();
    let mut stack = FakeStack::default();
    stack.log_entries[0]["message"] = json!(format!("login {JWT}"));
    root.capture("s1-t1", "FAIL", "a.robot", &mut stack);
    for entry in std::fs::read_dir(root.path().join("s1-t1")).expect("directory") {
        let path = entry.expect("entry").path();
        let text = String::from_utf8_lossy(&std::fs::read(&path).expect("file")).into_owned();
        for secret in ["hunter2", "datafix:", JWT, "X-Amz-Signature", "signing_key"] {
            assert!(!text.contains(secret), "{} holds {secret}", path.display());
        }
    }
    let logs = std::fs::read_to_string(root.path().join("s1-t1/event-logs.json")).expect("logs");
    assert!(logs.contains("<redacted token>"));
    assert_eq!(
        root.read("s1-t1", "admin-event.json")["electionEvent"]["annotations"],
        json!({"kept": "yes"})
    );
}

#[test]
fn sanitize_masks_drops_and_redacts() {
    let pem = "-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----";
    let value = json!({
        "client_secret": "abc", "password": {"value": "p"}, "token_count": 0, "is_secret": true,
        "empty_token": null, "randomness": [1], "datafix:id": "x",
        "nested": [{"api_key": "k"}, pem], "public_key": "pub",
    });
    assert_eq!(
        sanitize(&value),
        json!({"client_secret": "<redacted>", "password": "<redacted>",
               "token_count": "<redacted>", "is_secret": true, "empty_token": null,
               "nested": [{"api_key": "<redacted>"}, "<redacted>"], "public_key": "pub"})
    );
}

#[test]
fn problems_carry_no_token() {
    let mut stack = FakeStack::default();
    let mut capture = Capture::new(PathBuf::from("/nowhere"), &mut stack, CAPTURE_SECONDS);
    capture.problem(
        "electoral log",
        &format!("Hasura answered: Bearer {JWT}\n refused"),
    );
    assert_eq!(
        capture.problems,
        ["electoral log: Hasura answered: Bearer <redacted token> refused"]
    );
}

#[test]
fn the_electoral_log_and_documents_use_the_administrators_roles() {
    let root = Root::new();
    let (_, stack) = root.failed();
    for role in [LOG_ROLE, DOCUMENT_ROLE, EXPORT_ROLE] {
        assert!(
            stack
                .calls
                .iter()
                .any(|call| call.starts_with(&format!("{role} "))),
            "{role}"
        );
    }
    assert_eq!(LOG_ROLE, "admin-user");
}

#[test]
fn the_export_zip_leaves_out_the_protocol_manager_keys() {
    let root = Root::new();
    let (manifest, _) = root.failed();
    let export = manifest["files"]
        .as_array()
        .expect("files")
        .iter()
        .find(|entry| entry["kind"] == "event-export")
        .expect("export")
        .clone();
    assert_eq!(
        export["label"],
        "Election event export without the protocol manager keys"
    );
    let bytes = std::fs::read(root.path().join("s1-s1-t1/election-event-export.zip")).expect("zip");
    assert!(!bytes.windows(11).any(|window| window == b"signing_key"));
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).expect("zip");
    let mut members: Vec<&str> = archive.file_names().collect();
    members.sort_unstable();
    assert_eq!(members, ["export.json", "publication_files/p/event.json"]);
    let mut event = String::new();
    std::io::Read::read_to_string(
        &mut archive
            .by_name("publication_files/p/event.json")
            .expect("member"),
        &mut event,
    )
    .expect("read");
    assert_eq!(event, "{}");
    let plain = {
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive
            .start_file("export.json", zip::write::SimpleFileOptions::default())
            .expect("member");
        archive.finish().expect("zip").into_inner()
    };
    assert_eq!(
        without_secret_members(plain.clone()).expect("zip"),
        (plain, Vec::new())
    );
    assert!(without_secret_members(b"PK not a zip".to_vec()).is_err());
}

#[test]
fn the_tally_archive_is_named_by_its_bytes() {
    assert_eq!(
        archive_type("tally-results.tar.gz", "application/gzip", b"\x1f\x8b..."),
        ("tally-results.tar.gz", "application/gzip")
    );
    assert_eq!(
        archive_type("tally-results.tar.gz", "application/gzip", b"output/"),
        ("tally-results.tar", "application/x-tar")
    );
    assert_eq!(
        archive_type("results-report.pdf", "application/pdf", b"%PDF"),
        ("results-report.pdf", "application/pdf")
    );
    let root = Root::new();
    let mut stack = FakeStack::default();
    let mut tar = b"output/".to_vec();
    tar.extend(vec![0; 600]);
    stack.documents.insert("tar", tar);
    let manifest = root
        .capture("s1-t1", "FAIL", "a.robot", &mut stack)
        .expect("captured");
    let archive = manifest["files"]
        .as_array()
        .expect("files")
        .iter()
        .find(|entry| entry["label"] == "Tally results archive")
        .expect("archive")
        .clone();
    assert_eq!(archive["file"], "tally-results.tar");
    assert_eq!(archive["mediaType"], "application/x-tar");
}
