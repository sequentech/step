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
    let checks = event_package_checks(&zip).unwrap();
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
        event_package_checks(&fine).unwrap(),
        EventPackageChecks::default()
    );
}
