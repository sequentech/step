// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `test_robot.py`'s WithheldSummaryTests that need no Robot run (the others,
//! which run a shard with step-robot, are in `tests/harness_tools.rs`).

#![allow(clippy::unwrap_used)]

use super::*;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// This checkout's battery runner: run-battery.sh on OVCS, run.sh on release 10.1.
fn runner() -> PathBuf {
    let named = crate::libraries::product::product_of(&repo()).unwrap();
    repo().join(super::super::product::runner_script(&named))
}

const OUTPUT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<robot generator="Robot 7.1" rpa="false" schemaversion="5">
<suite id="s1" name="Shard" source="/x/shard.robot">
<test id="s1-t1" name="A case that passes" line="2">
<kw name="No Operation" owner="BuiltIn"><status status="PASS" start="x" elapsed="0.0"/></kw>
<status status="PASS" start="x" elapsed="0.0"/>
</test>
<test id="s1-t2" name="A case that fails &amp; says so" line="4">
<kw name="Fail" owner="BuiltIn"><msg time="x" level="FAIL">first</msg><status status="FAIL" start="x" elapsed="0.0">inner</status></kw>
<status status="FAIL" start="x" elapsed="0.0">  first line &lt;here&gt;&#10;second line
third</status>
</test>
<status status="FAIL" start="x" elapsed="0.0"/>
</suite>
<statistics/>
</robot>
"#;

fn lane_dir(results: &Path, lane: &str, text: &str) {
    let lane = results.join("robot").join(lane);
    std::fs::create_dir_all(&lane).unwrap();
    std::fs::write(lane.join("output.xml"), text).unwrap();
}

fn browser() -> Vec<String> {
    vec!["browser".into()]
}

#[test]
fn the_default_lanes_are_read_from_run_battery() {
    let lanes = lanes(&runner()).unwrap();
    assert_eq!(lanes, ["core", "plurality", "stack", "browser"]);
    for lane in super::super::coverage::LANES {
        assert!(lanes.iter().any(|l| l == lane), "{lane}");
    }
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("run-battery.sh");
    std::fs::write(&script, "lanes=\n").unwrap();
    assert!(lanes_err(&script).ends_with("declares no default lanes"));
}

fn lanes_err(script: &Path) -> String {
    lanes(script).unwrap_err().to_string()
}

#[test]
fn cases_are_read_with_their_suite_status_and_redacted_first_reason() {
    let directory = tempfile::tempdir().unwrap();
    lane_dir(directory.path(), "browser", OUTPUT);
    let (found, unreadable) = cases(directory.path(), &browser()).unwrap();
    assert!(unreadable.is_empty());
    assert_eq!(
        found,
        [
            Case {
                lane: "browser".into(),
                suite: "Shard".into(),
                case: "A case that passes".into(),
                status: "PASS".into(),
                reason: String::new()
            },
            Case {
                lane: "browser".into(),
                suite: "Shard".into(),
                case: "A case that fails & says so".into(),
                status: "FAIL".into(),
                reason: "first line <here>".into()
            },
        ]
    );
}

#[test]
fn the_combined_rebot_output_is_never_counted_again() {
    let directory = tempfile::tempdir().unwrap();
    let results = directory.path();
    lane_dir(results, "browser", OUTPUT);
    lane_dir(results, "combined", OUTPUT);
    lane_dir(results, "stray", "<robot><suite");
    let lanes = lanes(&runner()).unwrap();
    let (found, unreadable) = cases(results, &lanes).unwrap();
    assert_eq!(
        found
            .iter()
            .map(|c| (c.lane.as_str(), c.case.as_str()))
            .collect::<Vec<_>>(),
        [
            ("browser", "A case that passes"),
            ("browser", "A case that fails & says so")
        ]
    );
    assert!(unreadable.is_empty());
    let findings = BTreeSet::new();
    for level in [0, 2] {
        let report = summary(
            "browser-portal-layout",
            &found,
            &unreadable,
            &findings,
            level,
        );
        assert_eq!(
            report["counts"],
            json!([{"lane": "browser", "status": "FAIL", "cases": 1}, {"lane": "browser", "status": "PASS", "cases": 1}])
        );
        assert_eq!(
            report
                .get("cases")
                .map_or(2, |c| c.as_array().unwrap().len()),
            2
        );
    }
    lane_dir(results, "browser", "<robot><suite");
    assert_eq!(
        cases(results, &lanes).unwrap(),
        (vec![], vec!["browser".to_string()])
    );
}

#[test]
fn a_cut_off_output_keeps_the_cases_that_ended_before_the_cut() {
    let directory = tempfile::tempdir().unwrap();
    let cut = &OUTPUT[..OUTPUT.find("<test id=\"s1-t2\"").unwrap() + 30];
    lane_dir(directory.path(), "browser", cut);
    let (found, unreadable) = cases(directory.path(), &browser()).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(unreadable, ["browser"]);
    for broken in [
        "<robot><test name='a'><status status='PASS'/></test></robot><x/>",
        "<robot><test name='a'><status status='PASS'/></test></rob>",
        "<robot><test name='a'><status status='PASS'>&nope;</status></test></robot>",
    ] {
        lane_dir(directory.path(), "browser", broken);
        let (found, unreadable) = cases(directory.path(), &browser()).unwrap();
        assert_eq!(unreadable, ["browser"], "{broken}");
        assert!(found.len() <= 1, "{broken}");
    }
}

#[test]
fn the_markdown_lists_findings_counts_and_cases_on_one_line_each() {
    let found = vec![Case {
        lane: "core".into(),
        suite: "S".into(),
        case: "C\nD".into(),
        status: "FAIL".into(),
        reason: "why".into(),
    }];
    let findings: BTreeSet<_> = [("a/b.xml".to_string(), "JSON web token".to_string())].into();
    let report = summary("core", &found, &["stack".to_string()], &findings, 0);
    assert_eq!(
        markdown(&report),
        "# Shard core: report withheld by the publication scan\n\nDetail: cases and first reasons.\n\n## Scanner findings\n\n- `a/b.xml`: JSON web token\n\n## Cases\n\n| Lane | Status | Cases |\n| --- | --- | --- |\n| core | FAIL | 1 |\n\nUnreadable output.xml: stack\n\n| Lane | Suite | Case | Status | First reason |\n| --- | --- | --- | --- | --- |\n| core | S | C D | FAIL | why |\n"
    );
    let report = summary("core", &[], &[], &BTreeSet::new(), 2);
    assert!(markdown(&report).contains("- none recorded\n"));
    assert!(report.get("cases").is_none());
}
