// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::services::signing::actions::configuration::{canonical_text, target_scope_key};
use serde_json::json;

/// A subject as a request from before `report_templates` stored it.
fn old_subject() -> Value {
    json!({
        "ballot_publication_id": "5b7b2a46-7a4e-4f3a-9a53-2f6f3b0a3c11",
        "digest": "ab".repeat(32),
        "signing_rules": ["approve-configuration=1>2"],
        "scheduled_events": 1,
        "ballots_and_contests": "changed",
        "policies": serde_json::to_value(sequent_core::ballot::LifecyclePolicies::default()).unwrap(),
        "open_voting": serde_json::to_value(sequent_core::types::scheduled_outcome::RuleSnapshot::default()).unwrap(),
        "close_voting": serde_json::to_value(sequent_core::types::scheduled_outcome::RuleSnapshot::default()).unwrap(),
        "schedule": [],
        "post_channels": {"post": ["ONLINE"]},
        "initialization_countries": {"post": ["PH"]},
    })
}

fn approval(scope_key: String, code: &str, templates: Option<Value>) -> ExecutedApproval {
    let mut subject = old_subject();
    if let Some(templates) = templates {
        subject["report_templates"] = templates;
    }
    ExecutedApproval {
        scope_key,
        code: code.to_owned(),
        subject,
    }
}

#[test]
fn an_old_subject_reads_and_writes_back_byte_for_byte() {
    let old = old_subject();
    let subject: ConfigurationSubject = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(subject.report_templates, None);
    let again = serde_json::to_value(&subject).unwrap();
    assert!(again.get("report_templates").is_none());
    assert_eq!(canonical_text(&again), canonical_text(&old));
    // The canonical JSON the signers signed stays the same bytes.
    assert_eq!(
        sequent_core::signing::canonical::canonical_json(&again).unwrap(),
        sequent_core::signing::canonical::canonical_json(&old).unwrap()
    );
}

#[test]
fn a_subject_with_templates_signs_them() {
    let mut with = old_subject();
    with["report_templates"] = json!({"results": "cd".repeat(32)});
    let subject: ConfigurationSubject = serde_json::from_value(with.clone()).unwrap();
    assert_eq!(
        subject.report_templates,
        Some(BTreeMap::from([("results".to_owned(), "cd".repeat(32))]))
    );
    assert_eq!(
        canonical_text(&serde_json::to_value(&subject).unwrap()),
        canonical_text(&with)
    );
}

#[test]
fn a_posts_approval_covers_that_posts_reports_only() {
    let post_a = Uuid::new_v4().to_string();
    let post_b = Uuid::new_v4().to_string();
    let approvals = vec![approval(
        target_scope_key(Some(&post_a)),
        "A",
        Some(json!({"results": "aa"})),
    )];
    assert_eq!(
        approved_templates_of(&approvals, Some(&post_a)).unwrap(),
        BTreeMap::from([("results".to_owned(), vec!["aa".to_owned()])])
    );
    // Post B's report and a report of the whole event: not covered.
    assert!(approved_templates_of(&approvals, Some(&post_b))
        .unwrap()
        .is_empty());
    assert!(approved_templates_of(&approvals, None).unwrap().is_empty());
}

#[test]
fn an_event_approval_covers_every_report() {
    let post = Uuid::new_v4().to_string();
    let approvals = vec![
        approval(
            target_scope_key(Some(&post)),
            "P",
            Some(json!({"results": "pp"})),
        ),
        approval(target_scope_key(None), "E", Some(json!({"results": "ee"}))),
    ];
    assert_eq!(
        approved_templates_of(&approvals, Some(&post)).unwrap()["results"],
        vec!["pp".to_owned(), "ee".to_owned()]
    );
    assert_eq!(
        approved_templates_of(&approvals, None).unwrap()["results"],
        vec!["ee".to_owned()]
    );
}

#[test]
fn only_the_newest_approval_of_a_target_counts() {
    let post = Uuid::new_v4().to_string();
    // Newest first: an approval from before the field, then one that named a
    // template. The newest names none, so the package alone decides.
    let approvals = vec![
        approval(target_scope_key(None), "NEW", None),
        approval(
            target_scope_key(None),
            "OLD",
            Some(json!({"results": "v1"})),
        ),
        approval(
            format!("|||{post}"),
            "LEGACY",
            Some(json!({"results": "v2"})),
        ),
    ];
    assert!(approved_templates_of(&approvals, None).unwrap().is_empty());
    // A Post's request from before it carried the Post still counts.
    assert_eq!(
        approved_templates_of(&approvals, Some(&post)).unwrap()["results"],
        vec!["v2".to_owned()]
    );
}

#[test]
fn a_subject_that_does_not_read_is_an_error() {
    let approvals = vec![ExecutedApproval {
        scope_key: target_scope_key(None),
        code: "BAD".to_owned(),
        subject: json!({"report_templates": {"results": "x"}}),
    }];
    assert!(approved_templates_of(&approvals, None).is_err());
}
