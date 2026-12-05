// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::services::import::configuration_package_schedule::{
    event_primary_timezone, schedule_from_event_zip,
};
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
        read_in(&unzoned(), manila_event())
            .unwrap()
            .primary_timezone
            .as_deref(),
        Some("Asia/Manila")
    );
    // Absent or blank: none, never a default.
    assert_eq!(read(Some(&unzoned())).unwrap().primary_timezone, None);
    let blank = json!({"timezones": {"configured": [], "primary": "  "}});
    assert_eq!(read_in(&unzoned(), blank).unwrap().primary_timezone, None);
}

/// The Settings application of a signed package: its zone and where from.
fn settings(
    schedule: Result<PackageSchedule, PackageScheduleError>,
    chosen: Option<&str>,
) -> (Availability, TimezoneSource) {
    classify_with(
        schedule,
        "Plan",
        chosen,
        TimezonePolicy::SettingsSignedPackage,
    )
}

/// The manual (Harvest) schedule import of the same signed schedule.
fn manual(
    schedule: Result<PackageSchedule, PackageScheduleError>,
    chosen: Option<&str>,
) -> (Availability, TimezoneSource) {
    classify_with(schedule, "Plan", chosen, TimezonePolicy::OperatorDecides)
}

fn ready_with(classified: (Availability, TimezoneSource)) -> (Value, TimezoneSource) {
    match classified {
        (Availability::Ready(input), source) => (input, source),
        (other, _) => panic!("expected an import, got {other:?}"),
    }
}

#[test]
fn a_schedule_without_a_zone_uses_the_signed_events_primary_zone() {
    // COMELEC-style signed event (primary Asia/Manila), schedule without
    // zones: resolved on the server, never from a browser, on both paths.
    for classified in [
        settings(read_in(&unzoned(), manila_event()), None),
        manual(read_in(&unzoned(), manila_event()), None),
    ] {
        let (input, source) = ready_with(classified);
        assert_eq!(input["timezone"], json!("Asia/Manila"));
        assert_eq!(source, TimezoneSource::SignedEventPrimary);
        // The signed scheduled instants are forwarded exactly as signed.
        assert_eq!(input["schedule"], json!(unzoned()));
    }
    // Mixed zones in the schedule: the signed primary decides too.
    let (mixed, source) = ready_with(settings(read_in(&mixed(), manila_event()), None));
    assert_eq!(mixed["timezone"], json!("Asia/Manila"));
    assert_eq!(source, TimezoneSource::SignedEventPrimary);
}

#[test]
fn settings_defaults_a_new_project_to_manila_only_when_every_signed_zone_is_absent() {
    // No scheduled event names a zone and the signed event names no primary:
    // a Settings application labels a new project Asia/Manila automatically,
    // with no prompt and nothing taken from a browser.
    let (input, source) = ready_with(settings(read(Some(&unzoned())), None));
    assert_eq!(input["timezone"], json!(SETTINGS_DEFAULT_TIMEZONE));
    assert_eq!(SETTINGS_DEFAULT_TIMEZONE, "Asia/Manila");
    assert_eq!(source, TimezoneSource::SettingsDefault);
    assert_eq!(unknown_zone_problem(&input), None);
    // The signed RFC 3339 instants are forwarded exactly as signed: the zone
    // only labels the project.
    assert_eq!(input["schedule"], json!(unzoned()));
    // A blank signed primary is absent too.
    let blank = json!({"timezones": {"configured": [], "primary": "  "}});
    let (blanked, source) = ready_with(settings(read_in(&unzoned(), blank), None));
    assert_eq!(blanked["timezone"], json!("Asia/Manila"));
    assert_eq!(source, TimezoneSource::SettingsDefault);
    // Preview and Apply classify the same verified package with the same
    // recorded choice: the very same project input and source, so an Apply
    // creates exactly the project its Preview showed.
    let previewed = ready_with(settings(read(Some(&unzoned())), None));
    let applied = ready_with(settings(read(Some(&unzoned())), None));
    assert_eq!(previewed, applied);
    assert_eq!(previewed, (input, TimezoneSource::SettingsDefault));
    // The source is recorded with the Preview for a new project, as
    // `settings-default`.
    let traced = with_timezone_source(
        ProjectsStatus::Previewed {
            preview: preview(false, false),
        },
        TimezoneSource::SettingsDefault,
    );
    let ProjectsStatus::Previewed { preview: traced } = traced else {
        panic!("previewed");
    };
    assert_eq!(
        traced.timezone_source,
        Some(TimezoneSource::SettingsDefault)
    );
    assert_eq!(
        serde_json::to_value(TimezoneSource::SettingsDefault).unwrap(),
        json!("settings-default")
    );
}

#[test]
fn the_manual_import_never_defaults_a_zone() {
    // The same unzoned package through the manual (Harvest) import: nothing
    // is guessed, the plugin asks the operator (NeedsTimezone).
    let Availability::Ready(undecided) = classify(read(Some(&unzoned())), "Plan", None) else {
        panic!("ready");
    };
    assert_eq!(undecided["timezone"], Value::Null);
    let (undecided, _) = ready_with(manual(read(Some(&unzoned())), None));
    assert_eq!(undecided["timezone"], Value::Null);
    // `classify_plan`, which the manual import calls, keeps that policy.
    let plan = PackagePlan {
        external_id: "CFG-PH-2028".into(),
        revision: 7,
        manifest_sha256: "b".repeat(64),
        schedule: ScheduleMember::Carried(read(Some(&unzoned())).unwrap()),
        primary_timezone: None,
        tasks: None,
    };
    let Availability::Ready(input) = classify_plan(Ok(plan), "Plan", None) else {
        panic!("ready");
    };
    assert_eq!(input["timezone"], Value::Null);
    // And an operator's explicit choice still wins over a signed primary
    // there, as before.
    let (chosen, source) = ready_with(manual(
        read_in(&unzoned(), manila_event()),
        Some("Europe/Madrid"),
    ));
    assert_eq!(chosen["timezone"], json!("Europe/Madrid"));
    assert_eq!(source, TimezoneSource::Operator);
}

#[test]
fn a_valid_signed_zone_binds_in_settings_and_a_different_choice_is_refused() {
    // The schedule's single signed zone: it decides, the primary is unused.
    let dubai = json!({"timezones": {"configured": ["Asia/Dubai"], "primary": "Asia/Dubai"}});
    let (input, source) = ready_with(settings(read_in(&voting(), dubai.clone()), None));
    assert_eq!(input["timezone"], Value::Null);
    assert_eq!(source, TimezoneSource::Schedule);
    assert!(matches!(
        settings(read_in(&voting(), dubai), Some("Europe/Madrid")).0,
        Availability::Invalid(message) if message.contains("Asia/Manila")
    ));
    // The signed event's valid primary zone: a different manual choice is
    // refused, never silently preferred; the same one is consistent.
    assert!(matches!(
        settings(read_in(&unzoned(), manila_event()), Some("Europe/Madrid")).0,
        Availability::Invalid(message)
            if message.contains("Asia/Manila") && message.contains("Europe/Madrid")
    ));
    let (same, source) = ready_with(settings(
        read_in(&unzoned(), manila_event()),
        Some("Asia/Manila"),
    ));
    assert_eq!(same["timezone"], json!("Asia/Manila"));
    assert_eq!(source, TimezoneSource::SignedEventPrimary);
}

#[test]
fn conflicting_signed_zones_are_never_defaulted_in_settings() {
    // Scheduled events that name different zones, with no signed primary:
    // a conflict, not an absence. Nothing defaults; the plugin asks.
    let (undecided, source) = ready_with(settings(read(Some(&mixed())), None));
    assert_eq!(undecided["timezone"], Value::Null);
    assert_eq!(source, TimezoneSource::Schedule);
    // The operator's explicit decision settles it.
    let (decided, source) = ready_with(settings(read(Some(&mixed())), Some("Europe/Madrid")));
    assert_eq!(decided["timezone"], json!("Europe/Madrid"));
    assert_eq!(source, TimezoneSource::Operator);
}

#[test]
fn an_existing_project_keeps_its_zone_whatever_the_signed_package_names() {
    // The plugin keeps an existing project's stored zone; the Preview says
    // so whatever a new project would have been given.
    for source in [
        TimezoneSource::SettingsDefault,
        TimezoneSource::SignedEventPrimary,
        TimezoneSource::Operator,
    ] {
        let traced = with_timezone_source(
            ProjectsStatus::Unchanged {
                preview: preview(true, true),
            },
            source,
        );
        let ProjectsStatus::Unchanged { preview: kept } = traced else {
            panic!("unchanged");
        };
        assert_eq!(kept.timezone_source, Some(TimezoneSource::ExistingProject));
    }
}

#[test]
fn a_workbook_only_package_still_names_its_signed_primary_zone() {
    // An event without a scheduled-events member still names its primary
    // zone, read from the signed event document.
    let event_archive = event_zip_in(None, manila_event());
    assert!(matches!(
        read_zip_schedule(&event_archive),
        Err(PackageScheduleError::Absent(_))
    ));
    assert_eq!(
        event_primary_timezone(&event_archive).unwrap().as_deref(),
        Some("Asia/Manila")
    );
    assert_eq!(
        event_primary_timezone(&event_zip_in(None, json!({}))).unwrap(),
        None
    );
    // A missing event document is malformed, not "no zone".
    let no_document = zip(&[("export_scheduled_events-e1.csv", HEADER.as_bytes())]);
    assert!(matches!(
        event_primary_timezone(&no_document),
        Err(PackageScheduleError::Refused(_))
    ));
    // Settings labels the workbook-only plan with that signed zone, and
    // with Manila only when the event names none.
    let kickoff = crate::services::import::configuration_package_schedule::PackageTask {
        id: "kickoff".into(),
        kind: "milestone".into(),
        title: "Kick-off".into(),
        start: "2028-03-01T09:00:00+08:00".into(),
        end: None,
    };
    let workbook = |primary: Option<&str>| PackagePlan {
        external_id: "CFG-PH-2028".into(),
        revision: 7,
        manifest_sha256: "b".repeat(64),
        schedule: ScheduleMember::Absent("no scheduled-events file".into()),
        primary_timezone: primary.map(str::to_owned),
        tasks: Some(vec![kickoff.clone()]),
    };
    let dubai = classify_plan_with(
        Ok(workbook(Some("Asia/Dubai"))),
        "Plan",
        None,
        TimezonePolicy::SettingsSignedPackage,
    );
    let (input, source) = ready_with(dubai);
    assert_eq!(input["timezone"], json!("Asia/Dubai"));
    assert_eq!(source, TimezoneSource::SignedEventPrimary);
    // The task's signed instant is forwarded as signed.
    assert_eq!(
        input["tasks"][0]["start"],
        json!("2028-03-01T09:00:00+08:00")
    );
    let (input, source) = ready_with(classify_plan_with(
        Ok(workbook(None)),
        "Plan",
        None,
        TimezonePolicy::SettingsSignedPackage,
    ));
    assert_eq!(input["timezone"], json!("Asia/Manila"));
    assert_eq!(source, TimezoneSource::SettingsDefault);
    // The manual import of the same plan still asks.
    let Availability::Ready(manual) = classify_plan(Ok(workbook(None)), "Plan", None) else {
        panic!("ready");
    };
    assert_eq!(manual["timezone"], Value::Null);
}

fn read_zip_schedule(zip: &[u8]) -> Result<PackageSchedule, PackageScheduleError> {
    schedule_from_event_zip("CFG-PH-2028", 7, &"b".repeat(64), zip)
}

#[test]
fn an_unknown_signed_primary_zone_is_passed_on_and_named_not_replaced() {
    // Not silently dropped or swapped for another zone (nor for the Settings
    // default): the plugin refuses it for a new project, and the Preview
    // names it.
    let odd = || json!({"timezones": {"configured": ["Mars/Base"], "primary": "Mars/Base"}});
    for classified in [
        settings(read_in(&unzoned(), odd()), None),
        manual(read_in(&unzoned(), odd()), None),
    ] {
        let (input, _) = ready_with(classified);
        assert_eq!(input["timezone"], json!("Mars/Base"));
        assert_eq!(
            unknown_zone_problem(&input).as_deref(),
            Some("The project timezone Mars/Base is not a known IANA timezone. Correct the signed election event's primary timezone, or choose one")
        );
    }
    // Only an explicit choice corrects it.
    let (chosen, source) = ready_with(settings(read_in(&unzoned(), odd()), Some("Asia/Manila")));
    assert_eq!(chosen["timezone"], json!("Asia/Manila"));
    assert_eq!(source, TimezoneSource::Operator);
    let Availability::Ready(fine) = classify(read_in(&unzoned(), manila_event()), "Plan", None)
    else {
        panic!("ready");
    };
    assert_eq!(unknown_zone_problem(&fine), None);
}

#[test]
fn conflicting_named_zones_ask_for_a_timezone_without_claiming_none_is_named() {
    // The signed scheduled events name two different zones, and the event
    // no primary: the plugin settles no zone for the new project.
    let schedule = read(Some(&mixed())).unwrap();
    assert_eq!(schedule.primary_timezone, None);
    let elections = schedule.elections.clone().into_iter().collect();
    let mapping = sequent_plugin_projects::schedule::map(&schedule.schedule, &elections);
    let mapping = mapping.expect("the signed schedule maps");
    assert_eq!(mapping.zones_named, 2);
    assert_eq!(mapping.timezone, None);
    let status = unplannable(
        false,
        mapping.timezone.is_some(),
        vec![PluginRowError {
            line: 0,
            message: "The schedule doesn't name a single timezone. Choose the project's timezone"
                .into(),
        }],
        None,
    );
    let ProjectsStatus::NeedsTimezone { errors } = &status else {
        panic!("a new project needs the operator's timezone: {status:?}");
    };
    // Never says no timezone is named: these zones are named, and conflict.
    for error in errors {
        assert!(!error.contains("Neither"), "{error}");
        assert!(!error.contains("names a timezone"), "{error}");
    }
    assert_eq!(
        errors.last().map(String::as_str),
        Some(NO_CONSISTENT_TIMEZONE)
    );
    assert!(NO_CONSISTENT_TIMEZONE.contains("consistent, valid timezone"));
    // The same neutral reason when no zone is named at all (manual import),
    // and none for an existing project, which keeps its own zone.
    assert!(matches!(
        unplannable(false, false, vec![], None),
        ProjectsStatus::NeedsTimezone { errors } if errors.last().map(String::as_str)
            == Some(NO_CONSISTENT_TIMEZONE)
    ));
    assert!(matches!(
        unplannable(true, false, vec![], None),
        ProjectsStatus::Blocked { errors } if !errors.iter().any(|e| e == NO_CONSISTENT_TIMEZONE)
    ));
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
            step: Some(ProjectsStep::Write),
        },
        ProjectsStatus::Unknown {
            error: "lost".into(),
            step: Some(ProjectsStep::Preview),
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
fn an_unknown_result_is_a_maybe_saved_write_only_after_a_write_began() {
    // Recorded with its step, the step decides and reads back unchanged.
    let preview = ProjectsStatus::Unknown {
        error: "e".into(),
        step: Some(ProjectsStep::Preview),
    };
    let value = serde_json::to_value(&preview).unwrap();
    assert_eq!(value["state"], "unknown");
    assert_eq!(value["step"], "preview");
    assert_eq!(
        serde_json::from_value::<ProjectsStatus>(value).unwrap(),
        preview
    );
    // Written before the step was recorded: still readable, and the
    // record's write marker (saved before any write begins, kept while its
    // result is unknown) tells a stopped preview from a stopped write.
    let legacy = |in_flight: bool| -> ProjectsRecord {
        serde_json::from_value(json!({
            "choice": "import",
            "status": {"state": "unknown", "error": "e"},
            "history": {"applied": false, "inFlight": in_flight},
        }))
        .unwrap()
    };
    assert_eq!(legacy(false).stop(), Some(ProjectsStop::NotPreviewed));
    assert!(!legacy(false).write_unconfirmed());
    assert_eq!(legacy(true).stop(), Some(ProjectsStop::NotConfirmed));
    assert!(legacy(true).write_unconfirmed());
    // A recorded write is never taken for a preview, marker or not.
    let mut write = legacy(false);
    write.status = ProjectsStatus::Unknown {
        error: "e".into(),
        step: Some(ProjectsStep::Write),
    };
    assert_eq!(write.stop(), Some(ProjectsStop::NotConfirmed));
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

#[test]
fn a_projects_stop_is_typed_and_names_no_cause() {
    let cause = "db-host:5432 column \"x\" {\"k\": 1}";
    let stops = [
        (
            ProjectsStatus::Blocked {
                errors: vec![cause.into()],
            },
            ProjectsStop::Blocked,
            "blocked",
        ),
        (
            ProjectsStatus::NeedsTimezone {
                errors: vec![cause.into()],
            },
            ProjectsStop::NeedsTimezone,
            "needs-timezone",
        ),
        (
            ProjectsStatus::Failed {
                error: cause.into(),
            },
            ProjectsStop::Failed,
            "failed",
        ),
        (
            ProjectsStatus::Unknown {
                error: cause.into(),
                step: Some(ProjectsStep::Write),
            },
            ProjectsStop::NotConfirmed,
            "not-confirmed",
        ),
        (
            ProjectsStatus::Unknown {
                error: cause.into(),
                step: Some(ProjectsStep::Preview),
            },
            ProjectsStop::NotPreviewed,
            "not-previewed",
        ),
        // A status alone, without its step, never claims nothing was written.
        (
            ProjectsStatus::Unknown {
                error: cause.into(),
                step: None,
            },
            ProjectsStop::NotConfirmed,
            "not-confirmed",
        ),
    ];
    for (status, stop, code) in stops {
        assert_eq!(status.stop(), Some(stop));
        assert_eq!(stop.code(), code);
        // Fixed text only: never the recorded cause or package data.
        assert!(!stop.detail().contains("db-host"), "{}", stop.detail());
        assert!(stop.detail().starts_with("Projects"), "{}", stop.detail());
    }
    // Not confirmed is uncertainty: not a rollback, not a lost connection.
    let unknown = ProjectsStop::NotConfirmed.detail();
    assert!(unknown.contains("not known"), "{unknown}");
    assert!(!unknown.contains("connection"), "{unknown}");
    assert!(!unknown.contains("rolled back"), "{unknown}");
    assert!(
        unknown.contains("already applied stay applied"),
        "{unknown}"
    );
    // Not previewed is a read that stopped: nothing written, no "maybe saved".
    let unread = ProjectsStop::NotPreviewed.detail();
    assert!(unread.contains("wrote nothing"), "{unread}");
    assert!(!unread.contains("saved"), "{unread}");
    assert!(!unread.contains("not known"), "{unread}");
    assert!(unread.contains("applied earlier stays"), "{unread}");
    for not_stopped in [
        ProjectsStatus::NotSelected,
        ProjectsStatus::Pending,
        ProjectsStatus::NoSchedule { reason: "r".into() },
    ] {
        assert_eq!(not_stopped.stop(), None);
    }
}

#[test]
fn an_unconfirmed_projects_commit_states_uncertainty_only() {
    use crate::services::import::configuration_package_target::PROJECTS_COMMIT_UNKNOWN;
    // The commit error is not classified, so the record claims no cause
    // (such as a lost connection) it never established.
    assert!(!PROJECTS_COMMIT_UNKNOWN.contains("connection"));
    assert!(PROJECTS_COMMIT_UNKNOWN.contains("not known"));
    assert!(PROJECTS_COMMIT_UNKNOWN.contains("already applied stay applied"));
}
