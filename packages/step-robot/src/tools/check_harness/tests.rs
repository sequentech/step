// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The harness checks: the Bash, workspace and option cases, the rustfmt
//! probe, the shard partition, the workflow's shards and the battery's freedom
//! from Python files.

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
    // This checkout's battery runner: run-battery.sh on OVCS, run.sh on release 10.1.
    let named = crate::libraries::product::product_of(&checkout.root).unwrap();
    let runner = crate::tools::product::runner_script(&named);
    assert!(scripts(&checkout).iter().any(|s| s.ends_with(runner)));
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
    // Layer-tag problems always fail; the flag that claimed to require them is gone.
    assert_eq!(run(&["--require-layer-tags".to_string()]).unwrap(), 2);
    assert_eq!(run(&["--temp-sites".to_string()]).unwrap(), 2);
}

/// Review round 6: the OVCS branch kept release 10.1's enum schema, which
/// nothing read or regenerated there. Each line holds its own file alone.
#[test]
fn the_enum_schemas_hold_this_products_file_alone() {
    let checkout = checkout();
    let product = crate::libraries::product::product_of(&checkout.root).unwrap();
    assert_eq!(
        enum_schema_problems(&checkout.battery(), &product),
        Vec::<String>::new()
    );
    let directory = tempfile::tempdir().unwrap();
    let schemas = directory.path().join("coverage/rust-enums");
    std::fs::create_dir_all(&schemas).unwrap();
    for name in ["ovcs.json", "ovcs.json.license", "release-10.1.json"] {
        std::fs::write(schemas.join(name), "{}").unwrap();
    }
    let found = enum_schema_problems(directory.path(), "ovcs");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("coverage/rust-enums/release-10.1.json: only ovcs.json belongs here")
    );
    let missing = enum_schema_problems(directory.path(), "release-10.1");
    assert!(
        missing
            .iter()
            .any(|p| p.contains("ovcs.json: only release-10.1.json")),
        "{missing:?}"
    );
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
fn the_battery_holds_no_python_file() {
    let checkout = checkout();
    assert_eq!(python_problems(&checkout), Vec::<String>::new());
    let directory = tempfile::tempdir().unwrap();
    let robot = directory.path().join("scripts/e2e/robot/battery/common");
    std::fs::create_dir_all(robot.join("__pycache__")).unwrap();
    std::fs::write(robot.join("BatteryElection.py"), "").unwrap();
    std::fs::write(robot.join("__pycache__/cached.py"), "").unwrap();
    std::fs::write(robot.join("requirements.txt"), "").unwrap();
    std::fs::write(robot.join("battery.robot"), "").unwrap();
    let other = Checkout {
        root: directory.path().canonicalize().unwrap(),
    };
    assert_eq!(
        python_problems(&other),
        [
            "scripts/e2e/robot/battery/common/BatteryElection.py: the battery runs on step-robot; remove this Python file",
            "scripts/e2e/robot/battery/common/requirements.txt: the battery runs on step-robot; remove this Python file",
        ]
    );
}

// The rules on a synthetic workflow and battery.

const SUITE: &str = "*** Test Cases ***\nCore case\n    [Tags]    lane-core\n    No Operation\n\nStack case\n    [Tags]    lane-stack\n    No Operation\n";
const PLURALITY: &str = "*** Test Cases ***\nFive ballots\n    No Operation\n";

/// A workflow that derives its matrix and the aggregate's expected shards from the plan.
fn derived_workflow(plan: &str) -> String {
    format!(
        "jobs:\n  plan:\n    steps:\n      - run: step-robot select --plan {plan} --github-output \"$GITHUB_OUTPUT\"\n  battery:\n    strategy:\n      matrix:\n        include: ${{{{ fromJSON(needs.plan.outputs.matrix) }}}}\n\n  coverage:\n    env:\n      ROBOT_SHARDS: ${{{{ needs.plan.outputs.shards }}}}\n    steps:\n      - run: step-robot coverage --strict\n"
    )
}

struct Shards {
    _directory: tempfile::TempDir,
    base: PathBuf,
    plurality: PathBuf,
    plan: PathBuf,
    workflow: PathBuf,
    shards: Vec<Json>,
}

impl Shards {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_path_buf();
        let base = root.join("battery");
        std::fs::create_dir_all(base.join("fam")).unwrap();
        std::fs::write(base.join("fam/fam.robot"), SUITE).unwrap();
        std::fs::create_dir(base.join("other")).unwrap();
        std::fs::write(
            base.join("other/other.robot"),
            SUITE
                .replace("lane-stack", "lane-core")
                .replace("Stack", "More"),
        )
        .unwrap();
        let plurality = root.join("plurality.robot");
        std::fs::write(&plurality, PLURALITY).unwrap();
        Self {
            _directory: directory,
            base,
            plurality,
            plan: root.join("battery-shards.json"),
            workflow: root.join("robot-election.yml"),
            shards: vec![
                serde_json::json!({"shard": "core-fam", "lanes": "core", "paths": ["fam"]}),
                serde_json::json!({"shard": "stack-fam", "lanes": "stack", "paths": ["fam"]}),
                serde_json::json!({"shard": "core-other", "lanes": "core", "paths": ["other"]}),
            ],
        }
    }

    fn with(&self, extra: &[Json]) -> Vec<Json> {
        self.shards.iter().chain(extra).cloned().collect()
    }

    fn problems(&self, shards: Option<&[Json]>, workflow: Option<&str>) -> Vec<String> {
        let shards = shards.unwrap_or(&self.shards);
        std::fs::write(
            &self.plan,
            serde_json::json!({ "shards": shards }).to_string(),
        )
        .unwrap();
        let workflow =
            workflow.map_or_else(|| derived_workflow("battery-shards.json"), String::from);
        std::fs::write(&self.workflow, workflow).unwrap();
        shard_problems(
            &checkout(),
            &self.plan,
            &self.workflow,
            &self.base,
            &self.plurality,
        )
    }

    fn plan_name(&self) -> String {
        checkout().relative(&self.plan)
    }
}

#[test]
fn a_complete_plan_and_a_derived_workflow_pass() {
    assert_eq!(Shards::new().problems(None, None), Vec::<String>::new());
}

#[test]
fn each_case_in_exactly_one_shard() {
    let shards = Shards::new();
    let found = shards.problems(Some(&shards.shards[..2]), None);
    assert!(found
        .iter()
        .any(|p| p.contains("other.robot") && p.contains("'Core case'") && p.contains("0 shards")));
    let twice = shards.problems(
        Some(
            &shards.with(&[serde_json::json!({"shard": "core-all", "lanes": "core", "paths": []})]),
        ),
        None,
    );
    assert!(twice.iter().any(|p| p.contains("runs in 2 shards")));
}

#[test]
fn a_shard_that_selects_no_case_fails() {
    let shards = Shards::new();
    let found = shards.problems(
        Some(&shards.with(&[
            serde_json::json!({"shard": "browser-fam", "lanes": "browser", "paths": ["fam"]}),
        ])),
        None,
    );
    assert_eq!(
        found,
        [format!(
            "{}: shard browser-fam selects no case",
            shards.plan_name()
        )]
    );
}

#[test]
fn the_plurality_shard_runs_the_plurality_story_with_its_electorate() {
    let shards = Shards::new();
    let all = shards.with(&[serde_json::json!({"shard": "plurality", "lanes": "plurality", "paths": [], "electorate": 1000})]);
    assert_eq!(shards.problems(Some(&all), None), Vec::<String>::new());
    std::fs::write(&shards.plurality, "*** Test Cases ***\n").unwrap();
    assert_eq!(
        shards.problems(Some(&all), None),
        [format!(
            "{}: shard plurality selects no case",
            shards.plan_name()
        )]
    );
}

#[test]
fn a_malformed_or_duplicate_shard_fails() {
    let shards = Shards::new();
    for (extra, wanted) in [
        (shards.shards[0].clone(), "core-fam is listed twice"),
        (
            serde_json::json!({"shard": "x", "lanes": "core,nightly", "paths": []}),
            "unknown lane",
        ),
        (
            serde_json::json!({"shard": "x", "lanes": "core", "paths": ["absent"]}),
            "does not exist",
        ),
        (
            serde_json::json!({"shard": "x", "lanes": "core", "paths": "fam"}),
            "paths must be a list",
        ),
    ] {
        let found = shards.problems(Some(&shards.with(&[extra])), None);
        assert!(
            found.iter().any(|p| p.contains(wanted)),
            "{wanted}: {found:?}"
        );
    }
}

#[test]
fn a_workflow_matrix_that_is_not_the_plan_fails() {
    let shards = Shards::new();
    let workflow = derived_workflow("battery-shards.json");
    let fixed = workflow.replace(
        "include: ${{ fromJSON(needs.plan.outputs.matrix) }}",
        "include:\n          - shard: core-fam\n            lanes: core\n            paths: 'fam'",
    );
    assert!(shards
        .problems(None, Some(&fixed))
        .iter()
        .any(|p| p.contains("matrix")));
    let listed = workflow.replace(
        "${{ needs.plan.outputs.shards }}",
        "core-fam=core stack-fam=stack",
    );
    assert!(shards
        .problems(None, Some(&listed))
        .iter()
        .any(|p| p.contains("ROBOT_SHARDS")));
    let other = derived_workflow("other-plan.json");
    assert!(shards
        .problems(None, Some(&other))
        .iter()
        .any(|p| p.contains("--plan")));
}

#[test]
fn a_missing_plan_or_workflow_is_a_problem_not_a_crash() {
    let shards = Shards::new();
    let missing = shards.workflow.with_file_name("absent.yml");
    let checkout = checkout();
    std::fs::write(&shards.workflow, derived_workflow("battery-shards.json")).unwrap();
    assert_eq!(
        shard_problems(
            &checkout,
            &missing,
            &shards.workflow,
            &shards.base,
            &shards.plurality
        ),
        [format!("{}: no such shard plan", missing.display())]
    );
    std::fs::write(
        &shards.plan,
        serde_json::json!({ "shards": shards.shards }).to_string(),
    )
    .unwrap();
    assert_eq!(
        shard_problems(
            &checkout,
            &shards.plan,
            &missing,
            &shards.base,
            &shards.plurality
        ),
        [format!("{}: no such workflow", missing.display())]
    );
}

#[test]
fn each_product_selection_is_partitioned_on_its_own() {
    // A case only one product runs still lands in one shard of that product's selection, and a
    // shard whose only cases belong to the other product selects nothing for this one.
    let shards = Shards::new();
    std::fs::write(
        shards.base.join("fam/fam.robot"),
        SUITE.replace("lane-stack", "lane-stack    product:ovcs"),
    )
    .unwrap();
    assert_eq!(
        shards.problems(None, None),
        [format!(
            "release-10.1 selection: {}: shard stack-fam selects no case",
            shards.plan_name()
        )]
    );
    let both =
        shards.with(&[serde_json::json!({"shard": "stack-all", "lanes": "stack", "paths": []})]);
    let found = shards.problems(Some(&both), None);
    assert!(
        found
            .iter()
            .any(|p| p.starts_with("ovcs selection: ") && p.contains("runs in 2 shards")),
        "{found:?}"
    );
}

fn product_tag_problems(tags: &str) -> Vec<String> {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir(directory.path().join("fam")).unwrap();
    std::fs::write(
        directory.path().join("fam/fam.robot"),
        format!("*** Test Cases ***\nTagged case\n    [Tags]    lane-core    layer:core-library    {tags}\n    No Operation\n"),
    )
    .unwrap();
    let (mut lanes, layers) = lane_problems(directory.path());
    lanes.extend(layers);
    lanes
}

#[test]
fn no_tag_or_one_known_product_tag_passes() {
    for tags in ["", "product:ovcs", "product:release-10.1"] {
        assert_eq!(product_tag_problems(tags), Vec::<String>::new(), "{tags}");
    }
}

#[test]
fn two_or_unknown_product_tags_fail() {
    for tags in ["product:ovcs    product:release-10.1", "product:10.1"] {
        let found = product_tag_problems(tags);
        assert!(found.iter().any(|p| p.contains("product tag")), "{found:?}");
    }
}

#[test]
fn the_product_file_names_a_known_product() {
    use std::ffi::OsStr;
    if crate::test_support::in_child(
        module_path!(),
        "the_product_file_names_a_known_product",
        &[("STEP_E2E_PRODUCT", OsStr::new("release-10.1"))],
    ) {
        assert_eq!(product_problems(&checkout().root), Vec::<String>::new());
    }
}

#[test]
fn an_unknown_product_is_a_problem() {
    use std::ffi::OsStr;
    if crate::test_support::in_child(
        module_path!(),
        "an_unknown_product_is_a_problem",
        &[("STEP_E2E_PRODUCT", OsStr::new("10.1"))],
    ) {
        assert!(!product_problems(&checkout().root).is_empty());
    }
}

#[test]
fn every_runner_script_is_checked() {
    // Each product branch has its own runner scripts; every one of them is checked.
    let checkout = checkout();
    let names: BTreeSet<String> = scripts(&checkout)
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    for name in ["run.sh", "build.sh", "free_space.sh"] {
        assert!(names.contains(name), "{name}");
    }
}

#[test]
fn a_case_left_out_by_its_shards_credential_issuer_runs_nowhere() {
    let shards = Shards::new();
    let suite = shards.base.join("fam/fam.robot");
    std::fs::write(
        &suite,
        format!("{SUITE}\nIssuer case\n    [Tags]    lane-core    needs-credential-issuer\n    No Operation\n"),
    )
    .unwrap();
    // core-fam has no issuer (none): run-battery.sh leaves the case out there.
    let found = shards.problems(None, None);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains("'Issuer case' (lane-core) runs in 0 shards"),
        "{found:?}"
    );
    let mut with_issuer = shards.shards.clone();
    with_issuer[0]["credential_issuer"] = serde_json::json!("test");
    assert_eq!(
        shards.problems(Some(&with_issuer), None),
        Vec::<String>::new()
    );
    // Under the test issuer, a case that needs no issuer is left out instead.
    std::fs::write(
        &suite,
        SUITE.replace("lane-core", "lane-core    needs-no-credential-issuer"),
    )
    .unwrap();
    let found = shards.problems(Some(&with_issuer), None);
    assert!(
        found
            .iter()
            .any(|p| p.contains("'Core case' (lane-core) runs in 0 shards")),
        "{found:?}"
    );
    with_issuer[0]["credential_issuer"] = serde_json::json!("vault");
    let found = shards.problems(Some(&with_issuer), None);
    assert_eq!(
        found,
        [format!(
            "{}: shard core-fam has an unknown credential issuer: 'vault' (none or test)",
            shards.plan_name()
        )]
    );
}
