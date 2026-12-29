// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The battery's harness tools as the runner and the workflow call them: the
//! step-robot binary's `select`, `retry`, `withheld-summary`, `coverage` and
//! `scan-artifacts`, and what scripts/e2e/run-battery.sh and
//! .github/workflows/robot-election.yml promise about them. Ported from
//! EmptySelectionTests, ShardSelectionTests, WorkflowShardTests,
//! WithheldSummaryTests and the script and workflow halves of
//! TransientRetryTests and BackgroundSeedTests in scripts/e2e/test_robot.py.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use regex::Regex;
use serde_json::{json, Value as Json};

const SYNTHETIC_JWT: &str =
    "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJyb2JvdC1wcm9iZSJ9.U2lnbmF0dXJlT2ZUaGVQcm9iZQ";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn workflow() -> String {
    read(".github/workflows/robot-election.yml")
}

/// The workflow text from one top-level job's header to the next one's.
fn job(workflow: &str, name: &str, next: &str) -> String {
    let start = workflow.find(&format!("\n  {name}:\n")).expect(name);
    let end = workflow.find(&format!("\n  {next}:\n")).expect(next);
    workflow[start..end].to_string()
}

/// `step-robot ARGS...` from the checkout, with `env` added (an empty value removes it).
fn step_robot(args: &[&str], env: &[(&str, &str)], cwd: &Path) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_step-robot"));
    command.args(args).current_dir(cwd);
    for (key, value) in env {
        if value.is_empty() {
            command.env_remove(key);
        } else {
            command.env(key, value);
        }
    }
    command.output().expect("running step-robot")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn status(output: &Output) -> i32 {
    output.status.code().unwrap_or(-1)
}

/// Every run of `size` characters of `secret` that survives in `text`.
fn fragments_left(text: &str, secret: &str) -> Vec<String> {
    let chars: Vec<char> = secret.chars().collect();
    chars
        .windows(5)
        .map(|window| window.iter().collect::<String>())
        .filter(|fragment| text.contains(fragment.as_str()))
        .collect()
}

// EmptySelectionTests

/// `step-robot select FILTERS --target plurality.robot OUTPUTS`: an output per lane with these counts.
fn run_check(counts: &[(&str, u32)], filters: &[&str]) -> (i32, String) {
    let directory = tempfile::tempdir().unwrap();
    let mut args: Vec<String> = filters.iter().map(|f| (*f).to_string()).collect();
    args.push("--target".into());
    args.push(
        root()
            .join("scripts/e2e/robot/plurality.robot")
            .display()
            .to_string(),
    );
    for (lane, count) in counts {
        let path = directory.path().join(format!("{lane}.xml"));
        std::fs::write(
            &path,
            format!(
                "<robot><statistics><total><stat pass=\"{count}\" fail=\"0\" skip=\"0\">All Tests</stat></total></statistics></robot>"
            ),
        )
        .unwrap();
        args.push(path.display().to_string());
    }
    let mut all = vec!["select"];
    all.extend(args.iter().map(String::as_str));
    let output = step_robot(&all, &[], &root());
    (status(&output), stderr(&output))
}

#[test]
fn a_mistyped_case_name_fails_with_the_filter_and_the_closest_names() {
    let (code, printed) = run_check(
        &[("core", 0), ("plurality", 0)],
        &["--test", "Five ballots elect to council members"],
    );
    assert_eq!(code, 1);
    assert!(printed
        .contains("--test 'Five ballots elect to council members' selected no case in any lane"));
    assert!(printed.contains("spelling and the shell quoting"));
    assert!(
        printed.contains("'Five ballots elect two council members'"),
        "{printed}"
    );
}

#[test]
fn a_filter_that_selects_a_case_in_one_lane_passes() {
    assert_eq!(
        run_check(&[("core", 0), ("plurality", 1)], &["--include", "smoke"]).0,
        0
    );
}

#[test]
fn an_unfiltered_check_without_require_is_unchanged() {
    assert_eq!(
        run_check(&[("core", 0), ("stack", 0)], &[]),
        (0, String::new())
    );
}

#[test]
fn the_plurality_output_must_record_the_expected_electorate() {
    let directory = tempfile::tempdir().unwrap();
    let output = |name: &str, electorate: u32, cases: u32| {
        let path = directory.path().join(name);
        std::fs::write(
            &path,
            format!(
                "<robot><suite name=\"Plurality\"><meta name=\"Electorate\">{electorate}</meta></suite>\
                 <statistics><total><stat pass=\"{cases}\" fail=\"0\" skip=\"0\">All Tests</stat></total></statistics></robot>"
            ),
        )
        .unwrap();
        path.display().to_string()
    };
    let check = |outputs: &[String]| {
        let mut args = vec!["select", "--require", "--electorate", "1000"];
        args.extend(outputs.iter().map(String::as_str));
        step_robot(&args, &[], &root())
    };
    assert_eq!(status(&check(&[output("a.xml", 1000, 1)])), 0);
    let wrong = check(&[output("b.xml", 5, 1)]);
    assert_eq!(status(&wrong), 1);
    assert!(stderr(&wrong).contains("electorate 1000"));
    assert_eq!(status(&check(&[output("c.xml", 1000, 0)])), 1);
    assert_eq!(status(&check(&[])), 1);
}

#[test]
fn a_lane_whose_cases_were_all_skipped_selected_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("output.xml");
    std::fs::write(
        &path,
        "<robot><statistics><total><stat pass=\"0\" fail=\"0\" skip=\"3\">All Tests</stat></total></statistics></robot>",
    )
    .unwrap();
    let path = path.display().to_string();
    let output = step_robot(
        &["select", "--require", "--lanes", "stack", &path],
        &[],
        &root(),
    );
    assert_eq!(status(&output), 1, "{}", stderr(&output));
}

#[test]
fn a_required_selection_fails_without_cases_and_names_the_selection() {
    let (code, printed) = run_check(
        &[("stack", 0)],
        &["--require", "--lanes", "stack", "--paths", "portal"],
    );
    assert_eq!(code, 1);
    assert!(printed.contains("--lanes stack --paths portal selected no case in any lane"));
    assert_eq!(run_check(&[], &["--require"]).0, 1);
    assert_eq!(
        run_check(&[("stack", 2)], &["--require", "--lanes", "stack"]).0,
        0
    );
}

// ShardSelectionTests

struct Plan {
    directory: tempfile::TempDir,
}

/// What one `select --plan` printed and wrote.
struct Picked {
    status: i32,
    shards: Vec<String>,
    written: BTreeMap<String, String>,
    printed: String,
}

impl Plan {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let suites: [(&str, &[(&str, &str)]); 6] = [
            (
                "ballot/rules.robot",
                &[("Ballot rule", "lane-core"), ("Ballot stack", "lane-stack")],
            ),
            (
                "tally/count.robot",
                &[
                    ("Tally count", "lane-core"),
                    ("Tally stack", "lane-stack"),
                    ("Tally issuer", "lane-stack    needs-credential-issuer"),
                ],
            ),
            (
                "admin/form.robot",
                &[
                    ("Admin form", "lane-browser    pr"),
                    ("Admin nightly", "lane-browser"),
                ],
            ),
            (
                "event/branding.robot",
                &[("Event branding", "lane-browser")],
            ),
            (
                "portal/a.robot",
                &[("Portal A", "lane-browser    pr    needs-credential-issuer")],
            ),
            (
                "portal/b.robot",
                &[
                    ("Portal B", "lane-browser"),
                    (
                        "Portal no issuer",
                        "lane-browser    needs-no-credential-issuer",
                    ),
                ],
            ),
        ];
        for (name, cases) in suites {
            let path = directory.path().join("battery").join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let body: String = cases
                .iter()
                .map(|(case, tags)| format!("{case}\n    [Tags]    {tags}\n    No Operation\n"))
                .collect();
            std::fs::write(path, format!("*** Test Cases ***\n{body}")).unwrap();
        }
        std::fs::write(
            directory.path().join("plurality.robot"),
            "*** Test Cases ***\nPlurality\n    No Operation\n",
        )
        .unwrap();
        let plan = json!({"shards": [
            {"shard": "core", "lanes": "core", "paths": []},
            {"shard": "plurality", "lanes": "plurality", "paths": [], "electorate": 1000},
            {"shard": "stack-ballot", "lanes": "stack", "paths": ["ballot"]},
            {"shard": "stack-tally", "lanes": "stack", "paths": ["tally"], "credential_issuer": "test"},
            {"shard": "browser-admin-event", "lanes": "browser", "paths": ["admin", "event"]},
            {"shard": "browser-portal-voter", "lanes": "browser", "paths": ["portal/a.robot", "portal/b.robot"],
             "credential_issuer": "test"},
        ]});
        std::fs::write(
            directory.path().join("battery-shards.json"),
            plan.to_string(),
        )
        .unwrap();
        Self { directory }
    }

    fn path(&self, name: &str) -> String {
        self.directory.path().join(name).display().to_string()
    }

    fn pick_as(&self, product: &str, arguments: &[&str]) -> Picked {
        let output = self.directory.path().join("github-output");
        let _ = std::fs::remove_file(&output);
        let (plan, written, battery, plurality) = (
            self.path("battery-shards.json"),
            self.path("github-output"),
            self.path("battery"),
            self.path("plurality.robot"),
        );
        let mut args = vec![
            "select",
            "--plan",
            &plan,
            "--github-output",
            &written,
            "--battery",
            &battery,
            "--plurality",
            &plurality,
        ];
        args.extend_from_slice(arguments);
        let result = step_robot(&args, &[("STEP_E2E_PRODUCT", product)], &root());
        let text = std::fs::read_to_string(&output).unwrap_or_default();
        Picked {
            status: status(&result),
            shards: stdout(&result).lines().map(String::from).collect(),
            written: text
                .lines()
                .map(|line| {
                    let (key, value) = line.split_once('=').unwrap();
                    (key.to_string(), value.to_string())
                })
                .collect(),
            printed: stderr(&result),
        }
    }

    fn pick(&self, arguments: &[&str]) -> Picked {
        self.pick_as("ovcs", arguments)
    }
}

#[test]
fn a_shard_whose_only_cases_belong_to_the_other_product_is_left_out() {
    let plan = Plan::new();
    let suite = plan.directory.path().join("battery/event/branding.robot");
    let text = std::fs::read_to_string(&suite).unwrap();
    std::fs::write(
        &suite,
        text.replace("lane-browser", "lane-browser    product:release-10.1"),
    )
    .unwrap();
    for (product, expected) in [("ovcs", false), ("release-10.1", true)] {
        let picked = plan.pick_as(product, &["--paths", "event"]);
        assert_eq!(
            picked.status,
            if expected { 0 } else { 1 },
            "{product}: {}",
            picked.printed
        );
        let want: Vec<String> = if expected {
            vec!["browser-admin-event browser event".into()]
        } else {
            vec![]
        };
        assert_eq!(picked.shards, want, "{product}");
    }
}

#[test]
fn no_filter_selects_every_shard_as_planned() {
    let picked = Plan::new().pick(&[]);
    assert_eq!(picked.status, 0, "{}", picked.printed);
    assert_eq!(
        picked.shards,
        [
            "core core -",
            "plurality plurality -",
            "stack-ballot stack ballot",
            "stack-tally stack tally",
            "browser-admin-event browser admin,event",
            "browser-portal-voter browser portal/a.robot,portal/b.robot"
        ]
    );
    let matrix: Json = serde_json::from_str(&picked.written["matrix"]).unwrap();
    assert_eq!(
        matrix[1],
        json!({"shard": "plurality", "lanes": "plurality", "paths": "", "electorate": "1000", "credential_issuer": "none"})
    );
    assert_eq!(
        (&matrix[0]["electorate"], &matrix[3]["credential_issuer"]),
        (&json!("5"), &json!("test"))
    );
    assert_eq!(
        picked.written["shards"],
        "core=core plurality=plurality stack-ballot=stack stack-tally=stack browser-admin-event=browser browser-portal-voter=browser"
    );
    assert_eq!(picked.written["lanes"], "core,plurality,stack,browser");
}

#[test]
fn a_suite_file_runs_only_in_its_shards_and_only_that_file() {
    let picked = Plan::new().pick(&["--paths", "portal/b.robot"]);
    assert_eq!(picked.status, 0, "{}", picked.printed);
    assert_eq!(
        picked.shards,
        ["browser-portal-voter browser portal/b.robot"]
    );
    let matrix: Json = serde_json::from_str(&picked.written["matrix"]).unwrap();
    assert_eq!(matrix[0]["paths"], "portal/b.robot");
}

#[test]
fn families_narrow_the_core_shard_and_drop_shards_without_cases() {
    let plan = Plan::new();
    let picked = plan.pick(&["--paths", "tally,event"]);
    assert_eq!(picked.status, 0, "{}", picked.printed);
    assert_eq!(
        picked.shards,
        [
            "core core tally",
            "stack-tally stack tally",
            "browser-admin-event browser event"
        ]
    );
    let picked = plan.pick(&["--lanes", "core,stack", "--paths", "ballot"]);
    assert_eq!(
        picked.shards,
        ["core core ballot", "stack-ballot stack ballot"]
    );
    assert_eq!(picked.written["lanes"], "core,stack");
}

#[test]
fn a_test_name_runs_only_the_shard_that_holds_it() {
    let plan = Plan::new();
    let picked = plan.pick(&["--test", "Tally stack"]);
    assert_eq!(picked.status, 0, "{}", picked.printed);
    assert_eq!(picked.shards, ["stack-tally stack tally"]);
    // Each shard runs only the parts where the filters select a case.
    assert_eq!(
        plan.pick(&["--include", "pr"]).shards,
        [
            "browser-admin-event browser admin",
            "browser-portal-voter browser portal/a.robot"
        ]
    );
    assert_eq!(
        plan.pick(&[
            "--lanes",
            "stack",
            "--exclude",
            "needs-credential-issuer",
            "--paths",
            "tally"
        ])
        .shards,
        ["stack-tally stack tally"]
    );
}

#[test]
fn the_browser_set_and_the_shards_issuer_decide_what_a_shard_selects() {
    let plan = Plan::new();
    let picked = plan.pick(&["--paths", "event", "--browser-set", "pr"]);
    assert_eq!(picked.status, 1);
    assert!(picked.printed.contains("selects no case in any shard"));
    assert_eq!(
        plan.pick(&["--paths", "event"]).shards,
        ["browser-admin-event browser event"]
    );
    // Portal no issuer needs a stack without the issuer: no planned shard can run it.
    assert_eq!(plan.pick(&["--test", "Portal no issuer"]).status, 1);
    assert_eq!(
        plan.pick(&["--test", "Portal A"]).shards,
        ["browser-portal-voter browser portal/a.robot"]
    );
}

#[test]
fn the_plurality_shard_runs_when_asked_for_or_when_its_story_matches() {
    let plan = Plan::new();
    assert_eq!(
        plan.pick(&["--lanes", "plurality"]).shards,
        ["plurality plurality -"]
    );
    assert_eq!(
        plan.pick(&["--lanes", "plurality", "--paths", "tally"])
            .shards,
        ["plurality plurality -"]
    );
    assert!(!plan
        .pick(&["--paths", "tally"])
        .shards
        .contains(&"plurality plurality -".to_string()));
    assert_eq!(
        plan.pick(&["--test", "Plurality"]).shards,
        ["plurality plurality -"]
    );
}

#[test]
fn a_selection_of_no_case_or_an_unknown_family_or_lane_fails_and_writes_nothing() {
    let plan = Plan::new();
    let picked = plan.pick(&["--lanes", "browser", "--paths", "tally"]);
    assert_eq!(
        (picked.status, picked.shards.len(), picked.written.len()),
        (1, 0, 0)
    );
    let picked = plan.pick(&["--test", "No such case"]);
    assert_eq!(picked.status, 1);
    assert!(picked.written.is_empty());
    assert_eq!(plan.pick(&["--paths", "talley"]).status, 2);
    assert_eq!(plan.pick(&["--paths", "../tally"]).status, 2);
    assert_eq!(plan.pick(&["--lanes", "nightly"]).status, 2);
    assert_eq!(plan.pick(&["--browser-set", "some"]).status, 2);
}

fn real_plan() -> Vec<Json> {
    let plan: Json = serde_json::from_str(&read("scripts/e2e/battery-shards.json")).unwrap();
    plan["shards"].as_array().unwrap().clone()
}

#[test]
fn the_real_plan_lists_every_family_and_lane() {
    let shards = real_plan();
    let battery = root().join("scripts/e2e/robot/battery");
    let families: BTreeSet<String> = std::fs::read_dir(&battery)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry.path().is_dir()
                && std::fs::read_dir(entry.path())
                    .unwrap()
                    .flatten()
                    .any(|file| file.path().extension().is_some_and(|ext| ext == "robot"))
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    let named: BTreeSet<String> = shards
        .iter()
        .flat_map(|shard| shard["paths"].as_array().unwrap().clone())
        .map(|path| {
            path.as_str()
                .unwrap()
                .split('/')
                .next()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(named, families);
    let lanes: BTreeSet<&str> = shards
        .iter()
        .flat_map(|shard| shard["lanes"].as_str().unwrap().split(','))
        .collect();
    assert_eq!(lanes, ["browser", "core", "plurality", "stack"].into());
    for shard in &shards {
        let issuer = shard
            .get("credential_issuer")
            .and_then(Json::as_str)
            .unwrap_or("none");
        assert!(["none", "test"].contains(&issuer));
    }
    let issuers: BTreeSet<&str> = shards
        .iter()
        .filter(|shard| shard.get("credential_issuer").and_then(Json::as_str) == Some("test"))
        .map(|shard| shard["shard"].as_str().unwrap())
        .collect();
    assert_eq!(issuers, ["browser-portal-voter", "stack-tally"].into());
    // The refusal without an issuer keeps a shard without one.
    assert!(!issuers.contains("stack-event"));
}

#[test]
fn the_plurality_shard_has_its_own_stack_and_a_thousand_voters() {
    let shards = real_plan();
    let plurality: Vec<&Json> = shards
        .iter()
        .filter(|shard| {
            shard["lanes"]
                .as_str()
                .unwrap()
                .split(',')
                .any(|l| l == "plurality")
        })
        .collect();
    assert_eq!(plurality.len(), 1);
    let plurality = plurality[0];
    assert_eq!(
        (
            &plurality["lanes"],
            &plurality["paths"],
            &plurality["electorate"]
        ),
        (&json!("plurality"), &json!([]), &json!(1000))
    );
    let with_electorate: Vec<&Json> = shards
        .iter()
        .filter(|s| s.get("electorate").is_some())
        .collect();
    assert_eq!(with_electorate, [plurality]);
    let workflow = workflow();
    assert!(workflow.contains("STEP_ROBOT_ELECTORATE: ${{ matrix.electorate }}"));
    assert!(workflow.contains("STEP_E2E_CREDENTIAL_ISSUER: ${{ matrix.credential_issuer }}"));
    assert!(workflow.contains("--electorate"));
    let backend = read(".github/workflows/backend-e2e.yml");
    assert!(!backend.contains("--suite all"));
    assert!(!backend.contains("robot-rust"));
    assert!(!backend.contains("STEP_ROBOT_ELECTORATE"));
}

#[test]
fn the_plan_job_selects_with_the_dispatch_filters_and_browser_set() {
    let plan = job(&workflow(), "plan", "checks");
    for option in [
        "--include \"$INCLUDE\"",
        "--exclude \"$EXCLUDE\"",
        "--test \"$TEST\"",
        "--browser-set \"$BROWSER_SET\"",
    ] {
        assert!(plan.contains(option), "{option}");
    }
    // Adapted: the plan job selects with the tools job's step-robot, not the Robot wheel.
    assert!(plan.contains("needs: [tools]"));
    assert!(plan.contains("name: robot-election-step-robot"));
    assert!(plan.contains("select --plan scripts/e2e/battery-shards.json"));
    assert!(!plan.contains("robotframework-"));
}

#[test]
fn full_runs_include_every_browser_case_and_require_strict_coverage() {
    let workflow = workflow();
    assert!(workflow.contains("BROWSER_SET: ${{ inputs.browser_set || 'all' }}"));
    assert!(workflow.contains("if [[ $BROWSER_SET == all ]]; then args+=(--nightly); fi"));
    assert!(workflow
        .contains("mode=(--strict --require-integration --require-lanes core,stack,browser)"));
    // A pr browser set is never a full run: its skipped browser cases would read as out of scope.
    assert!(workflow.contains(
        "if [[ -z $LANES$PATHS$FILTERED && $BROWSER_SET == all ]]; then echo full=true;"
    ));
    // The nightly run is the full battery with the run id as its seed.
    assert!(!workflow.contains("\n  schedule:"));
}

#[test]
fn a_push_has_a_concurrency_group_no_other_run_cancels() {
    // cancel-in-progress is read from the incoming run: a dispatch on the base branch in the
    // push's group would cancel the push and its benchmark record. Review round 10 (4): the
    // dispatches that record (a reset, accepted keys) ran in another group, so a push in
    // flight saved its history over an accepting dispatch's, or the dispatch over the push's.
    // Every recording run of the base branch shares one group and none cancels another.
    let workflow = workflow();
    let recording = "(github.event_name == 'push' || (github.ref == 'refs/heads/ovcs' && (inputs.reset_benchmark_history || inputs.accept_benchmark_keys)))";
    assert!(workflow.contains(&format!(
        "group: robot-election-${{{{ {recording} && 'record' || 'other' }}}}-${{{{ github.ref }}}}"
    )));
    assert!(workflow.contains(&format!("cancel-in-progress: ${{{{ !{recording} }}}}")));
}

#[test]
fn the_battery_rejects_other_refs_before_builds_and_reports() {
    let workflow = workflow();
    let tools = job(&workflow, "tools", "plan");
    assert!(tools.contains("if: &product-ref"));
    assert!(tools.contains("github.repository == 'sequentech/step'"));
    assert!(
        tools.contains("github.event_name == 'push' || github.event_name == 'workflow_dispatch'")
    );
    assert!(tools.contains("github.ref == 'refs/heads/ovcs'"));
    assert!(job(&workflow, "checks", "build").contains("if: *product-ref"));
    assert!(job(&workflow, "embeds", "coverage").contains("needs: [tools]"));
    assert!(!workflow.contains("\n  pull_request:"));
    assert!(!workflow.contains("\n  schedule:"));
    assert!(workflow.contains("github.event_name == 'push' && 'plurality'"));
}

#[test]
fn the_nightly_dispatch_adds_extra_seeds() {
    let workflow = workflow();
    assert!(workflow.contains("nightly:\n        description:"));
    assert!(workflow.contains("inputs.nightly && '100' || '0'"));
    assert!(workflow.contains("inputs.nightly && '3' || '1'"));
    assert!(!workflow.contains("github.event_name == 'schedule'"));
}

#[test]
fn only_the_upstream_battery_pr_can_run_smoke() {
    let smoke = read(".github/workflows/robot-election-smoke.yml");
    assert!(smoke.contains("\n  pull_request:"));
    for condition in [
        "github.repository == 'sequentech/step'",
        "github.event.pull_request.head.repo.full_name == github.repository",
        "github.event.pull_request.number == 4996",
        "github.head_ref == 'feat/meta-11877-robot-election/ovcs'",
        "github.base_ref == 'ovcs'",
    ] {
        assert!(smoke.contains(condition), "{condition}");
    }
    assert!(smoke.contains("GIT_TERMINAL_PROMPT: '0'"));
    assert!(smoke.contains("persist-credentials: false"));
    assert!(smoke.contains("cargo metadata --frozen --no-deps"));
    assert!(smoke.contains("node --test"));
    for forbidden in [
        "secrets.",
        "pull_request_target",
        "cargo fetch",
        "cargo build",
        "cargo test",
        "actions: write",
    ] {
        assert!(!smoke.contains(forbidden), "{forbidden}");
    }
}

// WorkflowShardTests (the no-Python case is in src/tools/check_harness/tests.rs)

#[test]
fn the_matrix_and_the_aggregate_derive_from_the_plan() {
    let workflow = workflow();
    assert!(workflow.contains("include: ${{ fromJSON(needs.plan.outputs.matrix) }}"));
    assert!(workflow.contains("ROBOT_SHARDS: ${{ needs.plan.outputs.shards }}"));
    assert!(workflow.contains("--plan scripts/e2e/battery-shards.json"));
    assert!(!workflow.contains("- shard:"));
}

#[test]
fn the_aggregate_reports_every_unsuccessful_dependency() {
    let workflow = workflow();
    let header = Regex::new(r"\n  coverage:\n((?:    .*\n)+?)    steps:")
        .unwrap()
        .captures(&workflow)
        .unwrap()[1]
        .to_string();
    // Pushes run only the plurality shard to record the benchmark, and are no pull request's check.
    assert!(header.contains("if: ${{ always() && github.event_name == 'workflow_dispatch' && needs.tools.result != 'skipped' }}"));
    // Adapted: the tools job that builds step-robot is a dependency too.
    assert!(header.contains("needs: [tools, plan, checks, build, battery, embeds]"));
    let aggregate = workflow.split_once("\n  coverage:\n").unwrap().1;
    // After the dependency check fails, GitHub skips steps with the default success condition.
    assert!(
        aggregate.find("actions/checkout@").unwrap() < aggregate.find("RESULTS: tools=").unwrap()
    );
    for job in ["tools", "plan", "checks", "build", "battery", "embeds"] {
        assert!(
            aggregate.contains(&format!("{job}=${{{{ needs.{job}.result }}}}")),
            "{job}"
        );
    }
    assert!(aggregate.contains("${entry#*=} != success"));
    assert!(aggregate.contains("exit \"$status\""));
}

/// fnmatch with `*` only, as the artifact patterns use.
fn matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        Some((prefix, suffix)) => {
            name.len() >= prefix.len() + suffix.len()
                && name.starts_with(prefix)
                && name.ends_with(suffix)
        }
        None => pattern == name,
    }
}

#[test]
fn the_coverage_job_downloads_shard_reports_and_nothing_else() {
    let workflow = workflow();
    let shards: Vec<String> = real_plan()
        .iter()
        .map(|row| row["shard"].as_str().unwrap().to_string())
        .collect();
    let coverage = &workflow[workflow.find("\n  coverage:\n").unwrap()..];
    let battery = job(&workflow, "battery", "coverage");
    let uploaded: Vec<String> = Regex::new(r"name: (robot-election-[\w${}. -]+)")
        .unwrap()
        .captures_iter(&workflow)
        .map(|capture| capture[1].to_string())
        .collect();
    assert_eq!(
        uploaded
            .iter()
            .filter(|name| name.contains("matrix.shard"))
            .count(),
        2
    );
    let reports: BTreeSet<String> = uploaded
        .iter()
        .filter(|name| name.contains("matrix.shard"))
        .flat_map(|name| {
            shards
                .iter()
                .map(move |shard| name.replace("${{ matrix.shard }}", shard))
        })
        .collect();
    let builds: BTreeSet<&str> = uploaded
        .iter()
        .filter(|name| !name.contains("matrix.shard") && !name.ends_with("-coverage"))
        .map(String::as_str)
        .collect();
    assert_eq!(reports.len(), shards.len());
    // Adapted: the tools job's step-robot is an artifact of its own, never a shard report.
    assert_eq!(
        builds,
        [
            "robot-election-binaries",
            "robot-election-images",
            "robot-election-step-robot"
        ]
        .into()
    );
    let patterns: Vec<String> = Regex::new(r"pattern: (\S+)")
        .unwrap()
        .captures_iter(coverage)
        .map(|capture| capture[1].to_string())
        .collect();
    assert_eq!(patterns.len(), 1);
    assert!(reports.iter().all(|name| matches(&patterns[0], name)));
    assert!(!builds.iter().any(|name| matches(&patterns[0], name)));
    let prefix = Regex::new(r"--shard-prefix (\S+)")
        .unwrap()
        .captures(coverage)
        .unwrap()[1]
        .to_string();
    let prefixed: BTreeSet<String> = shards
        .iter()
        .map(|shard| format!("{prefix}{shard}"))
        .collect();
    assert_eq!(prefixed, reports);
    let downloads: Vec<String> = Regex::new(r"download-artifact@\S+.*\n\s+with:\n\s+name: (\S+)")
        .unwrap()
        .captures_iter(&battery)
        .map(|capture| capture[1].to_string())
        .collect();
    assert_eq!(
        downloads,
        ["robot-election-binaries", "robot-election-images"]
    );
    assert!(!battery.contains("pattern:"));
    assert!(battery.contains("background-seed.json"));
}

#[test]
fn the_coverage_job_requires_the_integration_account_and_every_planned_shard() {
    let workflow = workflow();
    assert!(workflow
        .contains("mode=(--strict --require-integration --require-lanes core,stack,browser)"));
    assert!(workflow.contains("echo \"::error::No report from planned shard(s): ${missing[*]}\""));
    // Adapted: selection.py --require is step-robot select --require.
    assert!(workflow.contains("step-robot\" select --require"));
}

#[test]
fn only_image_fetches_retry_and_no_shard_continues_on_error() {
    let workflow = workflow();
    let battery = job(&workflow, "battery", "coverage");
    assert!(!battery.contains("continue-on-error"));
    assert!(!workflow.contains("--rerunfailed"));
    // The one continue-on-error is the optional registry login for the layer cache.
    assert_eq!(workflow.matches("continue-on-error").count(), 1);
    assert!(battery.contains("STEP_E2E_PULL_ATTEMPTS"));
    assert!(!workflow.contains("\n  pull_request:"));
    assert!(workflow.contains("\n  workflow_dispatch:"));
}

#[test]
fn actions_are_pinned_to_commits() {
    let pinned = Regex::new(r"@[0-9a-f]{40}$").unwrap();
    for capture in Regex::new(r"uses: (\S+)")
        .unwrap()
        .captures_iter(&workflow())
    {
        let action = &capture[1];
        // A local action (./.github/actions/...) is versioned with the commit that uses it.
        if action.starts_with("./") {
            continue;
        }
        assert!(pinned.is_match(action), "{action}");
    }
}

// TransientRetryTests: the script and workflow halves.

#[test]
fn the_helper_runs_from_anywhere() {
    // Adapted: the Python helper ran as a file and as a module; step-robot's retry runs from any directory.
    let elsewhere = tempfile::tempdir().unwrap();
    for cwd in [root(), elsewhere.path().to_path_buf()] {
        for (command, expected) in [
            (&["/usr/bin/true"][..], 0),
            (&["/bin/sh", "-c", "exit 7"], 7),
        ] {
            let mut args = vec!["retry", "--attempts", "1", "--delays", "0", "--"];
            args.extend_from_slice(command);
            let output = step_robot(&args, &[], &cwd);
            assert_eq!(
                status(&output),
                expected,
                "{cwd:?} {command:?}: {}",
                stderr(&output)
            );
            assert!(!stderr(&output).contains("panicked"));
        }
    }
    let printed = format!(
        "echo 'Error response from daemon: Get \"https://robot:SyntheticPull9@registry.example.invalid/v2/?probe=QueryValue77\": token {SYNTHETIC_JWT} context deadline exceeded'; exit 18"
    );
    let output = step_robot(
        &[
            "retry",
            "--attempts",
            "2",
            "--delays",
            "0",
            "--",
            "/bin/sh",
            "-c",
            &printed,
        ],
        &[],
        elsewhere.path(),
    );
    assert_eq!(status(&output), 18, "{}", stderr(&output));
    let log = stderr(&output);
    assert!(log.contains(
        "Last error: Error response from daemon: Get \"https://registry.example.invalid/v2/\": token <redacted token>"
    ), "{log}");
    for fragment in [
        "SyntheticPull9",
        "QueryValue77",
        SYNTHETIC_JWT.split('.').nth(2).unwrap(),
        "panicked",
    ] {
        assert!(!log.contains(fragment), "{fragment}");
    }
}

#[test]
fn the_pull_takes_its_own_bound_and_jitter_while_builds_keep_the_defaults() {
    // The option half is src/tools/retry/tests.rs; here what the runner and the workflow pass.
    let script = read("scripts/e2e/run-battery.sh");
    let workflow = workflow();
    // Only image pulls go through the retry helper; builds and Robot never do.
    assert!(script.contains("then pulling --quiet \"${pulled[@]}\""));
    assert_eq!(script.matches("\"$STEP_ROBOT\" retry").count(), 1);
    assert!(!script[script.find("robot_in() {").unwrap()..].contains("\"$STEP_ROBOT\" retry"));
    let battery = job(&workflow, "battery", "coverage");
    for line in [
        "STEP_E2E_PULL_ATTEMPTS: \"5\"",
        "STEP_E2E_PULL_DELAYS: \"30,90,180,300\"",
        "STEP_E2E_PULL_JITTER: \"60\"",
        "STEP_E2E_PULL_JITTER_SEED: ${{ matrix.shard }}",
    ] {
        assert!(battery.contains(line), "{line}");
    }
    assert!(!workflow.contains("STEP_E2E_FETCH_"));
    assert_eq!(workflow.matches("STEP_E2E_PULL_ATTEMPTS").count(), 1);
}

// BackgroundSeedTests

#[test]
fn scheduled_runs_use_the_run_id_and_dispatches_can_override_the_seed() {
    let workflow = workflow();
    assert!(workflow
        .contains("STEP_ROBOT_BACKGROUND_SEED: ${{ inputs.background_seed || github.run_id }}"));
    assert!(workflow.contains("for file in bootstrap.json background-seed.json services.txt"));
    assert!(workflow.contains("cat \"$seed_file\""));
    let runner = read("scripts/e2e/run-battery.sh");
    assert!(runner.contains(
        "--variable \"BACKGROUND_SEED:$background_seed\" --metadata \"Background seed:$background_seed\""
    ));
    assert!(runner.contains("--record \"$OUTPUT/background-seed.json\""));
}

// WithheldSummaryTests (the cases that need no Robot run are in src/tools/withheld_summary/tests.rs)

const SECRET: &str = "Zk4qW8vR2pL6nT1x";

/// Runs a one-suite shard with step-robot into `base/results/robot/browser`, and copies its
/// output.xml to `base/upload/robot/browser` as the collect step would.
fn run_shard(base: &Path, suite_text: &str, env: &[(&str, &str)]) -> (PathBuf, PathBuf) {
    let suite = base.join("shard.robot");
    std::fs::write(&suite, suite_text).unwrap();
    let lane = base.join("results/robot/browser");
    std::fs::create_dir_all(&lane).unwrap();
    let output = lane.join("output.xml");
    step_robot(
        &[
            "--output",
            &output.display().to_string(),
            "--log",
            "NONE",
            "--report",
            "NONE",
            "--console",
            "none",
            &suite.display().to_string(),
        ],
        env,
        base,
    );
    assert!(output.is_file(), "no output.xml");
    let scanned = base.join("upload/robot/browser");
    std::fs::create_dir_all(&scanned).unwrap();
    std::fs::copy(&output, scanned.join("output.xml")).unwrap();
    (base.join("results"), base.join("upload"))
}

fn withheld_suite() -> String {
    format!(
        "*** Test Cases ***\nA case that passes\n    No Operation\nA case that fails with a token in its message\n    Fail    request refused for token {SYNTHETIC_JWT} and secret {SECRET}\n\n"
    )
}

fn summarize(
    shard: &str,
    results: &Path,
    upload: &Path,
    out: &Path,
    env: &[(&str, &str)],
) -> Output {
    step_robot(
        &[
            "withheld-summary",
            "--shard",
            shard,
            "--results",
            &results.display().to_string(),
            "--scanned",
            &upload.display().to_string(),
            "--out",
            &out.display().to_string(),
        ],
        env,
        &root(),
    )
}

#[test]
fn a_withheld_report_leaves_a_scrubbed_case_summary() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path();
    let env = [("ROBOT_PROBE_SECRET", SECRET)];
    let (results, upload) = run_shard(base, &withheld_suite(), &env);
    let scan = step_robot(
        &["scan-artifacts", &upload.display().to_string()],
        &env,
        &root(),
    );
    assert_eq!(status(&scan), 1);
    let refused = stderr(&scan);
    assert!(
        refused
            .lines()
            .any(|line| line.contains("robot/browser/output.xml")
                && line.ends_with("it contains a JSON web token")),
        "{refused}"
    );
    let out = base.join("withheld");
    let summary = summarize("browser-admin-event", &results, &upload, &out, &env);
    assert_eq!(status(&summary), 0, "{}", stderr(&summary));
    assert!(stdout(&summary).contains("browser-admin-event: cases and first reasons"));
    let json_text = std::fs::read_to_string(out.join("withheld.json")).unwrap();
    let report: Json = serde_json::from_str(&json_text).unwrap();
    let text = json_text + &std::fs::read_to_string(out.join("withheld.md")).unwrap();
    assert!(report["findings"]
        .as_array()
        .unwrap()
        .contains(&json!({"file": "robot/browser/output.xml", "rule": "JSON web token"})));
    let cases: Vec<(&str, &str)> = report["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["case"].as_str().unwrap(), c["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        cases,
        [
            ("A case that passes", "PASS"),
            ("A case that fails with a token in its message", "FAIL")
        ]
    );
    assert!(
        report["cases"][1]["reason"]
            .as_str()
            .unwrap()
            .contains("request refused for token <redacted token> and secret <redacted>"),
        "{}",
        report["cases"][1]["reason"]
    );
    for segment in SYNTHETIC_JWT.split('.') {
        assert_eq!(fragments_left(&text, segment), Vec::<String>::new());
    }
    assert_eq!(fragments_left(&text, SECRET), Vec::<String>::new());
}

#[test]
fn a_summary_the_scanner_still_refuses_keeps_only_the_counts() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path();
    let named = format!("*** Test Cases ***\nCase {SYNTHETIC_JWT}\n    No Operation\n");
    let (results, upload) = run_shard(base, &named, &[]);
    let out = base.join("withheld");
    let summary = summarize("stack-tally", &results, &upload, &out, &[]);
    // Adapted: Python's write() returned the level (2); the command exits 0 and prints it.
    assert_eq!(status(&summary), 0, "{}", stderr(&summary));
    assert!(stdout(&summary).contains("stack-tally: counts only"));
    let report: Json =
        serde_json::from_str(&std::fs::read_to_string(out.join("withheld.json")).unwrap()).unwrap();
    assert!(report.get("cases").is_none());
    assert_eq!(
        report["counts"],
        json!([{"lane": "browser", "status": "PASS", "cases": 1}])
    );
}

#[test]
fn the_coverage_job_names_a_withheld_shard_and_its_rule() {
    let directory = tempfile::tempdir().unwrap();
    let shards = directory.path().join("shards");
    let artifact = shards.join("robot-x-browser-admin-event");
    std::fs::create_dir_all(&artifact).unwrap();
    std::fs::write(
        artifact.join("withheld.json"),
        json!({"findings": [{"file": "coverage/coverage.json", "rule": "JSON web token"}]})
            .to_string(),
    )
    .unwrap();
    let out = directory.path().join("out");
    let result = step_robot(
        &[
            "coverage",
            "--strict",
            "--report-dir",
            &out.display().to_string(),
            "--require-lanes",
            "browser",
            "--shards-dir",
            &shards.display().to_string(),
            "--shard-prefix",
            "robot-x-",
            "--expect-shard",
            "browser-admin-event=browser",
        ],
        &[],
        &root(),
    );
    assert_eq!(status(&result), 1);
    let report: Json =
        serde_json::from_str(&std::fs::read_to_string(out.join("coverage.json")).unwrap()).unwrap();
    let failures: Vec<&str> = report["failures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|failure| failure.as_str().unwrap())
        .collect();
    assert!(failures.contains(
        &"Shard browser-admin-event: the publication scan withheld its report (JSON web token in coverage/coverage.json); its artifact holds only withheld.md and withheld.json"
    ), "{failures:?}");
    assert!(!failures
        .iter()
        .any(|failure| failure.starts_with("Shard browser-admin-event, lane")));
}

#[test]
fn the_workflow_uploads_the_summary_under_the_shard_name_only_after_a_refusal() {
    let workflow = workflow();
    let summary = workflow
        .find("- name: Summarize a withheld report")
        .unwrap();
    let upload = workflow
        .find("- name: Upload the summary of a withheld report")
        .unwrap();
    assert!(
        workflow[summary..upload].contains("if: always() && steps.collect.outcome == 'failure'")
    );
    // Adapted: the summary is step-robot's withheld-summary.
    assert!(workflow[summary..upload].contains("withheld-summary --shard \"$SHARD\""));
    let after = &workflow[upload..];
    assert!(after[..300].contains("if: always() && steps.withheld.outcome == 'success'"));
    assert!(after[..400].contains("name: robot-election-shard-${{ matrix.shard }}"));
    assert!(after[..400].contains("path: ${{ runner.temp }}/robot-withheld/"));
}

/// Review round 4: the benchmark overlay's memory limits added up to 26 GiB
/// on GitHub's 16 GB runner. They fit in 12 GiB, and every service the run
/// script samples has one (a service without one is only reported).
#[test]
fn the_benchmark_overlay_s_memory_limits_fit_the_runner() {
    let overlay = read(".devcontainer/docker-compose-robot-benchmark.yml");
    let service = Regex::new(r"^  ([a-z0-9-]+):\s*$").unwrap();
    let limit = Regex::new(r"^    mem_limit: (\d+)([mg])\s*$").unwrap();
    let mut current = String::new();
    let mut limits: BTreeMap<String, u64> = BTreeMap::new();
    for line in overlay.lines() {
        if let Some(found) = service.captures(line) {
            current = found[1].to_string();
        } else if let Some(found) = limit.captures(line) {
            let amount: u64 = found[1].parse().unwrap();
            let mib = if &found[2] == "g" {
                amount * 1024
            } else {
                amount
            };
            limits.insert(current.clone(), mib);
        }
    }
    let total: u64 = limits.values().sum();
    assert!(
        total <= 12 * 1024,
        "the memory limits add up to {total} MiB, more than 12 GiB of a 16 GB runner: {limits:?}"
    );
    let script = ["scripts/e2e/run-battery.sh", "scripts/e2e/run.sh"]
        .iter()
        .filter_map(|path| std::fs::read_to_string(root().join(path)).ok())
        .find(|text| text.contains("memory_services=("))
        .expect("a run script samples the services' memory");
    let sampled = Regex::new(r"memory_services=\(([^)]*)\)").unwrap();
    let names = sampled.captures(&script).unwrap()[1].to_string();
    for name in names.split_whitespace() {
        assert!(
            limits.contains_key(name),
            "{name} is sampled but has no memory limit in the overlay"
        );
    }
}

/// Review round 4: the collect step's `find robot coverage` exited 1 for a shard
/// that failed before its lanes ran, and bash -e then dropped its diagnostics;
/// the benchmarks' summary reached the step summary before the secret scan; a
/// re-run's cache save collided with the first attempt's key; and the
/// Explorer's step-robot tests ran before any build, so they always skipped.
#[test]
fn the_workflow_keeps_diagnostics_scans_first_and_runs_the_explorer_after_the_build() {
    let workflow = workflow();
    let battery = job(&workflow, "battery", "embeds");
    let collect_step = &battery[battery
        .find("name: Collect reports without credentials")
        .unwrap()..];
    let collect_step = &collect_step[..collect_step.find("scan-artifacts").unwrap()];
    for line in collect_step
        .lines()
        .filter(|line| line.contains("find ") && !line.trim_start().starts_with('#'))
    {
        let guarded =
            line.contains("if [[ -d") || line.trim_start().starts_with("find \"$directory\"");
        assert!(guarded, "an unguarded find: {line}");
    }
    assert!(battery.contains(
        "for directory in robot coverage; do\n              if [[ -d $directory ]]; then"
    ));
    let collect = battery
        .find("name: Collect reports without credentials")
        .unwrap();
    let report = battery.find("name: Report the benchmarks").unwrap();
    assert!(collect < report, "the summary is shown before the scan");
    assert!(battery.contains("summary=\"$RUNNER_TEMP/robot-upload/benchmarks/summary.md\""));
    assert!(battery.contains("steps.collect.outcome == 'success'"));
    // Review round 5: the history's format version is in the cache key, so a
    // history of another format is never restored.
    let version = format!("benchmarks-v{}-", step_robot::libraries::benchmark::VERSION);
    assert_eq!(battery.matches("benchmarks-v").count(), 3, "{battery}");
    assert_eq!(battery.matches(&version).count(), 3, "{version}");
    // Review round 11 (nit): the keys' product and generation suffix are pinned.
    let product = std::fs::read_to_string(root().join("scripts/e2e/product")).unwrap();
    let prefix = format!(
        "{version}{}-g${{{{ vars.BENCHMARK_HISTORY_GENERATION || '0' }}}}-",
        product.trim()
    );
    assert_eq!(
        battery
            .matches(&format!(
                "key: {prefix}${{{{ github.run_id }}}}-${{{{ github.run_attempt }}}}\n"
            ))
            .count(),
        2
    );
    assert_eq!(
        battery
            .matches(&format!("restore-keys: {prefix}\n"))
            .count(),
        1
    );
    let keys =
        Regex::new(r"key: benchmarks-v[0-9]+-[a-z0-9.-]+-g\$\{\{ vars.BENCHMARK_HISTORY_GENERATION \|\| '0' \}\}-\$\{\{ github.run_id \}\}(.*)").unwrap();
    let found: Vec<String> = keys
        .captures_iter(&battery)
        .map(|found| found[1].to_string())
        .collect();
    assert_eq!(found.len(), 2, "{found:?}");
    for rest in found {
        assert_eq!(rest, "-${{ github.run_attempt }}");
    }
    assert!(battery.contains("STEP_ROBOT_BENCHMARK_RECORD: ${{ (github.event_name == 'push'"));
    // Review round 8: the history's generation is in the restore keys too, so a reset (a
    // raised BENCHMARK_HISTORY_GENERATION) never restores an older generation's cache.
    assert!(battery.contains("restore-keys: benchmarks-v1-"));
    assert!(
        Regex::new(r"restore-keys: benchmarks-v[0-9]+-[a-z0-9.-]+-g\$\{\{ vars.BENCHMARK_HISTORY_GENERATION \|\| '0' \}\}-\n")
            .unwrap()
            .is_match(&battery),
        "the restore keys ignore the generation"
    );
    // Review round 9 (D): a dispatch on the base branch accepts some keys' new level, and
    // records; no other run drops a recorded run. Review round 11 (4): not with a reset, and
    // the plan job checks the keys against the ones the lane can record before any shard.
    let plan = job(&workflow, "plan", "checks");
    let check_keys = plan
        .find("name: Check the benchmark keys a dispatch accepts")
        .unwrap();
    assert!(check_keys < plan.find("name: Select the shards from the plan").unwrap());
    assert!(plan.contains("\"$robot\" benchmark-keys --check \"$ACCEPT\""));
    assert!(
        plan.contains("&& !inputs.reset_benchmark_history && inputs.accept_benchmark_keys != ''")
    );
    let product = std::fs::read_to_string(root().join("scripts/e2e/product")).unwrap();
    let tally = format!("{}/10000x10/tally_seconds", product.trim());
    let checked = |keys: &str| step_robot(&["benchmark-keys", "--check", keys], &[], &root());
    let known = checked(&tally);
    assert_eq!(known.status.code(), Some(0), "{known:?}");
    let mistyped = checked(&format!("{tally},{}/10000x10/tally_secs", product.trim()));
    assert_eq!(mistyped.status.code(), Some(1), "{mistyped:?}");
    assert!(String::from_utf8_lossy(&mistyped.stderr).contains("10000x10/tally_secs."));
    // Review round 12 (nit): a list naming no key passed the check and accepted nothing; a
    // dispatch off the base branch ignored its keys without a word.
    for blank in [" ", ","] {
        let none = checked(blank);
        assert_eq!(none.status.code(), Some(1), "{none:?}");
        assert!(String::from_utf8_lossy(&none.stderr).starts_with("no keys: "));
    }
    let ignored = plan
        .find("name: Say that a dispatch off the base branch accepts and resets nothing")
        .unwrap();
    assert!(ignored < plan.find("name: Select the shards from the plan").unwrap());
    assert!(Regex::new(r"if: github.event_name == 'workflow_dispatch' && github.ref != 'refs/heads/[a-z0-9./-]+' && \(inputs.accept_benchmark_keys != '' \|\| inputs.reset_benchmark_history\)\n")
        .unwrap()
        .is_match(&plan));
    // Review round 12 (4): a re-run of an accepting dispatch dropped the keys' values again,
    // those recorded at the new level since too. The run's creation, the same for every
    // attempt, bounds what is dropped; the driver's container is given it.
    let created = battery
        .find("name: Say when the run accepting benchmark keys was created")
        .unwrap();
    assert!(created < battery.find("name: Run the ").unwrap());
    let created_step = &battery[created..battery.find("name: Run the ").unwrap()];
    assert!(created_step.contains(
        "if: contains(matrix.lanes, 'plurality') && env.STEP_ROBOT_BENCHMARK_ACCEPT != ''"
    ));
    assert!(created_step.contains(
        "created=$(gh api \"repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID\" --jq .created_at)"
    ));
    assert!(created_step.contains(&format!(
        "echo \"{}=$created\" >> \"$GITHUB_ENV\"",
        step_robot::libraries::benchmark_case::ACCEPT_BEFORE_VARIABLE
    )));
    assert!(created_step.contains("exit 1"), "{created_step}");
    assert!(
        Regex::new(r"STEP_ROBOT_BENCHMARK_ACCEPT: \$\{\{ github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/[a-z0-9./-]+' && !inputs.reset_benchmark_history && inputs.accept_benchmark_keys \|\| '' \}\}\n")
            .unwrap()
            .is_match(&battery),
        "the accepted keys reach a run other than a dispatch on the base branch"
    );
    assert_eq!(
        workflow
            .matches("inputs.reset_benchmark_history || inputs.accept_benchmark_keys")
            .count(),
        4
    );
    assert!(battery.contains("accepted: $accepted}"));
    let overlay =
        std::fs::read_to_string(root().join(".devcontainer/docker-compose-robot-benchmark.yml"))
            .unwrap();
    assert!(overlay.contains("STEP_ROBOT_BENCHMARK_ACCEPT: ${STEP_ROBOT_BENCHMARK_ACCEPT:-}"));
    assert!(overlay
        .contains("STEP_ROBOT_BENCHMARK_ACCEPT_BEFORE: ${STEP_ROBOT_BENCHMARK_ACCEPT_BEFORE:-}"));
    assert!(!workflow.contains("pull_request"));
    assert!(!workflow.contains("generation-unknown"));
    assert!(workflow.contains("STEP_E2E_COMMIT: ${{ github.sha }}"));
    assert!(workflow.contains("::warning title=Benchmarks::No history"));
    let run = battery.find("name: Run the ").unwrap();
    assert_eq!(
        workflow.matches("sleep $((attempt * 5))").count(),
        workflow
            .matches("if (( attempt < 3 )); then sleep $((attempt * 5)); fi")
            .count()
    );
    // Review round 12 (3): a case a busy calibration left nothing to judge fails, and its
    // error is an annotation as the warnings are.
    assert!(battery.contains(
        "jq -r '.cases[]? | .case as $case | (.errors // [])[] | \"\\($case): \\(.)\"' \"$run\" |"
    ));
    assert!(battery.contains("echo \"::error title=Benchmarks (nothing judged)::$error\""));
    let judged = battery.find("if [[ -f .cache/benchmarks/history.json ]]; then\n            export STEP_ROBOT_BENCHMARK_HISTORY").unwrap();
    assert!(run < judged);
    let checks = job(&workflow, "checks", "build");
    let build = checks.find("cargo build --frozen --manifest-path packages/step-robot/Cargo.toml --target-dir packages/target").unwrap();
    let explorer = checks
        .find("node --test packages/election-test-explorer/*.test.mjs")
        .unwrap();
    assert!(
        build < explorer,
        "the Explorer's tests run before step-robot is built"
    );
    let explorer_step = &checks[checks[..explorer].rfind("- name:").unwrap()..explorer];
    assert!(explorer_step
        .contains("STEP_E2E_STEP_ROBOT: ${{ github.workspace }}/packages/target/debug/step-robot"));
    // Review round 5: under CI the Actions reader's tests fail without zip and unzip, so the
    // step installs them where the runner lacks them.
    assert!(
        explorer_step.contains("sudo apt-get install --yes zip unzip"),
        "{explorer_step}"
    );
}

/// The battery runs no Python: run-battery.sh holds its project lock with step-robot and has
/// run.sh check it with the same step-robot and bootstrap the stack with the driver's; the
/// workflow tests all of it with cargo. run.sh keeps the Python lock and bootstrap only for
/// the journeys suite, which sets no STEP_E2E_BATTERY_STEP_ROBOT, and coverage.py only for
/// coverage runs, which the battery refuses.
#[test]
fn the_battery_path_runs_no_python() {
    let battery = read("scripts/e2e/run-battery.sh");
    let commands = battery
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!commands.to_lowercase().contains("python"));
    assert!(!commands.contains(".py"));
    assert!(battery.contains(
        "    if ! \"$STEP_ROBOT\" project-lock --check \"$STEP_E2E_PROJECT\"; then\n        exec \"$STEP_ROBOT\" project-lock \"$STEP_E2E_PROJECT\" -- \"$ROOT/scripts/e2e/run-battery.sh\""
    ));
    assert!(battery.contains("    export STEP_E2E_BATTERY_STEP_ROBOT=$STEP_ROBOT"));
    // --down without such a step-robot: the same claim with flock(1), still no Python.
    assert!(battery.contains("    flock_claim \"$STEP_E2E_PROJECT\" || exit 1"));
    let fallback = read("scripts/e2e/flock-claim.sh");
    assert!(!fallback.to_lowercase().contains("python"));
    assert!(battery.contains("STEP_E2E_COVERAGE"));
    let run = read("scripts/e2e/run.sh");
    let python: Vec<&str> = run
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("python3"))
        .collect();
    assert_eq!(
        python,
        [
            "project_lock=(python3 \"$ROOT/scripts/e2e/project_lock.py\")",
            "python3 /workspaces/step/scripts/e2e/coverage.py /coverage /opt/step-e2e/bin",
        ]
    );
    for battery_branch in [
        "if [[ -n ${STEP_E2E_BATTERY_STEP_ROBOT:-} ]]; then\n    project_lock=(\"$STEP_E2E_BATTERY_STEP_ROBOT\" project-lock)\nelif [[ ${STEP_E2E_BATTERY_LOCK:-} == flock ]]; then",
        "if [[ -n ${STEP_E2E_BATTERY_STEP_ROBOT:-} ]]; then\n        compose run --rm --no-deps --entrypoint /opt/step-e2e/bin/step-robot driver bootstrap\n    else",
    ] {
        assert!(run.contains(battery_branch), "{battery_branch}");
    }
    let workflow = workflow();
    assert!(!workflow.to_lowercase().contains("python"));
    let checks = job(&workflow, "checks", "build");
    // One run of step-robot's tests, the run scripts' included, every host tool required.
    assert_eq!(
        workflow
            .matches("cargo test --frozen --manifest-path packages/step-robot/Cargo.toml --target-dir packages/target")
            .count(),
        1
    );
    let step = &checks[checks
        .find("name: Test step-robot, the Rust runner of the .robot suites")
        .unwrap()..];
    let step = &step[..step.find("\n      - ").unwrap()];
    assert!(step.contains("STEP_E2E_REQUIRE_TOOLS: \"1\""), "{step}");
    assert!(
        step.contains("\n          cargo test --frozen --manifest-path packages/step-robot/Cargo.toml --target-dir packages/target\n"),
        "{step}"
    );
}

/// Review round 7: no battery file tells its reader to run Robot Framework or Python; the
/// battery runs on step-robot.
#[test]
fn no_battery_file_sends_its_reader_to_robot_framework_or_python() {
    fn walk(directory: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(directory).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
            } else if let Ok(text) = std::fs::read_to_string(&path) {
                for hint in ["--pythonpath", "pip install", "python3 ", "python -m"] {
                    if text.contains(hint) {
                        found.push(format!("{}: {hint}", path.display()));
                    }
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(&root().join("scripts/e2e/robot"), &mut found);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_public_runner_is_pinned_and_only_used_by_the_adapter() {
    let manifest = read("packages/step-robot/Cargo.toml");
    let parsed: toml::Value = toml::from_str(&manifest).unwrap();
    let engine = &parsed["dependencies"]["robot-rust"];
    let revision = engine["rev"].as_str().unwrap();
    assert!(Regex::new("^[a-f0-9]{40}$").unwrap().is_match(revision));
    assert!(engine["version"].as_str().unwrap().starts_with('='));
    assert!(read("packages/step-robot/Cargo.lock").contains(&format!("?rev={revision}#{revision}")));
    assert!(!read("packages/Cargo.lock").contains("robot-rust"));
    assert!(!read("scripts/e2e/robot/battery/common/core-tools.txt")
        .lines()
        .any(|line| line.starts_with("step-robot ")));
    assert!(!read("packages/Cargo.toml").contains("\"step-robot\""));
    let build = read("scripts/e2e/build.sh");
    assert!(build.contains("cargo fetch --locked --manifest-path packages/step-robot/Cargo.toml"));
    assert!(build.contains("cargo build --frozen --manifest-path packages/step-robot/Cargo.toml"));
    assert!(!build.contains("GH_TOKEN"));
    let workflow = workflow();
    assert_eq!(
        engine["git"].as_str(),
        Some("https://github.com/Findeton/robot-rust.git")
    );
    for forbidden in [
        "secrets.",
        "git-credential",
        "credential.https",
        "GIT_CONFIG_KEY",
    ] {
        assert!(!workflow.contains(forbidden), "{forbidden}");
    }
    assert!(workflow
        .contains("run: cargo fetch --locked --manifest-path packages/step-robot/Cargo.toml"));
    assert_eq!(workflow.matches("*fetch-robot-rust").count(), 2);
}
