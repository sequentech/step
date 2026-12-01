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
