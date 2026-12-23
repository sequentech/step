// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The workbook task list (`projects_tasks.json`) as a signed package
//! carries it, and what a Settings application forwards to Projects.

use super::*;
use crate::services::import::configuration_package_schedule::{tasks_from_members, PackageTask};
use serde_json::json;

const MEMBER: &str = "projects_tasks.json";
const HEADER: &str = "id,tenant_id,election_event_id,created_at,stopped_at,archived_at,labels,annotations,event_processor,cron_config,event_payload,task_id\n";

fn one_event(zone: &str) -> String {
    format!(
        "{HEADER}\"\"\"e1\"\"\",null,null,null,null,null,null,null,\"\"\"ALLOW_TALLY\"\"\",\"{{\"\"cron\"\":null,\"\"scheduled_date\"\":\"\"2028-04-10T08:00:00+08:00\"\",\"\"timezone\"\":\"\"{zone}\"\"}}\",\"{{}}\",null\n"
    )
}

fn document(tasks: Value) -> Vec<u8> {
    json!({"version": 1, "tasks": tasks})
        .to_string()
        .into_bytes()
}

fn kickoff() -> PackageTask {
    PackageTask {
        id: "kickoff".into(),
        kind: "milestone".into(),
        title: "Kick-off".into(),
        start: "2028-03-01T09:00:00+08:00".into(),
        end: None,
    }
}

fn read(members: &[(&str, Vec<u8>)]) -> Result<Option<Vec<PackageTask>>, PackageScheduleError> {
    tasks_from_members(
        members
            .iter()
            .map(|(name, bytes)| (*name, bytes.as_slice())),
    )
}

fn plan(schedule: ScheduleMember, tasks: Option<Vec<PackageTask>>) -> PackagePlan {
    PackagePlan {
        external_id: "CFG-PH-2028".into(),
        revision: 4,
        manifest_sha256: "a".repeat(64),
        schedule,
        primary_timezone: None,
        tasks,
    }
}

fn carried(csv: &str) -> ScheduleMember {
    ScheduleMember::Carried(PackageSchedule {
        external_id: "CFG-PH-2028".into(),
        revision: 4,
        manifest_sha256: "a".repeat(64),
        schedule: csv.into(),
        elections: Default::default(),
        primary_timezone: None,
    })
}

fn ready(availability: Availability) -> Value {
    match availability {
        Availability::Ready(input) => input,
        other => panic!("expected an import, got {other:?}"),
    }
}

#[test]
fn an_absent_task_list_is_none_and_an_empty_one_is_kept_empty() {
    assert_eq!(
        read(&[("official_election_setup.zip", vec![1])]).unwrap(),
        None
    );
    // Only the exact root name counts.
    assert_eq!(
        read(&[("extras/projects_tasks.json", document(json!([])))]).unwrap(),
        None
    );
    assert_eq!(
        read(&[(MEMBER, document(json!([])))]).unwrap(),
        Some(vec![])
    );
    let tasks = read(&[(
        MEMBER,
        document(json!([{
            "id": "kickoff", "kind": "milestone", "title": "Kick-off",
            "start": "2028-03-01T09:00:00+08:00",
        }])),
    )])
    .unwrap();
    assert_eq!(tasks, Some(vec![kickoff()]));
}

#[test]
fn projects_task_kinds_keep_their_wire_names() {
    let starts = "2026-12-18T09:00:00+08:00";
    let ends = "2026-12-18T10:00:00+08:00";
    let tasks = read(&[(
        MEMBER,
        document(json!([
            {"id": "a", "kind": "task", "title": "Task", "start": starts, "end": ends},
            {"id": "b", "kind": "milestone", "title": "Milestone", "start": starts}
        ])),
    )])
    .unwrap()
    .unwrap();
    assert_eq!(tasks[0].kind, "task");
    assert_eq!(tasks[0].end.as_deref(), Some(ends));
    assert_eq!(tasks[1].kind, "milestone");
    assert_eq!(tasks[1].end, None);
}

#[test]
fn a_malformed_or_duplicated_task_list_is_refused_not_ignored() {
    for bytes in [
        b"not json".to_vec(),
        json!({"version": 2, "tasks": []}).to_string().into_bytes(),
        json!({"tasks": []}).to_string().into_bytes(),
        document(
            json!([{"id": "a", "kind": "phase", "title": "A", "start": "2028-03-01T09:00:00+08:00"}]),
        ),
        document(json!([{"id": "a", "kind": "task", "title": "A", "start": "1 March 2028"}])),
    ] {
        assert!(
            matches!(
                read(&[(MEMBER, bytes)]),
                Err(PackageScheduleError::Refused(_))
            ),
            "a malformed task list was accepted"
        );
    }
    let twice = read(&[(MEMBER, document(json!([]))), (MEMBER, document(json!([])))]);
    assert!(matches!(twice, Err(PackageScheduleError::Refused(_))));
}

#[test]
fn without_a_task_list_the_schedule_keeps_its_own_semantics() {
    // No scheduled event and no list: nothing to plan, as before.
    for schedule in [
        carried(HEADER),
        ScheduleMember::NoEvent,
        ScheduleMember::Absent("no scheduled-events file".into()),
    ] {
        assert!(matches!(
            classify_plan(Ok(plan(schedule, None)), "Plan", None),
            Availability::Absent(_)
        ));
    }
    // A schedule-only import forwards no task list, so earlier workbook
    // tasks are preserved.
    let input = ready(classify_plan(
        Ok(plan(carried(&one_event("Asia/Manila")), None)),
        "Plan",
        None,
    ));
    assert!(input.get("tasks").is_none());
    assert!(input.get("schedule").is_some());
    assert!(!clears_only(&input));
}

#[test]
fn an_extras_only_package_plans_its_task_list_and_keeps_schedule_tasks() {
    // An empty (or missing) schedule is not forwarded beside a task list,
    // so an automatic import never clears earlier schedule tasks.
    for schedule in [
        carried(HEADER),
        ScheduleMember::NoEvent,
        ScheduleMember::Absent("no scheduled-events file".into()),
    ] {
        let input = ready(classify_plan(
            Ok(plan(schedule, Some(vec![kickoff()]))),
            "Plan",
            Some("Asia/Manila"),
        ));
        assert!(input.get("schedule").is_none());
        assert!(input.get("elections").is_none());
        assert_eq!(input["tasks"][0]["id"], "kickoff");
        assert_eq!(input["timezone"], "Asia/Manila");
        assert!(!clears_only(&input));
    }
}

#[test]
fn an_explicit_empty_list_is_forwarded_as_a_clear_only_instruction() {
    let input = ready(classify_plan(
        Ok(plan(ScheduleMember::NoEvent, Some(vec![]))),
        "Plan",
        None,
    ));
    assert_eq!(input["tasks"], json!([]));
    assert!(clears_only(&input));
    // Beside a schedule that plans, an empty list is not clear-only: the
    // schedule's import goes on and only workbook tasks are removed.
    let input = ready(classify_plan(
        Ok(plan(carried(&one_event("Asia/Manila")), Some(vec![]))),
        "Plan",
        None,
    ));
    assert!(input.get("schedule").is_some());
    assert!(!clears_only(&input));
}

#[test]
fn a_timezone_is_never_guessed() {
    // Without a schedule zone, only the operator's explicit choice goes on;
    // none leaves it to Projects (a new project then needs a choice).
    let input = ready(classify_plan(
        Ok(plan(ScheduleMember::NoEvent, Some(vec![kickoff()]))),
        "Plan",
        None,
    ));
    assert_eq!(input["timezone"], Value::Null);
    // A schedule's single zone still decides, and a different choice is
    // refused as before.
    let schedule = || carried(&one_event("Asia/Manila"));
    let input = ready(classify_plan(
        Ok(plan(schedule(), Some(vec![kickoff()]))),
        "Plan",
        None,
    ));
    assert_eq!(input["timezone"], Value::Null);
    assert!(matches!(
        classify_plan(
            Ok(plan(schedule(), Some(vec![kickoff()]))),
            "Plan",
            Some("Europe/Madrid")
        ),
        Availability::Invalid(_)
    ));
}

#[test]
fn the_same_verified_plan_gives_the_same_input_on_both_paths() {
    // The standalone dialog and Settings share `plan_input`: same verified
    // plan, same input, so the plugin plans the same changes.
    let verified = plan(carried(&one_event("Asia/Manila")), Some(vec![kickoff()]));
    let settings = ready(classify_plan(Ok(verified.clone()), "Plan", None));
    assert_eq!(settings, plan_input(&verified, true, "Plan", None));
    assert_eq!(
        settings["source"],
        json!({"key": "CFG-PH-2028", "revision": 4, "sha256": "a".repeat(64)})
    );
}
