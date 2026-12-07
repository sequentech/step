// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tests for [`super`].

use serde_json::json;

use super::*;

fn ids(problems: &[Problem]) -> Vec<&str> {
    problems
        .iter()
        .filter_map(|problem| problem.id.as_deref())
        .collect()
}

#[test]
fn the_final_test_suffix_is_spelled_tfl() {
    assert_eq!(FINAL_TEST_EXTERNAL_ID_SUFFIX, "-tfl");
    assert_eq!(
        companion_external_id(CompanionRole::FinalTest, "ov-2028"),
        "ov-2028-tfl"
    );
}

#[test]
fn a_companion_reads_and_writes_its_role_in_kebab_case() {
    let companion = CompanionEvent {
        role: CompanionRole::FinalTest,
        external_id: "ov-2028-tfl".to_string(),
        display_name_suffix: None,
        census: None,
    };
    let value = serde_json::to_value(&companion).unwrap();
    assert_eq!(
        value,
        json!({"role": "final-test", "external_id": "ov-2028-tfl"})
    );
    assert_eq!(
        serde_json::from_value::<CompanionEvent>(value).unwrap(),
        companion
    );
}

#[test]
fn an_unknown_role_or_field_is_refused_when_read() {
    for bad in [
        json!({"role": "rehearsal", "external_id": "ov-2028-tfl"}),
        json!({"role": "FinalTest", "external_id": "ov-2028-tfl"}),
        json!({"role": null, "external_id": "ov-2028-tfl"}),
        json!({"external_id": "ov-2028-tfl"}),
        json!({
            "role": "final-test",
            "external_id": "ov-2028-tfl",
            "election_event_id": "00000000-0000-0000-0000-000000000000"
        }),
    ] {
        assert!(
            serde_json::from_value::<CompanionEvent>(bad.clone()).is_err(),
            "{bad} was read"
        );
    }
}

#[test]
fn the_policy_defaults_to_none_and_declares_nothing() {
    assert_eq!(
        CompanionEventsPolicy::default(),
        CompanionEventsPolicy::None
    );
    assert!(CompanionEventsPolicy::default().is_none());
    let declared = companion_events(CompanionEventsPolicy::None, "ov-2028");
    assert!(declared.is_empty());
    assert_eq!(
        serde_json::to_value(CompanionEventsPolicy::FinalTest).unwrap(),
        json!("final-test")
    );
    let unknown =
        serde_json::from_value::<CompanionEventsPolicy>(json!("both"));
    assert!(unknown.is_err());
}

#[test]
fn the_final_test_policy_declares_one_derived_companion() {
    let declared =
        companion_events(CompanionEventsPolicy::FinalTest, "ov-2028");
    assert_eq!(
        declared,
        vec![CompanionEvent {
            role: CompanionRole::FinalTest,
            external_id: "ov-2028-tfl".to_string(),
            display_name_suffix: None,
            census: None,
        }]
    );
    assert!(companion_problems("ov-2028", &declared, "companions").is_empty());
    assert_eq!(
        companion_of(&declared, CompanionRole::FinalTest)
            .map(|companion| companion.external_id.as_str()),
        Some("ov-2028-tfl")
    );
}

#[test]
fn nothing_declared_is_never_a_problem() {
    assert!(companion_problems("ov-2028-tfl", &[], "companions").is_empty());
}

#[test]
fn a_companion_must_carry_exactly_the_derived_external_id() {
    for wrong in ["ov-2028-ftl", "ov-2028", "other-tfl", "ov-2028-tfl ", ""] {
        let declared = vec![CompanionEvent {
            role: CompanionRole::FinalTest,
            external_id: wrong.to_string(),
            display_name_suffix: None,
            census: None,
        }];
        let problems = companion_problems("ov-2028", &declared, "companions");
        assert_eq!(ids(&problems), vec!["package.companion-external-id"]);
        assert_eq!(problems[0].path, "companions[0].external_id");
    }
}

#[test]
fn one_companion_per_role() {
    let one = companion_events(CompanionEventsPolicy::FinalTest, "ov-2028");
    let declared = vec![one[0].clone(), one[0].clone()];
    let problems = companion_problems("ov-2028", &declared, "companions");
    assert_eq!(ids(&problems), vec!["package.companion-duplicate-role"]);
}

#[test]
fn a_final_test_configuration_can_not_declare_a_companion() {
    let declared =
        companion_events(CompanionEventsPolicy::FinalTest, "ov-2028-tfl");
    let problems = companion_problems("ov-2028-tfl", &declared, "companions");
    assert_eq!(ids(&problems), vec!["package.companion-of-companion"]);
}

fn rehearsal(external_id: &str) -> CompanionEvent {
    CompanionEvent {
        role: CompanionRole::Rehearsal,
        external_id: external_id.to_string(),
        display_name_suffix: Some("ERT".to_string()),
        census: Some(CompanionCensus {
            member: "ert/export_voters.csv".to_string(),
            sha256: "ab".repeat(32),
        }),
    }
}

#[test]
fn a_rehearsal_is_its_own_role_with_its_own_operational_id() {
    assert_eq!(REHEARSAL_EXTERNAL_ID_SUFFIX, "-ert");
    assert_eq!(
        companion_external_id(CompanionRole::Rehearsal, "ov-2028"),
        "ov-2028-ert"
    );
    assert_ne!(
        CompanionRole::Rehearsal.as_str(),
        CompanionRole::FinalTest.as_str()
    );
    assert_eq!(CompanionRole::Rehearsal.display_name_suffix(), Some("ERT"));
    assert_eq!(CompanionRole::FinalTest.display_name_suffix(), None);
    assert!(CompanionRole::Rehearsal.has_own_census());
    assert!(!CompanionRole::FinalTest.has_own_census());
}

#[test]
fn a_rehearsal_declares_its_name_and_census_in_signed_content() {
    let value = serde_json::to_value(rehearsal("ov-2028-ert")).unwrap();
    assert_eq!(
        value,
        json!({
            "role": "ert",
            "external_id": "ov-2028-ert",
            "display_name_suffix": "ERT",
            "census": {"member": "ert/export_voters.csv", "sha256": "ab".repeat(32)}
        })
    );
    assert_eq!(
        serde_json::from_value::<CompanionEvent>(value).unwrap(),
        rehearsal("ov-2028-ert")
    );
    // A final test's declaration is written exactly as before.
    let final_test =
        companion_events(CompanionEventsPolicy::FinalTest, "ov-2028");
    assert_eq!(
        serde_json::to_value(&final_test).unwrap(),
        json!([{"role": "final-test", "external_id": "ov-2028-tfl"}])
    );
}

#[test]
fn a_sound_pair_of_final_test_and_rehearsal_has_no_problems() {
    let declared = vec![
        companion_events(CompanionEventsPolicy::FinalTest, "ov-2028").remove(0),
        rehearsal("ov-2028-ert"),
    ];
    assert!(companion_problems("ov-2028", &declared, "companions").is_empty());
}

#[test]
fn a_rehearsal_without_its_census_or_name_is_refused() {
    let mut no_census = rehearsal("ov-2028-ert");
    no_census.census = None;
    assert_eq!(
        ids(&companion_problems("ov-2028", &[no_census], "companions")),
        vec!["package.companion-census-missing"]
    );

    let mut no_name = rehearsal("ov-2028-ert");
    no_name.display_name_suffix = None;
    let mut other_name = rehearsal("ov-2028-ert");
    other_name.display_name_suffix = Some("FTL".to_string());
    for bad in [no_name, other_name] {
        let problems = companion_problems("ov-2028", &[bad], "companions");
        assert_eq!(ids(&problems), vec!["package.companion-display-name"]);
        assert_eq!(problems[0].path, "companions[0].display_name_suffix");
    }
}

#[test]
fn a_final_test_names_no_census_and_no_suffix() {
    let mut with_census =
        companion_events(CompanionEventsPolicy::FinalTest, "ov-2028").remove(0);
    with_census.census = rehearsal("x").census;
    with_census.display_name_suffix = Some("ERT".to_string());
    assert_eq!(
        ids(&companion_problems("ov-2028", &[with_census], "companions")),
        vec![
            "package.companion-display-name",
            "package.companion-census-unexpected"
        ]
    );
}

#[test]
fn a_rehearsal_census_must_be_a_package_member_with_a_digest() {
    for (member, sha256, expected) in [
        (
            "/etc/voters.csv",
            "ab".repeat(32),
            "package.companion-census-member",
        ),
        (
            "ert/../export_voters.csv",
            "ab".repeat(32),
            "package.companion-census-member",
        ),
        (
            " ert.csv",
            "ab".repeat(32),
            "package.companion-census-member",
        ),
        ("", "ab".repeat(32), "package.companion-census-member"),
        (
            "ert.csv",
            "AB".repeat(32),
            "package.companion-census-digest",
        ),
        (
            "ert.csv",
            "ab".repeat(31),
            "package.companion-census-digest",
        ),
    ] {
        let mut bad = rehearsal("ov-2028-ert");
        bad.census = Some(CompanionCensus {
            member: member.to_string(),
            sha256,
        });
        assert_eq!(
            ids(&companion_problems("ov-2028", &[bad], "companions")),
            vec![expected],
            "{member}"
        );
    }
}

#[test]
fn a_rehearsal_is_never_a_final_test_and_cannot_declare_companions() {
    // An ERT id under the final-test role, or the reverse, is refused.
    let mut relabelled = rehearsal("ov-2028-ert");
    relabelled.role = CompanionRole::FinalTest;
    relabelled.display_name_suffix = None;
    relabelled.census = None;
    assert_eq!(
        ids(&companion_problems("ov-2028", &[relabelled], "companions")),
        vec!["package.companion-external-id"]
    );
    assert_eq!(
        ids(&companion_problems(
            "ov-2028-ert",
            &[rehearsal("ov-2028-ert-ert")],
            "companions"
        )),
        vec!["package.companion-of-companion"]
    );
    assert_eq!(
        ids(&companion_problems(
            "ov-2028",
            &[rehearsal("ov-2028-ert"), rehearsal("ov-2028-ert")],
            "companions"
        )),
        vec!["package.companion-duplicate-role"]
    );
}

#[cfg(feature = "election_config_archive")]
fn file(
    path: &str,
    sha256: &str,
    members: Vec<super::super::manifest::FileEntry>,
) -> super::super::manifest::FileEntry {
    super::super::manifest::FileEntry {
        path: path.to_string(),
        size: 1,
        sha256: sha256.to_string(),
        members,
    }
}

#[cfg(feature = "election_config_archive")]
#[test]
fn a_rehearsal_census_is_one_signed_file_with_its_digest() {
    let ert = rehearsal("ov-2028-ert");
    let digest = "ab".repeat(32);
    let nested = vec![file(
        "delivery.zip",
        &"cd".repeat(32),
        vec![file("ert/export_voters.csv", &digest, Vec::new())],
    )];
    assert!(companion_census_problems(&[ert.clone()], &nested, "c").is_empty());

    let other_digest =
        vec![file("ert/export_voters.csv", &"ef".repeat(32), Vec::new())];
    assert_eq!(
        ids(&companion_census_problems(
            &[ert.clone()],
            &other_digest,
            "c"
        )),
        vec!["package.companion-census-digest-mismatch"]
    );
    assert_eq!(
        ids(&companion_census_problems(&[ert.clone()], &[], "c")),
        vec!["package.companion-census-absent"]
    );
    let twice = vec![
        file("ert/export_voters.csv", &digest, Vec::new()),
        file(
            "x.zip",
            &digest,
            vec![file("ert/export_voters.csv", &digest, Vec::new())],
        ),
    ];
    assert_eq!(
        ids(&companion_census_problems(&[ert], &twice, "c")),
        vec!["package.companion-census-ambiguous"]
    );
    // A final test names no census, so nothing is looked up for it.
    let final_test =
        companion_events(CompanionEventsPolicy::FinalTest, "ov-2028");
    assert!(companion_census_problems(&final_test, &[], "c").is_empty());
}

#[test]
fn each_policy_declares_its_roles_and_a_rehearsing_profile_keeps_the_final_test(
) {
    type P = CompanionEventsPolicy;
    assert!(P::None.roles().is_empty());
    assert_eq!(P::FinalTest.roles(), &[CompanionRole::FinalTest]);
    assert_eq!(P::Rehearsal.roles(), &[CompanionRole::Rehearsal]);
    assert_eq!(
        P::FinalTestAndRehearsal.roles(),
        &[CompanionRole::FinalTest, CompanionRole::Rehearsal]
    );
    assert_eq!(P::None.with_rehearsal(), P::Rehearsal);
    assert_eq!(P::Rehearsal.with_rehearsal(), P::Rehearsal);
    assert_eq!(P::FinalTest.with_rehearsal(), P::FinalTestAndRehearsal);
    assert_eq!(
        P::FinalTestAndRehearsal.with_rehearsal(),
        P::FinalTestAndRehearsal
    );
    for (policy, written) in [
        (P::Rehearsal, "ert"),
        (P::FinalTestAndRehearsal, "final-test-and-ert"),
        (P::FinalTest, "final-test"),
    ] {
        assert_eq!(serde_json::to_value(policy).unwrap(), json!(written));
        assert_eq!(
            serde_json::from_value::<CompanionEventsPolicy>(json!(written))
                .unwrap(),
            policy
        );
    }
    // Before a census is bound, an ERT companion has none, and is refused.
    let unbound = companion_events(P::Rehearsal, "ov-2028");
    assert!(unbound[0].census.is_none());
    assert_eq!(
        ids(&companion_problems("ov-2028", &unbound, "c")),
        vec!["package.companion-census-missing"]
    );
}

#[test]
fn a_test_twin_is_known_by_its_annotation_never_by_its_name() {
    let twin = json!({"test_copy_of": " e1 "});
    assert_eq!(test_copy_of(Some(&twin)), Some("e1"));
    assert!(is_test_election(Some(&twin)));
    for official in [
        json!({}),
        json!({"test_copy_of": ""}),
        json!({"test_copy_of": "  "}),
        json!({"test_copy_of": 7}),
        json!({"name": "Rome TEST"}),
        json!("test_copy_of"),
    ] {
        assert_eq!(test_copy_of(Some(&official)), None, "{official}");
        assert!(!is_test_election(Some(&official)), "{official}");
    }
    assert!(!is_test_election(None));
}
