// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The gate rules of coverage.py on small synthetic fixtures (ported from
//! `scripts/e2e/robot/battery/coverage/test_coverage.py`), and the coverage cases of
//! `scripts/e2e/test_robot.py` (`CoverageIndexTests`, `CoverageStrictnessTests`,
//! `FamilyOpenRuleTests`).
//!
//! Each fixture is a temporary repository: a field index, one battery family with its
//! evidence and suite, and Robot outputs. Python ran the suite with Robot; here the
//! fixture writes the output.xml Robot 7 writes for it (one library keyword per case),
//! and the strictness cases read genuine Robot 7.4.2 outputs kept in `testdata/`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde_json::{json, Value as Json};
use tempfile::TempDir;

use super::*;

const OVCS: &str =
    "https://github.com/sequentech/step/blob/ea40ef4f5d69ca3ba95b1da3f68fdcc968eaf5a7";
const RELEASE: &str =
    "https://github.com/sequentech/step/blob/ece06bc1e75c3057c32e5302fb76494a82c90e5c";
const HEADER: &str = "| Field | Declared values or test partition | Primary battery | Source  | Runtime reader | Change class | Write path |\n| --- | --- | --- | ---  | --- | --- | --- |";
const SUITE: &str = "scripts/e2e/robot/battery/fam/fam.robot";

fn link(branch: &str, path: &str) -> String {
    let base = if branch == "OVCS" { OVCS } else { RELEASE };
    format!("[{branch}]({base}/{path}#L1)")
}

fn row(field: &str, values: &str, branches: &[&str], reader: &str) -> String {
    let source: Vec<String> = branches
        .iter()
        .map(|branch| link(branch, "packages/core/types.rs"))
        .collect();
    format!(
        "| `{field}` | {values} | Fam | {}  | {reader} | Policy | Writer unconfirmed here |",
        source.join(" · ")
    )
}

/// One shared row with a finite domain, one shared free-text row, one OVCS-only row whose
/// OVCS cell adds a level, one 10.1-only row, and one shared row whose portal reader moved.
fn index_rows_text() -> Vec<String> {
    let both = ["10.1", "OVCS"];
    vec![
        row("policy", "`on`, `off`", &both, "—"),
        row("label", "Text / legacy value", &both, "—"),
        row(
            "signing",
            "10.1 `none`, `signed` / OVCS `none`, `signed`, `credential`",
            &["OVCS"],
            "—",
        ),
        row("legacy", "`a`, `b`", &["10.1"], "—"),
        row(
            "order",
            "`asc`, `desc`",
            &both,
            &format!(
                "{} · {}",
                link("10.1", "packages/voting-portal/src/Old.tsx"),
                link("OVCS", "packages/ui-essentials/src/New.tsx")
            ),
        ),
    ]
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A temporary repository with an index, a family and Robot outputs.
struct Fixture {
    _directory: TempDir,
    root: PathBuf,
    index: PathBuf,
    battery: PathBuf,
    /// The suite's cases: name, tags after `lane-`, passes.
    cases: RefCell<Vec<(String, String, bool)>>,
}

/// The fixture's source files, which the evidence's rationales quote.
const TYPES: &str = "pub struct Fam {\n    pub label: Option<String>,\n    pub order: Option<String>,\n    // pub policy: Option<String>,\n}\n";

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_path_buf();
        let index = root.join("docs/fields.md");
        write(
            &index,
            &format!(
                "## Fam\n\nScope `fam`.\n\n{HEADER}\n{}\n",
                index_rows_text().join("\n")
            ),
        );
        for path in [
            "packages/core/types.rs",
            "packages/voting-portal/src/Old.tsx",
            "packages/ui-essentials/src/New.tsx",
        ] {
            write(&root.join(path), TYPES);
        }
        let battery = root.join("scripts/e2e/robot/battery");
        write(
            &battery.join("fam/Fam.py"),
            "def observe(*args):\n    pass\n\ndef fail_now():\n    raise AssertionError('no')\n",
        );
        Self {
            _directory: directory,
            root,
            index,
            battery,
            cases: RefCell::new(Vec::new()),
        }
    }

    fn gate(&self) -> Gate {
        let mut gate = Gate::new(&self.root, "ovcs");
        gate.index = self.index.clone();
        gate.battery = self.battery.clone();
        gate.expected = [4, 1, 3, 7];
        gate.check_variants = false;
        gate
    }

    /// cases: (name, lane, passes); every case calls one library keyword.
    fn suite(&self, cases: &[(String, String, bool)]) {
        let mut body = String::from("*** Settings ***\nLibrary    Fam.py\n\n*** Test Cases ***\n");
        for (name, lane, passes) in cases {
            body += &format!(
                "{name}\n    [Tags]    lane-{lane}\n    {}\n",
                if *passes { "Observe" } else { "Fail Now" }
            );
        }
        write(&self.root.join(SUITE), &body);
        *self.cases.borrow_mut() = cases.to_vec();
    }

    fn evidence(&self, entries: &[Json]) {
        let full: Vec<Json> = entries
            .iter()
            .map(|entry| {
                let mut full = json!({"scope": "fam", "value": "", "layer": "portal-behaviour", "state": "observed",
                                      "kind": "configurable", "rationale": "", "suite": SUITE});
                for (key, value) in entry.as_object().unwrap() {
                    full[key] = value.clone();
                }
                full
            })
            .collect();
        write(
            &self.battery.join("fam/evidence.json"),
            &py::dumps(&Json::Array(full)),
        );
    }

    /// The output.xml Robot 7 writes for `robot --include lane-LANE [--test NAME]... --runemptysuite`.
    fn run(&self, lane: &str, include: Option<&[&str]>, name: &str) -> String {
        let target = self.root.join("out").join(lane).join(name);
        let mut xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<robot generator=\"Robot 7.4.2 (Python 3.11.2 on linux)\" generated=\"2026-01-01T00:00:00.000000\" rpa=\"false\" schemaversion=\"5\">\n<suite id=\"s1\" name=\"Fam\" source=\"{}\">\n",
            escape(&self.root.join(SUITE).display().to_string())
        );
        let mut failed = false;
        let mut n = 0;
        for (case, tags, passes) in self.cases.borrow().iter() {
            let tags: Vec<String> = format!("lane-{tags}")
                .split("    ")
                .map(str::to_string)
                .collect();
            if !tags.iter().any(|tag| *tag == format!("lane-{lane}")) {
                continue;
            }
            if include.is_some_and(|names| !names.contains(&case.as_str())) {
                continue;
            }
            n += 1;
            let (keyword, status, message) = if *passes {
                ("Observe", "PASS", String::new())
            } else {
                failed = true;
                ("Fail Now", "FAIL", "no".to_string())
            };
            let mut sorted = tags.clone();
            sorted.sort();
            xml += &format!("<test id=\"s1-t{n}\" name=\"{}\" line=\"1\">\n<kw name=\"{keyword}\" owner=\"Fam\">\n", escape(case));
            if !message.is_empty() {
                xml += &format!(
                    "<msg time=\"2026-01-01T00:00:00.000000\" level=\"FAIL\">{message}</msg>\n"
                );
            }
            xml += &format!("<status status=\"{status}\" start=\"2026-01-01T00:00:00.000000\" elapsed=\"0.000100\">{message}</status>\n</kw>\n");
            for tag in sorted {
                xml += &format!("<tag>{}</tag>\n", escape(&tag));
            }
            xml += &format!("<status status=\"{status}\" start=\"2026-01-01T00:00:00.000000\" elapsed=\"0.000200\">{message}</status>\n</test>\n");
        }
        xml += &format!(
            "<status status=\"{}\" start=\"2026-01-01T00:00:00.000000\" elapsed=\"0.001000\"/>\n</suite>\n<statistics>\n</statistics>\n<errors>\n</errors>\n</robot>\n",
            if failed { "FAIL" } else { "PASS" }
        );
        write(&target, &xml);
        target.display().to_string()
    }

    fn run_lane(&self, lane: &str) -> String {
        self.run(lane, None, "output.xml")
    }
}

fn report_of(fx: &Fixture, outputs: &[String], lanes: &[&str], integration: bool) -> Json {
    report_with(&fx.gate(), fx, outputs, lanes, integration)
}

fn report_with(
    gate: &Gate,
    fx: &Fixture,
    outputs: &[String],
    lanes: &[&str],
    integration: bool,
) -> Json {
    let options = ReportOptions {
        require_integration: integration,
        ..ReportOptions::default()
    };
    gate.build_report(
        outputs,
        &RunScope::new(lanes, "all"),
        Some(&fx.battery),
        &options,
    )
    .unwrap()
}

fn browser_report(fx: &Fixture) -> Json {
    report_of(fx, &[fx.run_lane("browser")], &["browser"], false)
}

type Override<'a> = ((&'a str, &'a str), Option<Json>);

/// Every OVCS row and level covered by passing browser behaviour, unless overridden.
fn full_evidence(overrides: Vec<Override>) -> Vec<Json> {
    let mut entries: Vec<((String, String), Option<Json>)> = vec![
        (("policy", "on"), json!({"case": "On"})),
        (("policy", "off"), json!({"case": "Off"})),
        (("label", ""), json!({"case": "Label"})),
        (("signing", "none"), json!({"case": "None"})),
        (("signing", "signed"), json!({"case": "Signed"})),
        (("signing", "credential"), json!({"case": "Credential"})),
        (
            ("order", "asc"),
            json!({"case": "Asc", "binding": "packages/ui-essentials/src/New.tsx"}),
        ),
        (("order", "desc"), json!({"case": "Desc"})),
    ]
    .into_iter()
    .map(|((field, value), entry)| ((field.to_string(), value.to_string()), Some(entry)))
    .collect();
    for ((field, value), entry) in overrides {
        let key = (field.to_string(), value.to_string());
        match entries.iter_mut().find(|(own, _)| *own == key) {
            Some(slot) => slot.1 = entry,
            None => entries.push((key, entry)),
        }
    }
    entries
        .into_iter()
        .filter_map(|((field, value), entry)| {
            let mut full = json!({"field": field, "value": value});
            for (key, item) in entry?.as_object()? {
                full[key] = item.clone();
            }
            Some(full)
        })
        .collect()
}

fn passing_suite(fx: &Fixture, extra: &[(&str, &str, bool)], drop: &[&str]) {
    let mut cases: Vec<(String, String, bool)> = [
        "On",
        "Off",
        "Label",
        "None",
        "Signed",
        "Credential",
        "Asc",
        "Desc",
    ]
    .iter()
    .filter(|name| !drop.contains(name))
    .map(|name| ((*name).to_string(), "browser".to_string(), true))
    .collect();
    for (name, lane, passes) in extra {
        let case = ((*name).to_string(), (*lane).to_string(), *passes);
        match cases.iter_mut().find(|own| own.0 == *name) {
            Some(slot) => *slot = case,
            None => cases.push(case),
        }
    }
    fx.suite(&cases);
}

fn state<'a>(report: &'a Json, field: &str) -> &'a Json {
    report["row_states"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["field"] == field)
        .unwrap()
}

fn strings(value: &Json) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap().to_string())
        .collect()
}

fn any(value: &Json, test: impl Fn(&str) -> bool) -> bool {
    strings(value).iter().any(|item| test(item))
}

fn main_of(gate: &Gate, args: &[&str]) -> u8 {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    match parse(&args) {
        Ok(options) => run_with(gate, &options).unwrap(),
        Err(code) => code,
    }
}

fn index_of(fx: &Fixture, branch: &str) -> Vec<Row> {
    index_rows(&fx.index, None, branch).unwrap()
}

// DenominatorTests

#[test]
fn the_denominator_is_the_ovcs_rows_with_their_ovcs_levels() {
    let fx = Fixture::new();
    let rows = index_of(&fx, "OVCS");
    let fields: Vec<&str> = rows.iter().map(|row| row.field.as_str()).collect();
    assert_eq!(fields, ["policy", "label", "signing", "order"]);
    let signing = rows.iter().find(|row| row.field == "signing").unwrap();
    assert_eq!(signing.discrete, ["none", "signed", "credential"]);
    let label = rows.iter().find(|row| row.field == "label").unwrap();
    assert!(label.discrete.is_empty());
}

#[test]
fn the_release_rows_remain_readable_for_comparison() {
    let fx = Fixture::new();
    let rows = index_of(&fx, "10.1");
    let fields: Vec<&str> = rows.iter().map(|row| row.field.as_str()).collect();
    assert_eq!(fields, ["policy", "label", "legacy", "order"]);
    assert_eq!(
        branch_levels("10.1 `a`, `b` / OVCS `a`, `b`, `c`", "10.1"),
        (vec!["a".to_string(), "b".to_string()], String::new())
    );
}

#[test]
fn a_moved_binding_marks_the_row_and_names_the_ovcs_file() {
    let fx = Fixture::new();
    let rows = index_of(&fx, "OVCS");
    let by = |field: &str| rows.iter().find(|row| row.field == field).unwrap();
    assert_eq!(by("order").bindings, ["packages/ui-essentials/src/New.tsx"]);
    assert!(by("order").binding_changed);
    assert!(!by("policy").binding_changed);
    assert!(!by("signing").binding_changed);
}

fn real_counts(rows: &[Row]) -> [usize; 4] {
    let scopes: BTreeSet<&Option<String>> = rows.iter().map(|row| &row.scope).collect();
    let domains: Vec<&Row> = rows.iter().filter(|row| !row.discrete.is_empty()).collect();
    [
        rows.len(),
        scopes.len(),
        domains.len(),
        domains.iter().map(|row| row.discrete.len()).sum(),
    ]
}

fn checkout_product(root: &Path) -> String {
    std::fs::read_to_string(root.join("scripts/e2e/product"))
        .unwrap()
        .trim()
        .to_string()
}

#[test]
fn the_real_index_holds_the_checkouts_denominator() {
    // The index is each product branch's own document; it lists this branch's rows.
    let root = crate::tools::root();
    let checkout = checkout_product(&root);
    let rows = index_rows(&root.join(INDEX), None, branch_of(&checkout)).unwrap();
    assert_eq!(real_counts(&rows), expected_for(&checkout));
}

#[test]
fn the_real_index_holds_the_ovcs_denominator() {
    let root = crate::tools::root();
    if checkout_product(&root) != "ovcs" {
        // The OVCS rows of this checkout's index are another branch's.
        return;
    }
    let rows = index_rows(&root.join(INDEX), None, "OVCS").unwrap();
    assert_eq!(real_counts(&rows), [246, 38, 113, 268]);
    assert_eq!(expected_for("ovcs"), [246, 38, 113, 268]);
    let signing = rows
        .iter()
        .find(|row| row.field == "voter_signing_policy")
        .unwrap();
    assert_eq!(
        signing.discrete,
        ["no-signature", "with-signature", "with-credential"]
    );
    let named = |scope: &str, field: &str| {
        rows.iter()
            .find(|row| row.scope.as_deref() == Some(scope) && row.field == field)
    };
    assert!(named("event", "permission_label").is_none());
    let column = named("election", "initialization_report_generated").unwrap();
    let nested = named("election.presentation", "initialization_report_generated").unwrap();
    assert_eq!(column.discrete, ["false", "true"]);
    assert_eq!(nested.discrete, ["required", "not-required"]);
    assert_eq!(
        column.readers,
        ["packages/windmill/src/services/election_event_status.rs"]
    );
}

#[test]
fn drift_from_the_pinned_counts_is_a_problem() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![]));
    let mut gate = fx.gate();
    gate.expected = [5, 1, 3, 7];
    let report = report_with(&gate, &fx, &[fx.run_lane("browser")], &["browser"], false);
    assert!(any(&report["problems"], |p| p.contains("now has 4 rows")));
}

// RowStateTests

#[test]
fn a_fully_evidenced_run_covers_every_row_with_cases_lanes_and_observations() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![]));
    let report = report_of(&fx, &[fx.run_lane("browser")], &["browser"], true);
    assert_eq!(report["problems"], json!([]));
    assert_eq!(report["failures"], json!([]));
    let states: BTreeSet<String> = report["row_states"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| py_str(&row["state"]))
        .collect();
    assert_eq!(states, BTreeSet::from(["covered".to_string()]));
    let policy = state(&report, "policy");
    assert_eq!(policy["values"], json!({"on": "covered", "off": "covered"}));
    assert!(policy["cases"].as_array().unwrap().contains(&json!({
        "case": "On", "suite": SUITE, "lane": "browser", "value": "on",
        "observation": "observed portal-behaviour", "credit": "behaviour", "verdict": "PASS"
    })));
}

#[test]
fn every_row_has_exactly_one_state() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![]));
    let report = browser_report(&fx);
    let mut names: Vec<String> = report["row_states"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| format!("{}.{}", py_str(&row["scope"]), py_str(&row["field"])))
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["fam.label", "fam.order", "fam.policy", "fam.signing"]
    );
    assert!(report["row_states"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| ROW_STATES.contains(&row["state"].as_str().unwrap())));
}

#[test]
fn a_row_without_evidence_has_no_state_and_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(("label", ""), None)]));
    let report = browser_report(&fx);
    assert_eq!(state(&report, "label")["state"], "no evidence");
    assert!(any(&report["problems"], |p| p
        .contains("fam.label: no observed")));
}

#[test]
fn a_finite_level_without_evidence_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(("signing", "credential"), None)]));
    let report = browser_report(&fx);
    let signing = state(&report, "signing");
    assert_eq!(signing["state"], "value gap");
    assert_eq!(signing["values"]["credential"], "no evidence");
    assert!(any(&report["problems"], |p| p
        .contains("value credential has no case")));
}

#[test]
fn a_stored_configurable_value_is_not_coverage() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("label", ""),
        Some(json!({"case": "Label", "state": "read-back", "layer": "import-persistence-publication-contract"})),
    )]));
    let report = browser_report(&fx);
    assert_eq!(state(&report, "label")["state"], "stored only");
    assert!(any(&report["failures"], |f| f
        .contains("fam.label: stored only")));
}

#[test]
fn a_read_back_of_a_copied_output_value_is_storage_not_behaviour() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("label", ""),
        Some(json!({"case": "Label", "state": "read-back", "kind": "output", "layer": "service-behaviour"})),
    )]));
    let report = browser_report(&fx);
    assert_eq!(state(&report, "label")["state"], "stored only");
}

#[test]
fn every_level_needs_its_own_behaviour_even_when_a_sibling_is_observed() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    let copied = json!({"case": "Off", "state": "read-back", "kind": "output", "layer": "service-behaviour"});
    fx.evidence(&full_evidence(vec![(("policy", "off"), Some(copied))]));
    let report = browser_report(&fx);
    let policy = state(&report, "policy");
    assert_eq!(policy["values"]["off"], "stored only");
    assert_eq!(policy["state"], "value gap");
    assert!(any(&report["failures"], |f| f
        .contains("fam.policy: value gap (off: stored only)")));
}

#[test]
fn a_container_is_credited_by_its_storage_contract() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("label", ""),
        Some(
            json!({"case": "Label", "state": "read-back", "kind": "container",
                    "layer": "import-persistence-publication-contract"}),
        ),
    )]));
    let report = browser_report(&fx);
    let label = state(&report, "label");
    assert_eq!(
        (&label["state"], &label["storage"], &label["behaviour"]),
        (
            &json!("storage contract, container"),
            &json!("contract"),
            &json!("container")
        )
    );
    assert_eq!(report["failures"], json!([]));
}

#[test]
fn a_refusal_alone_does_not_cover_a_level() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![
        (
            ("policy", "off"),
            Some(json!({"case": "Off", "layer": "expected-refusal"})),
        ),
        (
            ("policy", "on"),
            Some(json!({"case": "On", "layer": "expected-refusal"})),
        ),
    ]));
    let report = browser_report(&fx);
    assert_eq!(state(&report, "policy")["values"]["off"], "refusal only");
    assert_eq!(state(&report, "policy")["state"], "refusal only");
}

#[test]
fn a_refusal_in_some_combination_does_not_credit_its_level() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("policy", "off"),
        Some(json!({"case": "Off", "layer": "expected-refusal"})),
    )]));
    let report = browser_report(&fx);
    assert_eq!(state(&report, "policy")["values"]["off"], "refusal only");
    assert_eq!(state(&report, "policy")["state"], "value gap");
}

#[test]
fn refused_level_credit_needs_a_refusal_of_a_finite_level() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("label", ""),
        Some(json!({"case": "Label", "credit": "refused-level"})),
    )]));
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p.contains("refused-level")
        && p.contains("expected-refusal")));
}

#[test]
fn a_refused_level_is_credited_beside_an_accepted_counterpart() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    let refused = json!({"case": "Off", "layer": "expected-refusal", "credit": "refused-level",
                         "rationale": "Always refused for this kind of area"});
    fx.evidence(&full_evidence(vec![(("policy", "off"), Some(refused))]));
    let report = browser_report(&fx);
    let policy = state(&report, "policy");
    assert_eq!(
        policy["values"]["off"],
        "refused, accepted counterpart covered"
    );
    assert_eq!(policy["value_credits"]["off"]["behaviour"], "refused");
    assert_eq!(policy["state"], "covered");
    assert_eq!(report["failures"], json!([]));
}

#[test]
fn an_unsupported_row_needs_a_reason_and_a_source_line() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &["Label"]);
    let unsupported = json!({"state": "unreachable", "reason": "no-release-reader", "suite": "", "case": "",
                             "rationale": "Only declared: packages/core/types.rs `pub label: Option<String>,`"});
    fx.evidence(&full_evidence(vec![
        (("label", "*"), Some(unsupported.clone())),
        (("label", ""), None),
    ]));
    let report = browser_report(&fx);
    let label = state(&report, "label");
    assert_eq!(label["state"], "unsupported, no storage case");
    assert_eq!(label["behaviour"], "unsupported");
    assert_eq!(label["storage"], "open");
    assert_eq!(
        label["reason"],
        "no-release-reader: Only declared: packages/core/types.rs `pub label: Option<String>,`"
    );
    assert_eq!(report["problems"], json!([]));
    assert!(any(&report["failures"], |f| f
        .contains("fam.label: unsupported, no storage case")));
    let mut bad = unsupported;
    bad["rationale"] = json!("Only declared, says nobody");
    fx.evidence(&full_evidence(vec![
        (("label", "*"), Some(bad)),
        (("label", ""), None),
    ]));
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p
        .contains("needs a citation that quotes a line")));
}

#[test]
fn a_core_pass_alone_is_not_integration_coverage() {
    let fx = Fixture::new();
    passing_suite(&fx, &[("Label", "core", true)], &[]);
    fx.evidence(&full_evidence(vec![(
        ("label", ""),
        Some(json!({"case": "Label", "layer": "core-library"})),
    )]));
    let report = report_of(
        &fx,
        &[fx.run_lane("browser"), fx.run_lane("core")],
        &["core", "browser"],
        true,
    );
    assert_eq!(state(&report, "label")["state"], "core only");
    assert!(any(&report["failures"], |f| f
        .contains("fam.label: has no stack or browser case")));
}

// TwoCreditTests

fn inert() -> Json {
    json!({"state": "unreachable", "reason": "no-behaviour-reader", "suite": "", "case": "",
           "rationale": "Declared at packages/core/types.rs `pub label: Option<String>,` and read nowhere else",
           "reader_search": "label in packages/*/src"})
}

fn stored() -> Json {
    json!({"case": "Label", "state": "read-back", "layer": "import-persistence-publication-contract"})
}

fn with(base: Json, key: &str, value: Json) -> Json {
    let mut entry = base;
    entry[key] = value;
    entry
}

#[test]
fn a_stored_value_with_a_proven_inert_record_passes_with_both_columns() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![
        (("label", ""), Some(stored())),
        (("label", "*"), Some(inert())),
    ]));
    let report = report_of(&fx, &[fx.run_lane("browser")], &["browser"], true);
    let label = state(&report, "label");
    assert_eq!(
        (&label["state"], &label["storage"], &label["behaviour"]),
        (
            &json!("storage contract, behaviour unsupported"),
            &json!("contract"),
            &json!("unsupported")
        )
    );
    assert_eq!(report["problems"], json!([]));
    assert_eq!(report["failures"], json!([]));
    assert_eq!(
        report["credit_totals"],
        json!({"behaviour covered": 3, "storage contract, behaviour unsupported": 1,
               "storage contract, container": 0, "open": 0})
    );
}

#[test]
fn an_ignored_path_case_is_a_storage_contract_never_behaviour() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    let ignored = json!({"case": "Label", "credit": "ignored-path", "layer": "portal-behaviour",
                         "rationale": "The ballot looks the same with and without the label"});
    fx.evidence(&full_evidence(vec![(("label", ""), Some(ignored.clone()))]));
    let report = browser_report(&fx);
    assert_eq!(state(&report, "label")["state"], "stored only");
    fx.evidence(&full_evidence(vec![
        (("label", ""), Some(ignored)),
        (("label", "*"), Some(inert())),
    ]));
    let report = browser_report(&fx);
    assert_eq!(
        state(&report, "label")["state"],
        "storage contract, behaviour unsupported"
    );
}

#[test]
fn behaviour_claimed_from_a_storage_only_case_is_a_problem() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("label", ""),
        Some(with(stored(), "credit", json!("behaviour"))),
    )]));
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p
        .contains("claims behaviour from a storage-only case")));
}

#[test]
fn an_unsupported_behaviour_record_needs_its_reader_search() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    let mut bare = inert();
    bare.as_object_mut().unwrap().shift_remove("reader_search");
    fx.evidence(&full_evidence(vec![
        (("label", ""), Some(stored())),
        (("label", "*"), Some(bare)),
    ]));
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p.contains("needs a reader_search")));
}

#[test]
fn a_row_with_an_indexed_reader_cannot_be_declared_inert() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("order", "*"),
        Some(with(
            inert(),
            "rationale",
            json!("See packages/core/types.rs `pub order: Option<String>,`"),
        )),
    )]));
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p.contains("fam.order")
        && p.contains("has an OVCS runtime reader")));
}

#[test]
fn each_finite_level_needs_its_own_storage_case() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    // An unreachable entry's citation names its field.
    write(
        &fx.root.join("packages/core/policy.rs"),
        "pub fn policy() {}\n",
    );
    let declared = with(
        inert(),
        "rationale",
        json!("Declared at packages/core/policy.rs `pub fn policy() {}`"),
    );
    fx.evidence(&full_evidence(vec![
        (("policy", "on"), Some(with(stored(), "case", json!("On")))),
        (("policy", "off"), None),
        (("policy", "*"), Some(declared)),
    ]));
    passing_suite(&fx, &[], &["Off"]);
    let report = browser_report(&fx);
    let policy = state(&report, "policy");
    assert_eq!(
        policy["values"]["on"],
        "storage contract, behaviour unsupported"
    );
    assert_eq!(policy["values"]["off"], "unsupported, no storage case");
    assert_eq!(policy["state"], "value gap");
    assert_eq!(
        policy["value_credits"]["off"],
        json!({"storage": "open", "behaviour": "unsupported"})
    );
}

#[test]
fn a_level_with_no_named_case_at_all_fails_even_when_inert() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &["Label"]);
    fx.evidence(&full_evidence(vec![
        (("label", ""), None),
        (("label", "*"), Some(inert())),
    ]));
    let report = browser_report(&fx);
    assert_eq!(
        state(&report, "label")["state"],
        "unsupported, no storage case"
    );
    assert_eq!(report["credit_totals"]["open"], 1);
}

// EvidenceRuleTests

#[test]
fn evidence_for_a_path_outside_the_denominator_is_a_problem() {
    let fx = Fixture::new();
    passing_suite(&fx, &[("Legacy", "browser", true)], &[]);
    fx.evidence(&full_evidence(vec![(
        ("legacy", "a"),
        Some(json!({"case": "Legacy"})),
    )]));
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p
        .contains("fam.legacy is not an OVCS index row")));
}

#[test]
fn evidence_of_the_other_product_is_left_out() {
    // A case tagged for the other product, and an entry whose product is the other one, may
    // name that product's rows: this product's run neither checks nor counts them.
    let fx = Fixture::new();
    passing_suite(
        &fx,
        &[("Legacy", "browser    product:release-10.1", true)],
        &[],
    );
    fx.evidence(&full_evidence(vec![
        (("legacy", "a"), Some(json!({"case": "Legacy"}))),
        (
            ("legacy", "b"),
            Some(json!({"case": "On", "product": "release-10.1"})),
        ),
    ]));
    let report = browser_report(&fx);
    assert!(
        !any(&report["problems"], |p| p.contains("legacy")
            || p.contains("Legacy")),
        "{}",
        report["problems"]
    );
    let gate = fx.gate();
    let tags = |items: &[&str]| -> Vec<String> { items.iter().map(|t| (*t).to_string()).collect() };
    assert!(!RunScope::new(&["browser"], "all")
        .includes(&gate, &tags(&["lane-browser", "product:release-10.1"])));
    assert!(RunScope::new(&["browser"], "all")
        .includes(&gate, &tags(&["lane-browser", "product:ovcs"])));
}

#[test]
fn evidence_naming_no_known_product_is_a_problem() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("policy", "on"),
        Some(json!({"case": "On", "product": "ovsc"})),
    )]));
    let report = browser_report(&fx);
    assert!(
        any(&report["problems"], |p| p
            .contains("product 'ovsc' is not one of ovcs, release-10.1")),
        "{}",
        report["problems"]
    );
}

#[test]
fn a_duplicate_evidence_entry_is_a_problem() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    let mut entries = full_evidence(vec![]);
    entries.push(entries[0].clone());
    fx.evidence(&entries);
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p.contains("repeats")
        && p.contains("'On'")));
}

#[test]
fn evidence_naming_a_missing_case_is_a_problem() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("policy", "on"),
        Some(json!({"case": "No Such Case"})),
    )]));
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p
        .contains("'No Such Case' is not in")));
    assert_eq!(state(&report, "policy")["state"], "missing case");
}

#[test]
fn evidence_naming_a_case_that_did_not_run_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![]));
    let output = fx.run("browser", Some(&["On", "Label"]), "output.xml");
    let report = report_of(&fx, &[output], &["browser"], false);
    assert!(any(&report["failures"], |f| f.contains("'Off' is NOT RUN")));
    assert_eq!(state(&report, "policy")["state"], "not run in scope");
}

#[test]
fn evidence_naming_a_failing_case_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[("Off", "browser", false)], &[]);
    fx.evidence(&full_evidence(vec![]));
    let report = browser_report(&fx);
    assert_eq!(state(&report, "policy")["state"], "failed");
    assert!(any(&report["failures"], |f| f.contains("'Off' is FAIL")));
}

#[test]
fn a_moved_binding_needs_a_passing_browser_case_of_the_ovcs_binding() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(
        ("order", "asc"),
        Some(json!({"case": "Asc"})),
    )]));
    let report = browser_report(&fx);
    assert_eq!(state(&report, "order")["state"], "binding not verified");
    assert!(any(&report["failures"], |f| f
        .contains("fam.order: no passing")
        && f.contains("New.tsx")));
}

#[test]
fn a_binding_must_be_one_of_the_rows_ovcs_bindings() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    let moved = json!({"case": "Asc", "binding": "packages/voting-portal/src/Old.tsx"});
    fx.evidence(&full_evidence(vec![(("order", "asc"), Some(moved))]));
    let report = browser_report(&fx);
    assert!(any(&report["problems"], |p| p
        .contains("Old.tsx is not an OVCS binding of fam.order")));
}

#[test]
fn a_portal_binding_needs_a_browser_case() {
    let fx = Fixture::new();
    passing_suite(&fx, &[("Asc", "stack", true)], &[]);
    fx.evidence(&full_evidence(vec![]));
    let report = report_of(
        &fx,
        &[fx.run_lane("browser"), fx.run_lane("stack")],
        &["stack", "browser"],
        false,
    );
    assert_eq!(state(&report, "order")["state"], "binding not verified");
}

// OutputRuleTests

#[test]
fn a_required_lane_without_output_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![]));
    let report = report_of(&fx, &[fx.run_lane("browser")], &["stack", "browser"], false);
    assert!(strings(&report["failures"])
        .contains(&"Lane stack was required in this run but has no output.xml".to_string()));
}

#[test]
fn an_output_with_no_executed_test_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![]));
    let empty = fx.run_lane("stack");
    let report = report_of(
        &fx,
        &[fx.run_lane("browser"), empty],
        &["stack", "browser"],
        false,
    );
    assert!(any(&report["failures"], |f| f
        .contains("holds no executed test")));
}

#[test]
fn a_case_executed_in_two_outputs_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![]));
    let first = fx.run_lane("browser");
    let second = fx.run("browser", Some(&["On"]), "again.xml");
    let report = report_of(&fx, &[first, second], &["browser"], false);
    assert!(any(&report["failures"], |f| f.contains("'On' ran in 2 outputs")));
}

#[test]
fn shards_merge_and_a_missing_or_unknown_shard_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[("Label", "stack", true)], &[]);
    fx.evidence(&full_evidence(vec![]));
    let shards = fx.root.join("shards");
    for (shard, lane) in [("one", "browser"), ("two", "stack")] {
        let output = fx.run_lane(lane);
        let target = shards.join(format!("p-{shard}/robot/{lane}/output.xml"));
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::rename(output, target).unwrap();
    }
    let report_dir = fx.root.join("report");
    let (report_text, shards_text) = (
        report_dir.display().to_string(),
        shards.display().to_string(),
    );
    let common = [
        "--report-dir",
        report_text.as_str(),
        "--require-lanes",
        "stack,browser",
        "--shards-dir",
        shards_text.as_str(),
        "--shard-prefix",
        "p-",
        "--expect-shard",
        "one=browser",
        "--expect-shard",
        "two=stack",
    ];
    let gate = fx.gate();
    let args = |extra: &[&'static str]| -> Vec<&str> {
        let mut args = vec!["--strict"];
        args.extend(common);
        args.extend(extra);
        args
    };
    assert_eq!(main_of(&gate, &args(&[])), 0);
    let states: Json =
        serde_json::from_str(&std::fs::read_to_string(report_dir.join("row-states.json")).unwrap())
            .unwrap();
    let all: BTreeSet<String> = states["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| py_str(&row["state"]))
        .collect();
    assert_eq!(all, BTreeSet::from(["covered".to_string()]));
    assert_eq!(main_of(&gate, &args(&["--expect-shard", "three=core"])), 1);
    std::fs::create_dir_all(shards.join("p-four/robot/core")).unwrap();
    assert_eq!(main_of(&gate, &args(&[])), 1);
    let report: Json =
        serde_json::from_str(&std::fs::read_to_string(report_dir.join("coverage.json")).unwrap())
            .unwrap();
    assert!(any(&report["problems"], |p| p
        .contains("p-four is not an expected shard")));
}

#[test]
fn report_only_exits_zero_on_gaps_but_strict_fails() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![(("label", ""), None)]));
    let output = fx.run_lane("browser");
    let report_dir = fx.root.join("r").display().to_string();
    let common = [
        "--report-dir",
        report_dir.as_str(),
        "--require-lanes",
        "browser",
        "--robot-output",
        output.as_str(),
    ];
    let gate = fx.gate();
    let mut report_only = vec!["--report-only"];
    report_only.extend(common);
    assert_eq!(main_of(&gate, &report_only), 0);
    let mut strict = vec!["--strict"];
    strict.extend(common);
    assert_eq!(main_of(&gate, &strict), 1);
}

// test_robot.py CoverageIndexTests (the coverage cases)

/// A number the reviewed field index states in its prose, independent of the parser under test.
fn stated(pattern: &str) -> usize {
    let text = std::fs::read_to_string(crate::tools::root().join(INDEX)).unwrap();
    Regex::new(pattern).unwrap().captures(&text).unwrap()[1]
        .parse()
        .unwrap()
}

#[test]
fn the_reviewed_index_pins_rows_scopes_domains_and_levels() {
    let index = crate::tools::root().join(INDEX);
    // A release 10.1 checkout's index holds the release rows only, pinned as its checker states.
    let named = crate::libraries::product::product_of(&crate::tools::root()).unwrap();
    if named != crate::libraries::product::OVCS {
        let mut excluded = IndexMap::new();
        let rows = index_rows(&index, Some(&mut excluded), branch_of(&named)).unwrap();
        let domains: Vec<_> = rows.iter().filter(|row| !row.discrete.is_empty()).collect();
        let scopes: BTreeSet<&Option<String>> = rows.iter().map(|row| &row.scope).collect();
        assert_eq!((rows.len(), scopes.len(), domains.len()), (225, 34, 97));
        assert_eq!(
            domains.iter().map(|row| row.discrete.len()).sum::<usize>(),
            235
        );
        assert_eq!(excluded.values().sum::<usize>(), 31);
        return;
    }
    let mut excluded = IndexMap::new();
    let rows = index_rows(&index, Some(&mut excluded), "OVCS").unwrap();
    let domains = rows.iter().filter(|row| !row.discrete.is_empty()).count();
    assert_eq!(branch_of("ovcs"), "OVCS");
    assert_eq!(branch_of("release-10.1"), "10.1");
    assert_eq!(rows.len(), stated(r"(\d+) occur on OVCS"));
    assert_eq!(
        domains,
        stated(r"On OVCS, (\d+) of the paths have a finite domain")
    );
    assert_eq!(
        rows.iter().map(|row| row.discrete.len()).sum::<usize>(),
        stated(r"with (\d+) OVCS levels")
    );
    let scopes: BTreeSet<&Option<String>> = rows.iter().map(|row| &row.scope).collect();
    assert!(scopes.len() > 30);
    assert!(!excluded.is_empty());
    let mut none = IndexMap::new();
    let release = index_rows(&index, Some(&mut none), "10.1").unwrap();
    assert_eq!(release.len(), stated(r"(\d+) on release/10\.1"));
}

#[test]
fn mixed_prose_and_branch_labelled_cells_keep_their_branch_levels() {
    let index = crate::tools::root().join(INDEX);
    let levels = |branch: &str| -> IndexMap<(Option<String>, String), Vec<String>> {
        index_rows(&index, None, branch)
            .unwrap()
            .into_iter()
            .map(|row| ((row.scope, row.field), row.discrete))
            .collect()
    };
    let (ovcs, release) = (levels("OVCS"), levels("10.1"));
    let key = |scope: &str, field: &str| (Some(scope.to_string()), field.to_string());
    // 10.1 only: not an OVCS row.
    assert!(!ovcs.contains_key(&key("event.presentation", "number_format_policy")));
    assert_eq!(
        release[&key("event.presentation", "number_format_policy")],
        [
            "comma-period",
            "period-comma",
            "space-comma",
            "space-period",
            "apostrophe-period"
        ]
    );
    // OVCS adds a credential signature.
    assert_eq!(
        ovcs[&key("event.presentation", "voter_signing_policy")],
        ["no-signature", "with-signature", "with-credential"]
    );
    assert_eq!(
        release[&key("event.presentation", "voter_signing_policy")],
        ["no-signature", "with-signature"]
    );
    assert_eq!(
        ovcs[&key("event.presentation", "voting_portal_datetime_format")],
        [
            "legacy-gb-24h",
            "iso-local",
            "us-12h",
            "locale-medium",
            "date-only",
            "custom"
        ]
    );
    assert_eq!(
        ovcs[&key("contest", "counting_algorithm")],
        [
            "plurality-at-large",
            "instant-runoff",
            "borda-nauru",
            "borda",
            "borda-mas-madrid",
            "pairwise-beta",
            "desborda3",
            "desborda2",
            "desborda",
            "cumulative"
        ]
    );
    assert!(ovcs[&key("election", "num_allowed_revotes")].is_empty());
    assert_eq!(branch_levels("`object`", "10.1"), (vec![], String::new()));
}

// test_robot.py CoverageStrictnessTests: genuine Robot 7.4.2 outputs of an executed run, a
// --dryrun and a run with no test, kept in testdata/ with the suite's directory as @DIR@.

const STRICTNESS_SUITE: &str = "*** Settings ***
Library    ${CURDIR}/AuditProbe.py

*** Test Cases ***
Audit button shown
    [Tags]    lane-core
    [Template]    Checked through
    The audit button is shown
Audit button not shown
    [Tags]    lane-core
    Skip    not reachable here
Audit button in help
    [Tags]    lane-core
    Fail    the help dialog has no button

*** Keywords ***
Checked through
    [Arguments]    ${check}
    Run Keyword    ${check}

The audit button is shown
    IF    True
        Log    shown
        Audit Button Is Read
        RETURN
    END
";

const STORED_SUITE: &str = "*** Settings ***\nLibrary    ${CURDIR}/AuditProbe.py\n\n*** Test Cases ***\nStored audit button read back\n    [Tags]    lane-stack\n    Audit Button Is Read\n";

/// The suite, its outputs and a battery with one probe family.
struct Strictness {
    _directory: TempDir,
    base: PathBuf,
    suite: PathBuf,
    battery: PathBuf,
    root: PathBuf,
}

impl Strictness {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let base = directory.path().to_path_buf();
        let suite = base.join("audit.robot");
        write(&suite, STRICTNESS_SUITE);
        write(
            &base.join("AuditProbe.py"),
            "def audit_button_is_read():\n    pass\n",
        );
        for (name, text) in [
            ("run", include_str!("testdata/run.xml")),
            ("dry", include_str!("testdata/dry.xml")),
            ("empty", include_str!("testdata/empty.xml")),
        ] {
            write(
                &base.join(name).join("core/output.xml"),
                &text.replace("@DIR@", &base.display().to_string()),
            );
        }
        let battery = base.join("battery");
        let suite_text = suite.display().to_string();
        let entry = |value: &str, case: &str| {
            json!({"scope": "election.presentation", "field": "audit_button_cfg", "layer": "portal-behaviour",
                   "state": "observed", "kind": "configurable", "suite": suite_text, "rationale": "probe",
                   "value": value, "case": case})
        };
        let evidence = json!([
            entry("show", "Audit button shown"),
            entry("not-show", "Audit button not shown"),
            entry("show-in-help", "Audit button in help"),
            {"scope": "election", "field": "eml", "value": "*", "layer": "service-behaviour",
             "state": "unreachable", "kind": "output", "reason": "no-release-reader",
             "rationale": "packages/sequent-core/src/types/hasura/core.rs `pub eml: Option<String>,`"},
        ]);
        write(&battery.join("probe/evidence.json"), &py::dumps(&evidence));
        let root = crate::tools::root();
        Self {
            _directory: directory,
            base,
            suite,
            battery,
            root,
        }
    }

    fn output(&self, name: &str) -> String {
        self.base
            .join(name)
            .join("core/output.xml")
            .display()
            .to_string()
    }

    fn gate(&self) -> Gate {
        Gate::new(&self.root, &checkout_product(&self.root))
    }

    fn build(&self, outputs: &[String], lanes: &[&str], base: &Path, integration: bool) -> Json {
        let options = ReportOptions {
            require_integration: integration,
            ..ReportOptions::default()
        };
        self.gate()
            .build_report(outputs, &RunScope::new(lanes, "all"), Some(base), &options)
            .unwrap()
    }

    fn report(
        &self,
        outputs: &[String],
        lanes: &[&str],
    ) -> (Json, IndexMap<(String, String), Json>) {
        let report = self.build(outputs, lanes, &self.battery, false);
        let rows = report["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| ((py_str(&row["scope"]), py_str(&row["field"])), row.clone()))
            .collect();
        (report, rows)
    }

    /// A copy of the battery, for a case that changes it.
    fn copy(&self, into: &Path) -> PathBuf {
        let battery = into.join("battery");
        let evidence = std::fs::read_to_string(self.battery.join("probe/evidence.json")).unwrap();
        write(&battery.join("probe/evidence.json"), &evidence);
        battery
    }
}

fn audit_row(rows: &IndexMap<(String, String), Json>) -> &Json {
    &rows[&(
        "election.presentation".to_string(),
        "audit_button_cfg".to_string(),
    )]
}

#[test]
fn executed_verdicts_keep_pass_skip_and_fail_apart() {
    let st = Strictness::new();
    let (report, rows) = st.report(&[st.output("run")], &["core"]);
    assert_eq!(
        audit_row(&rows)["value_classes"],
        json!({"show": "verified", "not-show": "skipped", "show-in-help": "failed"})
    );
    let failures = strings(&report["failures"]).join("\n");
    assert!(failures.contains("value not-show not verified (skipped)"));
    assert!(failures.contains("value show-in-help not verified (failed)"));
    assert!(!failures.contains("value show not verified"));
}

#[test]
fn a_genuine_dry_run_output_verifies_nothing() {
    let st = Strictness::new();
    let (report, rows) = st.report(&[st.output("dry")], &["core"]);
    let values: BTreeSet<String> = audit_row(&rows)["value_classes"]
        .as_object()
        .unwrap()
        .values()
        .map(py_str)
        .collect();
    assert_eq!(values, BTreeSet::from(["not run in scope".to_string()]));
    assert_eq!(report["totals"]["verified (case passed)"], 0);
    assert!(any(&report["failures"], |f| f
        .contains("holds no executed test")));
}

#[test]
fn an_output_without_tests_and_a_missing_lane_fail() {
    let st = Strictness::new();
    let (report, _) = st.report(&[st.output("empty")], &["core", "stack"]);
    assert!(any(&report["failures"], |f| f
        .contains("holds no executed test")));
    assert!(any(&report["failures"], |f| f
        .contains("Lane stack was required")));
    let (report, _) = st.report(&[], &["core"]);
    assert!(any(&report["failures"], |f| f.contains("No Robot output.xml")));
}

#[test]
fn an_output_cut_off_by_a_dying_run_names_its_lane() {
    let st = Strictness::new();
    let directory = tempfile::tempdir().unwrap();
    let cut = directory.path().join("browser/output.xml");
    let data = std::fs::read(st.output("run")).unwrap();
    std::fs::create_dir_all(cut.parent().unwrap()).unwrap();
    std::fs::write(&cut, &data[..data.len() / 2]).unwrap();
    let (report, _) = st.report(&[cut.display().to_string()], &["browser"]);
    let problems: Vec<String> = strings(&report["failures"])
        .into_iter()
        .filter(|f| f.contains("unreadable"))
        .collect();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].starts_with("Lane browser: "));
}

#[test]
fn a_failing_case_fails_strict_even_when_no_row_needs_it() {
    let st = Strictness::new();
    let (report, _) = st.report(&[st.output("run")], &["core"]);
    let suite = relative(&st.suite);
    let failures = strings(&report["failures"]);
    assert!(failures.contains(&format!("{suite}: 'Audit button in help' is FAIL")));
    assert!(failures.contains(&format!("{suite}: 'Audit button not shown' is SKIP")));
}

#[test]
fn every_case_is_referenced_or_listed_as_supplementary_with_a_reason() {
    let st = Strictness::new();
    let directory = tempfile::tempdir().unwrap();
    let battery = st.copy(directory.path());
    let extra = battery.join("extra/extra.robot");
    write(
        &extra,
        "*** Test Cases ***\nLonely case\n    [Tags]    lane-core\n    No Operation\n",
    );
    let suite = relative(&extra);
    let listing = battery.join("coverage/supplementary.json");
    std::fs::create_dir_all(listing.parent().unwrap()).unwrap();
    let problems = || -> Vec<String> {
        let found = st.build(&[], &["core"], &battery, false);
        strings(&found["problems"])
            .into_iter()
            .filter(|p| p.contains("Lonely") || p.contains("Gone"))
            .collect()
    };
    assert!(problems()
        .iter()
        .any(|p| p.contains("'Lonely case' is named by no evidence")));
    let list = |case: &str, reason: &str| {
        std::fs::write(
            &listing,
            py::dumps(&json!([{"suite": suite, "case": case, "reason": reason}])),
        )
        .unwrap();
    };
    list("Lonely case", "");
    assert!(problems().iter().any(|p| p.contains("needs a reason")));
    list("Lonely case", "harness check");
    assert_eq!(problems(), Vec::<String>::new());
    list("Gone", "harness check");
    assert!(problems().iter().any(|p| p.contains("'Gone' is not in")));
}

#[test]
fn a_missing_shard_is_named_and_fails_strict() {
    let st = Strictness::new();
    let directory = tempfile::tempdir().unwrap();
    let shards = directory.path().join("shards");
    let present = shards.join("robot-x-core-plurality/robot/core");
    std::fs::create_dir_all(&present).unwrap();
    std::fs::copy(st.output("run"), present.join("output.xml")).unwrap();
    let out = directory.path().join("out");
    let (out_text, shards_text) = (out.display().to_string(), shards.display().to_string());
    let status = main_of(
        &st.gate(),
        &[
            "--strict",
            "--report-dir",
            &out_text,
            "--require-lanes",
            "core,stack",
            "--shards-dir",
            &shards_text,
            "--shard-prefix",
            "robot-x-",
            "--expect-shard",
            "core-plurality=core",
            "--expect-shard",
            "stack-event=stack",
        ],
    );
    assert_eq!(status, 1);
    let report: Json =
        serde_json::from_str(&std::fs::read_to_string(out.join("coverage.json")).unwrap()).unwrap();
    let failures = strings(&report["failures"]);
    assert!(failures
        .iter()
        .any(|f| f.starts_with("Shard stack-event, lane stack: no output.xml")));
    assert!(!failures
        .iter()
        .any(|f| f.starts_with("Shard core-plurality")));
}

#[test]
fn the_strongest_evidence_keeps_refusals_and_read_backs_apart() {
    let entry =
        json!({"scope": "event.presentation", "field": "f", "state": "observed", "value": "x"});
    let classify = |changes: Json| {
        let mut data = entry.clone();
        for (key, value) in changes.as_object().unwrap() {
            data[key] = value.clone();
        }
        evidence_class(&Entry::new(data))
    };
    assert_eq!(classify(json!({"layer": "portal-behaviour"})), "behaviour");
    assert_eq!(
        classify(json!({"layer": "admin-authoring"})),
        "admin authoring only"
    );
    assert_eq!(
        classify(json!({"layer": "expected-refusal", "value": "refused: \"y\""})),
        "refusal only"
    );
    assert_eq!(
        classify(json!({"layer": "core-library", "value": "core-library refusal reason: \"y\""})),
        "refusal only"
    );
    assert_eq!(
        classify(json!({"layer": "core-library", "state": "read-back"})),
        "read-back only"
    );
    let st = Strictness::new();
    let (report, rows) = st.report(&[st.output("run")], &["core"]);
    let row = audit_row(&rows);
    assert_eq!(
        row["evidence"],
        json!({"declared": "behaviour", "verified": "behaviour"})
    );
    assert_eq!(
        row["value_evidence"]["show-in-help"],
        json!({"declared": "behaviour", "verified": "none"})
    );
    assert_eq!(report["rows_by_evidence"]["verified"]["behaviour"], 1);
}

#[test]
fn a_row_with_only_a_lane_core_pass_is_an_integration_gap() {
    let st = Strictness::new();
    let (report, rows) = st.report(&[st.output("run")], &["core"]);
    let row = audit_row(&rows);
    assert_eq!(row["evidence"]["verified"], "behaviour");
    assert_eq!(row["integration"]["verified"], "none");
    assert!(strings(&report["integration"]["gaps"]["verified"]["rows"])
        .contains(&"election.presentation.audit_button_cfg".to_string()));
    let strict = st.build(&[st.output("run")], &["core"], &st.battery, true);
    let failures = strings(&strict["failures"]);
    assert!(failures.contains(
        &"election.presentation.audit_button_cfg: has no stack or browser case (integration)"
            .to_string()
    ));
    assert!(failures.contains(
        &"election.presentation.audit_button_cfg: value show has no stack or browser case (integration)"
            .to_string()
    ));
}

#[test]
fn an_output_row_with_only_a_lane_core_pass_still_fails_integration() {
    let st = Strictness::new();
    let directory = tempfile::tempdir().unwrap();
    let battery = st.copy(directory.path());
    let path = battery.join("probe/evidence.json");
    let mut evidence: Json =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for entry in evidence.as_array_mut().unwrap() {
        entry["kind"] = json!("output");
    }
    std::fs::write(&path, py::dumps(&evidence)).unwrap();
    let report = st.build(&[st.output("run")], &["core"], &battery, true);
    assert!(strings(&report["failures"]).contains(
        &"election.presentation.audit_button_cfg: has no stack or browser case (integration)"
            .to_string()
    ));
    let inaccessible = report["integration"]["inaccessible"]["rows"]
        .as_array()
        .unwrap();
    assert_eq!(inaccessible[0][0], "election.eml");
    assert_eq!(inaccessible.len(), 1);
}

#[test]
fn an_unreachable_entry_needs_a_known_reason_and_a_citation() {
    let st = Strictness::new();
    let gate = st.gate();
    let entry = json!({"scope": "election", "field": "eml", "value": "*", "layer": "service-behaviour",
                       "state": "unreachable", "kind": "output", "reason": "no-release-reader",
                       "rationale": "packages/sequent-core/src/types/hasura/core.rs `pub eml: Option<String>,`", "origin": "probe"});
    let known = BTreeSet::from([(Some("election".to_string()), "eml".to_string())]);
    let errors = |changes: Json| {
        let mut data = entry.clone();
        for (key, value) in changes.as_object().unwrap() {
            data[key] = value.clone();
        }
        gate.entry_errors(&Entry::new(data), &known, None)
    };
    let has = |found: Vec<String>, text: &str| found.iter().any(|e| e.contains(text));
    assert_eq!(errors(json!({})), Vec::<String>::new());
    assert!(has(errors(json!({"reason": null})), "needs a reason"));
    assert!(has(
        errors(json!({"reason": "an output"})),
        "needs a reason"
    ));
    assert!(has(
        errors(json!({"rationale": "no reader"})),
        "needs a citation that quotes a line"
    ));
    let external =
        json!({"reason": "external-system-not-in-stack", "rationale": "the provider sends it"});
    let external_with = |changes: Json| {
        let mut data = external.clone();
        for (key, value) in changes.as_object().unwrap() {
            data[key] = value.clone();
        }
        errors(data)
    };
    assert!(has(external_with(json!({})), "names a system"));
    assert!(has(
        external_with(json!({"system": "anything"})),
        "names a system"
    ));
    assert_eq!(
        external_with(json!({"system": "telephony provider"})),
        Vec::<String>::new()
    );
    for empty in ["", "-", " . "] {
        assert!(has(
            external_with(json!({"system": "telephony provider", "rationale": empty})),
            "needs a rationale"
        ));
    }
    assert!(has(
        errors(json!({"rationale": "No reader (made/up/file.rs `x`)."})),
        "made/up/file.rs, which is not a source file under packages/"
    ));
    // Review round 6: a rationale cited by line number, which moves with
    // every edit above it; it quotes the line instead.
    assert!(has(
        errors(json!({"rationale": "No reader (packages/sequent-core/src/ballot.rs:2960-2965)."})),
        "by line number"
    ));
    assert!(has(
        errors(
            json!({"state": "observed", "suite": "s.robot", "case": "c", "reason": null,
                      "rationale": "Read back from the published style (sequent-core ballot.rs:3508)."})
        ),
        "by line number"
    ));
    assert!(has(
        errors(
            json!({"rationale": "No reader (packages/sequent-core/src/ballot.rs `no such line here`)."})
        ),
        "no longer holds the quoted text"
    ));
    assert!(has(
        errors(json!({"rationale": "No reader (packages/step-robot/src/lib.rs `pub mod exec;`)."})),
        "the battery's own harness"
    ));
    assert_eq!(
        errors(
            json!({"rationale": "No reader (packages/sequent-core/src/types/hasura/core.rs `pub eml: Option<String>,`)."})
        ),
        Vec::<String>::new()
    );
    let mut unknown = entry.clone();
    unknown["reason"] = json!("an output");
    assert!(inaccessible(&[Entry::new(unknown)], None).is_none());
}

#[test]
fn an_unreachable_entry_beside_evidence_for_the_same_row_or_value_is_structural() {
    let st = Strictness::new();
    let problems = |extra: Vec<Json>| -> Vec<String> {
        let directory = tempfile::tempdir().unwrap();
        let battery = st.copy(directory.path());
        let path = battery.join("probe/evidence.json");
        let mut evidence: Json =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        evidence.as_array_mut().unwrap().extend(extra);
        std::fs::write(&path, py::dumps(&evidence)).unwrap();
        let report = st.build(&[st.output("run")], &["core"], &battery, false);
        strings(&report["problems"])
            .into_iter()
            .filter(|p| p.contains("is marked unreachable"))
            .collect()
    };
    let stale = |value: &str| {
        json!({"scope": "election.presentation", "field": "audit_button_cfg", "layer": "portal-behaviour",
               "state": "unreachable", "kind": "configurable", "reason": "not-exposed-on-service-or-portal",
               "rationale": "packages/sequent-core/src/ballot.rs `pub audit_button_cfg: Option<AuditButtonCfg>,`", "value": value})
    };
    assert_eq!(problems(vec![]), Vec::<String>::new());
    let value = problems(vec![stale("show")]);
    assert_eq!(value.len(), 1);
    assert!(value[0].contains("audit_button_cfg value show is marked unreachable"));
    let row = problems(vec![stale("*")]);
    assert_eq!(row.len(), 1);
    assert!(row[0].contains("audit_button_cfg is marked unreachable"));
    assert_eq!(problems(vec![stale("not-a-level")]), Vec::<String>::new());
}

/// Copies a directory tree, as `shutil.copytree(ignore=ignore_patterns("__pycache__"))`.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_name() == "__pycache__" {
            continue;
        }
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&source, &target);
        } else {
            std::fs::copy(&source, &target).unwrap();
        }
    }
}

#[test]
fn deleting_the_stack_mapping_of_an_editable_container_leaf_fails_integration() {
    // An editable container the OVCS admin and event families map with stack or browser cases.
    let root = crate::tools::root();
    let gate = Gate::new(&root, &checkout_product(&root));
    let name = "tenant.settings.language_conf";
    let scope = RunScope::new(&["core", "stack", "browser"], "all");
    let options = ReportOptions {
        require_integration: true,
        ..ReportOptions::default()
    };
    let before = gate.build_report(&[], &scope, None, &options).unwrap();
    assert!(
        !strings(&before["integration"]["gaps"]["declared"]["rows"]).contains(&name.to_string())
    );
    assert!(!strings(&before["failures"]).contains(&format!(
        "{name}: has no stack or browser case (integration)"
    )));
    let (entries, _) = load_evidence(&gate.battery).unwrap();
    let lane_core = entries
        .into_iter()
        .find(|entry| {
            let (Some(suite), Some(case)) = (
                entry.get("suite").and_then(Json::as_str),
                entry.get("case").and_then(Json::as_str),
            ) else {
                return false;
            };
            gate.suite_cases(suite)
                .ok()
                .flatten()
                .and_then(|cases| cases.get(case).cloned())
                .is_some_and(|tags| tags.iter().any(|tag| tag == "lane-core"))
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let battery = directory.path().join("battery");
    copy_tree(&gate.battery, &battery);
    let mut mapped = 0;
    for path in sorted_glob(&battery, "evidence.json") {
        let entries: Json = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let entries = entries.as_array().unwrap();
        let mut kept: Vec<Json> = entries
            .iter()
            .filter(|e| !(e["scope"] == "tenant.settings" && e["field"] == "language_conf"))
            .cloned()
            .collect();
        mapped += entries.len() - kept.len();
        if path.parent().unwrap().file_name().unwrap() == "admin" {
            kept.push(json!({"scope": "tenant.settings", "field": "language_conf", "value": "object",
                             "layer": lane_core.data["layer"], "state": "observed", "kind": "container",
                             "suite": lane_core.data["suite"], "case": lane_core.data["case"],
                             "rationale": "core only"}));
        }
        std::fs::write(&path, py::dumps(&Json::Array(kept))).unwrap();
    }
    assert!(mapped > 0);
    let after = gate
        .build_report(&[], &scope, Some(&battery), &options)
        .unwrap();
    let row = after["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| format!("{}.{}", py_str(&r["scope"]), py_str(&r["field"])) == name)
        .unwrap();
    let kinds: Vec<String> = row["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| py_str(&e["kind"]))
        .collect();
    assert_eq!(kinds, ["container"]);
    assert!(row["integration"]["inaccessible"].is_null());
    assert!(strings(&after["integration"]["gaps"]["declared"]["rows"]).contains(&name.to_string()));
    assert!(strings(&after["failures"]).contains(&format!(
        "{name}: has no stack or browser case (integration)"
    )));
}

#[test]
fn a_stack_read_back_satisfies_integration_as_a_read_back() {
    let st = Strictness::new();
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path();
    let battery = st.copy(base);
    write(
        &base.join("AuditProbe.py"),
        "def audit_button_is_read():\n    pass\n",
    );
    let suite = base.join("stored.robot");
    write(&suite, STORED_SUITE);
    let path = battery.join("probe/evidence.json");
    let mut evidence: Json =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    evidence.as_array_mut().unwrap().push(json!({
        "scope": "election.presentation", "field": "audit_button_cfg", "value": "show",
        "layer": "import-persistence-publication-contract", "state": "read-back",
        "kind": "configurable", "suite": suite.display().to_string(),
        "case": "Stored audit button read back", "rationale": "probe"}));
    std::fs::write(&path, py::dumps(&evidence)).unwrap();
    let output = base.join("stack/output.xml");
    write(
        &output,
        &include_str!("testdata/stored.xml").replace("@DIR@", &base.display().to_string()),
    );
    let report = st.build(
        &[st.output("run"), output.display().to_string()],
        &["core", "stack"],
        &battery,
        false,
    );
    let row = report["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["field"] == "audit_button_cfg")
        .unwrap();
    assert_eq!(row["integration"]["verified"], "read-back only");
    assert_eq!(
        row["value_integration"]["show"]["verified"],
        "read-back only"
    );
    assert_eq!(row["evidence"]["verified"], "behaviour");
    let gaps = &report["integration"]["gaps"]["verified"];
    assert!(!strings(&gaps["rows"]).contains(&"election.presentation.audit_button_cfg".to_string()));
    assert!(gaps["values"].as_array().unwrap().contains(&json!([
        "election.presentation.audit_button_cfg",
        "not-show"
    ])));
}

#[test]
fn a_report_crediting_admin_authoring_holds_no_credential_shape() {
    // The scanner half of this case belongs to scan_artifacts; here the written report credits
    // admin authoring and names no credential.
    let st = Strictness::new();
    let directory = tempfile::tempdir().unwrap();
    let battery = st.copy(directory.path());
    let path = battery.join("probe/evidence.json");
    let mut evidence: Json =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for entry in evidence.as_array_mut().unwrap() {
        if entry["field"] == "audit_button_cfg" {
            entry["layer"] = json!("admin-authoring");
        }
    }
    std::fs::write(&path, py::dumps(&evidence)).unwrap();
    let report = st.build(&[st.output("run")], &["core"], &battery, false);
    let row = report["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["field"] == "audit_button_cfg")
        .unwrap();
    assert_eq!(row["evidence"]["verified"], "admin authoring only");
    let written = py::Dumps {
        indent: Some(2),
        ..py::Dumps::DEFAULT
    }
    .write(&report)
        + &markdown::markdown(&report);
    assert!(written.contains("\"verified\": \"admin authoring only\""));
    assert!(!written.contains("ROBOT_PROBE_PASSWORD"));
}

#[test]
fn unreachable_is_never_verified() {
    let st = Strictness::new();
    let (report, rows) = st.report(&[st.output("run")], &["core"]);
    assert_eq!(
        rows[&("election".to_string(), "eml".to_string())]["class"],
        "unreachable"
    );
    assert_eq!(report["totals"]["verified (case passed)"], 1);
    assert_eq!(report["totals"]["unreachable (rationale only)"], 1);
}

#[test]
fn cases_outside_the_declared_scope_are_reported_not_failed() {
    let st = Strictness::new();
    let (report, rows) = st.report(&[], &["stack"]);
    let values: BTreeSet<String> = audit_row(&rows)["value_classes"]
        .as_object()
        .unwrap()
        .values()
        .map(py_str)
        .collect();
    assert_eq!(values, BTreeSet::from(["outside run scope".to_string()]));
    assert!(!any(&report["failures"], |f| f.contains("audit_button_cfg")));
    assert!(py_str(&report["scope"]).contains("lanes stack"));
}

#[test]
fn pr_browser_scope_excludes_untagged_browser_cases() {
    let gate = Gate::new(&crate::tools::root(), "ovcs");
    let tags = |items: &[&str]| -> Vec<String> { items.iter().map(|t| (*t).to_string()).collect() };
    let scope = RunScope::new(&["browser"], "pr");
    assert!(scope.includes(&gate, &tags(&["lane-browser", "pr"])));
    assert!(!scope.includes(&gate, &tags(&["lane-browser", "nightly"])));
    assert!(scope.label().contains("PR subset"));
    assert!(RunScope::new(&["browser"], "all").includes(&gate, &tags(&["lane-browser"])));
}

#[test]
fn strict_mode_exits_non_zero_without_outputs() {
    let root = crate::tools::root();
    let gate = Gate::new(&root, &checkout_product(&root));
    let directory = tempfile::tempdir().unwrap();
    let report_dir = directory.path().display().to_string();
    let status = main_of(
        &gate,
        &[
            "--strict",
            "--require-lanes",
            "core",
            "--report-dir",
            &report_dir,
        ],
    );
    assert_eq!(status, 1);
}

// test_robot.py FamilyOpenRuleTests

fn probe_factors() -> Json {
    Json::Array(
        "PQRST"
            .chars()
            .map(|name| json!({"name": name.to_string(), "levels": ["a", "b"]}))
            .collect(),
    )
}

fn probe_settings(flip: &str) -> Json {
    let mut settings = Map::new();
    for name in "PQRST".chars() {
        let level = if flip.contains(name) { "b" } else { "a" };
        settings.insert(name.to_string(), json!(level));
    }
    Json::Object(settings)
}

const FLIPS: [&str; 10] = ["", "PQ", "PRS", "QRT", "PST", "QS", "RT", "PT", "QT", "RS"];

fn check(family: &Json) -> Json {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("family.json");
    std::fs::write(&path, py::dumps(family)).unwrap();
    let root = crate::tools::root();
    let gate = Gate::new(&root, &checkout_product(&root));
    check_family(
        &gate,
        &path,
        &Verdicts::new(),
        &RunScope::new(&["core"], "all"),
    )
}

#[test]
fn open_rules_cover_a_pair_without_counting_as_coverage() {
    let rows: Vec<Json> = FLIPS
        .iter()
        .enumerate()
        .map(|(n, flip)| {
            json!({"id": format!("R{n}"), "case": "none", "settings": probe_settings(flip),
                   "expected": "x", "state": "observed", "layer": "core"})
        })
        .filter(|row| !(row["settings"]["P"] == "b" && row["settings"]["Q"] == "b"))
        .collect();
    let mut family = json!({"name": "probe", "suite": "nowhere.robot", "fixed_intention": "x",
        "factors": probe_factors(), "rows": rows,
        "open_rules": [{"id": "O1", "case": "none", "settings": probe_settings("PQ"),
                        "question": "Should a ranked count include the paper count?"}],
        "four_corners": [{"factors": ["P", "Q"], "rows": ["R0", "R0", "R0", "R0"]}]});
    let result = check(&family);
    let pair = result["pairs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["factors"] == json!(["P", "Q"]) && p["levels"] == json!(["\"b\"", "\"b\""]))
        .unwrap();
    assert_eq!(
        (&pair["rows"], &pair["open_rules"], &pair["infeasible"]),
        (&json!([]), &json!(["O1"]), &json!(false))
    );
    assert!(!any(&result["errors"], |e| e.contains("pair P=")
        && e.contains("Q=\"b\"")));
    let open: Vec<String> = result["open_rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| py_str(&r["id"]))
        .collect();
    assert_eq!(open, ["O1"]);
    assert!(result["rows"].get("O1").is_none());
    assert!(!any(&result["failures"], |f| f.contains("O1")));
    let layered = &result["by_layer"];
    let count = family["rows"].as_array().unwrap().len();
    assert_eq!(layered["rows"]["core"], count);
    assert!(!any(&result["errors"], |e| e.contains("layer")));
    assert_eq!(
        (
            &layered["pairs_only_in_open_rules"],
            &layered["infeasible_pairs"],
            &layered["open_rules"]
        ),
        (&json!(1), &json!(0), &json!(1))
    );
    assert_eq!(
        layered["pairs"]["core"].as_u64().unwrap(),
        layered["feasible_pairs"].as_u64().unwrap() - 1
    );
    family["rows"][1]
        .as_object_mut()
        .unwrap()
        .shift_remove("layer");
    let missing = check(&family);
    let id = py_str(&family["rows"][1]["id"]);
    assert!(strings(&missing["errors"])
        .join(" ")
        .contains(&format!("row {id} has no layer")));
    assert_eq!(missing["by_layer"]["rows"]["core"], count - 1);
}

#[test]
fn a_family_item_naming_no_known_product_or_a_repeated_row_id_is_an_error() {
    let mut rows: Vec<Json> = FLIPS
        .iter()
        .enumerate()
        .map(|(n, flip)| {
            json!({"id": format!("R{n}"), "case": "none", "settings": probe_settings(flip),
                   "expected": "x", "state": "observed", "layer": "core"})
        })
        .collect();
    let family = |rows: &[Json]| {
        json!({"name": "probe", "suite": "nowhere.robot", "fixed_intention": "x",
               "factors": probe_factors(), "rows": rows})
    };
    let clean = strings(&check(&family(&rows))["errors"]);
    assert!(
        !clean
            .iter()
            .any(|e| e.contains("product") || e.contains("two rows")),
        "{clean:?}"
    );
    rows.push(
        json!({"id": "R1", "case": "none", "settings": probe_settings("QS"),
                     "expected": "y", "state": "observed", "layer": "core"}),
    );
    rows.push(json!({"id": "R11", "case": "none", "settings": probe_settings(""),
                     "expected": "x", "state": "observed", "layer": "core", "product": "release-101"}));
    let errors = strings(&check(&family(&rows))["errors"]);
    assert!(
        errors
            .iter()
            .any(|e| e.ends_with(": two rows have the id R1")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.ends_with(": rows: product 'release-101' is not one of ovcs, release-10.1")),
        "{errors:?}"
    );
}

#[test]
fn a_family_row_layer_must_match_its_case_lane() {
    let directory = tempfile::tempdir().unwrap();
    let suite = directory.path().join("lanes.robot");
    write(
        &suite,
        "*** Test Cases ***\n\
         Counted in the library\n    [Tags]    lane-core\n    No Operation\n\
         Counted on the stack\n    [Tags]    lane-stack\n    No Operation\n\
         Seen in the portal\n    [Tags]    lane-browser\n    No Operation\n\
         Without a lane\n    No Operation\n",
    );
    let rows: Vec<Json> = [
        ("R0", "Counted in the library", "core"),
        ("R1", "Counted on the stack", "service"),
        ("R2", "Seen in the portal", "portal"),
        ("R3", "Counted in the library", "service"),
        ("R4", "Counted on the stack", "portal"),
        ("R5", "Without a lane", "core"),
    ]
    .iter()
    .map(|(id, case, layer)| {
        json!({"id": id, "case": case, "layer": layer, "settings": probe_settings(""),
               "expected": "x", "state": "observed"})
    })
    .collect();
    let family = json!({"name": "probe", "suite": suite.display().to_string(), "fixed_intention": "x",
                        "factors": probe_factors(), "rows": rows});
    let errors = check(&family)["errors"].clone();
    let lanes: Vec<String> = strings(&errors)
        .into_iter()
        .filter(|e| e.contains("its case carries"))
        .map(|e| e.split_once(": ").unwrap().1.to_string())
        .collect();
    assert_eq!(
        lanes,
        [
            "row R3 has layer 'service', but its case carries lane-core, not lane-stack",
            "row R4 has layer 'portal', but its case carries lane-stack, not lane-browser",
            "row R5 has layer 'core', but its case carries no lane tag, not lane-core",
        ]
    );
}

#[test]
fn family_rows_and_pairs_are_counted_by_their_layer() {
    let mut rows: Vec<Json> = FLIPS
        .iter()
        .enumerate()
        .map(|(n, flip)| {
            json!({"id": format!("R{n}"), "case": "none", "settings": probe_settings(flip),
                   "expected": "x", "state": "observed", "layer": if n % 2 == 1 { "service" } else { "core" }})
        })
        .collect();
    rows[0]["layer"] = json!("browser");
    let family = json!({"name": "probe", "suite": "nowhere.robot", "fixed_intention": "x",
        "factors": probe_factors(), "rows": rows,
        "infeasible_pairs": [{"factors": {"P": "b", "Q": "b"}, "reason": "probe"}],
        "four_corners": [{"factors": ["P", "Q"], "rows": ["R0", "R0", "R0", "R0"]}]});
    let result = check(&family);
    assert!(strings(&result["errors"])
        .join(" ")
        .contains("row R0 has layer 'browser'"));
    let layered = &result["by_layer"];
    assert_eq!(
        (
            &layered["rows"]["core"],
            &layered["rows"]["service"],
            &layered["rows"]["portal"]
        ),
        (&json!(4), &json!(5), &json!(0))
    );
    assert_eq!(layered["rows_passing"]["service"], 0);
    assert_eq!(layered["feasible_pairs"], 39);
    assert_eq!(layered["infeasible_pairs"], 0);
    assert_eq!(layered["pairs"]["portal"], 0);
    assert!(layered["pairs"]["service"].as_u64() <= layered["feasible_pairs"].as_u64());
}

// Beyond the Python tests: argparse's errors, and expat's first line for a cut-off output.

#[test]
fn argparse_errors_exit_two() {
    let parsed = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        parse(&args).err()
    };
    assert_eq!(parsed(&[]), Some(2));
    assert_eq!(
        parsed(&["--strict", "--report-only", "--report-dir", "x"]),
        Some(2)
    );
    assert_eq!(
        parsed(&["--report-dir", "x", "--browser-set", "some"]),
        Some(2)
    );
    assert_eq!(parsed(&["--report-dir", "x", "--bogus"]), Some(2));
    assert_eq!(parsed(&["--rep", "x"]), Some(2));
    assert_eq!(parsed(&["--report-d", "x", "--strict"]), None);
    let root = crate::tools::root();
    let gate = Gate::new(&root, "ovcs");
    assert_eq!(
        main_of(&gate, &["--report-dir", "x", "--require-lanes", "core,web"]),
        2
    );
    assert_eq!(
        main_of(&gate, &["--report-dir", "x", "--expect-shard", "a=core"]),
        2
    );
}

#[test]
fn a_cut_off_output_reads_as_expat_reports_it() {
    let directory = tempfile::tempdir().unwrap();
    let read_error = |text: &str| {
        let path = directory.path().join("output.xml");
        std::fs::write(&path, text).unwrap();
        let shown = path.display().to_string();
        match outputs::read(&shown) {
            outputs::Read::Unreadable(error) => error.replace(&shown, "P"),
            outputs::Read::Tests(_) => "ok".into(),
        }
    };
    assert_eq!(
        read_error(""),
        "Reading XML source 'P' failed: ParseError: no element found: line 1, column 0"
    );
    assert_eq!(
        read_error("<?xml version=\"1.0\"?>\n<robot>\n<suite name=\"x\">\n<test na"),
        "Reading XML source 'P' failed: ParseError: unclosed token: line 4, column 0"
    );
    assert_eq!(
        read_error("<robot>\n<suite>text"),
        "Reading XML source 'P' failed: ParseError: no element found: line 2, column 11"
    );
    assert_eq!(
        read_error("<foo/>"),
        "Reading XML source 'P' failed: Incompatible root element 'foo'."
    );
}

#[test]
fn a_fail_or_skip_without_an_executed_keyword_is_not_downgraded_to_not_run() {
    // A failed parent setup leaves its cases FAIL with no keyword of their own; an unknown
    // first keyword fails before any library keyword runs; a skip of the same shape stays
    // SKIP. Only a PASS with nothing executed below it (a --dryrun output) is NOT RUN.
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("output.xml");
    write(
        &output,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<robot generator="Robot 7.4.2 (Python 3.11.2 on linux)" rpa="false" schemaversion="5">
<suite id="s1" name="Fam" source="/w/scripts/e2e/robot/battery/fam/fam.robot">
<kw name="Start The Stack" owner="Stack" type="SETUP">
<status status="FAIL" start="2026-12-16T02:20:11.0" elapsed="0.1">boom</status>
</kw>
<test id="s1-t1" name="Setup failed">
<status status="FAIL" start="2026-12-16T02:20:11.1" elapsed="0.0">Parent suite setup failed:
boom</status>
</test>
<test id="s1-t2" name="Unknown keyword">
<kw name="No Such Keyword">
<status status="FAIL" start="2026-12-16T02:20:11.1" elapsed="0.0">No keyword with name 'No Such Keyword' found.</status>
</kw>
<status status="FAIL" start="2026-12-16T02:20:11.1" elapsed="0.0">No keyword with name 'No Such Keyword' found.</status>
</test>
<test id="s1-t3" name="Skipped before running">
<status status="SKIP" start="2026-12-16T02:20:11.1" elapsed="0.0">Skipped in setup</status>
</test>
<test id="s1-t4" name="Passed in a dry run">
<kw name="Log" owner="BuiltIn">
<status status="PASS" start="2026-12-16T02:20:11.1" elapsed="0.0"/>
</kw>
<status status="PASS" start="2026-12-16T02:20:11.1" elapsed="0.0"/>
</test>
<status status="FAIL" start="2026-12-16T02:20:11.0" elapsed="0.2"/>
</suite>
</robot>
"#,
    );
    let (verdicts, executed, _) = read_outputs(&[output.display().to_string()]);
    let verdict = |case: &str| {
        verdicts[&(
            "scripts/e2e/robot/battery/fam/fam.robot".to_string(),
            case.to_string(),
        )]
            .clone()
    };
    assert_eq!(verdict("Setup failed"), "FAIL");
    assert_eq!(verdict("Unknown keyword"), "FAIL");
    assert_eq!(verdict("Skipped before running"), "SKIP");
    assert_eq!(verdict("Passed in a dry run"), "NOT RUN");
    assert!(matches!(executed.values().next(), Some(Executed::Count(3))));
}

// The variant check and the credit split through the command

fn fixture_schema(policy: &[&str]) -> Json {
    json!({"version": 1, "roots": {"fam": {"type": "object", "properties": {
        "policy": {"anyOf": [{"$ref": "#/definitions/Policy"}, {"type": "null"}]},
        "label": {"type": ["string", "null"]},
        "signing": {"$ref": "#/definitions/Signing"},
        "order": {"$ref": "#/definitions/Order"}},
        "definitions": {
            "Policy": {"type": "string", "enum": policy},
            "Signing": {"type": "string", "enum": ["none", "signed", "credential"]},
            "Order": {"type": "string", "enum": ["asc", "desc"]}}}}, "types": {}})
}

#[test]
fn a_variant_the_index_does_not_document_fails_every_mode() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![]));
    let output = fx.run_lane("browser");
    let report_dir = fx.root.join("r");
    let shown = report_dir.display().to_string();
    let args = [
        "--report-only",
        "--report-dir",
        shown.as_str(),
        "--require-lanes",
        "browser",
        "--robot-output",
        output.as_str(),
    ];
    let mut gate = fx.gate();
    gate.check_variants = true;
    let schema = variants::schema_path(&fx.battery, "ovcs");
    write(&schema, &py::dumps(&fixture_schema(&["on", "off", "auto"])));
    assert_eq!(main_of(&gate, &args), 1);
    let written: Json = serde_json::from_str(
        &std::fs::read_to_string(report_dir.join("enum-variants.json")).unwrap(),
    )
    .unwrap();
    let policy = &written["enums"][0];
    assert_eq!(policy["enum"], "Policy");
    assert_eq!(policy["rows"], json!(["fam.policy"]));
    assert_eq!(policy["variants"][2]["variant"], "auto");
    assert_eq!(policy["variants"][2]["documented"], false);
    assert_eq!(policy["variants"][2]["state"], "missing");
    assert_eq!(policy["variants"][0]["state"], "runtime");
    assert_eq!(
        policy["variants"][0]["cases"],
        json!([{"source": SUITE, "name": "On"}])
    );
    let report: Json =
        serde_json::from_str(&std::fs::read_to_string(report_dir.join("coverage.json")).unwrap())
            .unwrap();
    assert!(any(&report["enum_variant_problems"], |p| p
        .contains("Policy has the variant auto")));
    let markdown = std::fs::read_to_string(report_dir.join("coverage.md")).unwrap();
    assert!(markdown.contains("## Rust enum variants"));
    assert!(markdown.contains("- fam.policy: Policy has the variant auto"));

    write(&schema, &py::dumps(&fixture_schema(&["on", "off"])));
    assert_eq!(main_of(&gate, &args), 0);
    write(&schema, &py::dumps(&fixture_schema(&["on"])));
    assert_eq!(main_of(&gate, &args), 1);
    let report: Json =
        serde_json::from_str(&std::fs::read_to_string(report_dir.join("coverage.json")).unwrap())
            .unwrap();
    assert!(any(&report["enum_variant_problems"], |p| p.contains(
        "the documented level off is not a variant of Policy"
    )));
}

#[test]
fn row_states_split_each_levels_credits_and_coverage_md_lists_admin_only_levels() {
    let fx = Fixture::new();
    passing_suite(&fx, &[], &[]);
    fx.evidence(&full_evidence(vec![
        (
            ("policy", "on"),
            Some(json!({"case": "On", "layer": "admin-authoring"})),
        ),
        (
            ("policy", "off"),
            Some(json!({"case": "Off", "state": "read-back",
                        "layer": "import-persistence-publication-contract"})),
        ),
    ]));
    let output = fx.run_lane("browser");
    let report_dir = fx.root.join("r");
    let shown = report_dir.display().to_string();
    let gate = fx.gate();
    main_of(
        &gate,
        &[
            "--report-only",
            "--report-dir",
            shown.as_str(),
            "--require-lanes",
            "browser",
            "--robot-output",
            output.as_str(),
        ],
    );
    let states: Json =
        serde_json::from_str(&std::fs::read_to_string(report_dir.join("row-states.json")).unwrap())
            .unwrap();
    let policy = states["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["field"] == "policy")
        .unwrap();
    // The keys readers already use are kept; the split is added beside them.
    assert!(policy["values"].is_object() && policy["value_credits"].is_object());
    assert_eq!(
        policy["level_credits"],
        json!({"on": {"credits": ["admin"], "state": "admin-only"},
               "off": {"credits": ["storage"], "state": "storage-only"}})
    );
    assert_eq!(policy["credits"], json!(["admin", "storage"]));
    assert_eq!(states["credit_split"]["admin-only"], 1);
    assert_eq!(states["credit_split"]["storage-only"], 1);
    assert_eq!(states["credit_split"]["runtime"], 5);
    assert!(!report_dir.join("enum-variants.json").exists());
    let markdown = std::fs::read_to_string(report_dir.join("coverage.md")).unwrap();
    let admin = markdown
        .split("## Covered only through the admin form")
        .nth(1)
        .unwrap();
    let (admin, storage) = admin
        .split_once("## Covered only by storage read-back")
        .unwrap();
    assert!(
        admin.contains("| `fam.policy` | `on` | On (scripts/e2e/robot/battery/fam/fam.robot) |")
    );
    assert!(storage.contains("| `fam.policy` | `off` | Off"));
}

/// Review F8: the enum-schema freshness case is only in supplementary.json,
/// so a core run that never ran it passed strict coverage.
#[test]
fn a_core_run_must_have_run_the_enum_schema_case() {
    let (_, suite, case) = REQUIRED_CASES[0];
    let key = (suite.to_string(), case.to_string());
    let core = RunScope::new(&["core"], "pr");
    let mut verdicts = Verdicts::new();
    let found = required_case_problems(&verdicts, &core);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("did not run"), "{found:?}");
    verdicts.insert(key.clone(), "PASS".to_string());
    assert!(required_case_problems(&verdicts, &core).is_empty());
    // A failure is reported where every failed case is; a run without the
    // core lane needs nothing.
    verdicts.insert(key, "FAIL".to_string());
    assert!(required_case_problems(&verdicts, &core).is_empty());
    let stack = RunScope::new(&["stack"], "pr");
    assert!(required_case_problems(&Verdicts::new(), &stack).is_empty());
    let text = std::fs::read_to_string(crate::libraries::fixtures::repository_root().join(suite))
        .expect("the enum schema suite");
    assert!(text.contains(case));
}
