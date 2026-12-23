// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::browser_admission_fixture::fixture_with_event;
use super::*;
use crate::services::browser_package_policy::{
    REQUIRED_APPROVALS, ROSTER_FILE, ROSTER_SHA256, SWITCH, SWITCH_VALUE, TENANT,
};
use sequent_core::election_config::archive::{zip, Artifact};
use sequent_core::election_config::manifest::{sha256_hex, MANIFEST_MEMBER};
use sequent_core::election_config::webauthn_proof::Roster;
use serde_json::json;

const TENANT_ID: &str = "00000000-0000-4000-8000-00000000000a";
const POST_A: &str = "6f1c1d9e-0000-4000-8000-00000000000a";
const POST_B: &str = "6f1c1d9e-0000-4000-8000-00000000000b";
const HEADER: &str = "id,tenant_id,election_event_id,created_at,stopped_at,archived_at,labels,annotations,event_processor,cron_config,event_payload,task_id\n";

fn schedule_csv() -> String {
    format!(
        "{HEADER}\"\"\"e1\"\"\",null,null,null,null,null,null,null,\"\"\"START_VOTING_PERIOD\"\"\",\"{{\"\"cron\"\":null,\"\"scheduled_date\"\":\"\"2028-04-10T08:00:00+08:00\"\"}}\",\"{{\"\"election_id\"\":\"\"{POST_A}\"\"}}\",null\n"
    )
}

fn event_document() -> Vec<u8> {
    json!({
        "election_event": {"presentation": {"language_conf": {"default_language_code": "tl"}}},
        "elections": [
            {"id": POST_A, "presentation": {"i18n": {
                "tl": {"alias": "Madrid", "name": "Konsulado sa Madrid"},
                "en": {"alias": "Madrid (en)"}}}},
            {"id": POST_B, "presentation": {"i18n": {"en": {"name": "x".repeat(200)}}}},
            {"id": "no-name", "presentation": null},
        ],
    })
    .to_string()
    .into_bytes()
}

fn member(name: &str, bytes: impl Into<Vec<u8>>) -> Artifact {
    Artifact {
        name: name.into(),
        bytes: bytes.into(),
    }
}

fn event(schedule: &str) -> Vec<Artifact> {
    vec![
        member("export_election_event-e1.json", event_document()),
        member("export_scheduled_events-e1.csv", schedule),
    ]
}

fn from_event(members: &[Artifact]) -> Result<PackageSchedule, PackageScheduleError> {
    schedule_from_event_zip("CFG-PH-2028", 4, &"a".repeat(64), &zip(members).unwrap())
}

fn refusal<T: std::fmt::Debug>(result: Result<T, PackageScheduleError>) -> String {
    match result {
        Err(PackageScheduleError::Refused(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn carried(plan: PackagePlan) -> PackageSchedule {
    match plan.schedule {
        ScheduleMember::Carried(schedule) => schedule,
        other => panic!("expected a schedule, got {other:?}"),
    }
}

#[test]
fn the_schedule_and_election_names_are_read_as_the_importer_finds_them() {
    let read = from_event(&event(&schedule_csv())).unwrap();
    assert_eq!(read.external_id, "CFG-PH-2028");
    assert_eq!(read.revision, 4);
    assert_eq!(read.manifest_sha256, "a".repeat(64));
    assert_eq!(read.schedule, schedule_csv());
    // Alias in the event's language; names cut to what a title allows;
    // elections without a name are left to the plan's fallback.
    assert_eq!(
        read.elections.get(POST_A).map(String::as_str),
        Some("Madrid")
    );
    assert_eq!(read.elections[POST_B].chars().count(), 150);
    assert!(!read.elections.contains_key("no-name"));

    // A schedule with no scheduled event is still a schedule.
    let empty = from_event(&event(HEADER)).unwrap();
    assert_eq!(empty.schedule, HEADER);
}

#[test]
fn a_missing_ambiguous_or_unreadable_schedule_is_refused() {
    // Absence (an older signed package) is reported apart from a present
    // member that cannot be read: the caller decides skip or refusal.
    let missing = match from_event(&[member("export_election_event-e1.json", event_document())]) {
        Err(PackageScheduleError::Absent(message)) => message,
        other => panic!("expected an absence, got {other:?}"),
    };
    assert!(missing.contains("no scheduled-events file"), "{missing}");

    let mut two = event(HEADER);
    two.push(member(
        "export_S3_files/export_scheduled_events-e2.csv",
        HEADER,
    ));
    assert!(refusal(from_event(&two)).contains("2 scheduled-events files"));

    let not_csv = vec![
        member("export_election_event-e1.json", event_document()),
        member("export_scheduled_events-e1.json", "[]"),
    ];
    assert!(refusal(from_event(&not_csv)).contains("exactly one CSV"));

    let mut latin1 = event(HEADER);
    latin1[1].bytes = vec![0xff, 0xfe, b'x'];
    assert!(refusal(from_event(&latin1)).contains("UTF-8"));

    let no_document = vec![member("export_scheduled_events-e1.csv", HEADER)];
    assert!(refusal(from_event(&no_document)).contains("no event document"));

    assert!(matches!(
        schedule_from_event_zip("k", 1, "a", b"not a zip"),
        Err(PackageScheduleError::Refused(_))
    ));
}

#[test]
fn unsigned_and_encrypted_deliveries_are_refused() {
    let unsigned = zip(&[member(
        "official_election_setup.zip",
        zip(&event(HEADER)).unwrap(),
    )])
    .unwrap();
    // Even where the tenant's policy admits unsigned imports.
    for policy in [BrowserPolicy::Off, BrowserPolicy::OtherTenant] {
        let message = refusal(admit_schedule(
            &unsigned,
            None,
            TENANT_ID,
            vec![],
            Utc::now(),
            &policy,
            None,
        ));
        assert!(message.contains("signed"), "{message}");
    }
    let garbage = admit_schedule(
        b"garbage",
        None,
        TENANT_ID,
        vec![],
        Utc::now(),
        &BrowserPolicy::Off,
        None,
    );
    assert!(matches!(garbage, Err(PackageScheduleError::Refused(_))));

    // An encrypted delivery is refused before anything is parsed, whatever
    // the policy: the server never holds its password.
    let encrypted = sequent_core::election_config::encrypted_delivery::encrypt_signed_delivery(
        &unsigned,
        "correct horse battery staple",
    )
    .unwrap();
    let message = refusal(admit_schedule(
        &encrypted,
        None,
        TENANT_ID,
        vec![],
        Utc::now(),
        &BrowserPolicy::Off,
        None,
    ));
    assert!(message.contains(".ezip"), "{message}");
}

fn browser_policy(roster: &str) -> BrowserPolicy {
    let pin = Roster::sha256(roster);
    let policy = BrowserPolicy::from_sources(
        TENANT_ID,
        |name| match name {
            name if name == SWITCH => Some(SWITCH_VALUE.into()),
            TENANT => Some(TENANT_ID.into()),
            ROSTER_FILE => Some("fixture-roster".into()),
            ROSTER_SHA256 => Some(pin.clone()),
            REQUIRED_APPROVALS => Some("2".into()),
            _ => None,
        },
        |_| Ok(roster.to_owned()),
    );
    assert!(
        matches!(policy, BrowserPolicy::BrowserOnly(_)),
        "{policy:?}"
    );
    policy
}

fn manifest_sha256(package: &[u8]) -> String {
    let members = read_zip(package, "package").unwrap();
    let manifest = members
        .iter()
        .find(|member| member.name == MANIFEST_MEMBER)
        .unwrap();
    sha256_hex(&manifest.bytes)
}

#[test]
fn a_signed_package_binds_its_schedule_revision_and_digest() {
    let fixture = fixture_with_event(TENANT_ID, event(&schedule_csv()));
    let policy = browser_policy(&fixture.roster);
    let read = admit_schedule(
        &fixture.package,
        None,
        TENANT_ID,
        vec![],
        Utc::now(),
        &policy,
        None,
    )
    .unwrap();
    assert_eq!(read.external_id, "synthetic-browser-coverage");
    assert_eq!(read.revision, 1);
    assert_eq!(read.manifest_sha256, manifest_sha256(&fixture.package));
    // The fixture carries no workbook task list: absent, not empty.
    assert_eq!(read.tasks, None);
    let read = carried(read);
    assert_eq!(read.manifest_sha256, manifest_sha256(&fixture.package));
    assert_eq!(read.schedule, schedule_csv());
    assert_eq!(
        read.elections.get(POST_A).map(String::as_str),
        Some("Madrid")
    );

    // A schedule changed after signing no longer matches the manifest.
    let mut members = read_zip(&fixture.package, "package").unwrap();
    let setup = members
        .iter_mut()
        .find(|member| member.name == "official_election_setup.zip")
        .unwrap();
    setup.bytes = zip(&event(HEADER)).unwrap();
    let tampered = zip(&members).unwrap();
    assert!(matches!(
        admit_schedule(
            &tampered,
            None,
            TENANT_ID,
            vec![],
            Utc::now(),
            &policy,
            None
        ),
        Err(PackageScheduleError::Refused(_))
    ));

    // A signed package whose schedule is empty is read as such, so a
    // reimport can clear the tasks earlier revisions planned.
    let empty = fixture_with_event(TENANT_ID, event(HEADER));
    let read = admit_schedule(
        &empty.package,
        None,
        TENANT_ID,
        vec![],
        Utc::now(),
        &browser_policy(&empty.roster),
        None,
    )
    .unwrap();
    assert_eq!(carried(read).schedule, HEADER);
}

#[test]
fn a_signed_projects_import_uses_live_dates_even_if_rehearsals_have_the_same_action() {
    const EVENT: &str = "01010101-0101-4101-8101-010101010101";
    let live = schedule_csv();
    let ert = live.replace("2028-04-10", "2028-03-10");
    let ftl = live.replace("2028-04-10", "2028-04-05");
    let mut files = vec![member("export_election_event-e1.json", event_document())];
    for (role, csv) in [("ert", ert), ("ftl", ftl), ("live", live.clone())] {
        files.push(member(&format!("scoped_dates_{role}-{EVENT}.csv"), csv));
    }
    let fixture = fixture_with_event(TENANT_ID, files);
    let plan = admit_schedule(
        &fixture.package,
        None,
        TENANT_ID,
        vec![],
        Utc::now(),
        &browser_policy(&fixture.roster),
        None,
    )
    .expect("the tenant signed this configuration");
    assert_eq!(carried(plan).schedule, live);
}

#[test]
fn a_plan_follows_the_tenant_import_chain() {
    let fixture = fixture_with_event(TENANT_ID, event(&schedule_csv()));
    let policy = browser_policy(&fixture.roster);
    let admit = |last: Option<&LastImport>| {
        admit_schedule(
            &fixture.package,
            None,
            TENANT_ID,
            vec![],
            Utc::now(),
            &policy,
            last,
        )
    };
    // The package imported last can be planned again.
    let imported = LastImport {
        revision: 1,
        manifest_sha256: manifest_sha256(&fixture.package),
    };
    assert_eq!(admit(Some(&imported)).unwrap().revision, 1);
    // A revision older than the tenant's last import is refused, as an import
    // would refuse it, so a plan never starts from a superseded schedule.
    let newer = LastImport {
        revision: 2,
        manifest_sha256: "c".repeat(64),
    };
    assert!(matches!(
        admit(Some(&newer)),
        Err(PackageScheduleError::Refused(_))
    ));
    // So is another package under the same revision.
    let other = LastImport {
        revision: 1,
        manifest_sha256: "d".repeat(64),
    };
    assert!(matches!(
        admit(Some(&other)),
        Err(PackageScheduleError::Refused(_))
    ));
}

/// A plan made from a document a Settings application read is bound to the
/// exact package applied (meta#15513): other bytes are refused; a document no
/// application read is verified as an upload.
#[test]
fn a_document_settings_applied_must_still_hold_that_package() {
    let applied = b"PK signed package as applied";
    let digest = crate::services::audit_log_export::sha256_hex(applied);
    assert!(bound_to_applied(Some(&digest), applied).is_ok());
    assert!(bound_to_applied(Some(&digest.to_uppercase()), applied).is_ok());
    match bound_to_applied(Some(&digest), b"PK another package") {
        Err(PackageScheduleError::Refused(message)) => {
            assert!(
                message.contains("no longer holds the package applied"),
                "{message}"
            )
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(bound_to_applied(None, b"PK an ordinary upload").is_ok());
}
