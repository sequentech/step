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
    format!(
        "{HEADER}{}{}",
        row("e1", "START_VOTING_PERIOD", "2028-04-10T08:00:00+08:00"),
        row("e2", "END_VOTING_PERIOD", "2028-05-09T18:00:00+08:00"),
    )
}

fn event_zip(schedule: Option<&str>) -> Vec<u8> {
    event_zip_in(schedule, json!({}))
}

/// The event archive with the given signed event presentation.
fn event_zip_in(schedule: Option<&str>, presentation: Value) -> Vec<u8> {
    let document = json!({
        "election_event": {"presentation": presentation},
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
    assert!(matches!(
        availability(None, false, None),
        Availability::Absent(_)
    ));
}

#[test]
fn an_unsigned_delivery_cannot_be_planned_and_says_how_to_proceed() {
    let Availability::Invalid(message) = availability(None, true, None) else {
        panic!("an unsigned package has no source to bind a plan to");
    };
    assert!(message.contains("signed configuration package"));
    assert!(message.contains("clear Import Projects"));
}

#[test]
fn a_schedule_with_only_its_header_is_absent_not_an_empty_project() {
    // Even a newer signed revision whose schedule is empty: an automatic
    // import skips, it never clears an existing plan or enables anything.
    let Availability::Absent(reason) = classify(read(Some(HEADER)), "Plan", None) else {
        panic!("an empty schedule is an optional absence");
    };
    assert!(reason.contains("no project is created"));
    assert!(reason.contains("existing plan is left as it is"));
}

#[test]
fn an_older_package_without_the_member_is_a_reported_skip_but_a_bad_member_blocks() {
    // Absent member (older signed package): optional absence, reported.
    let Availability::Absent(reason) = classify(read(None), "Plan", None) else {
        panic!("a package that predates schedules has nothing to plan");
    };
    assert!(reason.contains("no scheduled-events file"), "{reason}");
    // Present but malformed, not UTF-8, or ambiguous: blocks.
    assert!(matches!(
        classify(read(Some("not,a,schedule\n\"unterminated")), "Plan", None),
        Availability::Invalid(_)
    ));
    let not_utf8 = {
        let document = json!({"election_event": {}, "elections": []}).to_string();
        zip(&[
            ("export_election_event-e1.json", document.as_bytes()),
            ("export_scheduled_events-e1.csv", &[0xff, 0xfe, 0x00]),
        ])
    };
    assert!(matches!(
        classify(
            schedule_from_event_zip("CFG", 1, &"b".repeat(64), &not_utf8),
            "Plan",
            None
        ),
        Availability::Invalid(message) if message.contains("not UTF-8")
    ));
    let two = {
        let document = json!({"election_event": {}, "elections": []}).to_string();
        zip(&[
            ("export_election_event-e1.json", document.as_bytes()),
            ("export_scheduled_events-e1.csv", HEADER.as_bytes()),
            ("nested/export_scheduled_events-e2.csv", HEADER.as_bytes()),
        ])
    };
    assert!(matches!(
        classify(
            schedule_from_event_zip("CFG", 1, &"b".repeat(64), &two),
            "Plan",
            None
        ),
        Availability::Invalid(_)
    ));
}

fn mixed() -> String {
    let row_in = |id: &str, processor: &str, at: &str, zone: &str| {
        let quoted = |value: Value| format!("\"{}\"", value.to_string().replace('"', "\"\""));
        format!(
            "{},null,null,null,null,null,null,null,{},{},{},null\n",
            quoted(json!(id)),
            quoted(json!(processor)),
            quoted(json!({"cron": null, "scheduled_date": at, "timezone": zone})),
            quoted(json!({"election_id": POST})),
        )
    };
    format!(
        "{HEADER}{}{}",
        row_in(
            "e1",
            "START_VOTING_PERIOD",
            "2028-04-10T08:00:00+08:00",
            "Asia/Manila",
        ),
        row_in(
            "e2",
            "END_VOTING_PERIOD",
            "2028-05-09T18:00:00+02:00",
            "Europe/Madrid",
        ),
    )
}

#[test]
fn a_timezone_comes_from_the_signed_schedule_or_an_explicit_decision_never_a_guess() {
    // One zone in the signed schedule: it decides; no request zone is sent.
    let Availability::Ready(input) = classify(read(Some(&voting())), "Plan", None) else {
        panic!("ready");
    };
    assert_eq!(input["timezone"], Value::Null);
    let Availability::Ready(input) = classify(read(Some(&voting())), "Plan", Some("Asia/Manila"))
    else {
        panic!("the same zone is consistent");
    };
    assert_eq!(input["timezone"], Value::Null);
    // A different explicit choice would move its dates: refused, not
    // silently preferred or ignored.
    assert!(matches!(
        classify(read(Some(&voting())), "Plan", Some("Europe/Madrid")),
        Availability::Invalid(message) if message.contains("Asia/Manila")
    ));
    // Mixed zones: only the operator's explicit decision is passed on; with
    // none the plugin refuses (Preview shows NeedsTimezone), nothing defaults.
    let Availability::Ready(undecided) = classify(read(Some(&mixed())), "Plan", None) else {
        panic!("ready to preview");
    };
    assert_eq!(undecided["timezone"], Value::Null);
    let Availability::Ready(decided) =
        classify(read(Some(&mixed())), "Plan", Some("Europe/Madrid"))
    else {
        panic!("ready");
    };
    assert_eq!(decided["timezone"], json!("Europe/Madrid"));
}

/// A schedule whose scheduled events name no timezone at all.
fn unzoned() -> String {
    let quoted = |value: Value| format!("\"{}\"", value.to_string().replace('"', "\"\""));
    let row = |id: &str, processor: &str, at: &str| {
        format!(
            "{},null,null,null,null,null,null,null,{},{},{},null\n",
            quoted(json!(id)),
            quoted(json!(processor)),
            quoted(json!({"cron": null, "scheduled_date": at})),
            quoted(json!({"election_id": POST})),
        )
    };
    format!(
        "{HEADER}{}{}",
        row("e1", "START_VOTING_PERIOD", "2028-04-10T00:00:00Z"),
        row("e2", "END_VOTING_PERIOD", "2028-05-09T10:00:00Z"),
    )
}

fn read_in(schedule: &str, presentation: Value) -> Result<PackageSchedule, PackageScheduleError> {
    schedule_from_event_zip(
        "CFG-PH-2028",
        7,
        &"b".repeat(64),
        &event_zip_in(Some(schedule), presentation),
    )
}

fn manila_event() -> Value {
    json!({"timezones": {"configured": ["Asia/Manila", "Asia/Dubai"], "primary": "Asia/Manila"}})
}

#[test]
fn the_signed_events_primary_zone_is_read_with_the_schedule() {
    assert_eq!(
        read_in(&unzoned(), manila_event()).unwrap().primary_timezone.as_deref(),
        Some("Asia/Manila")
    );
    // Absent or blank: none, never a default.
    assert_eq!(read(Some(&unzoned())).unwrap().primary_timezone, None);
    let blank = json!({"timezones": {"configured": [], "primary": "  "}});
    assert_eq!(read_in(&unzoned(), blank).unwrap().primary_timezone, None);
}

#[test]
fn a_schedule_without_a_zone_uses_the_signed_events_primary_zone() {
    // COMELEC-style signed event (primary Asia/Manila), schedule without zones:
    // resolved on the server, the same for Preview and Apply (both classify
    // the same verified package), and never from a browser.
    let Availability::Ready(input) = classify(read_in(&unzoned(), manila_event()), "Plan", None)
    else {
        panic!("ready");
    };
    assert_eq!(input["timezone"], json!("Asia/Manila"));
    assert_eq!(
        timezone_source(&input, None, false),
        TimezoneSource::SignedEventPrimary
    );
    // The signed scheduled instants are forwarded exactly as signed.
    assert_eq!(input["schedule"], json!(unzoned()));
    // Mixed zones in the schedule: the signed primary decides too.
    let Availability::Ready(mixed) = classify(read_in(&mixed(), manila_event()), "Plan", None)
    else {
        panic!("ready");
    };
    assert_eq!(mixed["timezone"], json!("Asia/Manila"));
    // Without a signed primary nothing is guessed: the plugin asks.
    let Availability::Ready(undecided) = classify(read(Some(&unzoned())), "Plan", None) else {
        panic!("ready");
    };
    assert_eq!(undecided["timezone"], Value::Null);
}

#[test]
fn an_explicit_zone_wins_over_the_signed_events_primary_zone() {
    // The schedule's single signed zone: it decides, the primary is unused.
    let dubai = json!({"timezones": {"configured": ["Asia/Dubai"], "primary": "Asia/Dubai"}});
    let Availability::Ready(input) = classify(read_in(&voting(), dubai), "Plan", None) else {
        panic!("ready");
    };
    assert_eq!(input["timezone"], Value::Null);
    assert_eq!(timezone_source(&input, None, false), TimezoneSource::Schedule);
    // The operator's explicit decision, where the schedule names none.
    let Availability::Ready(chosen) = classify(
        read_in(&unzoned(), manila_event()),
        "Plan",
        Some("Europe/Madrid"),
    ) else {
        panic!("ready");
    };
    assert_eq!(chosen["timezone"], json!("Europe/Madrid"));
    assert_eq!(
        timezone_source(&chosen, Some("Europe/Madrid"), false),
        TimezoneSource::Operator
    );
    // An existing project always keeps its established zone.
    assert_eq!(
        timezone_source(&chosen, None, true),
        TimezoneSource::ExistingProject
    );
}

#[test]
fn an_unknown_signed_primary_zone_is_passed_on_and_named_not_replaced() {
    // Not silently dropped or swapped for another zone: the plugin refuses
    // it for a new project, and the Preview names it.
    let odd = json!({"timezones": {"configured": ["Mars/Base"], "primary": "Mars/Base"}});
    let Availability::Ready(input) = classify(read_in(&unzoned(), odd), "Plan", None) else {
        panic!("ready");
    };
    assert_eq!(input["timezone"], json!("Mars/Base"));
    assert_eq!(
        unknown_zone_problem(&input).as_deref(),
        Some("The project timezone Mars/Base is not a known IANA timezone. Correct the signed election event's primary timezone, or choose one")
    );
    let Availability::Ready(fine) = classify(read_in(&unzoned(), manila_event()), "Plan", None)
    else {
        panic!("ready");
    };
    assert_eq!(unknown_zone_problem(&fine), None);
}

#[test]
fn a_needs_timezone_preview_refuses_and_is_never_settled() {
    let status = ProjectsStatus::NeedsTimezone {
        errors: vec!["Choose the project's timezone".into()],
    };
    assert!(status.refuses());
    assert!(!status.settled());
    assert_eq!(
        serde_json::to_value(&status).unwrap()["state"],
        "needs-timezone"
    );
}

#[test]
fn a_plugin_lifecycle_change_after_preview_stops_the_apply() {
    let seen = PluginSnapshot {
        enabled: false,
        version: 3,
    };
    assert_eq!(plugin_drift(seen, seen), None);
    // Explicitly disabled again (version moved), or turned on meanwhile.
    for now in [
        PluginSnapshot {
            enabled: false,
            version: 5,
        },
        PluginSnapshot {
            enabled: true,
            version: 4,
        },
    ] {
        assert!(plugin_drift(seen, now)
            .unwrap()
            .contains("Preview the package again"));
    }
    // Recorded with the Preview and read back from older records as 0.
    let mut preview = preview(false, true);
    preview.plugin_version = 7;
    assert_eq!(
        preview.plugin(),
        PluginSnapshot {
            enabled: true,
            version: 7
        }
    );
    let mut value = serde_json::to_value(&preview).unwrap();
    value.as_object_mut().unwrap().remove("pluginVersion");
    let older: ProjectsPreview = serde_json::from_value(value).unwrap();
    assert_eq!(older.plugin_version, 0);
}

#[test]
fn a_schedule_with_rows_is_bound_to_the_verified_package_only() {
    let Availability::Ready(input) = classify(read(Some(&voting())), "Overseas voting 2028", None)
    else {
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
        plugin_version: 0,
        identical,
        timezone_source: None,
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
                reconciled: false,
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
        timezone: None,
        operator: None,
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
