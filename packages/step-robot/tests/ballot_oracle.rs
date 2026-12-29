// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The independent oracle of the ballot meaning family, checked against the
//! literal tables of the ballot suites and `family.json`. Ported from
//! `scripts/e2e/robot/battery/ballot/test_ballot_oracle.py`.
//!
//! Every expected outcome is computed here from the OVCS rules below and never
//! from the code under test, so a table that drifts from a rule, or a rule that
//! OVCS changes, fails here.
//!
//! - Voting screen (sequent-core util/voting_screen.rs:19 and :142): the voter
//!   must change the ballot under the not-allowed invalid or blank vote policy;
//!   a warning shows under warn-invalid-implicit-and-explicit or the warn blank
//!   vote policy.
//! - Decoded alerts (ballot_codec/checker.rs:153, :331): an explicit invalid mark
//!   alerts under warn-invalid-implicit-and-explicit; an empty contest alerts
//!   errors.implicit.blankVote under warn and warn-only-in-review.
//! - The packed decoder lists an explicit invalid option among the selections
//!   (multi_ballot.rs); the per-contest decoder only sets the mark.
//! - Voting portal (StartScreen.tsx:89, VotingScreen.tsx:389): decline and the
//!   whole blank mark exist only when enabled and contests are packed.
//! - Tally (velvet counting_algorithm/utils.rs:81, generate_reports.rs): declined
//!   ballots are not counted; valid votes include blank ones; whole blank
//!   ballots are reported only when enabled and packed.
//! - Over-votes in the packed layout (ballot_style.rs:211, multi_ballot.rs): an
//!   allowed over-vote policy publishes expanded-capacity, one slot per ordinary
//!   candidate, else legacy with max_votes slots; an over-vote past max_votes is
//!   an implicit invalid vote.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::Value as Json;

type Row = BTreeMap<String, String>;

const PACKED: &str = "multiple-contests";
const SETTING_NAMES: [&str; 5] = [
    "blank votes",
    "invalid votes",
    "whole blank ballots",
    "decline",
    "encryption",
];
const EXPANDING_OVER_VOTE_POLICIES: [&str; 3] =
    ["allowed", "allowed-with-msg", "allowed-with-msg-and-alert"];
const OVER_VOTE_REFUSED: &str = "does not cast: the packed encoder refuses votes for A and B";
const VOTERS: [&str; 5] = ["Ada", "Bo", "Cy", "Di", "Ed"];

fn here() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/e2e/robot/battery/ballot")
}

fn read(name: &str) -> String {
    let path = here().join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn at<'a>(row: &'a Row, key: &str) -> &'a str {
    row.get(key)
        .unwrap_or_else(|| panic!("no {key:?} in {row:?}"))
}

fn row_of(settings: &Json) -> Row {
    settings
        .as_object()
        .expect("settings")
        .iter()
        .map(|(key, value)| (key.clone(), value.as_str().expect("text").to_string()))
        .collect()
}

// The oracle

fn decline_offered(row: &Row) -> bool {
    at(row, "decline") == "enabled" && at(row, "encryption") == PACKED
}

fn whole_blank_marked(row: &Row) -> bool {
    at(row, "whole blank ballots") == "enabled" && at(row, "encryption") == PACKED
}

fn screen(row: &Row, voter: &str) -> &'static str {
    match voter {
        "Di" => "not shown",
        "Bo" => match at(row, "invalid votes") {
            "not-allowed" => "must change the ballot",
            "warn-invalid-implicit-and-explicit" => "warned",
            _ => "continues",
        },
        "Ed" => match at(row, "blank votes") {
            "not-allowed" => "must change the ballot",
            "warn" => "warned",
            _ => "continues",
        },
        _ => "continues",
    }
}

fn empty_contest(row: &Row) -> &'static str {
    if ["warn", "warn-only-in-review"].contains(&at(row, "blank votes")) {
        "nothing; alerts: implicit.blankVote"
    } else {
        "nothing"
    }
}

/// (voting screen, ballot, Mayor, Council, marks) as the meaning table writes them.
fn meaning(row: &Row, voter: &str) -> [String; 5] {
    let shown = screen(row, voter).to_string();
    let all = |ballot: &str, mayor: &str, council: &str, marks: &str| {
        [
            shown.clone(),
            ballot.to_string(),
            mayor.to_string(),
            council.to_string(),
            marks.to_string(),
        ]
    };
    if shown == "must change the ballot" {
        return all("-", "-", "-", "-");
    }
    match voter {
        "Di" => all("accepted", "nothing", "nothing", "declined"),
        "Bo" => {
            let mut mayor = if at(row, "encryption") == PACKED {
                "Invalid vote"
            } else {
                "nothing"
            }
            .to_string()
                + " + invalid mark";
            if at(row, "invalid votes") == "warn-invalid-implicit-and-explicit" {
                mayor += "; alerts: explicit.alert";
            }
            all("accepted", &mayor, "Y", "none")
        }
        "Ed" => {
            let marks = if whole_blank_marked(row) {
                "whole blank"
            } else {
                "none"
            };
            all("accepted", empty_contest(row), empty_contest(row), marks)
        }
        "Ada" => all("accepted", "A", "X", "none"),
        "Cy" => all("accepted", "Blank vote", "X", "none"),
        other => panic!("KeyError: {other:?}"),
    }
}

fn meaning_voters(row: &Row) -> Vec<&'static str> {
    let mut voters = vec!["Ada", "Bo", "Cy"];
    if decline_offered(row) {
        voters.push("Di");
    }
    voters.push("Ed");
    voters
}

fn service_actions(row: &Row) -> Row {
    let bo = if at(row, "invalid votes") == "not-allowed" {
        "does not cast: the voting screen refuses the invalid mark"
    } else {
        "marks Mayor invalid"
    };
    let di = if decline_offered(row) {
        "declines"
    } else {
        "does not cast: the ballot offers no decline"
    };
    let ed = if at(row, "blank votes") == "not-allowed" {
        "does not cast: the voting screen refuses an empty contest"
    } else if whole_blank_marked(row) {
        "leaves Mayor empty, ballot marked wholly blank"
    } else {
        "leaves Mayor empty"
    };
    [
        ("Ada", "votes A"),
        ("Bo", bo),
        ("Cy", "chooses the blank option"),
        ("Di", di),
        ("Ed", ed),
    ]
    .into_iter()
    .map(|(voter, action)| (voter.to_string(), action.to_string()))
    .collect()
}

/// The voters an action list lets cast, as 0 or 1.
fn casts(actions: &Row) -> BTreeMap<String, u32> {
    actions
        .iter()
        .map(|(voter, action)| {
            (
                voter.clone(),
                u32::from(!action.starts_with("does not cast")),
            )
        })
        .collect()
}

fn text_row(items: &[(&str, String)]) -> Row {
    items
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect()
}

fn service_counts(row: &Row) -> Row {
    let cast = casts(&service_actions(row));
    let whole_blank = if whole_blank_marked(row) {
        cast["Ed"].to_string()
    } else {
        "not reported".to_string()
    };
    text_row(&[
        ("valid", (2 + cast["Ed"]).to_string()),
        ("explicit blank", "1".into()),
        ("implicit blank", cast["Ed"].to_string()),
        ("explicit invalid", cast["Bo"].to_string()),
        ("A", "1".into()),
        ("B", "0".into()),
        ("Blank vote option", "1".into()),
        ("Invalid vote option", cast["Bo"].to_string()),
        ("declined", cast["Di"].to_string()),
        ("whole blank ballots", whole_blank),
    ])
}

fn packed_layout(row: &Row) -> &'static str {
    if EXPANDING_OVER_VOTE_POLICIES.contains(&at(row, "Mayor contest over_vote_policy")) {
        "expanded-capacity"
    } else {
        "legacy"
    }
}

/// Bo marks A and B (two ordinary candidates) in a Mayor contest of max_votes 1:
/// (layout, refused, actions, counts).
fn over_vote_outcome(row: &Row) -> (&'static str, bool, Row, Row) {
    let (ordinary, max_votes) = (2, 1);
    let slots = if packed_layout(row) == "expanded-capacity" {
        ordinary
    } else {
        max_votes
    };
    let encoded = ordinary <= slots;
    let mut actions = service_actions(row);
    actions.insert(
        "Bo".into(),
        if encoded {
            "votes A and B"
        } else {
            OVER_VOTE_REFUSED
        }
        .into(),
    );
    let cast = casts(&actions);
    let counts = text_row(&[
        ("valid", (2 + cast["Ed"]).to_string()),
        ("explicit blank", "1".into()),
        ("implicit blank", cast["Ed"].to_string()),
        ("explicit invalid", "0".into()),
        ("implicit invalid", u32::from(encoded).to_string()),
        ("A", "1".into()),
        ("B", "0".into()),
        ("Blank vote", "1".into()),
        ("Invalid vote", "0".into()),
        ("declined", cast["Di"].to_string()),
        (
            "whole blank ballots",
            if whole_blank_marked(row) {
                cast["Ed"].to_string()
            } else {
                "not reported".into()
            },
        ),
    ]);
    (packed_layout(row), !encoded, actions, counts)
}

// Reading the Robot tables

/// Each `*** Section ***` of a Robot file by name, with its lines.
fn robot_sections(text: &str) -> BTreeMap<String, Vec<String>> {
    let header = Regex::new(r"^\*\*\* (.+?) \*\*\*").unwrap();
    let mut sections: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        if let Some(found) = header.captures(line) {
            let section = found[1].split("  ").next().unwrap().trim().to_string();
            sections.insert(section.clone(), Vec::new());
            name = Some(section);
        } else if let Some(name) = &name {
            sections.get_mut(name).unwrap().push(line.to_string());
        }
    }
    sections
}

fn cells(line: &str) -> Vec<String> {
    let separator = Regex::new(r" {2,}|\t").unwrap();
    separator
        .split(line.trim())
        .filter(|cell| !cell.is_empty())
        .map(String::from)
        .collect()
}

fn pair(part: &str) -> (String, String) {
    let (key, value) = part
        .split_once('=')
        .unwrap_or_else(|| panic!("not a pair: {part:?}"));
    (key.to_string(), value.to_string())
}

/// `&{NAME}    k=v ...` with `...` continuations, as {NAME: {k: v}}.
fn robot_dictionaries(lines: &[String]) -> BTreeMap<String, Row> {
    let mut result: BTreeMap<String, Row> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in lines {
        let parts = cells(line);
        if parts.is_empty() {
            continue;
        }
        let rest = if parts[0].starts_with("&{") {
            let name = parts[0][2..parts[0].len() - 1].to_string();
            result.insert(name.clone(), Row::new());
            current = Some(name);
            &parts[1..]
        } else if parts[0] == "..." {
            &parts[1..]
        } else {
            current = None;
            continue;
        };
        let name = current
            .as_ref()
            .unwrap_or_else(|| panic!("a continuation without a dictionary: {line:?}"));
        for part in rest {
            let (key, value) = pair(part);
            result.get_mut(name).unwrap().insert(key, value);
        }
    }
    result
}

fn settings_of(dictionary: &Row) -> Row {
    SETTING_NAMES
        .iter()
        .filter_map(|key| {
            dictionary
                .get(*key)
                .map(|value| ((*key).to_string(), value.clone()))
        })
        .collect()
}

fn merged(rows: &[&Row]) -> Row {
    let mut all = Row::new();
    for row in rows {
        all.extend((*row).clone());
    }
    all
}

// MeaningTable: ballot-meaning.robot; every case equals the oracle; every offered voter has a case.

struct MeaningTable {
    rows: BTreeMap<String, Row>,
    cases: Vec<Vec<String>>,
}

fn meaning_table() -> MeaningTable {
    let sections = robot_sections(&read("ballot-meaning.robot"));
    let rows = robot_dictionaries(&sections["Variables"])
        .into_iter()
        .filter(|(name, _)| name.starts_with("ROW ") || name.starts_with("CONTROL "))
        .collect();
    let cases = sections["Test Cases"]
        .iter()
        .filter(|line| !line.starts_with(' '))
        .map(|line| cells(line))
        .filter(|parts| parts.len() == 8)
        .collect();
    MeaningTable { rows, cases }
}

#[test]
fn every_case_matches_the_oracle() {
    let table = meaning_table();
    assert_eq!(table.cases.len(), 128);
    for case in &table.cases {
        let (name, row, voter) = (&case[0], &case[1], &case[2]);
        let settings = &table.rows[&row[2..row.len() - 1]];
        assert_eq!(
            case[3..].to_vec(),
            meaning(settings, voter).to_vec(),
            "{name}"
        );
    }
}

#[test]
fn portal_blank_mark_column_follows_the_portal_rule() {
    for (name, settings) in meaning_table().rows {
        let marked = at(&settings, "portal marks an empty ballot wholly blank") == "yes";
        assert_eq!(marked, whole_blank_marked(&settings), "{name}");
    }
}

#[test]
fn each_row_lists_exactly_the_voters_the_portal_lets_act() {
    let table = meaning_table();
    for (name, settings) in &table.rows {
        let reference = format!("${{{name}}}");
        let voters: Vec<&str> = table
            .cases
            .iter()
            .filter(|case| case[1] == reference)
            .map(|case| case[2].as_str())
            .collect();
        assert_eq!(voters, meaning_voters(settings), "{name}");
    }
}

// FamilyRows: family.json rows hold the oracle's expectations and name existing cases.

fn family_rows(layer: &str) -> Vec<Json> {
    let family: Json = serde_json::from_str(&read("family.json")).unwrap();
    family["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["layer"] == layer)
        .cloned()
        .collect()
}

#[test]
fn core_rows() {
    let core = family_rows("core");
    assert_eq!(core.len(), 128);
    for row in core {
        let id = row["id"].as_str().unwrap();
        let voter = id.rsplit_once(' ').unwrap().1;
        let [shown, ballot, mayor, council, marks] = meaning(&row_of(&row["settings"]), voter);
        let expected = format!(
            "voting screen: {shown}; ballot: {ballot}; Mayor: {mayor}; Council: {council}; marks: {marks}"
        );
        assert_eq!(row["expected"].as_str(), Some(expected.as_str()), "{id}");
    }
}

#[test]
fn service_rows() {
    let service = family_rows("service");
    assert_eq!(service.len(), 20);
    let groups: [&[&str]; 3] = [
        &[
            "valid",
            "explicit blank",
            "implicit blank",
            "explicit invalid",
        ],
        &["A", "B", "Blank vote option", "Invalid vote option"],
        &["declined", "whole blank ballots"],
    ];
    for row in service {
        let settings = row_of(&row["settings"]);
        let actions = service_actions(&settings);
        let actions = VOTERS
            .iter()
            .map(|voter| format!("{voter}={}", actions[*voter]))
            .collect::<Vec<_>>()
            .join("; ");
        let counts = service_counts(&settings);
        let totals = groups
            .iter()
            .map(|group| {
                group
                    .iter()
                    .map(|key| format!("{key}={}", counts[*key]))
                    .collect::<Vec<_>>()
                    .join("    ")
            })
            .collect::<Vec<_>>()
            .join("; ");
        assert_eq!(
            row["expected"].as_str(),
            Some(format!("{actions}; {totals}").as_str()),
            "{}",
            row["id"]
        );
    }
}

// ServiceTables: ballot-service-*.robot; each row's plan and literal counts equal the oracle.

fn check_service_suite(suite: &str, encryption: &str) {
    let sections = robot_sections(&read(suite));
    let rows = robot_dictionaries(&sections["Variables"]);
    let template_row = Regex::new(r"^Row \d\d$").unwrap();
    let mut cases: Vec<(String, Vec<String>)> = Vec::new();
    for line in &sections["Test Cases"] {
        let parts = cells(line);
        if parts.is_empty() {
            continue;
        }
        if !line.starts_with(' ') {
            cases.push((parts[0].clone(), Vec::new()));
        } else if parts[0] == "..." {
            cases.last_mut().unwrap().1.extend_from_slice(&parts[1..]);
        } else if template_row.is_match(&parts[0]) {
            cases.last_mut().unwrap().1.push(parts[0].clone());
        }
    }
    // Only the template rows of the family; the over-vote pair has its own check.
    let cases: Vec<_> = cases
        .into_iter()
        .filter(|(_, parts)| {
            parts
                .first()
                .is_some_and(|first| template_row.is_match(first))
        })
        .collect();
    assert!(!cases.is_empty());
    for (name, parts) in cases {
        let declared = &rows[&parts[0].to_uppercase()];
        let given: Row = parts[1..].iter().map(|part| pair(part)).collect();
        let mut settings = settings_of(declared);
        settings.insert("encryption".into(), encryption.into());
        let actions = service_actions(&settings);
        assert_eq!(
            declared,
            &merged(&[&settings_of(declared), &actions]),
            "{name}"
        );
        assert_eq!(
            given,
            merged(&[&actions, &service_counts(&settings)]),
            "{name}"
        );
    }
}

#[test]
fn packed() {
    check_service_suite("ballot-service-packed.robot", PACKED);
}

#[test]
fn per_contest() {
    check_service_suite("ballot-service-per-contest.robot", "single-contest");
}

/// Each over-vote case's layout, refusal, casts and counts equal the oracle.
#[test]
fn packed_over_vote_pair() {
    let sections = robot_sections(&read("ballot-service-packed.robot"));
    let rows = robot_dictionaries(&sections["Variables"]);
    let mut bodies: Vec<(String, Vec<Vec<String>>)> = Vec::new();
    let mut current = false;
    for line in &sections["Test Cases"] {
        if !line.is_empty() && !line.starts_with(' ') {
            current = line.starts_with("Over-votes ");
            if current {
                bodies.push((line.trim().to_string(), Vec::new()));
            }
        } else if current && !cells(line).is_empty() {
            let parts = cells(line);
            let steps = &mut bodies.last_mut().unwrap().1;
            if parts[0] == "..." {
                steps.last_mut().unwrap().extend_from_slice(&parts[1..]);
            } else {
                steps.push(parts);
            }
        }
    }
    // Settings such as [Documentation] and [Tags] are not steps.
    let bodies: Vec<(String, Vec<Vec<String>>)> = bodies
        .into_iter()
        .map(|(name, steps)| {
            let steps = steps
                .into_iter()
                .filter(|step| !step[0].starts_with('['))
                .collect();
            (name, steps)
        })
        .collect();
    assert_eq!(bodies.len(), 2);
    let mut layouts = std::collections::BTreeSet::new();
    for (name, steps) in bodies {
        let label = name.split(':').next().unwrap();
        let row = &rows[&label.to_uppercase()];
        assert_eq!(
            row.get("encryption").map_or(PACKED, String::as_str),
            PACKED,
            "{name}"
        );
        let mut packed = row.clone();
        packed.insert("encryption".into(), PACKED.into());
        let (layout, refused, actions, counts) = over_vote_outcome(&packed);
        layouts.insert(layout);
        let declared: Row = actions
            .keys()
            .map(|voter| (voter.clone(), at(row, voter).to_string()))
            .collect();
        assert_eq!(declared, actions, "{name}");
        let text: BTreeMap<String, Vec<String>> = steps
            .iter()
            .map(|step| {
                let (_, rest) = step[0].split_once(' ').unwrap();
                (rest.to_string(), step[1..].to_vec())
            })
            .collect();
        assert!(
            text.contains_key(&format!("{label} publishes the {layout} packed layout")),
            "{name}"
        );
        assert_eq!(
            text.contains_key(&format!(
                "the packed encoder refused Bo's votes for A and B in {label}"
            )),
            refused,
            "{name}"
        );
        let stored = &text[&format!("{label} stored a ballot from each voter who casts")];
        let stored: Row = stored.iter().map(|part| pair(part)).collect();
        assert_eq!(stored, actions, "{name}");
        assert!(
            text.contains_key(&format!(
                "{label} counts {} valid ({} explicit and {} implicit blank), {} explicit and {} implicit invalid",
                counts["valid"],
                counts["explicit blank"],
                counts["implicit blank"],
                counts["explicit invalid"],
                counts["implicit invalid"]
            )),
            "{name}"
        );
        let totals: Row = text[&format!("{label} gives candidate totals")]
            .iter()
            .map(|part| pair(part))
            .collect();
        let expected: Row = ["A", "B", "Blank vote", "Invalid vote"]
            .iter()
            .map(|key| ((*key).to_string(), counts[*key].clone()))
            .collect();
        assert_eq!(totals, expected, "{name}");
        assert!(
            text.contains_key(&format!(
                "{label} records {} declined and {} whole blank ballots",
                counts["declined"], counts["whole blank ballots"]
            )),
            "{name}"
        );
    }
    assert_eq!(
        layouts,
        ["expanded-capacity", "legacy"].into_iter().collect()
    );
}
