// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `test_robot.py`'s harness-check cases: CoverageIndexTests' Bash, workspace
//! and option cases, RustfmtProbeTests, ShardPartitionTests and
//! WorkflowShardTests' preflight case. The Python-only cases (BatteryElection's
//! attribute surface, TempSiteTests and the suite-library reach) went with
//! those checks; see the module documentation.

#![allow(clippy::unwrap_used)]

use super::*;

fn checkout() -> Checkout {
    Checkout {
        root: Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap(),
    }
}

#[test]
fn the_runner_scripts_run_under_bash_3_2() {
    let checkout = checkout();
    assert_eq!(
        bash_problems(&checkout, &scripts(&checkout)),
        Vec::<String>::new()
    );
    assert!(scripts(&checkout)
        .iter()
        .any(|s| s.ends_with("run-battery.sh")));
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("run.sh");
    std::fs::write(
        &script,
        "mapfile -t a < f\ndeclare -A seen\necho \"${name,,}\"\n# mapfile in a comment\necho x # mapfile after code\n",
    )
    .unwrap();
    let found: Vec<String> = bash_problems(&checkout, &[script])
        .into_iter()
        .map(|p| p.split_once(": ").unwrap().1.to_string())
        .collect();
    assert_eq!(
        found,
        [
            "mapfile or readarray needs Bash 4",
            "associative array needs Bash 4",
            "case conversion expansion needs Bash 4"
        ]
    );
}

#[test]
fn every_bash_4_construct_is_named() {
    let checkout = checkout();
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("x.sh");
    let lines = [
        ("readarray x", "mapfile or readarray"),
        ("local -n ref=x", "name reference"),
        ("echo ${a[1]^^}", "case conversion expansion"),
        ("echo ${a@Q}", "transformation expansion"),
        ("cmd &>> log", "&>> redirection"),
        ("cmd |& tee", "|& pipe"),
        ("echo ${a[-1]}", "negative array index"),
        ("wait -n", "wait -n"),
        ("[[ -v x ]]", "[[ -v ]] test"),
        ("coproc cat", "coproc"),
        ("shopt -s globstar", "globstar or lastpipe"),
    ];
    std::fs::write(
        &script,
        lines
            .iter()
            .map(|(l, _)| format!("{l}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let found: Vec<String> = bash_problems(&checkout, &[script])
        .into_iter()
        .map(|p| p.split_once(": ").unwrap().1.to_string())
        .collect();
    let expected: Vec<String> = lines
        .iter()
        .map(|(_, n)| format!("{n} needs Bash 4"))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn the_harness_check_refuses_unknown_options() {
    assert_eq!(run(&["--require-layer-tag".to_string()]).unwrap(), 2);
    assert_eq!(run(&["--temp-sites".to_string()]).unwrap(), 2);
}

#[test]
fn no_standalone_cargo_workspace_under_the_harness() {
    let checkout = checkout();
    assert_eq!(stray_workspaces(&checkout.harness()), Vec::<String>::new());
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("Cargo.lock"), "").unwrap();
    std::fs::create_dir(directory.path().join("tool")).unwrap();
    std::fs::write(directory.path().join("tool/Cargo.toml"), "[package]\n").unwrap();
    std::fs::create_dir(directory.path().join("ws")).unwrap();
    std::fs::write(directory.path().join("ws/Cargo.toml"), " [workspace]\n").unwrap();
    let found = stray_workspaces(directory.path());
    assert_eq!(found.len(), 3);
    assert!(found[0].ends_with("Cargo.lock: own lock file"));
    assert!(found[1].ends_with("tool/Cargo.toml: standalone crate; use a release crate example"));
    assert!(found[2].ends_with("ws/Cargo.toml: own [workspace]"));
}

#[test]
fn the_real_battery_has_one_lane_one_product_at_most_and_one_known_layer() {
    let checkout = checkout();
    assert_eq!(lane_problems(&checkout.battery()), (vec![], vec![]));
    assert_eq!(product_problems(&checkout.root), Vec::<String>::new());
}

#[test]
fn a_case_with_wrong_lane_product_or_layer_tags_is_named() {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("scripts/e2e/robot/battery");
    std::fs::create_dir_all(base.join("x")).unwrap();
    std::fs::write(
        base.join("x/x.robot"),
        "*** Test Cases ***\nNo lane\n    [Tags]    layer:core-library\n    No Operation\n\
         Two products\n    [Tags]    lane-core    product:ovcs    product:moon    layer:core-library\n    No Operation\n\
         Two layers\n    [Tags]    lane-core    layer:core-library    layer:admin-authoring\n    No Operation\n\
         Claimed\n    [Tags]    lane-stack    layer:service-behaviour\n    No Operation\n",
    )
    .unwrap();
    std::fs::write(
        base.join("x/evidence.json"),
        r#"[{"suite": "scripts/e2e/robot/battery/x/x.robot", "case": "Claimed", "layer": "core-library"},
            {"product": "moon"}]"#,
    )
    .unwrap();
    let (lanes, layers) = lane_problems(&base);
    assert_eq!(
        lanes,
        [
            "scripts/e2e/robot/battery/x/evidence.json#1: unknown product 'moon', expected one of ovcs, release-10.1",
            "scripts/e2e/robot/battery/x/x.robot: 'No lane' has lane tags []",
            "scripts/e2e/robot/battery/x/x.robot: 'Two products' needs at most one product tag naming one of ovcs, release-10.1, has ['moon', 'ovcs']",
        ]
    );
    assert_eq!(
        layers,
        [
            "scripts/e2e/robot/battery/x/x.robot: 'Two layers' needs exactly one known layer: tag, has ['admin-authoring', 'core-library']",
            "scripts/e2e/robot/battery/x/x.robot: 'Claimed' is tagged ['service-behaviour'] but its evidence says ['core-library']",
        ]
    );
}

fn fake_proxy(directory: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let bin = directory.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let proxy = bin.join("rustfmt");
    std::fs::write(
        &proxy,
        "#!/bin/sh\necho \"error: 'rustfmt' is not installed for the toolchain '1.96.0'\" >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&proxy, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn example(directory: &Path, text: &str) -> Vec<PathBuf> {
    let example = directory.join("example.rs");
    std::fs::write(&example, text).unwrap();
    vec![example]
}

#[test]
fn an_absent_rustfmt_skips_with_a_note_or_fails_when_required() {
    let directory = tempfile::tempdir().unwrap();
    let files = example(directory.path(), "fn main() {}\n");
    let empty = directory.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let rustfmt = which("rustfmt", empty.as_os_str());
    let (found, note) = rustfmt_check(directory.path(), false, &files, rustfmt.clone());
    assert!(found.is_empty());
    assert!(note.unwrap().contains("Skipping the format check"));
    let (found, _) = rustfmt_check(directory.path(), true, &files, rustfmt);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("rustfmt is not installed"));
    assert!(found[0].contains("rustup component add rustfmt"));
}

#[test]
fn a_rustup_proxy_without_the_component_is_not_usable() {
    let directory = tempfile::tempdir().unwrap();
    let files = example(directory.path(), "fn main() {}\n");
    let bin = fake_proxy(directory.path());
    let rustfmt = which("rustfmt", bin.as_os_str());
    let (found, note) = rustfmt_check(directory.path(), false, &files, rustfmt.clone());
    assert!(found.is_empty());
    let note = note.unwrap();
    assert!(note.contains("not usable"));
    assert!(note.contains("is not installed for the toolchain '1.96.0'"));
    let (found, _) = rustfmt_check(directory.path(), true, &files, rustfmt);
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("not usable"));
    assert!(found[0].contains("the rustfmt component is missing"));
}

fn usable_rustfmt() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo/bin"));
    let found = rustfmt_from_environment()
        .or_else(|| home.and_then(|home| which("rustfmt", home.as_os_str())))?;
    Command::new(&found)
        .arg("--version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|_| found)
}

#[test]
fn a_working_rustfmt_passes_a_formatted_file_and_fails_a_badly_formatted_one() {
    let Some(rustfmt) = usable_rustfmt() else {
        assert!(
            std::env::var_os("STEP_E2E_REQUIRE_RUSTFMT").is_none(),
            "STEP_E2E_REQUIRE_RUSTFMT is set but no usable rustfmt was found"
        );
        eprintln!("skipped: needs a usable rustfmt");
        return;
    };
    let directory = tempfile::tempdir().unwrap();
    let files = example(directory.path(), "fn main() {}\n");
    assert_eq!(
        rustfmt_check(directory.path(), true, &files, Some(rustfmt.clone())),
        (vec![], None)
    );
    let files = example(directory.path(), "fn main(){let x=1;println!(\"{}\",x);}\n");
    let (found, _) = rustfmt_check(directory.path(), true, &files, Some(rustfmt));
    assert_eq!(found.len(), 1);
    assert!(found[0].contains("rustfmt --check fails"));
    assert!(found[0].contains("example.rs"));
}

#[test]
fn the_real_battery_examples_are_formatted() {
    let checkout = checkout();
    let examples = battery_examples(&checkout.root.join("packages"));
    if let Some(rustfmt) = usable_rustfmt() {
        assert_eq!(
            rustfmt_check(&checkout.root, true, &examples, Some(rustfmt)).0,
            Vec::<String>::new()
        );
    }
}

/// The shard problems of a three-suite battery under a plan of these shards.
fn partition(matrix: &[(&str, &str, &str)]) -> Vec<String> {
    let directory = tempfile::tempdir().unwrap();
    let base = directory.path().join("battery");
    std::fs::create_dir_all(base.join("portal")).unwrap();
    for (name, lane) in [
        ("layout", "browser"),
        ("voter", "browser"),
        ("rules", "core"),
    ] {
        std::fs::write(
            base.join(format!("portal/{name}.robot")),
            format!(
                "*** Test Cases ***\n{name} case\n    [Tags]    lane-{lane}\n    No Operation\n"
            ),
        )
        .unwrap();
    }
    let plan = directory.path().join("battery-shards.json");
    let shards: Vec<Json> = matrix
        .iter()
        .map(|(shard, lanes, paths)| {
            let paths: Vec<&str> = if *paths == "''" { vec![] } else { vec![paths] };
            serde_json::json!({"shard": shard, "lanes": lanes, "paths": paths})
        })
        .collect();
    std::fs::write(&plan, serde_json::json!({ "shards": shards }).to_string()).unwrap();
    let workflow = directory.path().join("robot-election.yml");
    std::fs::write(
        &workflow,
        "run: step-robot select --plan battery-shards.json\n".to_string()
            + &DERIVED
                .iter()
                .map(|(_, line)| format!("{line}\n"))
                .collect::<String>(),
    )
    .unwrap();
    shard_problems(
        &checkout(),
        &plan,
        &workflow,
        &base,
        &directory.path().join("none.robot"),
    )
}

#[test]
fn every_case_lands_in_exactly_one_shard_of_its_lane() {
    let split = [
        ("core", "core", "''"),
        ("layout", "browser", "portal/layout.robot"),
        ("voter", "browser", "portal/voter.robot"),
    ];
    assert_eq!(partition(&split), Vec::<String>::new());
    let missing = partition(&split[..2]);
    assert_eq!(missing.len(), 1);
    assert!(
        missing[0].contains("'voter case' (lane-browser) runs in 0 shards"),
        "{missing:?}"
    );
    let mut twice = split.to_vec();
    twice.push(("portal", "browser", "portal"));
    let twice = partition(&twice);
    assert_eq!(twice.len(), 2);
    assert!(twice.iter().all(|p| p.contains("runs in 2 shards")));
    let unknown = partition(&[("core", "core,moon", "''"), ("core", "core", "nowhere")]);
    assert_eq!(unknown.len(), 3, "{unknown:?}");
    assert!(unknown[0].ends_with("shard core has an unknown lane: 'core,moon'"));
    assert!(unknown[1].ends_with("shard core is listed twice"));
    assert!(unknown[2].ends_with("shard core runs nowhere, which does not exist"));
}

#[test]
fn the_real_shards_partition_the_battery() {
    let checkout = checkout();
    assert_eq!(
        shard_problems(
            &checkout,
            &checkout.plan(),
            &checkout.workflow(),
            &checkout.battery(),
            &checkout.plurality()
        ),
        Vec::<String>::new()
    );
}

#[test]
fn the_preflight_runs_while_python_unit_tests_remain() {
    let checkout = checkout();
    assert_eq!(
        preflight_problems(&checkout, &checkout.workflow()),
        Vec::<String>::new()
    );
    let modules = python_test_modules(&checkout);
    assert!(!modules
        .iter()
        .any(|m| m.ends_with("journeys/test_journeys.py")));
    let directory = tempfile::tempdir().unwrap();
    let workflow = directory.path().join("robot-election.yml");
    std::fs::write(&workflow, "run: cargo test -p step-robot\n").unwrap();
    let problems = preflight_problems(&checkout, &workflow);
    assert_eq!(problems.is_empty(), modules.is_empty());
    if !modules.is_empty() {
        assert!(problems[0].contains("does not run python3 -m scripts.e2e.preflight"));
    }
    assert_eq!(
        preflight_problems(&checkout, &directory.path().join("none.yml")),
        [format!(
            "{}: no such workflow",
            directory.path().join("none.yml").display()
        )]
    );
}
