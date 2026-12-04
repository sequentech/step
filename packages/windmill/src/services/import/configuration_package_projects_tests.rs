// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::services::import::configuration_package_schedule::schedule_from_event_zip;
use serde_json::json;

const HEADER: &str = "id,tenant_id,election_event_id,created_at,stopped_at,archived_at,labels,annotations,event_processor,cron_config,event_payload,task_id\n";
const POST: &str = "6f1c1d9e-0000-4000-8000-00000000000a";

fn zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in members {
        out.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn row(id: &str, processor: &str, at: &str) -> String {
    let quoted = |value: Value| format!("\"{}\"", value.to_string().replace('"', "\"\""));
    format!(
        "{},null,null,null,null,null,null,null,{},{},{},null\n",
        quoted(json!(id)),
        quoted(json!(processor)),
        quoted(json!({"cron": null, "scheduled_date": at, "timezone": "Asia/Manila"})),
        quoted(json!({"election_id": POST})),
    )
}

fn voting() -> String {
    HEADER.to_owned()
        + &row("e1", "START_VOTING_PERIOD", "2028-04-10T08:00:00+08:00")
        + &row("e2", "END_VOTING_PERIOD", "2028-05-09T18:00:00+08:00")
}

fn event_zip(schedule: Option<&str>) -> Vec<u8> {
    let document = json!({
        "election_event": {"presentation": {}},
        "elections": [{"id": POST, "presentation": {"i18n": {"en": {"alias": "Madrid"}}}}],
    })
    .to_string();
    let mut members: Vec<(&str, &[u8])> =
        vec![("export_election_event-e1.json", document.as_bytes())];
    if let Some(schedule) = schedule {
        members.push(("export_scheduled_events-e1.csv", schedule.as_bytes()));
    }
    zip(&members)
}

fn read(schedule: Option<&str>) -> Result<PackageSchedule, PackageScheduleError> {
    schedule_from_event_zip("CFG-PH-2028", 7, &"b".repeat(64), &event_zip(schedule))
}

#[test]
fn a_delivery_without_an_event_has_nothing_to_plan_and_is_not_an_error() {
    assert!(matches!(availability(None, false), Availability::Absent(_)));
}

#[test]
fn an_unsigned_delivery_cannot_be_planned_and_says_how_to_proceed() {
    let Availability::Invalid(message) = availability(None, true) else {
        panic!("an unsigned package has no source to bind a plan to");
    };
    assert!(message.contains("signed configuration package"));
    assert!(message.contains("clear Import Projects"));
}

#[test]
fn a_schedule_with_only_its_header_is_absent_not_an_empty_project() {
    let Availability::Absent(reason) = classify(read(Some(HEADER)), "Plan") else {
        panic!("an empty schedule is an optional absence");
    };
    assert!(reason.contains("no project is created"));
}

#[test]
fn a_missing_or_malformed_schedule_member_is_invalid() {
    assert!(matches!(
        classify(read(None), "Plan"),
        Availability::Invalid(message) if message.contains("no scheduled-events file")
    ));
    assert!(matches!(
        classify(read(Some("not,a,schedule\n\"unterminated")), "Plan"),
        Availability::Invalid(_)
    ));
}

#[test]
fn a_schedule_with_rows_is_bound_to_the_verified_package_only() {
    let Availability::Ready(input) = classify(read(Some(&voting())), "Overseas voting 2028") else {
        panic!("a schedule with scheduled events is ready to plan");
    };
    assert_eq!(
        input["source"],
        json!({"key": "CFG-PH-2028", "revision": 7, "sha256": "b".repeat(64)})
    );
    assert_eq!(input["name"], "Overseas voting 2028");
    // The timezone comes from the schedule; nothing is taken from a request.
    assert_eq!(input["timezone"], Value::Null);
    assert_eq!(input["elections"][POST], "Madrid");
    assert_eq!(input["schedule"], json!(voting()));
}

#[test]
fn a_choice_absent_from_a_request_never_imports_projects() {
    assert_eq!(ProjectsChoice::default(), ProjectsChoice::Skip);
    assert_eq!(
        serde_json::from_value::<ProjectsChoice>(json!("import")).unwrap(),
        ProjectsChoice::Import
    );
    assert!(serde_json::from_value::<ProjectsChoice>(json!("enable-and-grant")).is_err());
    let skipped = ProjectsRecord::new(ProjectsChoice::Skip, ProjectsHistory::default());
    assert_eq!(skipped.status, ProjectsStatus::NotSelected);
    assert!(!skipped.pending());
    let chosen = ProjectsRecord::new(ProjectsChoice::Import, ProjectsHistory::default());
    assert_eq!(chosen.status, ProjectsStatus::Pending);
    assert!(chosen.pending());
}

fn preview(identical: bool, plugin_enabled: bool) -> ProjectsPreview {
    ProjectsPreview {
        project_id: "p".into(),
        project_exists: identical,
        name: "Plan".into(),
        timezone: Some("Asia/Manila".into()),
        source: json!({"key": "k", "revision": 1, "sha256": "a".repeat(64)}),
        previous_source: None,
        counts: json!({"create": 2}),
        plugin_enabled,
        identical,
    }
}

#[test]
fn only_a_real_import_enables_the_plugin() {
    assert!(preview(false, false).enables_plugin());
    assert!(!preview(false, true).enables_plugin());
    // An identical package writes nothing, so an operator who turned
    // Projects off keeps it off.
    assert!(!preview(true, false).enables_plugin());
}

#[test]
fn only_a_finished_import_or_an_explicit_absence_settles_projects() {
    let settled = [
        ProjectsStatus::NoSchedule {
            reason: "none".into(),
        },
        ProjectsStatus::Unchanged {
            preview: preview(true, true),
        },
        ProjectsStatus::Applied {
            result: ProjectsApplied {
                project_id: "p".into(),
                enabled_plugin: true,
                source: json!({}),
                counts: json!({}),
            },
        },
    ];
    for status in settled {
        assert!(status.settled(), "{status:?}");
    }
    let unsettled = [
        ProjectsStatus::NotSelected,
        ProjectsStatus::Pending,
        ProjectsStatus::Blocked { errors: vec![] },
        ProjectsStatus::Previewed {
            preview: preview(false, false),
        },
        ProjectsStatus::Failed {
            error: "rolled back".into(),
        },
        ProjectsStatus::Unknown {
            error: "lost".into(),
        },
    ];
    for status in unsettled {
        assert!(!status.settled(), "{status:?}");
    }
}

#[test]
fn the_record_reads_as_tagged_json_for_the_receipt() {
    let record = ProjectsRecord {
        choice: ProjectsChoice::Import,
        status: ProjectsStatus::NoSchedule {
            reason: "none".into(),
        },
        history: ProjectsHistory::default(),
    };
    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(value["choice"], "import");
    assert_eq!(value["status"]["state"], "no-schedule");
    assert_eq!(value["history"]["applied"], false);
    let back: ProjectsRecord = serde_json::from_value(value).unwrap();
    assert_eq!(back, record);
    // Written before `history` existed.
    let older: ProjectsRecord =
        serde_json::from_value(json!({"choice": "skip", "status": {"state": "not-selected"}}))
            .unwrap();
    assert_eq!(older.history, ProjectsHistory::default());
}

#[test]
fn the_operator_is_bound_to_the_applications_tenant() {
    let tenant = "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61";
    let operator = ProjectsOperator {
        tenant_id: tenant.into(),
        user_id: "u".into(),
        username: "planner".into(),
        roles: vec!["admin-user".into()],
    };
    let identity = operator.identity(tenant).unwrap();
    assert_eq!(identity.tenant_id.to_string(), tenant);
    // Its roles are the token's, never added to.
    assert_eq!(identity.roles, ["admin-user"]);
    assert!(operator
        .identity("0b6c2c1f-1b7a-4b55-9d5c-6c1d1d4b7f10")
        .is_err());
    let anonymous = ProjectsOperator {
        user_id: String::new(),
        ..operator
    };
    assert!(anonymous.identity(tenant).is_err());
}

#[test]
fn the_bundled_projects_registry_is_compatible() {
    assert!(registry().is_ok());
}
