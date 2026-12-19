// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot check-harness`: supplementary harness checks that need no
//! stack. Ported from `scripts/e2e/robot/battery/coverage/check_harness.py`.
//!
//! - Test-support Rust tools are cargo examples of release crates, built with
//!   the release lock and vendored sources: no Cargo.lock or Cargo.toml may
//!   live under scripts/e2e.
//! - Every battery case carries exactly one lane tag and exactly one
//!   `layer:<evidence layer>` tag, equal to the layer of every evidence entry
//!   that names the case, and at most one `product:<product>` tag naming a
//!   known product; `STEP_E2E_PRODUCT` or scripts/e2e/product names one of
//!   them. An evidence entry's optional `product` names a known product too.
//! - Battery examples of release crates (packages/*/examples/battery_*) are
//!   rustfmt-clean.
//! - `coverage/rust-enums/` holds this product's enum schema alone: the variant
//!   check reads and the enum schema case regenerates no other product's.
//! - The runner scripts use no Bash 4 syntax: they must run under the Bash 3.2
//!   that macOS ships.
//! - The .robot battery runs on step-robot alone: no Python file and no pip
//!   requirements file lives under scripts/e2e/robot.
//! - For each product, every battery case that product runs (no
//!   `product:<other>` tag) lands in exactly one CI shard whose lanes include
//!   its lane tag and whose voter credential issuer (`credential_issuer`,
//!   `none` or `test`) the runner does not leave it out under
//!   (`needs-credential-issuer`, `needs-no-credential-issuer`), every shard
//!   selects at least one case, and the aggregate
//!   coverage job expects exactly the matrix shards with their lanes.
//!
//! The Python version also read the Python keyword libraries' syntax trees.
//! Those libraries are gone; the Rust libraries' compiler and
//! `libraries::scratch` cover what those checks guarded.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use anyhow::Result;
use clap::Parser;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value as Json;

use super::coverage::LAYERS;
use super::robot_data::{self, Case};
use super::select::{issuer_exclusion, NO_ISSUER};
use crate::libraries::product::{self, PRODUCTS};
use crate::libraries::py::{self, repr_list, repr_str};

const LANE_TAGS: [&str; 3] = ["lane-core", "lane-stack", "lane-browser"];
const PRODUCT_TAG: &str = "product:";
const SHARD_LANES: [&str; 4] = ["core", "plurality", "stack", "browser"];
/// The shard's credential issuer as the plan names it (`none` when it names none).
fn credential_issuer(shard: &Json) -> String {
    shard
        .get("credential_issuer")
        .map_or_else(|| NO_ISSUER.to_string(), py::str)
}

/// The tag of the cases a shard leaves out for its credential issuer, if the issuer is known.
fn left_out_for_issuer(shard: &Json) -> Option<&'static str> {
    issuer_exclusion(&credential_issuer(shard))
}
/// What the workflow must contain so its matrix and its aggregate derive from the plan job.
const DERIVED: [(&str, &str); 2] = [
    (
        "matrix",
        "include: ${{ fromJSON(needs.plan.outputs.matrix) }}",
    ),
    (
        "ROBOT_SHARDS",
        "ROBOT_SHARDS: ${{ needs.plan.outputs.shards }}",
    ),
];

#[allow(clippy::expect_used)]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

static BASH4: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("mapfile or readarray", r"\b(mapfile|readarray)\b"),
        (
            "associative array",
            r"\b(declare|local|typeset)\s+-[a-zA-Z]*A",
        ),
        (
            "name reference",
            r"\b(declare|local|typeset)\s+-[a-zA-Z]*n\b",
        ),
        (
            "case conversion expansion",
            r"\$\{[A-Za-z_][A-Za-z_0-9]*(\[[^\]]*\])?(,,?|\^\^?)",
        ),
        (
            "transformation expansion",
            r"\$\{[A-Za-z_][A-Za-z_0-9]*(\[[^\]]*\])?@[QEPAaKUuL]\}",
        ),
        ("&>> redirection", r"&>>"),
        ("|& pipe", r"\|&"),
        ("negative array index", r"\[-\d+\]\}"),
        ("wait -n", r"\bwait\s+-n\b"),
        ("[[ -v ]] test", r"\[\[\s+-v\b"),
        ("coproc", r"\bcoproc\b"),
        ("globstar or lastpipe", r"shopt\s+-s\s+(globstar|lastpipe)"),
    ]
    .into_iter()
    .map(|(name, pattern)| (name, regex(pattern)))
    .collect()
});

/// The checkout's paths.
pub struct Checkout {
    pub root: PathBuf,
}

impl Checkout {
    /// The checkout the working directory is in.
    pub fn here() -> Self {
        let root = super::root();
        Self {
            root: root.canonicalize().unwrap_or(root),
        }
    }

    fn harness(&self) -> PathBuf {
        self.root.join("scripts/e2e")
    }

    fn battery(&self) -> PathBuf {
        self.root.join("scripts/e2e/robot/battery")
    }

    fn workflow(&self) -> PathBuf {
        self.root.join(".github/workflows/robot-election.yml")
    }

    fn plan(&self) -> PathBuf {
        self.root.join("scripts/e2e/battery-shards.json")
    }

    fn plurality(&self) -> PathBuf {
        self.root.join("scripts/e2e/robot/plurality.robot")
    }

    /// A path relative to the checkout when it lies inside it.
    fn relative(&self, path: &Path) -> String {
        super::display_from(&self.root, path)
    }
}

/// Every file under `directory` (recursively) whose name matches, sorted by path.
fn files_named(directory: &Path, matches: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(path);
            } else if matches(&entry.file_name().to_string_lossy()) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Cargo workspaces and crates that do not belong under scripts/e2e.
pub fn stray_workspaces(base: &Path) -> Vec<String> {
    let mut problems: Vec<String> = files_named(base, &|name| name == "Cargo.lock")
        .into_iter()
        .map(|path| format!("{}: own lock file", path.display()))
        .collect();
    static WORKSPACE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?m)^\s*\[workspace\]"));
    for manifest in files_named(base, &|name| name == "Cargo.toml") {
        let text = std::fs::read_to_string(&manifest).unwrap_or_default();
        if WORKSPACE.is_match(&text) {
            problems.push(format!("{}: own [workspace]", manifest.display()));
        } else {
            problems.push(format!(
                "{}: standalone crate; use a release crate example",
                manifest.display()
            ));
        }
    }
    problems
}

/// `STEP_E2E_PRODUCT` or scripts/e2e/product names a known product.
pub fn product_problems(root: &Path) -> Vec<String> {
    match product::product_of(root) {
        Ok(_) => vec![],
        Err(error) => vec![error.message],
    }
}

/// The enum schemas the variant check reads hold this product's file only:
/// another product's file there is read and regenerated by nothing, so it
/// would rot unnoticed (`coverage/rust-enums/<product>.json`).
pub fn enum_schema_problems(battery: &Path, product: &str) -> Vec<String> {
    let directory = battery.join(crate::tools::coverage::ENUM_SCHEMA_DIR);
    let own = format!("{product}.json");
    let mut names: Vec<String> = std::fs::read_dir(&directory)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut problems: Vec<String> = names
        .iter()
        .filter(|name| **name != own && **name != format!("{own}.license"))
        .map(|name| {
            format!(
                "{}/{name}: only {own} belongs here: the variant check reads and the enum schema case regenerates this product's schema alone, so another file is checked by nothing",
                crate::tools::coverage::ENUM_SCHEMA_DIR
            )
        })
        .collect();
    if !names.contains(&own) {
        problems.push(format!(
            "{}/{own} is missing: the variant check reads it",
            crate::tools::coverage::ENUM_SCHEMA_DIR
        ));
    }
    problems
}

fn product_names(case: &Case) -> Vec<String> {
    let mut named: Vec<String> = case
        .tags
        .iter()
        .filter_map(|tag| tag.strip_prefix(PRODUCT_TAG).map(String::from))
        .collect();
    named.sort();
    named
}

fn lanes_of(case: &Case) -> Vec<String> {
    let mut lanes: Vec<String> = LANE_TAGS
        .iter()
        .filter(|lane| case.has(lane))
        .map(|lane| (*lane).to_string())
        .collect();
    lanes.sort();
    lanes
}

/// A list of optional layers as Python prints it, None sorted first.
fn repr_layers(layers: &BTreeSet<Option<String>>) -> String {
    let items: Vec<String> = layers
        .iter()
        .map(|layer| {
            layer
                .as_deref()
                .map_or_else(|| "None".to_string(), repr_str)
        })
        .collect();
    format!("[{}]", items.join(", "))
}

/// Lane and product tag problems, and layer tag problems, of the battery.
pub fn lane_problems(base: &Path) -> (Vec<String>, Vec<String>) {
    if !base.is_dir() || files_named(base, &|name| name.ends_with(".robot")).is_empty() {
        return (vec![], vec![]);
    }
    let known = PRODUCTS.join(", ");
    let mut problems = Vec::new();
    let mut claimed: BTreeMap<(String, String), BTreeSet<Option<String>>> = BTreeMap::new();
    let mut evidence_files: Vec<PathBuf> = std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("evidence.json"))
        .filter(|path| path.is_file())
        .collect();
    evidence_files.sort();
    for path in evidence_files {
        let entries: Json = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Json::Array(vec![]));
        for (number, entry) in entries.as_array().into_iter().flatten().enumerate() {
            if let Some(named) = entry.get("product") {
                if !named
                    .as_str()
                    .is_some_and(|named| PRODUCTS.contains(&named))
                {
                    problems.push(format!(
                        "{}#{number}: unknown product {}, expected one of {known}",
                        super::relative(&path),
                        py::repr(named)
                    ));
                }
            }
            let text = |key: &str| {
                entry
                    .get(key)
                    .map(py::str)
                    .filter(|_| truthy(entry.get(key)))
            };
            if let (Some(suite), Some(case)) = (text("suite"), text("case")) {
                claimed
                    .entry((suite, case))
                    .or_default()
                    .insert(entry.get("layer").and_then(Json::as_str).map(String::from));
            }
        }
    }
    let mut layer_problems = Vec::new();
    for case in robot_data::cases(base).unwrap_or_default() {
        let place = format!("{}: {}", case.source, repr_str(&case.name));
        let lanes = lanes_of(&case);
        if lanes.len() != 1 {
            problems.push(format!("{place} has lane tags {}", repr_list(&lanes)));
        }
        let named = product_names(&case);
        if named.len() > 1 || !named.iter().all(|name| PRODUCTS.contains(&name.as_str())) {
            problems.push(format!(
                "{place} needs at most one product tag naming one of {known}, has {}",
                repr_list(&named)
            ));
        }
        let layers: BTreeSet<String> = case
            .tags
            .iter()
            .filter_map(|tag| tag.strip_prefix("layer:").map(String::from))
            .collect();
        let sorted: Vec<&String> = layers.iter().collect();
        if layers.len() != 1 || !layers.iter().all(|layer| LAYERS.contains(&layer.as_str())) {
            layer_problems.push(format!(
                "{place} needs exactly one known layer: tag, has {}",
                repr_list(&sorted)
            ));
        }
        if let Some(evidence) = claimed.get(&(case.source.clone(), case.name.clone())) {
            let own: BTreeSet<Option<String>> = layers.iter().cloned().map(Some).collect();
            if !evidence.is_empty() && *evidence != own {
                layer_problems.push(format!(
                    "{place} is tagged {} but its evidence says {}",
                    repr_list(&sorted),
                    repr_layers(evidence)
                ));
            }
        }
    }
    (problems, layer_problems)
}

/// Python's truth of a JSON value.
fn truthy(value: Option<&Json>) -> bool {
    match value {
        None | Some(Json::Null | Json::Bool(false)) => false,
        Some(Json::String(text)) => !text.is_empty(),
        Some(Json::Array(items)) => !items.is_empty(),
        Some(Json::Object(items)) => !items.is_empty(),
        Some(Json::Number(number)) => number.as_f64() != Some(0.0),
        Some(Json::Bool(true)) => true,
    }
}

/// Bash 4 syntax in the runner scripts.
pub fn bash_problems(checkout: &Checkout, scripts: &[PathBuf]) -> Vec<String> {
    let mut problems = Vec::new();
    for script in scripts {
        let text = std::fs::read_to_string(script).unwrap_or_default();
        for (number, line) in py::splitlines(&text).into_iter().enumerate() {
            let code = line.split(" #").next().unwrap_or_default();
            if code.trim_start().starts_with('#') {
                continue;
            }
            for (name, pattern) in BASH4.iter() {
                if pattern.is_match(code) {
                    problems.push(format!(
                        "{}:{}: {name} needs Bash 4",
                        checkout.relative(script),
                        number + 1
                    ));
                }
            }
        }
    }
    problems
}

/// The runner scripts: every scripts/e2e/*.sh.
pub fn scripts(checkout: &Checkout) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(checkout.harness())
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sh"))
        .collect();
    found.sort();
    found
}

/// Python files and pip requirements under scripts/e2e/robot: the battery runs on step-robot,
/// which resolves a `Library` import by its name, so none is needed.
pub fn python_problems(checkout: &Checkout) -> Vec<String> {
    files_named(&checkout.harness().join("robot"), &|name| {
        name.ends_with(".py") || (name.starts_with("requirements") && name.ends_with(".txt"))
    })
    .into_iter()
    .filter(|path| {
        !path
            .components()
            .any(|part| part.as_os_str() == "__pycache__")
    })
    .map(|path| {
        format!(
            "{}: the battery runs on step-robot; remove this Python file",
            checkout.relative(&path)
        )
    })
    .collect()
}

/// A value of the plan as Python's str() shows it.
fn shown(value: Option<&Json>) -> String {
    value.map_or_else(|| "None".to_string(), py::str)
}

/// The CI shard plan partitions the battery: each lane-tagged case runs in
/// exactly one shard that runs its lane, every shard selects a case (the
/// plurality shard, the plurality story), and the workflow's matrix and
/// expected shards derive from the plan instead of restating it.
#[allow(clippy::too_many_lines)]
pub fn shard_problems(
    checkout: &Checkout,
    plan: &Path,
    workflow: &Path,
    base: &Path,
    plurality: &Path,
) -> Vec<String> {
    let plan_name = checkout.relative(plan);
    if !plan.is_file() {
        return vec![format!("{plan_name}: no such shard plan")];
    }
    let Ok(text) = std::fs::read_to_string(workflow) else {
        return vec![format!("{}: no such workflow", checkout.relative(workflow))];
    };
    let shards: Vec<Json> = std::fs::read_to_string(plan)
        .ok()
        .and_then(|text| serde_json::from_str::<Json>(&text).ok())
        .and_then(|plan| plan.get("shards").and_then(Json::as_array).cloned())
        .unwrap_or_default();
    if shards.is_empty() {
        return vec![format!("{plan_name}: no shards")];
    }
    let mut problems = Vec::new();
    let mut names = BTreeSet::new();
    for shard in &shards {
        let name = shown(shard.get("shard"));
        let lanes = shard.get("lanes").map(py::str).unwrap_or_default();
        if !names.insert(name.clone()) {
            problems.push(format!("{plan_name}: shard {name} is listed twice"));
        }
        let Some(paths) = shard.get("paths").and_then(Json::as_array) else {
            problems.push(format!("{plan_name}: shard {name}: paths must be a list"));
            continue;
        };
        if lanes.is_empty() || lanes.split(',').any(|lane| !SHARD_LANES.contains(&lane)) {
            problems.push(format!(
                "{plan_name}: shard {name} has an unknown lane: {}",
                repr_str(&lanes)
            ));
        }
        if left_out_for_issuer(shard).is_none() {
            problems.push(format!(
                "{plan_name}: shard {name} has an unknown credential issuer: {} (none or test)",
                repr_str(&credential_issuer(shard))
            ));
        }
        for path in paths {
            let path = py::str(path);
            if path.split('/').any(|part| part == "..") || !base.join(&path).exists() {
                problems.push(format!(
                    "{plan_name}: shard {name} runs {path}, which does not exist"
                ));
            }
        }
    }
    if !problems.is_empty() {
        return problems;
    }
    let mut found: BTreeMap<PathBuf, Vec<Case>> = BTreeMap::new();
    let mut by_product: IndexMap<String, Vec<&str>> = IndexMap::new();
    // Credential issuers are set up for the checkout's own product only; with no known
    // product, every product's selection must respect them.
    let own_product = product::product_of(&checkout.root).ok();
    for product in PRODUCTS {
        let issuer_applies = own_product.as_deref().is_none_or(|own| own == product);
        // A product's run leaves out the cases tagged for the other product (the runner's --exclude).
        let excluded: Vec<String> = PRODUCTS
            .iter()
            .filter(|other| **other != product)
            .map(|other| format!("{PRODUCT_TAG}{other}"))
            .collect();
        let mut runs = |target: &Path| -> Vec<Case> {
            found
                .entry(target.to_path_buf())
                .or_insert_with(|| robot_data::cases(target).unwrap_or_default())
                .iter()
                .filter(|case| !excluded.iter().any(|tag| case.has(tag)))
                .cloned()
                .collect()
        };
        let every = runs(base);
        let mut placed: IndexMap<(String, String), Vec<String>> = every
            .iter()
            .map(|case| ((case.source.clone(), case.name.clone()), vec![]))
            .collect();
        let mut selected = BTreeSet::new();
        for shard in &shards {
            let name = shown(shard.get("shard"));
            let lanes: Vec<String> = shard
                .get("lanes")
                .map(py::str)
                .unwrap_or_default()
                .split(',')
                .map(String::from)
                .collect();
            let left_out = if issuer_applies {
                left_out_for_issuer(shard).unwrap_or_default()
            } else {
                ""
            };
            if lanes.iter().any(|lane| lane == "plurality")
                && plurality.is_file()
                && runs(plurality).iter().any(|case| !case.has(left_out))
            {
                selected.insert(name.clone());
            }
            let wanted: Vec<String> = lanes.iter().map(|lane| format!("lane-{lane}")).collect();
            let paths: Vec<PathBuf> = shard
                .get("paths")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .map(|path| base.join(py::str(path)))
                .collect();
            let targets = if paths.is_empty() {
                vec![base.to_path_buf()]
            } else {
                paths
            };
            for target in targets {
                for case in runs(&target) {
                    if wanted.iter().any(|tag| case.has(tag)) && !case.has(left_out) {
                        if let Some(shards) =
                            placed.get_mut(&(case.source.clone(), case.name.clone()))
                        {
                            shards.push(name.clone());
                        }
                        selected.insert(name.clone());
                    }
                }
            }
        }
        let mut here = Vec::new();
        for case in &every {
            let lanes = lanes_of(case);
            let place = &placed[&(case.source.clone(), case.name.clone())];
            if !lanes.is_empty() && place.len() != 1 {
                let mut sorted = place.clone();
                sorted.sort();
                here.push(format!(
                    "{}: {} ({}) runs in {} shards: {}",
                    case.source,
                    repr_str(&case.name),
                    lanes.join(", "),
                    place.len(),
                    repr_list(&sorted)
                ));
            }
        }
        for shard in &shards {
            let name = shown(shard.get("shard"));
            if !selected.contains(&name) {
                here.push(format!("{plan_name}: shard {name} selects no case"));
            }
        }
        for problem in here {
            by_product.entry(problem).or_default().push(product);
        }
    }
    // A problem of every product's selection is reported once; one of a single product names it.
    for (problem, products) in by_product {
        if products.len() == PRODUCTS.len() {
            problems.push(problem);
        } else {
            problems.push(format!("{} selection: {problem}", products.join(", ")));
        }
    }
    let workflow_name = checkout.relative(workflow);
    static STATIC_MATRIX: LazyLock<Regex> = LazyLock::new(|| regex(r"(?m)^\s*- shard: "));
    if STATIC_MATRIX.is_match(&text) {
        problems.push(format!(
            "{workflow_name}: a static shard matrix restates {plan_name}; derive it from the plan job"
        ));
    }
    for (what, expected) in DERIVED {
        if !text.contains(expected) {
            problems.push(format!(
                "{workflow_name}: the {what} does not derive from the plan job ({expected})"
            ));
        }
    }
    let plan_argument = if plan.starts_with(&checkout.root) {
        plan_name.clone()
    } else {
        plan.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    if !text.contains(&format!("--plan {plan_argument}")) {
        problems.push(format!(
            "{workflow_name}: the plan job does not select from --plan {plan_name}"
        ));
    }
    problems
}

/// The battery examples of release crates: packages/*/examples/battery_*.
pub fn battery_examples(packages: &Path) -> Vec<PathBuf> {
    let mut examples: Vec<PathBuf> = std::fs::read_dir(packages)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|package| {
            std::fs::read_dir(package.path().join("examples"))
                .into_iter()
                .flatten()
                .flatten()
        })
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("battery_"))
        })
        .collect();
    examples.sort();
    let mut found = Vec::new();
    for example in examples {
        if example.is_dir() {
            found.extend(files_named(&example, &|_| true));
        } else {
            found.push(example);
        }
    }
    found
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .collect()
}

/// The first executable of this name in the directories of a PATH value.
pub fn which(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt as _;
    std::env::split_paths(path)
        .map(|directory| directory.join(name))
        .find(|path| {
            path.metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// The rustfmt to use: `RUSTFMT`, else the first on PATH.
pub fn rustfmt_from_environment() -> Option<PathBuf> {
    std::env::var_os("RUSTFMT")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| which("rustfmt", &std::env::var_os("PATH")?))
}

/// `rustfmt --check` on the battery examples: the problems, and the note
/// printed when an unusable rustfmt skips the check.
///
/// rustup installs a rustfmt proxy even without the rustfmt component; that
/// proxy exits non-zero, so usability is probed with --version, without
/// letting rustup install the pinned toolchain. An unusable rustfmt skips the
/// check with a note, or fails it when required.
pub fn rustfmt_check(
    root: &Path,
    required: bool,
    files: &[PathBuf],
    rustfmt: Option<PathBuf>,
) -> (Vec<String>, Option<String>) {
    if files.is_empty() {
        return (vec![], None);
    }
    let probe = rustfmt.as_ref().map(|rustfmt| {
        Command::new(rustfmt)
            .arg("--version")
            .current_dir(root)
            .env("RUSTUP_AUTO_INSTALL", "0")
            .output()
    });
    let usable = matches!(&probe, Some(Ok(output)) if output.status.success());
    let shown = rustfmt
        .as_ref()
        .map(|rustfmt| rustfmt.display().to_string());
    let Some(rustfmt) = rustfmt.filter(|_| usable) else {
        let detail = match (&probe, shown) {
            (Some(Ok(output)), Some(shown)) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let stdout = String::from_utf8_lossy(&output.stdout);
                let said = if stderr.trim().is_empty() {
                    stdout.trim().to_string()
                } else {
                    stderr.trim().to_string()
                };
                let code = output
                    .status
                    .code()
                    .map_or_else(|| "a signal".to_string(), |code| code.to_string());
                match said.lines().next() {
                    Some(first) => format!(
                        "not usable ({shown} --version exits {code}: {})",
                        first.chars().take(200).collect::<String>()
                    ),
                    None => format!("not usable ({shown} --version exits {code})"),
                }
            }
            (Some(Err(error)), _) => format!("not usable ({error})"),
            _ => "not installed".to_string(),
        };
        let reason = format!(
            "rustfmt is {detail}; the rustfmt component is missing, install it with `rustup component add rustfmt`"
        );
        if required {
            return (vec![reason], None);
        }
        return (
            vec![],
            Some(format!(
                "Skipping the format check of the battery examples: {reason}"
            )),
        );
    };
    let result = Command::new(&rustfmt)
        .args(["--check", "--edition", "2021"])
        .args(files)
        .current_dir(root)
        .output();
    let output = match result {
        Ok(output) if output.status.success() => return (vec![], None),
        Ok(output) => output,
        Err(error) => return (vec![format!("rustfmt --check fails: {error}")], None),
    };
    static DIFF: LazyLock<Regex> = LazyLock::new(|| regex(r"(?m)^Diff in (\S+?)(?::\d+)? "));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let changed: BTreeSet<&str> = DIFF
        .captures_iter(&stdout)
        .filter_map(|capture| capture.get(1).map(|m| m.as_str()))
        .collect();
    let detail = if changed.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let said = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        said.chars().take(500).collect()
    } else {
        changed.into_iter().collect::<Vec<_>>().join(", ")
    };
    (vec![format!("rustfmt --check fails: {detail}")], None)
}

#[derive(Parser)]
#[command(
    name = "step-robot check-harness",
    about = "Supplementary harness checks that need no stack."
)]
struct Args {
    /// Fail when rustfmt is not installed instead of skipping the format check.
    #[arg(long)]
    require_rustfmt: bool,
}

/// Every problem, in the order they are printed.
pub fn problems(checkout: &Checkout, require_rustfmt: bool) -> Vec<String> {
    let (lanes, layers) = lane_problems(&checkout.battery());
    let mut problems = product_problems(&checkout.root);
    problems.extend(stray_workspaces(&checkout.harness()));
    if let Ok(product) = product::product_of(&checkout.root) {
        problems.extend(enum_schema_problems(&checkout.battery(), &product));
    }
    problems.extend(lanes);
    problems.extend(layers);
    problems.extend(bash_problems(checkout, &scripts(checkout)));
    problems.extend(python_problems(checkout));
    problems.extend(shard_problems(
        checkout,
        &checkout.plan(),
        &checkout.workflow(),
        &checkout.battery(),
        &checkout.plurality(),
    ));
    let (rustfmt, note) = rustfmt_check(
        &checkout.root,
        require_rustfmt,
        &battery_examples(&checkout.root.join("packages")),
        rustfmt_from_environment(),
    );
    if let Some(note) = note {
        eprintln!("{note}");
    }
    problems.extend(rustfmt);
    problems
}

/// `step-robot check-harness ARGS...`.
///
/// # Errors
/// Never: problems are printed and fail the run with status 1.
pub fn run(arguments: &[String]) -> Result<u8> {
    let args = match Args::try_parse_from(
        std::iter::once("step-robot check-harness".to_string()).chain(arguments.iter().cloned()),
    ) {
        Ok(args) => args,
        Err(error) => {
            let _ = error.print();
            return Ok(if error.use_stderr() { 2 } else { 0 });
        }
    };
    let found = problems(&Checkout::here(), args.require_rustfmt);
    for problem in &found {
        eprintln!("{problem}");
    }
    Ok(u8::from(!found.is_empty()))
}

#[cfg(test)]
mod tests;
