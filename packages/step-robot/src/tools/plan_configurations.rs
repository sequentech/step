// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot plan-configurations`: list proposed election configurations.
//! This command does not run an election. Ported from
//! `scripts/e2e/robot/planning/plan_configurations.py`, with the same options,
//! output and exit statuses.
//!
//! Each battery of `scripts/e2e/robot/planning/configuration-model.json` is the
//! product of its factors' levels minus its exclusions; the plan greedily picks
//! rows until every feasible pair of levels, every level and every named case
//! is covered.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};
use sha2::{Digest, Sha256};

use super::stories::{describe, Row};
use crate::libraries::py::Dumps;

const PROG: &str = "step-robot plan-configurations";
const DESCRIPTION: &str =
    "List proposed election configurations. This command does not run an election.";

/// The planning model, under the checkout.
pub fn model_path(root: &Path) -> PathBuf {
    root.join("scripts/e2e/robot/planning/configuration-model.json")
}

/// One way to cover a planning obligation.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Obligation {
    /// Two levels of two factors in one row (factor order).
    Pair((String, String), (String, String)),
    /// One level of one factor.
    Level(String, String),
    /// A named case of the battery.
    Named(String),
}

/// A feasible row: its levels, the obligations it covers and the named cases it meets.
#[derive(Clone, Debug)]
pub struct Candidate {
    /// The levels, in factor order.
    pub row: Row,
    /// What choosing the row covers.
    pub obligations: HashSet<Obligation>,
    /// The named cases the row meets.
    pub named: BTreeSet<String>,
}

fn text_map(value: &Json, what: &str) -> Result<IndexMap<String, String>> {
    let Some(object) = value.as_object() else {
        bail!("{what} is not an object");
    };
    object
        .iter()
        .map(|(name, level)| match level.as_str() {
            Some(level) => Ok((name.clone(), level.to_string())),
            None => bail!("{what}: level of {name} is not text"),
        })
        .collect()
}

fn levels_map(value: &Json, what: &str) -> Result<IndexMap<String, Vec<String>>> {
    let Some(object) = value.as_object() else {
        bail!("{what} is not an object");
    };
    object
        .iter()
        .map(|(name, levels)| {
            let levels = levels
                .as_array()
                .with_context(|| format!("{what}: {name} has no level list"))?
                .iter()
                .map(|level| level.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .with_context(|| format!("{what}: a level of {name} is not text"))?;
            Ok((name.clone(), levels))
        })
        .collect()
}

fn patterns(value: Option<&Json>, what: &str) -> Result<Vec<IndexMap<String, String>>> {
    value
        .and_then(Json::as_array)
        .map(|items| items.iter().map(|item| text_map(item, what)).collect())
        .unwrap_or_else(|| Ok(Vec::new()))
}

/// Python's repr of a dict of text, for error messages.
fn repr_pattern(pattern: &IndexMap<String, String>) -> String {
    use crate::libraries::py::repr_str;
    let items: Vec<String> = pattern
        .iter()
        .map(|(name, level)| format!("{}: {}", repr_str(name), repr_str(level)))
        .collect();
    format!("{{{}}}", items.join(", "))
}

fn matches(row: &Row, pattern: &IndexMap<String, String>) -> bool {
    pattern
        .iter()
        .all(|(name, level)| row.get(name) == Some(level))
}

/// Whether a battery runs on `branch`: no `branches`, or one naming it.
fn on_branch(item: &Json, branch: &str) -> bool {
    item.get("branches")
        .and_then(Json::as_array)
        .is_none_or(|branches| branches.iter().any(|b| b.as_str() == Some(branch)))
}

/// The battery's feasible rows on `branch`, with the number of feasible pairs
/// and of named cases.
///
/// # Errors
/// When the battery is malformed or infeasible, with the Python tool's message.
pub fn build_candidates(battery: &Json, branch: &str) -> Result<(Vec<Candidate>, usize, usize)> {
    let id = battery["id"].as_str().unwrap_or_default();
    let mut factors = levels_map(&battery["factors"], id)?;
    if let Some(extra) = battery.get("branch_factors").and_then(|f| f.get(branch)) {
        for (name, levels) in levels_map(extra, id)? {
            factors.insert(name, levels);
        }
    }
    for (name, levels) in &factors {
        let unique: HashSet<&String> = levels.iter().collect();
        if levels.is_empty() || unique.len() != levels.len() {
            bail!("ValueError: {id}: empty or duplicate levels for {name}");
        }
    }
    let mut exclusions = patterns(battery.get("exclude"), id)?;
    exclusions.extend(patterns(
        battery.get("branch_exclude").and_then(|e| e.get(branch)),
        id,
    )?);
    let available: Vec<&Json> = battery
        .get("must")
        .and_then(Json::as_array)
        .map(|cases| {
            cases
                .iter()
                .filter(|case| on_branch(case, branch))
                .collect()
        })
        .unwrap_or_default();
    let mut required: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
    for case in &available {
        required.insert(
            case["id"].as_str().unwrap_or_default().to_string(),
            text_map(&case["when"], id)?,
        );
    }
    if required.len() != available.len() {
        bail!("ValueError: {id}: duplicate required case id");
    }
    for pattern in exclusions.iter().chain(required.values()) {
        if pattern.is_empty()
            || pattern
                .iter()
                .any(|(name, level)| !factors.get(name).is_some_and(|ls| ls.contains(level)))
        {
            bail!(
                "ValueError: {id}: unknown factor or level in {}",
                repr_pattern(pattern)
            );
        }
    }

    let names: Vec<&String> = factors.keys().collect();
    let mut candidates = Vec::new();
    let mut feasible_pairs: HashSet<Obligation> = HashSet::new();
    let mut seen_levels: HashMap<&String, HashSet<&String>> =
        names.iter().map(|name| (*name, HashSet::new())).collect();
    let mut seen_required: HashSet<String> = HashSet::new();
    // itertools.product: the last factor varies fastest.
    let sizes: Vec<usize> = factors.values().map(Vec::len).collect();
    let mut index = vec![0usize; sizes.len()];
    'rows: loop {
        let row: Row = names
            .iter()
            .zip(&index)
            .map(|(name, at)| ((*name).clone(), factors[*name][*at].clone()))
            .collect();
        if !exclusions.iter().any(|pattern| matches(&row, pattern)) {
            let items: Vec<(&String, &String)> = row.iter().collect();
            let mut pairs = HashSet::new();
            for (i, first) in items.iter().enumerate() {
                for second in &items[i + 1..] {
                    pairs.insert(Obligation::Pair(
                        (first.0.clone(), first.1.clone()),
                        (second.0.clone(), second.1.clone()),
                    ));
                }
            }
            let named: BTreeSet<String> = required
                .iter()
                .filter(|(_, pattern)| matches(&row, pattern))
                .map(|(name, _)| name.clone())
                .collect();
            let mut obligations: HashSet<Obligation> = pairs.clone();
            obligations.extend(
                row.iter()
                    .map(|(name, level)| Obligation::Level(name.clone(), level.clone())),
            );
            obligations.extend(named.iter().cloned().map(Obligation::Named));
            feasible_pairs.extend(pairs);
            seen_required.extend(named.iter().cloned());
            for (name, at) in names.iter().zip(&index) {
                if let Some(seen) = seen_levels.get_mut(*name) {
                    seen.insert(&factors[*name][*at]);
                }
            }
            candidates.push(Candidate {
                row,
                obligations,
                named,
            });
        }
        // Advance the odometer.
        let mut position = sizes.len();
        loop {
            if position == 0 {
                break 'rows;
            }
            position -= 1;
            index[position] += 1;
            if index[position] < sizes[position] {
                break;
            }
            index[position] = 0;
        }
    }
    let wanted: HashSet<String> = required.keys().cloned().collect();
    if candidates.is_empty() || seen_required != wanted {
        bail!("ValueError: {id}: infeasible battery or named case");
    }
    if factors
        .iter()
        .any(|(name, levels)| seen_levels[name] != levels.iter().collect::<HashSet<_>>())
    {
        bail!("ValueError: {id}: excluded every row for a declared level");
    }
    Ok((candidates, feasible_pairs.len(), required.len()))
}

/// The greedy plan: repeatedly the row covering the most open obligations,
/// the first such row in source order on a tie.
pub fn select_rows(candidates: &[Candidate]) -> Vec<&Candidate> {
    let mut remaining: HashSet<&Obligation> = candidates
        .iter()
        .flat_map(|candidate| candidate.obligations.iter())
        .collect();
    let mut selected = Vec::new();
    while !remaining.is_empty() {
        let mut best: Option<(&Candidate, usize)> = None;
        for candidate in candidates {
            let covered = candidate
                .obligations
                .iter()
                .filter(|o| remaining.contains(o))
                .count();
            if best.is_none_or(|(_, most)| covered > most) {
                best = Some((candidate, covered));
            }
        }
        let Some((choice, _)) = best else { break };
        selected.push(choice);
        for obligation in &choice.obligations {
            remaining.remove(obligation);
        }
    }
    selected
}

/// `json.dumps(value, ensure_ascii=False)`.
fn dumps_unicode(value: &Json) -> String {
    let mut out = String::new();
    write_unicode(&mut out, value);
    out
}

fn write_unicode(out: &mut String, value: &Json) {
    match value {
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_unicode(out, item);
            }
            out.push(']');
        }
        Json::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                string_unicode(out, key);
                out.push_str(": ");
                write_unicode(out, item);
            }
            out.push('}');
        }
        Json::String(text) => string_unicode(out, text),
        other => out.push_str(&Dumps::DEFAULT.write(other)),
    }
}

fn string_unicode(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The parsed command line.
#[derive(Debug, Default)]
struct Options {
    branch: Option<String>,
    battery: Option<String>,
    format: Option<String>,
    all: bool,
    case: Option<String>,
    help: bool,
}

/// An argparse-style usage error.
struct UsageError(String);

const OPTIONS: [&str; 6] = [
    "--help",
    "--branch",
    "--battery",
    "--format",
    "--all",
    "--case",
];

fn quoted_choices(choices: &[String]) -> String {
    choices
        .iter()
        .map(|choice| crate::libraries::py::repr_str(choice))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Parses like argparse: `--name value`, `--name=value`, unique prefixes.
fn parse(
    args: &[String],
    branches: &[String],
    batteries: &[String],
) -> std::result::Result<Options, UsageError> {
    let formats: Vec<String> = ["summary", "stories", "jsonl"].map(String::from).to_vec();
    let mut options = Options::default();
    let mut extras: Vec<String> = Vec::new();
    let mut at = 0;
    while at < args.len() {
        let arg = &args[at];
        at += 1;
        if arg == "-h" {
            options.help = true;
            continue;
        }
        if !arg.starts_with("--") || arg == "--" {
            if arg == "--" {
                extras.extend(args[at..].iter().cloned());
                break;
            }
            extras.push(arg.clone());
            continue;
        }
        let (word, inline) = match arg.split_once('=') {
            Some((word, value)) => (word, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        let name = if OPTIONS.contains(&word) {
            word
        } else {
            let found: Vec<&str> = OPTIONS
                .iter()
                .copied()
                .filter(|option| option.starts_with(word))
                .collect();
            match found.as_slice() {
                [one] => *one,
                [] => {
                    extras.push(arg.clone());
                    continue;
                }
                many => {
                    return Err(UsageError(format!(
                        "ambiguous option: {word} could match {}",
                        many.join(", ")
                    )))
                }
            }
        };
        if matches!(name, "--help" | "--all") {
            if let Some(value) = inline {
                return Err(UsageError(format!(
                    "argument {}: ignored explicit argument {}",
                    if name == "--help" { "-h/--help" } else { name },
                    crate::libraries::py::repr_str(&value)
                )));
            }
            if name == "--help" {
                options.help = true;
            } else {
                options.all = true;
            }
            continue;
        }
        let value = match inline {
            Some(value) => value,
            None => match args.get(at) {
                Some(next) if !next.starts_with('-') || next == "-" => {
                    at += 1;
                    next.clone()
                }
                _ => {
                    return Err(UsageError(format!(
                        "argument {name}: expected one argument"
                    )))
                }
            },
        };
        let choices = match name {
            "--branch" => Some(branches),
            "--battery" => Some(batteries),
            "--format" => Some(formats.as_slice()),
            _ => None,
        };
        if let Some(choices) = choices {
            if !choices.contains(&value) {
                return Err(UsageError(format!(
                    "argument {name}: invalid choice: {} (choose from {})",
                    crate::libraries::py::repr_str(&value),
                    quoted_choices(choices)
                )));
            }
        }
        let slot = match name {
            "--branch" => &mut options.branch,
            "--battery" => &mut options.battery,
            "--format" => &mut options.format,
            _ => &mut options.case,
        };
        *slot = Some(value);
    }
    if options.help {
        return Ok(options);
    }
    if options.branch.is_none() {
        return Err(UsageError(
            "the following arguments are required: --branch".into(),
        ));
    }
    if !extras.is_empty() {
        return Err(UsageError(format!(
            "unrecognized arguments: {}",
            extras.join(" ")
        )));
    }
    Ok(options)
}

fn usage(branches: &[String], batteries: &[String]) -> String {
    format!(
        "usage: {PROG} [-h] --branch {{{}}} [--battery {{{}}}] [--format {{summary,stories,jsonl}}] [--all] [--case CASE]",
        branches.join(","),
        batteries.join(",")
    )
}

fn error(branches: &[String], batteries: &[String], message: &str) -> u8 {
    eprintln!("{}", usage(branches, batteries));
    eprintln!("{PROG}: error: {message}");
    2
}

/// A story sentence as the stories format prints it: a few leading words in lower case.
fn sentence_case(sentence: &str) -> String {
    const LOWERED: [&str; 10] = [
        "The ", "An ", "One ", "Two ", "Both ", "No ", "This ", "Only ", "Four ", "Six ",
    ];
    if LOWERED.iter().any(|prefix| sentence.starts_with(prefix)) {
        let mut chars = sentence.chars();
        let first = chars.next().map(|c| c.to_lowercase().collect::<String>());
        format!("{}{}", first.unwrap_or_default(), chars.as_str())
    } else {
        sentence.to_string()
    }
}

/// Runs `step-robot plan-configurations ARGS`.
///
/// # Errors
/// When the model cannot be read or a battery is infeasible.
pub fn run(args: &[String]) -> Result<u8> {
    let path = model_path(&super::root());
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let model: Json =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let all_batteries: Vec<&Json> = model["batteries"]
        .as_array()
        .context("the model has no batteries")?
        .iter()
        .collect();
    let mut batteries: IndexMap<String, &Json> = IndexMap::new();
    for battery in &all_batteries {
        batteries.insert(
            battery["id"].as_str().unwrap_or_default().to_string(),
            battery,
        );
    }
    if batteries.len() != all_batteries.len() {
        bail!("ValueError: Duplicate battery id in configuration model");
    }
    let branches: Vec<String> = model["source_revisions"]
        .as_object()
        .map(|revisions| revisions.keys().cloned().collect())
        .unwrap_or_default();
    let battery_names: Vec<String> = batteries.keys().cloned().collect();
    let options = match parse(args, &branches, &battery_names) {
        Ok(options) => options,
        Err(UsageError(message)) => return Ok(error(&branches, &battery_names, &message)),
    };
    if options.help {
        println!("{}\n\n{DESCRIPTION}\n", usage(&branches, &battery_names));
        println!("options:\n  -h, --help            show this help message and exit\n  --branch {{{}}}\n  --battery {{{}}}\n                        Limit output to one battery\n  --format {{summary,stories,jsonl}}\n  --all                 List all feasible rows within each battery\n  --case CASE           Replay one stable case ID, including rows outside the reduced plan",
            branches.join(","), battery_names.join(","));
        return Ok(0);
    }
    let branch = options.branch.clone().unwrap_or_default();
    batteries.retain(|_, battery| on_branch(battery, &branch));
    if let Some(battery) = &options.battery {
        if !batteries.contains_key(battery) {
            return Ok(error(
                &branches,
                &battery_names,
                &format!("{battery} is unavailable on {branch}"),
            ));
        }
    }
    let format = options.format.clone().unwrap_or_else(|| {
        if options.case.is_some() {
            "stories".into()
        } else {
            "summary".into()
        }
    });
    if options.case.is_some() && format == "summary" {
        return Ok(error(
            &branches,
            &battery_names,
            "A case can be displayed as stories or jsonl",
        ));
    }
    let selected_batteries: Vec<&Json> = match &options.battery {
        Some(name) => vec![batteries[name]],
        None => batteries.values().copied().collect(),
    };
    let mut out = String::new();
    if format == "summary" {
        out.push_str("battery\tfeasible_rows\tplanned_rows\tfeasible_pairs\tnamed_obligations\n");
    }
    let flush = |out: &mut String| {
        use std::io::Write as _;
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(out.as_bytes());
        let _ = stdout.flush();
        out.clear();
    };
    for battery in selected_batteries {
        let id = battery["id"].as_str().unwrap_or_default();
        let built = build_candidates(battery, &branch);
        let (candidates, pairs, named) = match built {
            Ok(built) => built,
            Err(failure) => {
                flush(&mut out);
                return Err(failure);
            }
        };
        let selected: Vec<&Candidate> = if options.all || options.case.is_some() {
            candidates.iter().collect()
        } else {
            select_rows(&candidates)
        };
        if format == "summary" {
            out.push_str(&format!(
                "{id}\t{}\t{}\t{pairs}\t{named}\n",
                candidates.len(),
                selected.len()
            ));
            continue;
        }
        for candidate in selected {
            let factors: Map<String, Json> = candidate
                .row
                .iter()
                .map(|(name, level)| (name.clone(), json!(level)))
                .collect();
            let mut record = json!({"branch": branch, "battery": id, "factors": factors});
            let digest = hex::encode(Sha256::digest(Dumps::SORTED.write(&record).as_bytes()));
            let case_id = format!("{id}-{}", &digest[..12]);
            record["id"] = json!(case_id);
            record["required_cases"] = json!(candidate.named.iter().collect::<Vec<_>>());
            if options.case.as_ref().is_some_and(|case| *case != case_id) {
                continue;
            }
            let story = describe(id, &candidate.row)?;
            record["story"] = json!({
                "title": story.title, "given": story.given, "when": story.when, "then": story.then
            });
            if format == "stories" {
                out.push_str(&format!("{}  [{case_id}]\n", story.title));
                for (step, sentence) in [
                    ("Given", &story.given),
                    ("When", &story.when),
                    ("Then", &story.then),
                ] {
                    out.push_str(&format!("  {step} {}\n", sentence_case(sentence)));
                }
                out.push('\n');
            } else {
                out.push_str(&dumps_unicode(&record));
                out.push('\n');
            }
            if options.case.is_some() {
                flush(&mut out);
                return Ok(0);
            }
        }
    }
    flush(&mut out);
    if options.case.is_some() {
        return Ok(error(
            &branches,
            &battery_names,
            "No matching case in the selected branch and battery",
        ));
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    //! The cases of `scripts/e2e/robot/planning/test_plan_configurations.py`.

    use super::super::stories;
    use super::*;

    fn model() -> Json {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let text = std::fs::read_to_string(model_path(&root)).expect("the planning model");
        serde_json::from_str(&text).expect("JSON")
    }

    fn row(items: &[(&str, &str)]) -> Row {
        items
            .iter()
            .map(|(name, level)| ((*name).to_string(), (*level).to_string()))
            .collect()
    }

    fn describe(battery: &str, items: &[(&str, &str)]) -> stories::Story {
        stories::describe(battery, &row(items)).expect("a story")
    }

    fn sorted_items(row: &Row) -> Vec<(String, String)> {
        let mut items: Vec<(String, String)> =
            row.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        items.sort();
        items
    }

    fn pairs(rows: &[&Row]) -> HashSet<((String, String), (String, String))> {
        let mut found = HashSet::new();
        for row in rows {
            let items = sorted_items(row);
            for (i, first) in items.iter().enumerate() {
                for second in &items[i + 1..] {
                    found.insert((first.clone(), second.clone()));
                }
            }
        }
        found
    }

    fn levels(rows: &[&Row]) -> HashSet<(String, String)> {
        rows.iter().flat_map(|row| sorted_items(row)).collect()
    }

    fn subset(pattern: &Json, row: &Row) -> bool {
        pattern.as_object().is_some_and(|pattern| {
            pattern
                .iter()
                .all(|(name, level)| row.get(name).map(String::as_str) == level.as_str())
        })
    }

    #[test]
    fn every_feasible_pair_level_and_named_case_is_planned() {
        let model = model();
        for branch in model["source_revisions"]
            .as_object()
            .expect("branches")
            .keys()
        {
            for battery in model["batteries"].as_array().expect("batteries") {
                if !on_branch(battery, branch) {
                    continue;
                }
                let id = battery["id"].as_str().expect("id");
                let mut domains = levels_map(&battery["factors"], id).expect("factors");
                if let Some(extra) = battery.get("branch_factors").and_then(|f| f.get(branch)) {
                    for (name, levels) in levels_map(extra, id).expect("branch factors") {
                        domains.insert(name, levels);
                    }
                }
                let mut rules: Vec<Json> = battery
                    .get("exclude")
                    .and_then(Json::as_array)
                    .cloned()
                    .unwrap_or_default();
                rules.extend(
                    battery
                        .get("branch_exclude")
                        .and_then(|e| e.get(branch))
                        .and_then(Json::as_array)
                        .cloned()
                        .unwrap_or_default(),
                );
                // Python's itertools.product, written out independently.
                let mut feasible: Vec<Row> = vec![Row::new()];
                for (name, levels) in &domains {
                    feasible = feasible
                        .into_iter()
                        .flat_map(|partial| {
                            levels.iter().map(move |level| {
                                let mut next = partial.clone();
                                next.insert(name.clone(), level.clone());
                                next
                            })
                        })
                        .collect();
                }
                feasible.retain(|scenario| !rules.iter().any(|rule| subset(rule, scenario)));
                let (candidates, pair_count, named_count) =
                    build_candidates(battery, branch).expect("feasible");
                let selected: Vec<&Row> = select_rows(&candidates).iter().map(|c| &c.row).collect();
                let candidate_rows: Vec<&Row> = candidates.iter().map(|c| &c.row).collect();
                let feasible_rows: Vec<&Row> = feasible.iter().collect();
                assert_eq!(feasible_rows, candidate_rows, "{branch} {id}");
                assert_eq!(pairs(&feasible_rows), pairs(&selected), "{branch} {id}");
                assert_eq!(levels(&feasible_rows), levels(&selected), "{branch} {id}");
                assert_eq!(pair_count, pairs(&feasible_rows).len(), "{branch} {id}");
                let named: Vec<&Json> = battery
                    .get("must")
                    .and_then(Json::as_array)
                    .map(|items| items.iter().filter(|i| on_branch(i, branch)).collect())
                    .unwrap_or_default();
                assert_eq!(named_count, named.len(), "{branch} {id}");
                for item in named {
                    assert!(
                        selected.iter().any(|row| subset(&item["when"], row)),
                        "{branch} {id}: {item}"
                    );
                }
                for row in &feasible {
                    let story = stories::describe(id, row).expect("a story");
                    for text in [&story.title, &story.given, &story.when, &story.then] {
                        assert!(!text.trim().is_empty(), "{branch} {id}");
                    }
                }
            }
        }
    }

    #[test]
    fn supported_system_and_named_refusal_are_distinct() {
        let model = model();
        let batteries: HashMap<&str, &Json> = model["batteries"]
            .as_array()
            .expect("batteries")
            .iter()
            .map(|b| (b["id"].as_str().expect("id"), b))
            .collect();
        let names: HashSet<&str> = batteries.keys().copied().collect();
        let told: HashSet<&str> = stories::batteries().into_iter().collect();
        assert_eq!(names, told);
        for branch in model["source_revisions"]
            .as_object()
            .expect("branches")
            .keys()
        {
            let (system, _, _) = build_candidates(batteries["system"], branch).expect("system");
            assert!(
                !system.iter().any(|c| c.row["algorithm"] == "instant-runoff"
                    && c.row["contest_encryption"] == "multiple-contests")
            );
        }
        let story = describe(
            "codec-guards",
            &[
                ("contest_mix", "plurality-and-irv"),
                ("encoding", "multiple-contests"),
                ("consumer", "browser-wasm"),
            ],
        );
        assert!(story.then.contains("No cast ballot"));
    }

    #[test]
    fn full_tie_and_partial_tie_have_different_observations() {
        let base = [
            ("duplicates", "allowed-warn-and-dialog"),
            ("gaps", "allowed-warn-and-dialog"),
            ("tie_breaking", "external-procedure"),
        ];
        let with = |ballots| {
            let mut items = base.to_vec();
            items.push(("ballots", ballots));
            describe("ranks", &items).then
        };
        assert!(with("partial-elimination-tie").contains("both leave"));
        assert!(with("full-tie").contains("waits for an external winner decision"));
    }

    #[test]
    fn individual_weights_distinguish_people_from_weighted_marks() {
        let story = describe(
            "weights",
            &[
                ("weighted_voting", "voters-weighted-voting"),
                ("geography", "two-child-areas"),
                ("turnout", "one-abstention"),
                ("tally", "repeat"),
            ],
        );
        assert!(story.then.contains("A receives 5, B receives 15"));
        assert!(story.then.contains("10 distinct voters"));
    }

    #[test]
    fn combined_weighted_fixtures_count_people_and_paper_separately() {
        let base = [
            ("contest_encryption", "single-contest"),
            ("geography", "parent-and-two-children"),
            ("weight", "area-weighted"),
            ("browser_client", "online"),
            ("ceremony", "automatic"),
        ];
        let with = |algorithm, paper| {
            let mut items = base.to_vec();
            items.push(("algorithm", algorithm));
            items.push(("paper_sheet", paper));
            describe("system", &items).then
        };
        assert!(with("instant-runoff", "none").contains("C wins six to four"));
        assert!(with("plurality-at-large", "approved").contains("parent receives A10/B7"));
    }

    #[test]
    fn revote_fixture_has_an_independent_count() {
        for (limit, winner, receipts) in [
            ("omitted", "A", 1),
            ("0", "C", 3),
            ("1", "A", 1),
            ("2", "B", 2),
        ] {
            let story = describe(
                "revotes",
                &[
                    ("num_allowed_revotes", limit),
                    ("attempts", "A-then-B-then-C"),
                    ("between_attempts", "unchanged"),
                ],
            );
            assert!(story.then.contains(&format!("Only {winner} receives")));
            assert!(story.then.contains(&format!("{receipts} accepted receipt")));
        }
    }

    #[test]
    fn the_command_line_refuses_like_argparse() {
        let branches = vec!["ovcs".to_string(), "release/10.1".to_string()];
        let batteries = vec!["layout".to_string()];
        let refused = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            match parse(&args, &branches, &batteries) {
                Err(UsageError(message)) => message,
                Ok(_) => String::new(),
            }
        };
        assert_eq!(
            refused(&[]),
            "the following arguments are required: --branch"
        );
        assert_eq!(
            refused(&["--branch", "x"]),
            "argument --branch: invalid choice: 'x' (choose from 'ovcs', 'release/10.1')"
        );
        assert_eq!(
            refused(&["--b", "ovcs"]),
            "ambiguous option: --b could match --branch, --battery"
        );
        assert_eq!(
            refused(&["--branch", "ovcs", "--all=1"]),
            "argument --all: ignored explicit argument '1'"
        );
        assert_eq!(
            refused(&["--branch=ovcs", "extra"]),
            "unrecognized arguments: extra"
        );
        assert_eq!(
            refused(&["--branch", "ovcs", "--bat"]),
            "argument --battery: expected one argument"
        );
        assert_eq!(refused(&["--bra", "ovcs", "--form", "jsonl"]), "");
    }

    #[test]
    fn json_lines_keep_non_ascii_text() {
        assert_eq!(
            dumps_unicode(&json!({"a": "voter\u{2019}s \"é\"\n", "b": ["x"]})),
            "{\"a\": \"voter\u{2019}s \\\"é\\\"\\n\", \"b\": [\"x\"]}"
        );
    }
}
