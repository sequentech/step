// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! The configuration package schedule as a project: exact mapping, the
//! permissions it needs, and imports that can be repeated.
use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use sequent_plugin_api::{
    Audit, AuditEvent, Clock, HistoryScope, Plugin, PluginError, Record, RecordStore,
};
use sequent_plugin_projects::application::{operations, MANAGE, MANIFEST};
use sequent_plugin_projects::domain::{TaskKind, TaskStatus};
use sequent_plugin_projects::schedule::{map, ScheduleSource};
use sequent_plugin_projects::Projects;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use uuid::Uuid;

const POST_A: &str = "6f1c1d9e-0000-4000-8000-00000000000a";
const POST_B: &str = "6f1c1d9e-0000-4000-8000-00000000000b";
const HEADER: &str = "id,tenant_id,election_event_id,created_at,stopped_at,archived_at,labels,annotations,event_processor,cron_config,event_payload,task_id\n";

/// One row exactly as `json_csv` in sequent-core writes it: every field a
/// JSON literal, strings and objects quoted with doubled quotes.
fn row(id: &str, processor: &str, at: &str, election: Option<&str>, name: Option<&str>) -> String {
    let quoted = |value: Value| format!("\"{}\"", value.to_string().replace('"', "\"\""));
    let annotations = name.map_or("null".to_owned(), |name| {
        quoted(json!({ "janitor.event_name": name }))
    });
    format!(
        "{},{},{},{},null,null,null,{},{},{},{},{}\n",
        quoted(json!(id)),
        quoted(json!("90505c8a-23a9-4cdf-a26b-4e19f6a097d5")),
        quoted(json!("11111111-1111-4111-8111-111111111111")),
        quoted(json!("2028-01-01T00:00:00+00:00")),
        annotations,
        quoted(json!(processor)),
        quoted(json!({ "cron": null, "scheduled_date": at, "timezone": "Asia/Manila" })),
        quoted(json!({ "election_id": election })),
        quoted(json!(format!("task-{id}"))),
    )
}

fn schedule(voting_end: &str, with_tally: bool) -> String {
    let mut text = HEADER.to_owned();
    text += &row(
        "e1",
        "START_READINESS_TEST",
        "2028-03-01T09:00:00+08:00",
        Some(POST_A),
        Some("ERT opens"),
    );
    text += &row(
        "e2",
        "END_READINESS_TEST",
        "2028-03-01T17:00:00+08:00",
        Some(POST_A),
        None,
    );
    text += &row(
        "e3",
        "START_VOTING_PERIOD",
        "2028-04-10T08:00:00+08:00",
        Some(POST_A),
        None,
    );
    text += &row("e4", "END_VOTING_PERIOD", voting_end, Some(POST_A), None);
    text += &row(
        "e5",
        "START_VOTING_PERIOD",
        "2028-04-10T08:00:00+08:00",
        Some(POST_B),
        None,
    );
    text += &row(
        "e6",
        "START_TEST_VOTING",
        "2028-03-20T08:00:00+08:00",
        None,
        None,
    );
    if with_tally {
        text += &row(
            "e7",
            "ALLOW_TALLY",
            "2028-05-09T19:00:00+08:00",
            Some(POST_A),
            None,
        );
    }
    // Stopped events are not part of the plan.
    text += &row(
        "e8",
        "START_LOCKDOWN_PERIOD",
        "2028-02-01T00:00:00+08:00",
        None,
        None,
    )
    .replacen(
        ",null,null,null,",
        ",\"\"\"2028-01-02T00:00:00Z\"\"\",null,null,",
        1,
    );
    text
}

fn elections() -> HashMap<String, String> {
    HashMap::from([(POST_A.to_owned(), "Post Madrid".to_owned())])
}

#[test]
fn maps_the_package_member_exactly_and_in_time_order() {
    let mapping = map(&schedule("2028-05-09T18:00:00+08:00", true), &elections()).unwrap();
    assert!(mapping.errors.is_empty(), "{:?}", mapping.errors);
    assert_eq!(mapping.timezone.as_deref(), Some("Asia/Manila"));
    assert_eq!(mapping.skipped.len(), 1);
    let summary: Vec<_> = mapping
        .tasks
        .iter()
        .map(|planned| {
            (
                planned.key.as_str(),
                planned.task.title.as_str(),
                planned.task.kind.clone(),
                planned.task.start.as_str(),
                planned.task.end.as_deref(),
                planned.task.order,
            )
        })
        .collect();
    let a = format!("readiness-test/{POST_A}");
    let tv = "test-voting/event".to_owned();
    let va = format!("voting-period/{POST_A}");
    let vb = format!("voting-period/{POST_B}");
    let ta = format!("allow-tally/{POST_A}");
    assert_eq!(
        summary,
        vec![
            (
                a.as_str(),
                "Election Readiness Test — Post Madrid",
                TaskKind::Task,
                "2028-03-01T09:00:00+08:00",
                Some("2028-03-01T17:00:00+08:00"),
                0
            ),
            (
                tv.as_str(),
                "Test voting starts",
                TaskKind::Milestone,
                "2028-03-20T08:00:00+08:00",
                None,
                10
            ),
            (
                va.as_str(),
                "Voting — Post Madrid",
                TaskKind::Task,
                "2028-04-10T08:00:00+08:00",
                Some("2028-05-09T18:00:00+08:00"),
                20
            ),
            (
                vb.as_str(),
                "Voting starts — election 6f1c1d9e",
                TaskKind::Milestone,
                "2028-04-10T08:00:00+08:00",
                None,
                30
            ),
            (
                ta.as_str(),
                "Tally allowed — Post Madrid",
                TaskKind::Milestone,
                "2028-05-09T19:00:00+08:00",
                None,
                40
            ),
        ]
    );
    let first = &mapping.tasks[0].task;
    assert_eq!(first.status, TaskStatus::NotStarted);
    assert_eq!(first.source.as_deref(), Some(a.as_str()));
    assert!(first.notes.contains("START_READINESS_TEST (ERT opens)"));
    assert!(first
        .notes
        .contains("does not change the election's scheduled events"));
    // The same file always maps the same way, whatever its row order.
    let original = schedule("2028-05-09T18:00:00+08:00", true);
    let mut lines: Vec<&str> = original.lines().skip(1).collect::<Vec<_>>();
    lines.reverse();
    let reversed = format!("{HEADER}{}\n", lines.join("\n"));
    assert_eq!(map(&reversed, &elections()).unwrap().tasks, mapping.tasks);
}

#[test]
fn reports_every_row_that_does_not_fit_a_plan() {
    let mut text = HEADER.to_owned();
    text += &row(
        "x1",
        "START_VOTING_PERIOD",
        "2028-04-10T08:00:00+08:00",
        Some(POST_A),
        None,
    );
    text += &row(
        "x2",
        "END_VOTING_PERIOD",
        "2028-04-09T08:00:00+08:00",
        Some(POST_A),
        None,
    );
    text += &row(
        "x3",
        "DO_SOMETHING",
        "2028-04-10T08:00:00+08:00",
        None,
        None,
    );
    text += &row("x4", "ALLOW_TALLY", "2028-04-10T08:00:00", None, None);
    text += &row(
        "x5",
        "ALLOW_TALLY",
        "2028-04-11T08:00:00+08:00",
        Some(POST_B),
        None,
    );
    text += &row(
        "x6",
        "ALLOW_TALLY",
        "2028-04-12T08:00:00+08:00",
        Some(POST_B),
        None,
    );
    text += &row(
        "x7",
        "ALLOW_INIT_REPORT",
        "2028-04-12T08:00:00+08:00",
        None,
        None,
    )
    .replace("\"\"cron\"\":null", "\"\"cron\"\":\"\"0 * * * *\"\"");
    let mapping = map(&text, &HashMap::new()).unwrap();
    let lines: Vec<u64> = mapping.errors.iter().map(|error| error.line).collect();
    assert_eq!(lines, vec![4, 5, 8, 7, 3], "{:?}", mapping.errors);
    assert!(mapping.errors[0]
        .message
        .contains("not a known scheduled event"));
    assert!(mapping.errors[2].message.contains("cron"));
    assert!(mapping.errors[3].message.contains("more than once"));
    assert!(mapping.errors[4].message.contains("must be after"));

    assert!(map("title,start\nA,B\n", &HashMap::new()).is_err());
    assert!(map(&"x".repeat(1_048_577), &HashMap::new()).is_err());
    let long = HashMap::from([(POST_A.to_owned(), "x".repeat(151))]);
    assert!(map(HEADER, &long).is_err());
}

/// An in-memory host with the record store's version checks and audit trail.
#[derive(Default)]
struct Host {
    records: Mutex<BTreeMap<Uuid, Record>>,
    events: Mutex<Vec<AuditEvent>>,
}

impl Host {
    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2028, 1, 1, 0, 0, 0).unwrap()
    }
    fn event(&self, action: &str, record_id: Option<Uuid>, after: Option<Value>) {
        let mut events = self.events.lock().unwrap();
        let id = events.len() as i64 + 1;
        events.push(AuditEvent {
            id,
            record_id,
            parent_id: None,
            action: action.into(),
            actor: "user".into(),
            actor_name: "user".into(),
            at: Self::at(),
            before: None,
            after,
        });
    }
    fn snapshot(&self) -> Vec<(Uuid, i32, Value)> {
        let records = self.records.lock().unwrap();
        records
            .values()
            .map(|record| (record.id, record.version, record.data.clone()))
            .collect()
    }
}

#[async_trait]
impl RecordStore for Host {
    async fn get(&self, kind: &str, id: Uuid) -> Result<Record, PluginError> {
        let records = self.records.lock().unwrap();
        records
            .get(&id)
            .filter(|record| record.kind == kind)
            .cloned()
            .ok_or(PluginError::NotFound)
    }
    async fn list(
        &self,
        kind: &str,
        parent: Option<Uuid>,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<Record>, PluginError> {
        let records = self.records.lock().unwrap();
        Ok(records
            .values()
            .filter(|record| record.kind == kind && record.parent_id == parent)
            .skip(offset as usize)
            .take(limit as usize)
            .cloned()
            .collect())
    }
    async fn create(
        &self,
        kind: &str,
        id: Uuid,
        parent: Option<Uuid>,
        data: Value,
    ) -> Result<Record, PluginError> {
        let record = Record {
            id,
            kind: kind.into(),
            parent_id: parent,
            data,
            version: 1,
            created_at: Self::at(),
            updated_at: Self::at(),
            updated_by: "user".into(),
            updated_by_name: "user".into(),
        };
        {
            let mut records = self.records.lock().unwrap();
            if records.contains_key(&id) {
                return Err(PluginError::Storage("duplicate key".into()));
            }
            records.insert(id, record.clone());
        }
        self.event("create", Some(id), Some(record.data.clone()));
        Ok(record)
    }
    async fn replace(
        &self,
        kind: &str,
        id: Uuid,
        version: i32,
        data: Value,
    ) -> Result<Record, PluginError> {
        let saved = {
            let mut records = self.records.lock().unwrap();
            let record = records
                .get_mut(&id)
                .filter(|record| record.kind == kind)
                .ok_or(PluginError::NotFound)?;
            if record.version != version {
                return Err(PluginError::Conflict(Box::new(record.clone())));
            }
            record.version += 1;
            record.data = data;
            record.clone()
        };
        self.event("update", Some(id), Some(saved.data.clone()));
        Ok(saved)
    }
    async fn delete(&self, kind: &str, id: Uuid, version: i32) -> Result<(), PluginError> {
        {
            let mut records = self.records.lock().unwrap();
            let record = records
                .get(&id)
                .filter(|record| record.kind == kind)
                .ok_or(PluginError::NotFound)?;
            if record.version != version {
                return Err(PluginError::Conflict(Box::new(record.clone())));
            }
            records.remove(&id);
        }
        self.event("delete", Some(id), None);
        Ok(())
    }
}

#[async_trait]
impl Audit for Host {
    async fn record(
        &self,
        action: &str,
        record_id: Option<Uuid>,
        _before: Option<Value>,
        after: Option<Value>,
    ) -> Result<(), PluginError> {
        self.event(action, record_id, after);
        Ok(())
    }
    async fn history(
        &self,
        _scope: HistoryScope,
        _before_id: Option<i64>,
        _limit: u32,
    ) -> Result<Vec<AuditEvent>, PluginError> {
        Ok(self.events.lock().unwrap().clone())
    }
}

impl Clock for Host {
    fn now(&self) -> DateTime<Utc> {
        Self::at()
    }
    fn new_id(&self) -> Uuid {
        Uuid::new_v4()
    }
}

fn source(revision: u64, digit: char) -> ScheduleSource {
    ScheduleSource {
        key: "CFG-PH-2028".into(),
        revision,
        sha256: digit.to_string().repeat(64),
    }
}

fn request(source: &ScheduleSource, text: &str) -> Value {
    json!({
        "source": source,
        "name": "Overseas voting 2028",
        "timezone": null,
        "schedule": text,
        "elections": elections(),
    })
}

async fn run(host: &Host, operation: &str, value: Value) -> Result<Value, PluginError> {
    Projects.execute(operation, value, host).await
}

fn counts(value: &Value) -> (u64, u64, u64, u64, u64) {
    let counts = value
        .get("counts")
        .or_else(|| value.pointer("/import/counts"))
        .unwrap();
    let get = |name: &str| counts[name].as_u64().unwrap();
    (
        get("create"),
        get("update"),
        get("unchanged"),
        get("delete"),
        get("kept"),
    )
}

#[test]
fn schedule_imports_are_host_only_and_need_the_manage_permission() {
    for name in [
        operations::PREVIEW_SCHEDULE_IMPORT,
        operations::IMPORT_SCHEDULE,
    ] {
        assert_eq!(MANIFEST.host_operation(name).unwrap().permission, MANAGE);
        // Host-only: a client request through the gateway can't name them.
        assert!(matches!(
            MANIFEST.operation(name),
            Err(PluginError::NotFound)
        ));
    }
    MANIFEST.check_compatible().unwrap();
}

#[test]
fn the_plugin_cannot_reach_election_scheduling() {
    // Planning tasks are plugin records only: the crate has no dependency
    // through which it could create, change or run a scheduled event.
    let manifest = include_str!("../Cargo.toml");
    for crate_name in [
        "sequent-core",
        "windmill",
        "harvest",
        "electoral-log",
        "tokio-postgres",
    ] {
        assert!(!manifest.contains(crate_name), "{crate_name}");
    }
    let mapping = map(&schedule("2028-05-09T18:00:00+08:00", true), &elections()).unwrap();
    for planned in mapping.tasks {
        let stored = serde_json::to_value(&planned.task).unwrap();
        let mut keys: Vec<&str> = stored
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec!["end", "notes", "order", "source", "start", "status", "title", "type"]
        );
    }
}

#[tokio::test]
async fn import_then_reimport_is_idempotent_and_keeps_planning_edits() {
    let host = Host::default();
    let first = schedule("2028-05-09T18:00:00+08:00", true);

    let preview = run(
        &host,
        operations::PREVIEW_SCHEDULE_IMPORT,
        request(&source(3, 'a'), &first),
    )
    .await
    .unwrap();
    assert_eq!(preview["valid"], json!(true), "{preview}");
    assert_eq!(preview["project_exists"], json!(false));
    assert_eq!(preview["timezone"], json!("Asia/Manila"));
    assert_eq!(counts(&preview), (5, 0, 0, 0, 0));
    assert!(host.snapshot().is_empty(), "a preview writes nothing");

    let imported = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(3, 'a'), &first),
    )
    .await
    .unwrap();
    let project_id: Uuid = serde_json::from_value(imported["project"]["id"].clone()).unwrap();
    assert_eq!(project_id, source(3, 'a').project_id());
    assert_eq!(counts(&imported), (5, 0, 0, 0, 0));
    assert_eq!(host.snapshot().len(), 6);

    // The same package again changes no record.
    let before = host.snapshot();
    let again = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(3, 'a'), &first),
    )
    .await
    .unwrap();
    assert_eq!(counts(&again), (0, 0, 5, 0, 0));
    assert_eq!(host.snapshot(), before);
    let audit = host.events.lock().unwrap().clone();
    assert_eq!(audit.last().unwrap().action, "import-schedule");

    // People plan on the imported tasks and add their own.
    let detail = run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
        .await
        .unwrap();
    let voting = detail["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["data"]["title"] == json!("Voting — Post Madrid"))
        .unwrap()
        .clone();
    let mut edited = voting["data"].clone();
    edited["status"] = json!("in_progress");
    edited["notes"] = json!("Courier booked");
    edited.as_object_mut().unwrap().remove("source");
    let saved = run(
        &host,
        operations::SAVE_TASK,
        json!({ "project_id": project_id, "id": voting["id"], "expected_version": voting["version"], "task": edited }),
    )
    .await
    .unwrap();
    assert_eq!(
        saved["data"]["source"], voting["data"]["source"],
        "an edit keeps the link"
    );
    run(
        &host,
        operations::SAVE_TASK,
        json!({ "project_id": project_id, "id": null, "expected_version": null, "task": {
            "title": "Print manuals", "type": "milestone", "start": "2028-03-05T09:00:00+08:00",
            "end": null, "status": "not_started", "notes": "", "order": 5 } }),
    )
    .await
    .unwrap();

    // Revision 4 moves the end of voting and drops the tally milestone.
    let second = schedule("2028-05-10T18:00:00+08:00", false);
    let preview = run(
        &host,
        operations::PREVIEW_SCHEDULE_IMPORT,
        request(&source(4, 'b'), &second),
    )
    .await
    .unwrap();
    assert_eq!(counts(&preview), (0, 1, 3, 1, 1));
    let updated = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(4, 'b'), &second),
    )
    .await
    .unwrap();
    assert_eq!(counts(&updated), (0, 1, 3, 1, 1));
    let detail = run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
        .await
        .unwrap();
    let tasks = detail["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 5);
    let voting = tasks
        .iter()
        .find(|task| task["data"]["title"] == json!("Voting — Post Madrid"))
        .unwrap();
    assert_eq!(voting["data"]["end"], json!("2028-05-10T18:00:00+08:00"));
    assert_eq!(voting["data"]["status"], json!("in_progress"));
    assert_eq!(voting["data"]["notes"], json!("Courier booked"));
    assert!(tasks
        .iter()
        .any(|task| task["data"]["title"] == json!("Print manuals")));
    assert!(!tasks
        .iter()
        .any(|task| task["data"]["title"] == json!("Tally allowed — Post Madrid")));
    assert_eq!(detail["project"]["data"]["source"]["revision"], json!(4));
    assert_eq!(
        detail["project"]["data"]["name"],
        json!("Overseas voting 2028")
    );

    // An older revision, or the same revision from other bytes, is refused
    // and writes nothing.
    let before = host.snapshot();
    for stale in [source(3, 'a'), source(4, 'c')] {
        let preview = run(
            &host,
            operations::PREVIEW_SCHEDULE_IMPORT,
            request(&stale, &second),
        )
        .await
        .unwrap();
        assert_eq!(preview["valid"], json!(false));
        assert!(
            run(&host, operations::IMPORT_SCHEDULE, request(&stale, &second))
                .await
                .is_err()
        );
    }
    assert_eq!(host.snapshot(), before);
}

/// `schedule` with every time written as the same instant in UTC, as a
/// package exported on another machine can write it.
fn in_utc(schedule: &str) -> String {
    [
        ("2028-03-01T09:00:00+08:00", "2028-03-01T01:00:00Z"),
        ("2028-03-01T17:00:00+08:00", "2028-03-01T09:00:00Z"),
        ("2028-04-10T08:00:00+08:00", "2028-04-10T00:00:00Z"),
        ("2028-05-09T18:00:00+08:00", "2028-05-09T10:00:00Z"),
        ("2028-03-20T08:00:00+08:00", "2028-03-20T00:00:00Z"),
        ("2028-05-09T19:00:00+08:00", "2028-05-09T11:00:00Z"),
    ]
    .iter()
    .fold(schedule.to_owned(), |text, (local, utc)| {
        text.replace(local, utc)
    })
}

/// A reimport never undoes the operators' progress: the status, notes and
/// order they set survive it, and a time the package writes as the same
/// instant in another offset changes nothing, so the task keeps the time
/// as it was. Only a time the package really moves is updated.
#[tokio::test]
async fn a_reimport_keeps_operator_progress_and_times() {
    let host = Host::default();
    let first = schedule("2028-05-09T18:00:00+08:00", true);
    let imported = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(3, 'a'), &first),
    )
    .await
    .unwrap();
    let project_id: Uuid = serde_json::from_value(imported["project"]["id"].clone()).unwrap();
    let voting = |detail: &Value| {
        detail["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["data"]["title"] == json!("Voting — Post Madrid"))
            .unwrap()
            .clone()
    };
    let detail = run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
        .await
        .unwrap();
    let task = voting(&detail);
    let mut edited = task["data"].clone();
    edited["status"] = json!("done");
    edited["notes"] = json!("Ballots delivered");
    edited["order"] = json!(42);
    edited.as_object_mut().unwrap().remove("source");
    run(
        &host,
        operations::SAVE_TASK,
        json!({ "project_id": project_id, "id": task["id"], "expected_version": task["version"], "task": edited }),
    )
    .await
    .unwrap();
    let detail = run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
        .await
        .unwrap();
    let planned = voting(&detail);

    // The same instants in UTC: nothing changes, not even how a time reads.
    let before = host.snapshot();
    let same = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(4, 'b'), &in_utc(&first)),
    )
    .await
    .unwrap();
    assert_eq!(counts(&same), (0, 0, 5, 0, 0));
    let detail = run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
        .await
        .unwrap();
    let after = voting(&detail);
    assert_eq!(after["data"], planned["data"]);
    assert_eq!(after["data"]["start"], json!("2028-04-10T08:00:00+08:00"));
    assert_eq!(after["data"]["end"], json!("2028-05-09T18:00:00+08:00"));
    // Only the project records the new revision; no task is written.
    let tasks = |snapshot: Vec<(Uuid, i32, Value)>| {
        snapshot
            .into_iter()
            .filter(|(id, _, _)| *id != project_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(tasks(host.snapshot()), tasks(before));

    // A revision that moves the close updates that time and keeps the rest.
    let third = schedule("2028-05-10T18:00:00+08:00", true);
    let moved = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(5, 'c'), &third),
    )
    .await
    .unwrap();
    assert_eq!(counts(&moved), (0, 1, 4, 0, 0));
    let detail = run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
        .await
        .unwrap();
    let after = voting(&detail);
    assert_eq!(after["data"]["end"], json!("2028-05-10T18:00:00+08:00"));
    assert_eq!(after["data"]["start"], json!("2028-04-10T08:00:00+08:00"));
    assert_eq!(after["data"]["status"], json!("done"));
    assert_eq!(after["data"]["notes"], json!("Ballots delivered"));
    assert_eq!(after["data"]["order"], json!(42));
}

#[tokio::test]
async fn clients_cannot_forge_or_move_a_schedule_link() {
    let host = Host::default();
    let text = schedule("2028-05-09T18:00:00+08:00", true);
    let imported = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(1, 'a'), &text),
    )
    .await
    .unwrap();
    let project_id = imported["project"]["id"].clone();
    let task = json!({
        "title": "Fake", "type": "milestone", "start": "2028-03-05T09:00:00+08:00",
        "end": null, "status": "not_started", "notes": "", "order": 5,
        "source": format!("voting-period/{POST_A}"),
    });
    let created = run(
        &host,
        operations::SAVE_TASK,
        json!({ "project_id": project_id, "id": null, "expected_version": null, "task": task }),
    )
    .await;
    assert!(matches!(created, Err(PluginError::InvalidInput(_))));

    let detail = run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
        .await
        .unwrap();
    let first = detail["tasks"][0].clone();
    let mut moved = first["data"].clone();
    moved["source"] = json!(format!("voting-period/{POST_B}"));
    let replaced = run(
        &host,
        operations::SAVE_TASK,
        json!({ "project_id": project_id, "id": first["id"], "expected_version": first["version"], "task": moved }),
    )
    .await;
    assert!(matches!(replaced, Err(PluginError::InvalidInput(_))));
}

#[tokio::test]
async fn a_new_project_needs_one_timezone_and_a_valid_source() {
    let host = Host::default();
    let text = schedule("2028-05-09T18:00:00+08:00", true).replace("Asia/Manila", "Europe/Madrid");
    let mixed = text.replacen("Europe/Madrid", "Asia/Manila", 1);
    let preview = run(
        &host,
        operations::PREVIEW_SCHEDULE_IMPORT,
        request(&source(1, 'a'), &mixed),
    )
    .await
    .unwrap();
    assert_eq!(preview["valid"], json!(false));
    let mut chosen = request(&source(1, 'a'), &mixed);
    chosen["timezone"] = json!("Asia/Manila");
    let preview = run(&host, operations::PREVIEW_SCHEDULE_IMPORT, chosen)
        .await
        .unwrap();
    assert_eq!(preview["valid"], json!(true), "{preview}");

    let mut bad = source(1, 'a');
    bad.sha256 = "ABC".into();
    assert!(run(
        &host,
        operations::PREVIEW_SCHEDULE_IMPORT,
        request(&bad, &text)
    )
    .await
    .is_err());
    let empty = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(1, 'a'), HEADER),
    )
    .await;
    assert!(empty.is_err());
    assert!(host.snapshot().is_empty());
}

#[tokio::test]
async fn an_empty_schedule_clears_imported_tasks_and_keeps_manual_ones() {
    let host = Host::default();
    let text = schedule("2028-05-09T18:00:00+08:00", true);
    let imported = run(
        &host,
        operations::IMPORT_SCHEDULE,
        request(&source(1, 'a'), &text),
    )
    .await
    .unwrap();
    let project_id = imported["project"]["id"].clone();
    run(
        &host,
        operations::SAVE_TASK,
        json!({ "project_id": project_id, "id": null, "expected_version": null, "task": {
            "title": "Print manuals", "type": "milestone", "start": "2028-03-05T09:00:00+08:00",
            "end": null, "status": "not_started", "notes": "", "order": 5 } }),
    )
    .await
    .unwrap();

    // Revision 2 carries the member with its header and no rows; only
    // stopped events count the same.
    for (revision, digit, empty) in [
        (2, 'b', HEADER.to_owned()),
        (
            3,
            'c',
            schedule("2028-05-09T18:00:00+08:00", false)
                .lines()
                .take(1)
                .chain(schedule("2028-05-09T18:00:00+08:00", false).lines().last())
                .collect::<Vec<_>>()
                .join("\n")
                + "\n",
        ),
    ] {
        let preview = run(
            &host,
            operations::PREVIEW_SCHEDULE_IMPORT,
            request(&source(revision, digit), &empty),
        )
        .await
        .unwrap();
        assert_eq!(preview["valid"], json!(true), "{preview}");
        let cleared = run(
            &host,
            operations::IMPORT_SCHEDULE,
            request(&source(revision, digit), &empty),
        )
        .await
        .unwrap();
        let expected_deleted = if revision == 2 { 5 } else { 0 };
        assert_eq!(counts(&cleared), (0, 0, 0, expected_deleted, 1));
        let detail = run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
            .await
            .unwrap();
        let tasks = detail["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0]["data"]["title"], json!("Print manuals"));
        assert_eq!(
            detail["project"]["data"]["source"]["revision"],
            json!(revision)
        );
    }

    // A first import still needs something to plan.
    let other = ScheduleSource {
        key: "CFG-OTHER".into(),
        ..source(1, 'a')
    };
    let preview = run(
        &host,
        operations::PREVIEW_SCHEDULE_IMPORT,
        request(&other, HEADER),
    )
    .await
    .unwrap();
    assert_eq!(preview["valid"], json!(false));
    assert!(
        run(&host, operations::IMPORT_SCHEDULE, request(&other, HEADER))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn replay_preserves_manual_title_and_date_edits_in_both_signed_sources() {
    let host = Host::default();
    let csv = schedule("2028-05-09T18:00:00+08:00", true);
    let mut package = request(&source(3, 'a'), &csv);
    package["tasks"] = json!([{
        "id": "print-pack",
        "kind": "task",
        "title": "Print training pack",
        "start": "2028-05-05T09:00:00+08:00",
        "end": "2028-05-05T14:00:00+08:00"
    }]);
    let imported = run(&host, operations::IMPORT_SCHEDULE, package.clone())
        .await
        .unwrap();
    let project_id = imported["project"]["id"].clone();
    let detail =
        run(&host, operations::GET_PROJECT, json!({ "id": project_id }))
            .await
            .unwrap();
    for (title, new_end) in [
        ("Voting — Post Madrid", "2028-05-10T22:00:00+08:00"),
        ("Print training pack", "2028-05-05T15:00:00+08:00"),
    ] {
        let row = detail["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["data"]["title"] == title)
            .unwrap();
        let mut task = row["data"].clone();
        task["title"] = json!(format!("{title} (planner edit)"));
        task["end"] = json!(new_end);
        run(
            &host,
            operations::SAVE_TASK,
            json!({
                "project_id": project_id,
                "id": row["id"],
                "expected_version": row["version"],
                "task": task,
            }),
        )
        .await
        .unwrap();
    }
    let saved = host.snapshot();
    let audit_count = host.events.lock().unwrap().len();
    // Both standalone and Settings consume this shared preview. Even a
    // standalone Apply, which does not bypass the commit call, must be inert.
    for _ in 0..2 {
        let preview =
            run(&host, operations::PREVIEW_SCHEDULE_IMPORT, package.clone())
                .await
                .unwrap();
        assert_eq!(preview["valid"], true, "{preview}");
        let (_, updates, _, deletes, _) = counts(&preview);
        assert_eq!((updates, deletes), (0, 0), "{preview}");
        run(&host, operations::IMPORT_SCHEDULE, package.clone())
            .await
            .unwrap();
        assert_eq!(host.snapshot(), saved, "task data and versions stay put");
        assert_eq!(host.events.lock().unwrap().len(), audit_count);
    }
    package["source"] = json!(source(4, 'b'));
    let preview = run(&host, operations::PREVIEW_SCHEDULE_IMPORT, package)
        .await
        .unwrap();
    assert_eq!(preview["valid"], true, "{preview}");
    assert_eq!(
        counts(&preview).1,
        2,
        "a newer signed revision can preview source-owned updates"
    );
    assert_eq!(
        host.snapshot(),
        saved,
        "Preview does not modify either task"
    );
    assert_eq!(host.events.lock().unwrap().len(), audit_count);
}
