// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot select`: fail a run whose selection chose no case in any lane,
//! and choose the CI shards a run selects. Ported from `scripts/e2e/selection.py`.
//!
//! The battery runner (run-battery.sh on OVCS, run.sh on release 10.1) calls it
//! after its lanes, and run-battery.sh also after the lanes' dry runs in
//! --dry-run-only. Every lane runs with --runemptysuite, so a mistyped name,
//! tag or path would otherwise end in success with nothing run. The count comes
//! from each lane's output.xml statistics; a lane with no case is fine as long
//! as another lane ran one. Without --require only a run filtered by --test or
//! --include is checked; with it every run is, and --lanes and --paths name the
//! selection in the message.
//!
//! ```text
//! step-robot select [--require] [--lanes L] [--paths P] --test NAME --include TAG
//!     --target DIR_OR_SUITE OUTPUT.xml...
//! ```
//!
//! With --plan PLAN it instead prints the shards of the CI shard plan
//! (scripts/e2e/battery-shards.json) that a run selects, one "NAME LANES PATHS"
//! line each (PATHS "-" for the whole battery), and with --github-output FILE
//! writes the job outputs the workflow derives its matrix and its aggregate
//! from: matrix (JSON rows: shard, lanes, paths, electorate), shards
//! ("name=lanes ...") and lanes (their union). A shard runs when it shares a
//! lane with --lanes and a battery family (first directory of its paths) with
//! --paths; the whole-battery core shard narrows its paths to the families
//! asked for; the plurality shard ignores paths and runs when its lane is asked
//! for or nothing is filtered. Unknown lanes or families exit 2, a selection of
//! no shard exits 1 and writes nothing. Every shard leaves out the cases only
//! the other product line supports (tag product:<other>), as the battery runner
//! does.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use clap::Parser;
use indexmap::IndexMap;
use serde_json::{json, Value as Json};

use super::difflib::close_matches;
use super::robot_data;
use crate::libraries::product;
use crate::libraries::py::{self, repr_str, Dumps};
use crate::suite::{self, Selection};

/// The battery's lanes, in the order the runner runs them.
pub const LANES: [&str; 4] = ["core", "plurality", "stack", "browser"];
const DEFAULT_ELECTORATE: i64 = 5;
/// A shard's voter credential issuer (`credential_issuer` in the shard plan), and the tag
/// of the cases the battery runner leaves out under it (`STEP_E2E_CREDENTIAL_ISSUER`).
pub const CREDENTIAL_ISSUERS: [(&str, &str); 2] = [
    (NO_ISSUER, "needs-credential-issuer"),
    ("test", "needs-no-credential-issuer"),
];
/// The issuer of a shard whose plan row names none.
pub const NO_ISSUER: &str = "none";
const BROWSER_SETS: [&str; 2] = ["all", "pr"];

#[derive(Parser, Debug)]
#[command(
    name = "step-robot select",
    about = "Fail a run whose selection chose no case in any lane"
)]
struct Args {
    #[arg(long = "test")]
    test: Vec<String>,
    #[arg(long = "include")]
    include: Vec<String>,
    #[arg(long = "target")]
    target: Vec<PathBuf>,
    /// check even an unfiltered run
    #[arg(long)]
    require: bool,
    /// every output (one per lane) must select a case, not only all of them together:
    /// the run named its lanes
    #[arg(long = "each-lane")]
    each_lane: bool,
    #[arg(long, default_value = "")]
    lanes: String,
    #[arg(long, default_value = "")]
    paths: String,
    /// with --require: every output must record this Electorate metadata
    #[arg(long)]
    electorate: Option<i64>,
    /// select from this CI shard plan
    #[arg(long)]
    plan: Option<PathBuf>,
    /// with --plan: append the job outputs here
    #[arg(long = "github-output")]
    github_output: Option<PathBuf>,
    /// with --plan: Robot --exclude
    #[arg(long = "exclude")]
    exclude: Vec<String>,
    /// with --plan: all or pr
    #[arg(long = "browser-set", default_value = "all")]
    browser_set: String,
    #[arg(long, hide = true)]
    battery: Option<PathBuf>,
    #[arg(long, hide = true)]
    plurality: Option<PathBuf>,
    outputs: Vec<PathBuf>,
}

/// Parses an output.xml.
fn document<'a>(text: &'a str, path: &Path) -> Result<roxmltree::Document<'a>> {
    roxmltree::Document::parse(text).with_context(|| format!("parsing {}", path.display()))
}

fn children<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &'a str,
) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> + 'a {
    node.children()
        .filter(move |child| child.has_tag_name(name))
}

/// Cases that ran (passed or failed) in each output's statistics, summed over
/// the lanes: skipped cases do not count, so an all-skipped lane selected nothing.
///
/// # Errors
/// When an output cannot be read.
pub fn selected(outputs: &[PathBuf]) -> Result<u64> {
    let mut total = 0;
    for output in outputs {
        let text = std::fs::read_to_string(output)
            .with_context(|| format!("reading {}", output.display()))?;
        let document = document(&text, output)?;
        let stat = children(document.root_element(), "statistics")
            .next()
            .and_then(|statistics| children(statistics, "total").next())
            .and_then(|totals| children(totals, "stat").next());
        if let Some(stat) = stat {
            for key in ["pass", "fail"] {
                total += stat
                    .attribute(key)
                    .unwrap_or("0")
                    .trim()
                    .parse::<u64>()
                    .with_context(|| format!("{}: {key} is not a count", output.display()))?;
            }
        }
    }
    Ok(total)
}

/// The lane an output is of: its file's name (`core.xml`, a dry run's), or for an
/// `output.xml` its directory's (`robot/core/output.xml`, a run's).
fn lane_of(output: &Path) -> String {
    let stem = output
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    if stem != "output" {
        return stem;
    }
    output
        .parent()
        .and_then(Path::file_name)
        .map_or(stem, |name| name.to_string_lossy().into_owned())
}

/// The lanes whose output selected no case.
///
/// # Errors
/// When an output cannot be read.
pub fn empty_lanes(outputs: &[PathBuf]) -> Result<Vec<String>> {
    let mut empty = Vec::new();
    for output in outputs {
        if selected(std::slice::from_ref(output))? == 0 {
            empty.push(lane_of(output));
        }
    }
    Ok(empty)
}

/// The Electorate metadata each output's top suite records.
fn electorates(outputs: &[PathBuf]) -> Result<Vec<Option<String>>> {
    let mut found = Vec::new();
    for output in outputs {
        let text = std::fs::read_to_string(output)
            .with_context(|| format!("reading {}", output.display()))?;
        let document = document(&text, output)?;
        let meta = children(document.root_element(), "suite")
            .flat_map(|suite| children(suite, "meta"))
            .find(|meta| meta.attribute("name") == Some("Electorate"));
        found.push(meta.and_then(|meta| meta.text().map(str::to_string)));
    }
    Ok(found)
}

/// Every case name and tag under the targets, sorted.
fn known(targets: &[PathBuf]) -> (Vec<String>, Vec<String>) {
    let mut names = BTreeSet::new();
    let mut tags = BTreeSet::new();
    for target in targets {
        for case in robot_data::cases(target).unwrap_or_default() {
            names.insert(case.name);
            tags.extend(case.tags);
        }
    }
    (names.into_iter().collect(), tags.into_iter().collect())
}

/// The message of a selection that chose no case.
pub fn message(
    tests: &[String],
    includes: &[String],
    targets: &[PathBuf],
    lanes: &str,
    paths: &str,
) -> String {
    let mut typed = Vec::new();
    if !lanes.is_empty() {
        typed.push(format!("--lanes {lanes}"));
    }
    if !paths.is_empty() {
        typed.push(format!("--paths {paths}"));
    }
    typed.extend(
        tests
            .iter()
            .map(|name| format!("--test {}", repr_str(name))),
    );
    typed.extend(
        includes
            .iter()
            .map(|tag| format!("--include {}", repr_str(tag))),
    );
    let typed = if typed.is_empty() {
        "(all cases)".to_string()
    } else {
        typed.join(" ")
    };
    let mut lines = vec![
        format!("The selection {typed} selected no case in any lane."),
        "Check the spelling and the shell quoting: a --test name must match a whole case name \
         (case-insensitive; * and ? are wildcards) and --include matches a tag."
            .to_string(),
    ];
    // Sorted by code point, as Python sorts them (UTF-8 byte order is the same).
    let (names, tags) = known(targets);
    for wanted in tests {
        let close = close_matches(wanted, &names, 3, 0.6);
        if !close.is_empty() {
            let shown: Vec<String> = close.iter().map(|name| repr_str(name)).collect();
            lines.push(format!(
                "Closest case names to {}: {}",
                repr_str(wanted),
                shown.join("; ")
            ));
        }
    }
    for wanted in includes {
        let close = close_matches(wanted, &tags, 3, 0.6);
        if !close.is_empty() {
            lines.push(format!(
                "Closest tags to {}: {}",
                repr_str(wanted),
                close.join(", ")
            ));
        }
    }
    lines.join("\n")
}

/// The shards of the CI shard plan, as written.
///
/// # Errors
/// When the plan cannot be read or has no `shards` list.
pub fn plan_shards(plan: &Path) -> Result<Vec<IndexMap<String, Json>>> {
    let text =
        std::fs::read_to_string(plan).with_context(|| format!("reading {}", plan.display()))?;
    let value: Json =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", plan.display()))?;
    let shards = value
        .get("shards")
        .and_then(Json::as_array)
        .ok_or_else(|| anyhow!("{}: no shards list", plan.display()))?;
    shards
        .iter()
        .map(|row| {
            row.as_object()
                .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .ok_or_else(|| anyhow!("{}: a shard is not an object", plan.display()))
        })
        .collect()
}

/// The part of a shard path (a family or a suite file; "" for the whole battery) a
/// requested path covers, or None.
pub fn intersection(shard_path: &str, wanted: &str) -> Option<String> {
    if shard_path.is_empty()
        || wanted == shard_path
        || wanted.starts_with(&format!("{shard_path}/"))
    {
        return Some(wanted.to_string());
    }
    if wanted.is_empty() || shard_path.starts_with(&format!("{wanted}/")) {
        return Some(shard_path.to_string());
    }
    None
}

/// The tag a stack under this voter credential issuer leaves out, if the issuer is known.
pub fn issuer_exclusion(issuer: &str) -> Option<&'static str> {
    CREDENTIAL_ISSUERS
        .iter()
        .find(|(known, _)| *known == issuer)
        .map(|(_, tag)| *tag)
}

/// Robot --include patterns of a lane, as the battery runner builds them.
pub fn lane_includes(lane: &str, includes: &[String], browser_set: &str) -> Vec<String> {
    if lane == "plurality" {
        return includes.to_vec();
    }
    let tag = match lane {
        "core" => "lane-core",
        "stack" => "lane-stack",
        "browser" if browser_set == "all" => "lane-browser",
        "browser" => "lane-browserANDpr",
        _ => "None",
    };
    if includes.is_empty() {
        vec![tag.to_string()]
    } else {
        includes
            .iter()
            .map(|include| format!("{tag}AND{include}"))
            .collect()
    }
}

/// How many cases Robot selects from the target with these filters.
///
/// # Errors
/// When the target holds no suite.
pub fn case_count(
    target: &Path,
    includes: &[String],
    excludes: &[String],
    tests: &[String],
) -> Result<usize> {
    let mut root = robot_data::suite(target)?;
    suite::try_filter(
        &mut root,
        &Selection {
            include: includes.to_vec(),
            exclude: excludes.to_vec(),
            tests: tests.to_vec(),
            suites: Vec::new(),
        },
    )?;
    Ok(root.test_count())
}

/// The filters of one plan selection.
pub struct Request<'a> {
    /// `--lanes`, comma-separated.
    pub lanes: &'a str,
    /// `--paths`, comma-separated.
    pub paths: &'a str,
    /// `--include` tags.
    pub includes: &'a [String],
    /// `--exclude` tags.
    pub excludes: &'a [String],
    /// `--test` names.
    pub tests: &'a [String],
    /// `all` or `pr`.
    pub browser_set: &'a str,
    /// The battery directory.
    pub battery: &'a Path,
    /// The plurality story.
    pub plurality: &'a Path,
    /// The product line under test.
    pub product: &'a str,
}

/// Why a plan selection is refused (exit 2) rather than empty.
#[derive(Debug)]
pub struct Refused(pub String);

fn text(value: Option<&Json>) -> String {
    value.map(py::str).unwrap_or_default()
}

/// The plan rows a run selects: each narrowed to the request's intersection with
/// its paths, and kept only when Robot selects a case there with the shard's lane,
/// issuer and the filters.
///
/// # Errors
/// [`Refused`] for an unknown lane, path, browser set or issuer; others when a suite
/// cannot be read.
pub fn chosen_shards(
    rows: &[IndexMap<String, Json>],
    request: &Request<'_>,
) -> Result<std::result::Result<Vec<IndexMap<String, Json>>, Refused>> {
    let wanted_lanes: Vec<&str> = request.lanes.split(',').filter(|l| !l.is_empty()).collect();
    let mut wanted: Vec<String> = Vec::new();
    for path in request.paths.split(',').filter(|p| !p.is_empty()) {
        let path = path.trim_matches('/').to_string();
        if !wanted.contains(&path) {
            wanted.push(path);
        }
    }
    let mut unknown: Vec<String> = wanted_lanes
        .iter()
        .filter(|lane| !LANES.contains(lane))
        .map(|lane| (*lane).to_string())
        .collect();
    unknown.extend(
        wanted
            .iter()
            .filter(|path| {
                path.split('/').any(|part| part == "..") || !request.battery.join(path).exists()
            })
            .cloned(),
    );
    if !BROWSER_SETS.contains(&request.browser_set) {
        unknown.push(format!("browser set {}", request.browser_set));
    }
    if !unknown.is_empty() {
        return Ok(Err(Refused(format!(
            "Unknown lane, battery path or browser set: {}",
            unknown.join(", ")
        ))));
    }
    let mut excludes = request.excludes.to_vec();
    excludes.push(format!(
        "{}{}",
        product::TAG_PREFIX,
        other_product(request.product)
    ));
    let mut picked = Vec::new();
    for row in rows {
        let lanes_text = text(row.get("lanes"));
        let row_lanes: Vec<&str> = lanes_text.split(',').collect();
        let issuer = row
            .get("credential_issuer")
            .map_or_else(|| NO_ISSUER.to_string(), py::str);
        let Some(exclusion) = issuer_exclusion(&issuer) else {
            return Ok(Err(Refused(format!(
                "Shard {}: credential_issuer must be none or test",
                text(row.get("shard"))
            ))));
        };
        if !wanted_lanes.is_empty() && !wanted_lanes.iter().any(|lane| row_lanes.contains(lane)) {
            continue;
        }
        let mut parts: IndexMap<String, PathBuf> = IndexMap::new();
        if row_lanes == ["plurality"] {
            if !wanted.is_empty() && !wanted_lanes.contains(&"plurality") {
                continue;
            }
            parts.insert(String::new(), request.plurality.to_path_buf());
        } else {
            let shard_paths: Vec<String> = row
                .get("paths")
                .and_then(Json::as_array)
                .map(|paths| paths.iter().map(py::str).collect())
                .unwrap_or_default();
            let shard_paths = if shard_paths.is_empty() {
                vec![String::new()]
            } else {
                shard_paths
            };
            let asked = if wanted.is_empty() {
                vec![String::new()]
            } else {
                wanted.clone()
            };
            for shard_path in &shard_paths {
                for path in &asked {
                    if let Some(part) = intersection(shard_path, path) {
                        let target = request.battery.join(&part);
                        parts.entry(part).or_insert(target);
                    }
                }
            }
        }
        let mut excluded = excludes.clone();
        excluded.push(exclusion.to_string());
        let mut counts: Vec<(String, usize)> = Vec::new();
        for (part, target) in &parts {
            let mut cases = 0;
            for lane in &row_lanes {
                cases += case_count(
                    target,
                    &lane_includes(lane, request.includes, request.browser_set),
                    &excluded,
                    request.tests,
                )?;
            }
            counts.push((part.clone(), cases));
        }
        // Only the parts where this shard selects a case; the whole battery stays unnamed.
        let kept: Vec<&String> = counts
            .iter()
            .filter(|(_, cases)| *cases > 0)
            .map(|(part, _)| part)
            .collect();
        if !kept.is_empty() {
            let mut chosen = row.clone();
            chosen.insert(
                "paths".to_string(),
                json!(kept
                    .iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()),
            );
            chosen.insert(
                "cases".to_string(),
                json!(counts.iter().map(|(_, cases)| cases).sum::<usize>()),
            );
            picked.push(chosen);
        }
    }
    Ok(Ok(picked))
}

/// The product a run of `name` excludes.
pub fn other_product(name: &str) -> &'static str {
    if name == product::PRODUCTS[0] {
        product::PRODUCTS[1]
    } else {
        product::PRODUCTS[0]
    }
}

fn joined_paths(row: &IndexMap<String, Json>) -> String {
    row.get("paths")
        .and_then(Json::as_array)
        .map(|paths| paths.iter().map(py::str).collect::<Vec<_>>().join(","))
        .unwrap_or_default()
}

/// The job outputs the workflow derives its matrix and its aggregate from.
pub fn github_outputs(picked: &[IndexMap<String, Json>]) -> Vec<(&'static str, String)> {
    let matrix: Vec<Json> = picked
        .iter()
        .map(|row| {
            json!({
                "shard": row.get("shard").cloned().unwrap_or(Json::Null),
                "lanes": row.get("lanes").cloned().unwrap_or(Json::Null),
                "paths": joined_paths(row),
                "electorate": row
                    .get("electorate")
                    .map_or_else(|| DEFAULT_ELECTORATE.to_string(), py::str),
                "credential_issuer": row
                    .get("credential_issuer")
                    .cloned()
                    .unwrap_or_else(|| json!(NO_ISSUER)),
            })
        })
        .collect();
    let mut union: Vec<String> = Vec::new();
    for row in picked {
        for lane in text(row.get("lanes")).split(',') {
            if !union.iter().any(|known| known == lane) {
                union.push(lane.to_string());
            }
        }
    }
    vec![
        ("matrix", Dumps::COMPACT.write(&Json::Array(matrix))),
        (
            "shards",
            picked
                .iter()
                .map(|row| format!("{}={}", text(row.get("shard")), text(row.get("lanes"))))
                .collect::<Vec<_>>()
                .join(" "),
        ),
        (
            "lanes",
            LANES
                .iter()
                .filter(|lane| union.iter().any(|known| known == *lane))
                .copied()
                .collect::<Vec<_>>()
                .join(","),
        ),
    ]
}

fn plan(args: &Args, plan: &Path, root: &Path) -> Result<u8> {
    let battery = args
        .battery
        .clone()
        .unwrap_or_else(|| root.join("scripts/e2e/robot/battery"));
    let plurality = args
        .plurality
        .clone()
        .unwrap_or_else(|| root.join("scripts/e2e/robot/plurality.robot"));
    let product = match product::product_of(root) {
        Ok(product) => product,
        Err(error) => {
            eprintln!("{}", error.message.trim_start_matches("ValueError: "));
            return Ok(2);
        }
    };
    let rows = plan_shards(plan)?;
    let request = Request {
        lanes: &args.lanes,
        paths: &args.paths,
        includes: &args.include,
        excludes: &args.exclude,
        tests: &args.test,
        browser_set: &args.browser_set,
        battery: &battery,
        plurality: &plurality,
        product: &product,
    };
    let picked = match chosen_shards(&rows, &request)? {
        Ok(picked) => picked,
        Err(Refused(why)) => {
            eprintln!("{why}");
            return Ok(2);
        }
    };
    if picked.is_empty() {
        let mut typed = vec![
            format!(
                "--lanes {}",
                if args.lanes.is_empty() {
                    "any"
                } else {
                    &args.lanes
                }
            ),
            format!(
                "--paths {}",
                if args.paths.is_empty() {
                    "any"
                } else {
                    &args.paths
                }
            ),
        ];
        typed.extend(
            args.test
                .iter()
                .map(|name| format!("--test {}", repr_str(name))),
        );
        typed.extend(
            args.include
                .iter()
                .map(|tag| format!("--include {}", repr_str(tag))),
        );
        typed.extend(
            args.exclude
                .iter()
                .map(|tag| format!("--exclude {}", repr_str(tag))),
        );
        typed.push(format!("--browser-set {}", args.browser_set));
        eprintln!("{} selects no case in any shard", typed.join(" "));
        return Ok(1);
    }
    let mut stdout = std::io::stdout();
    for row in &picked {
        let paths = joined_paths(row);
        writeln!(
            stdout,
            "{} {} {}",
            text(row.get("shard")),
            text(row.get("lanes")),
            if paths.is_empty() { "-" } else { &paths }
        )?;
    }
    if let Some(path) = &args.github_output {
        let mut output = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        for (key, value) in github_outputs(&picked) {
            writeln!(output, "{key}={value}")?;
        }
    }
    Ok(0)
}

/// `step-robot select ARGS...`.
///
/// # Errors
/// When an output or the plan cannot be read.
pub fn run(arguments: &[String]) -> Result<u8> {
    let args = match Args::try_parse_from(
        std::iter::once("step-robot select".to_string()).chain(arguments.iter().cloned()),
    ) {
        Ok(args) => args,
        Err(error) => {
            let _ = error.print();
            return Ok(if error.use_stderr() { 2 } else { 0 });
        }
    };
    let root = super::root();
    if let Some(plan_file) = &args.plan {
        return plan(&args, plan_file, &root);
    }
    if let Some(electorate) = args.electorate {
        let recorded = electorates(&args.outputs)?;
        if recorded.is_empty()
            || recorded
                .iter()
                .any(|value| value.as_deref() != Some(electorate.to_string().as_str()))
        {
            let shown = if recorded.is_empty() {
                "none".to_string()
            } else {
                let items: Vec<String> = recorded
                    .iter()
                    .map(|value| {
                        value
                            .as_deref()
                            .map_or_else(|| "None".to_string(), repr_str)
                    })
                    .collect();
                format!("[{}]", items.join(", "))
            };
            eprintln!(
                "Expected the plurality story with electorate {electorate}; the outputs record {shown}"
            );
            return Ok(1);
        }
    }
    // A lane list of only commas (`--lanes ,`) names no lane: nothing would run.
    if args.require
        && !args.lanes.is_empty()
        && args.lanes.split(',').all(|lane| lane.trim().is_empty())
    {
        eprintln!("--lanes {} names no lane", repr_str(&args.lanes));
        return Ok(1);
    }
    let filtered = args.require || !args.test.is_empty() || !args.include.is_empty();
    if filtered && args.each_lane && !args.outputs.is_empty() {
        let empty = empty_lanes(&args.outputs)?;
        let total = selected(&args.outputs)?;
        if !empty.is_empty() && total > 0 {
            eprintln!(
                "{}",
                message(
                    &args.test,
                    &args.include,
                    &args.target,
                    &args.lanes,
                    &args.paths
                )
                .replacen(
                    " in any lane.",
                    &format!(" in the {} lane.", empty.join(", ")),
                    1
                )
            );
            eprintln!(
                "Each lane --lanes names must select a case: leave out the lanes that have none."
            );
            return Ok(1);
        }
    }
    if !filtered || selected(&args.outputs)? > 0 {
        return Ok(0);
    }
    eprintln!(
        "{}",
        message(
            &args.test,
            &args.include,
            &args.target,
            &args.lanes,
            &args.paths
        )
    );
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review round 4: an output of a lane that selected nothing passed when
    /// another lane's selected a case, and `--lanes ,` ran nothing and passed.
    #[test]
    fn with_each_lane_every_lane_must_select_a_case() {
        let directory = tempfile::tempdir().unwrap();
        let output = |path: &str, count: u32| {
            let path = directory.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(
                &path,
                format!(
                    "<robot><statistics><total><stat pass=\"{count}\" fail=\"0\" skip=\"0\">All Tests</stat></total></statistics></robot>"
                ),
            )
            .unwrap();
            path.display().to_string()
        };
        let core = output("robot/core/output.xml", 2);
        let stack = output("robot/stack/output.xml", 0);
        let dry = output("browser.xml", 0);
        let check = |extra: &[&str]| {
            let mut arguments: Vec<String> = ["--require", "--lanes", "core,stack"]
                .iter()
                .chain(extra)
                .map(|text| (*text).to_string())
                .collect();
            arguments.push(core.clone());
            run(&arguments).unwrap()
        };
        assert_eq!(
            check(&[]),
            0,
            "without --each-lane the lanes count together"
        );
        assert_eq!(check(&[&stack]), 0);
        assert_eq!(check(&["--each-lane", &stack]), 1);
        assert_eq!(check(&["--each-lane", &dry]), 1);
        assert_eq!(check(&["--each-lane"]), 0);
        assert_eq!(
            empty_lanes(&[
                core.clone().into(),
                stack.clone().into(),
                dry.clone().into()
            ])
            .unwrap(),
            ["stack", "browser"]
        );
        assert_eq!(
            run(&[
                "--require".into(),
                "--lanes".into(),
                ",".into(),
                core.clone()
            ])
            .unwrap(),
            1
        );
    }

    #[test]
    fn each_known_issuer_leaves_out_the_cases_of_the_other() {
        assert_eq!(issuer_exclusion(NO_ISSUER), Some("needs-credential-issuer"));
        assert_eq!(issuer_exclusion("test"), Some("needs-no-credential-issuer"));
        assert_eq!(issuer_exclusion("vault"), None);
    }
}
