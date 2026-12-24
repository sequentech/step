// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `test_robot.py`'s BackgroundSeedTests (the workflow case is in `tests/harness_tools.rs`).

use super::*;

fn repo() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn an_explicit_seed_wins_over_the_environment_and_the_default() {
    assert_eq!(resolve(Some("7"), Some("41")), Ok((7, "flag")));
    assert_eq!(resolve(None, Some("41")), Ok((41, "environment")));
    assert_eq!(resolve(None, Some("")), Ok((1, "default")));
    assert_eq!(resolve(None, None), Ok((1, "default")));
    assert_eq!(resolve(Some(" 007 "), None), Ok((7, "flag")));
    for wrong in ["-3", "seven", "1.5", " "] {
        assert_eq!(
            resolve(Some(wrong), None),
            Err(format!(
                "A background seed is a non-negative integer, not {}",
                repr_str(wrong)
            ))
        );
    }
}

#[test]
fn the_seed_is_recorded_with_one_line_replays_of_both_background_suites() {
    let text = record(24751, "environment", "scripts/e2e/run-battery.sh");
    let recorded: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (recorded["seed"].as_u64(), recorded["source"].as_str()),
        (Some(24751), Some("environment"))
    );
    let replay = recorded["replay"].as_object().unwrap();
    assert!(replay["core"]
        .as_str()
        .unwrap()
        .contains("--lanes core --paths ballot --seed 24751 --include family:ballot-background"));
    assert!(replay["stack"]
        .as_str()
        .unwrap()
        .contains("--lanes stack --paths tally --seed 24751 --test \"A seeded background"));
    for command in replay.values() {
        let command = command.as_str().unwrap();
        assert!(!command.contains('\n'));
        assert!(command.starts_with("scripts/e2e/run-battery.sh "));
    }
    // json.dumps(indent=2) and a newline, byte for byte.
    assert_eq!(
        text,
        "{\n  \"seed\": 24751,\n  \"source\": \"environment\",\n  \"replay\": {\n    \"core\": \"scripts/e2e/run-battery.sh --lanes core --paths ballot --seed 24751 --include family:ballot-background\",\n    \"stack\": \"scripts/e2e/run-battery.sh --lanes stack --paths tally --seed 24751 --test \\\"A seeded background of five area settings leaves the mayoral tally unchanged\\\"\"\n  }\n}\n"
    );
}

#[test]
fn the_replayed_suites_exist_where_the_shards_run_them() {
    let battery = repo().join("scripts/e2e/robot/battery");
    let stack = std::fs::read_to_string(battery.join("tally/background_stack.robot")).unwrap();
    assert!(stack.contains(&format!("\n{STACK_CASE}\n")));
    assert!(stack.contains("lane-stack"));
    assert!(stack.contains("${BACKGROUND_SEED}"));
    let core = std::fs::read_to_string(battery.join("ballot/ballot-backgrounds.robot")).unwrap();
    assert!(core.contains("lane-core    family:ballot-background"));
    assert!(core.contains("${BACKGROUND_SEED}"));
    let shards =
        super::super::select::plan_shards(&repo().join("scripts/e2e/battery-shards.json")).unwrap();
    let mut expected =
        serde_json::json!({"shard": "stack-tally", "lanes": "stack", "paths": ["tally"]});
    // Only OVCS's stack has the test voter credential issuer.
    if crate::libraries::product::product_of(&repo()).unwrap() == crate::libraries::product::OVCS {
        expected["credential_issuer"] = serde_json::json!("test");
    }
    assert!(shards
        .iter()
        .any(|row| serde_json::Value::Object(row.clone().into_iter().collect()) == expected));
    let cores: Vec<_> = shards
        .iter()
        .filter(|row| row["lanes"] == "core")
        .map(|row| row["paths"].clone())
        .collect();
    assert_eq!(cores, [serde_json::json!([])]);
}

#[test]
fn the_replay_names_each_product_lines_runner() {
    use crate::tools::product::{runner_command, runner_script};
    assert_eq!(runner_script("ovcs"), "scripts/e2e/run-battery.sh");
    assert_eq!(runner_script("release-10.1"), "scripts/e2e/run.sh");
    let release = replay(7, runner_command("release-10.1"));
    assert_eq!(
        release["core"],
        "scripts/e2e/run.sh --suite robot --lanes core --paths ballot --seed 7 --include family:ballot-background"
    );
    let ovcs = replay(7, runner_command("ovcs"));
    assert!(ovcs["stack"]
        .as_str()
        .unwrap()
        .starts_with("scripts/e2e/run-battery.sh --lanes stack --paths tally --seed 7 --test \""));
}
