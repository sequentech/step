// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use serde_json::json;

fn area(annotations: Option<Value>) -> Area {
    serde_json::from_value(json!({
        "id": "area-1", "tenant_id": "t", "election_event_id": "e",
        "name": "Canberra PE", "annotations": annotations,
    }))
    .unwrap()
}

#[test]
fn each_problem_names_its_level_record_and_field() {
    let problem = Problem {
        level: Level::Area,
        record: "'Canberra PE' (area-1)".into(),
        field: Some("miru:area-threshold".into()),
        issue: Issue::Unreadable {
            expected: "an integer",
        },
    };
    assert_eq!(
        problem.to_string(),
        "area 'Canberra PE' (area-1): miru:area-threshold is not an integer"
    );
    assert_eq!(readiness_error(&[]), None);
    let message = readiness_error(&[problem]).unwrap();
    assert!(message.contains("1 MIRU field(s)"), "{message}");
}

#[test]
fn an_area_reports_every_missing_unreadable_and_non_text_field() {
    assert_eq!(
        area_problems(&area(None)),
        vec![Problem {
            level: Level::Area,
            record: "'Canberra PE' (area-1)".into(),
            field: None,
            issue: Issue::NoAnnotations,
        }]
    );
    // Station data only, as the rc.42 demo areas had; a threshold that is
    // not a number; destinations kept as JSON instead of text.
    let problems = area_problems(&area(Some(json!({
        "miru:area-station-id": "8201",
        "miru:area-threshold": "two",
        "miru:area-ccs-servers": [{"name": "CCS", "tag": "x"}],
    }))));
    let found: Vec<(String, Issue)> = problems
        .into_iter()
        .map(|problem| (problem.field.unwrap(), problem.issue))
        .collect();
    assert_eq!(
        found,
        vec![
            ("miru:area-ccs-servers".to_string(), Issue::NotText),
            ("miru:area-station-name".to_string(), Issue::Missing),
            (
                "miru:area-threshold".to_string(),
                Issue::Unreadable {
                    expected: "an integer"
                }
            ),
            ("miru:area-trustee-users".to_string(), Issue::Missing),
            ("miru:area-country".to_string(), Issue::Missing),
            ("miru:registered-voters".to_string(), Issue::Missing),
        ]
    );
}
