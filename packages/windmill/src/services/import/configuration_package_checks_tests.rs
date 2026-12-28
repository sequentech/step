// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use serde_json::json;
use std::io::Write;

fn event_zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in members {
        out.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

const HEADER: &str = "election_alias,event_type,local_date_time,timezone\n";

fn schedule(rows: &[&str]) -> Vec<u8> {
    format!("{HEADER}{}", rows.join("\n")).into_bytes()
}

/// An event document whose realm offers `options` as enrollment Posts.
fn document(options: &[&str], areas: Value) -> Value {
    let profile = json!({
        "attributes": [
            {"name": "country"},
            {"name": "embassy", "validations": {"options": {"options": options}}},
        ]
    });
    json!({
        "keycloak_event_realm": {
            "components": {
                "org.keycloak.userprofile.UserProfileProvider": [
                    {"config": {"kc.user.profile.config": [profile.to_string()]}}
                ]
            }
        },
        "areas": areas,
    })
}

#[test]
fn a_post_option_matching_no_area_is_warned_about() {
    let doc = document(
        &["Tokyo PE", "Dubai PCG"],
        json!([{"name": "Japan - Tokyo PE", "description": "Tokyo PE"}]),
    );
    let warnings = post_option_problems(&doc);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("'Dubai PCG'"));
}

#[test]
fn a_post_option_matches_by_name_or_description_ignoring_case() {
    let doc = document(
        &["tokyo pe", "Madrid", "Japan - Osaka PCG"],
        json!([
            {"name": "Japan - Tokyo PE", "description": "Tokyo PE"},
            {"name": "Spain - Madrid PE", "description": "Madrid PE"},
            {"name": "Japan - Osaka PCG", "description": null},
        ]),
    );
    assert_eq!(post_option_problems(&doc), Vec::<String>::new());
}

#[test]
fn a_post_with_an_official_and_a_test_election_is_not_flagged() {
    // Areas carry no election here; the area_contests that tie one area to
    // its official and TEST elections are deliberately not looked at.
    let mut doc = document(
        &["Tokyo PE"],
        json!([{"id": "a1", "name": "Japan - Tokyo PE", "description": "Tokyo PE"}]),
    );
    doc["area_contests"] = json!([
        {"area_id": "a1", "contest_id": "official"},
        {"area_id": "a1", "contest_id": "test"},
    ]);
    assert_eq!(post_option_problems(&doc), Vec::<String>::new());
}

#[test]
fn an_event_without_post_options_has_nothing_to_check() {
    assert!(post_option_problems(&json!({"areas": []})).is_empty());
    assert!(post_option_problems(&document(&[], json!([]))).is_empty());
}

#[test]
fn the_event_archive_is_checked_member_by_member() {
    let doc = document(&["Nowhere"], json!([]));
    let zip = event_zip(&[
        (
            "export_scheduled_events-e1.csv",
            &schedule(&[",START_ENROLLMENT_PERIOD,2027-01-01T08:00,Asia/Manila"]),
        ),
        ("export_election_event-e1.json", doc.to_string().as_bytes()),
        ("export_voters-e1.csv", b"username\nada\n"),
    ]);
    let checks = event_package_checks(&zip, Some(&[])).unwrap();
    // Enrollment may open without a close (meta#15588): no blocker.
    assert!(checks.blockers.is_empty(), "{:?}", checks.blockers);
    assert_eq!(checks.warnings.len(), 1);
    assert!(checks.warnings[0].contains("'Nowhere'"));

    let fine = event_zip(&[(
        "export_scheduled_events-e1.csv",
        &schedule(&[
            ",START_ENROLLMENT_PERIOD,2027-01-01T08:00,Asia/Manila",
            // The close may even come after voting closes.
            ",START_VOTING_PERIOD,2027-01-10T08:00,Asia/Manila",
            ",END_VOTING_PERIOD,2027-01-20T08:00,Asia/Manila",
            ",END_ENROLLMENT_PERIOD,2027-02-01T08:00,Asia/Manila",
        ]),
    )]);
    assert_eq!(
        event_package_checks(&fine, Some(&[])).unwrap(),
        EventPackageChecks::default()
    );
}

/// An event document with one official election and its TEST election per
/// `(post, official label, test label)`, each in the Post's own area.
fn posts(rows: &[(&str, Option<&str>, Option<&str>)]) -> Value {
    let mut elections = vec![];
    let mut contests = vec![];
    let mut links = vec![];
    for (post, official, test) in rows {
        for (id, label, annotations) in [
            (post.to_string(), official, json!({})),
            (format!("{post}:test"), test, json!({"test_copy_of": post})),
        ] {
            elections.push(json!({
                "id": id, "alias": format!("{id} election"),
                "permission_label": label, "annotations": annotations,
            }));
            contests.push(json!({"id": format!("{id}-c"), "election_id": id}));
            links.push(json!({"area_id": format!("{post}-area"), "contest_id": format!("{id}-c")}));
        }
    }
    json!({"elections": elections, "contests": contests, "area_contests": links})
}

#[test]
fn a_test_election_with_its_posts_label_passes() {
    let doc = posts(&[
        ("bangkok", Some("BANGKOK"), Some("BANGKOK")),
        ("canberra", Some("CANBERRA"), Some(" CANBERRA ")),
        // An unlabelled Post names no label to differ from.
        ("tokyo", None, None),
    ]);
    assert!(test_election_label_problems(&doc).is_empty());
}

#[test]
fn a_test_election_with_a_label_of_its_own_is_a_blocker() {
    let doc = posts(&[
        // The legacy separate TEST label (meta#15602).
        ("bangkok", Some("BANGKOK"), Some("BANGKOK-TEST")),
        // Another Post's label.
        ("canberra", Some("CANBERRA"), Some("BANGKOK")),
        // No label: hidden from nobody the Post's admins expect.
        ("hongkong", Some("HONGKONG"), None),
        ("melbourne", Some("MELBOURNE"), Some("MELBOURNE")),
    ]);
    let problems = test_election_label_problems(&doc);
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(
        problems[0].contains("'bangkok:test election'"),
        "{}",
        problems[0]
    );
    assert!(problems[0].contains("'BANGKOK-TEST'"), "{}", problems[0]);
    assert!(
        problems[0].contains("Post's label is 'BANGKOK'"),
        "{}",
        problems[0]
    );
    assert!(
        problems[1].contains("Post's label is 'CANBERRA'"),
        "{}",
        problems[1]
    );
    assert!(
        problems[2].contains("no permission label"),
        "{}",
        problems[2]
    );
}

#[test]
fn only_a_test_election_is_held_to_its_posts_label() {
    // Two official elections of one area with different labels are not
    // TEST elections: this check leaves them alone.
    let mut doc = posts(&[("bangkok", Some("BANGKOK"), Some("BANGKOK"))]);
    doc["elections"][1]["annotations"] = json!({"test_copy_of": "  "});
    doc["elections"][1]["permission_label"] = json!("OTHER");
    assert!(test_election_label_problems(&doc).is_empty());
    // A TEST election in no area of an official election names no Post.
    let mut doc = posts(&[("bangkok", Some("BANGKOK"), Some("BANGKOK-TEST"))]);
    doc["area_contests"][1]["area_id"] = json!("elsewhere");
    assert!(test_election_label_problems(&doc).is_empty());
}

#[test]
fn the_event_archive_check_blocks_a_test_election_label() {
    let doc = posts(&[("bangkok", Some("BANGKOK"), Some("BANGKOK-TEST"))]);
    let zip = event_zip(&[("export_election_event-e1.json", doc.to_string().as_bytes())]);
    let checks = event_package_checks(&zip, Some(&[])).unwrap();
    assert_eq!(checks.blockers.len(), 1, "{checks:?}");
    assert!(checks.warnings.is_empty(), "{checks:?}");
}

#[test]
fn scoped_schedules_are_rejected_during_preview_for_the_same_reasons_as_apply() {
    let event = "export_election_event-e1.json";
    let live = "scoped_dates_live-01010101-0101-4101-8101-010101010101.csv";
    let ert = "scoped_dates_ert-01010101-0101-4101-8101-010101010101.csv";
    let ftl = "scoped_dates_ftl-01010101-0101-4101-8101-010101010101.csv";
    let files = [(event, &b"{}"[..]), (live, b""), (ert, b""), (ftl, b"")];
    let works = event_zip(&files);
    assert!(event_package_checks(&works, Some(&[]))
        .unwrap()
        .blockers
        .is_empty());
    assert!(event_package_checks(&works, None).unwrap().blockers[0].contains("signed"));
    let mut mixed = files.to_vec();
    mixed.push(("export_scheduled_events-e1.csv", b""));
    assert!(!event_package_checks(&event_zip(&mixed), Some(&[]))
        .unwrap()
        .blockers
        .is_empty());
    assert!(!event_package_checks(&event_zip(&files[..3]), Some(&[]))
        .unwrap()
        .blockers
        .is_empty());
    let mut inline = files;
    inline[0].1 = br#"{"scheduled_events":[{}]}"#;
    assert!(event_package_checks(&event_zip(&inline), Some(&[]))
        .unwrap()
        .blockers[0]
        .contains("inline"));
}

#[test]
fn scoped_parameter_preview_and_import_share_validation_and_trusted_target() {
    use super::super::configuration_package::{project_parameters, PackageMember};
    use sequent_core::election_config::{
        companion::{companion_events, CompanionEventsPolicy, CompanionRole},
        parameter_scope::MEMBER,
    };
    let companions = companion_events(CompanionEventsPolicy::FinalTestAndRehearsal, "demo");
    let declared = Some(companions.as_slice());
    let event = json!({"election_event":{"description":"Common"}, "keycloak_event_realm":{"realm":"unchanged"}});
    let scoped = json!([
        {"target":"ert","key":"election_event.description","value":"Rehearsal"},
        {"target":"ftl","key":"keycloak_event_realm.displayName","value":"Final test"},
        {"target":"live","key":"keycloak_event_realm.localizationTexts.en.scanovateProblemText","value":"Try again"}
    ]);
    let entries = vec![(MEMBER.to_string(), serde_json::to_vec(&scoped).unwrap())];
    let receive = |target| -> Value {
        serde_json::from_str(
            &project_parameters(event.to_string(), &entries, declared, target).unwrap(),
        )
        .unwrap()
    };
    let live = receive(PackageMember::Official);
    assert_eq!(live, receive(PackageMember::Standalone));
    assert_eq!(live["election_event"]["description"], "Common");
    assert_eq!(
        live.pointer("/keycloak_event_realm/localizationTexts/en/scanovateProblemText"),
        Some(&json!("Try again"))
    );
    assert!(live["keycloak_event_realm"].get("displayName").is_none());
    let ert = receive(PackageMember::Companion(CompanionRole::Rehearsal));
    assert_eq!(ert["election_event"]["description"], "Rehearsal");
    assert_eq!(ert["keycloak_event_realm"], event["keycloak_event_realm"]);
    let ftl = receive(PackageMember::Companion(CompanionRole::FinalTest));
    assert_eq!(ftl["keycloak_event_realm"]["displayName"], "Final test");
    assert_eq!(ftl["election_event"], event["election_event"]);
    for (rows, signed) in [
        (scoped.clone(), false),
        (
            json!([{"target":"ert","key":"tenant_id","value":"bad"}]),
            true,
        ),
        (
            json!([{"target":"ert","key":"keycloak_event_realm.browserFlow","value":"bad"}]),
            true,
        ),
        (
            json!([{"target":"bad","key":"election_event.description","value":"bad"}]),
            true,
        ),
        (
            json!([{"target":"ert","key":"election_event.description","value":"<em>bad</em>"}]),
            true,
        ),
        (json!([scoped[0], scoped[0]]), true),
    ] {
        let declared = if signed { declared } else { None };
        let bytes = serde_json::to_vec(&rows).unwrap();
        let zip = event_zip(&[
            (
                "export_election_event-demo.json",
                &serde_json::to_vec(&event).unwrap(),
            ),
            (MEMBER, &bytes),
        ]);
        assert!(!event_package_checks(&zip, declared)
            .unwrap()
            .blockers
            .is_empty());
        assert!(project_parameters(
            event.to_string(),
            &[(MEMBER.to_string(), bytes)],
            declared,
            PackageMember::Official
        )
        .is_err());
    }
    assert!(
        project_parameters(
            event.to_string(),
            &entries,
            Some(&[]),
            PackageMember::Official
        )
        .is_err(),
        "an ERT or FTL row requires the companion in the signed manifest"
    );
    let original = r#"{ "election_event": {} }"#;
    assert_eq!(
        project_parameters(original.into(), &[], None, PackageMember::Official).unwrap(),
        original
    );
}
