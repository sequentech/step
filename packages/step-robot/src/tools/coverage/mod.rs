// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot coverage`: joins the reviewed field index, the battery evidence
//! maps and Robot verdicts. Ported from
//! `scripts/e2e/robot/battery/coverage/coverage.py`, with the same options,
//! console lines, exit statuses and report files.
//!
//! The denominator is every row of election-configuration-fields.md that the
//! product under test has (`scripts/e2e/product`: OVCS rows link the OVCS
//! revision in their source cell, release/10.1 rows the 10.1 one), with that
//! branch's levels of its finite domain, read at run time. Rows only the other
//! branch has are outside it, and evidence for them is a structural problem.
//! Cases tagged `product:<the other product>`, and evidence or family entries
//! whose `product` is the other product, are left out: that product's run
//! checks them. Each evidence entry names a Robot case; its verdict comes from
//! the executed output.xml files: PASS, FAIL, SKIP, NOT RUN (the case exists
//! but no output holds it, or it passed without any library keyword below it
//! running, as in a --dryrun output) or MISSING (no such case). A FAIL or SKIP
//! stands even when no keyword below the case ran (a failed parent setup).
//!
//! A row is verified only by a PASS of an observed or read-back case.
//! Unreachable rows are their own class, never verified. Cases outside the
//! declared run scope (lanes not run, browser cases not tagged pr on a PR run)
//! are NOT RUN in their own column.
//!
//! Every row ends in exactly one state ([`ROW_STATES`]): covered by named
//! passing cases with their lane and observation, unsupported with a reason
//! and a source line, or a failing state. A configurable value that is only
//! stored and read back, refused, or passed only in the core lane where
//! integration is required, is never covered. A shared row whose OVCS reader
//! or writer differs from the release's needs a passing case that names its
//! OVCS binding.
//!
//! Denominator drift fails in every mode. --strict also fails on schema
//! errors, MISSING cases, rows or discrete values without an entry, invalid
//! family files, missing or empty lane outputs, and any in-scope case, row or
//! value that did not PASS.

mod cited_code;
mod family;
mod index;
mod markdown;
mod outputs;
mod split;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod variant_tests;
mod variants;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;

use anyhow::{bail, Context, Result};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Map, Value as Json};

pub use family::check_family;
pub use index::{branch_levels, index_rows, Row};
pub use outputs::{read_outputs, Executed};
pub use variants::SCHEMA_DIR as ENUM_SCHEMA_DIR;

use crate::libraries::product::PRODUCTS;
use crate::libraries::py;

/// The index, relative to the checkout.
pub const INDEX: &str = "docs/docusaurus/docs/07-developers/03-development-environment/testing/election-configuration-fields.md";
/// The battery, relative to the checkout.
pub const BATTERY: &str = "scripts/e2e/robot/battery";
/// The evidence layers a case's `layer:` tag and an entry's `layer` name.
pub const LAYERS: [&str; 7] = [
    "portal-behaviour",
    "service-behaviour",
    "tally-behaviour",
    "core-library",
    "import-persistence-publication-contract",
    "admin-authoring",
    "expected-refusal",
];
const STATES: [&str; 4] = ["observed", "read-back", "unreachable", "configured-only"];
const CASE_STATES: [&str; 2] = ["observed", "read-back"];
const KINDS: [&str; 6] = [
    "configurable",
    "container",
    "alias",
    "output",
    "immutable",
    "derived",
];
const INTEGRATION_LANES: [&str; 2] = ["stack", "browser"];
const NO_READER: [&str; 2] = ["no-behaviour-reader", "no-release-reader"];
const STORAGE_CREDITS: [&str; 2] = ["storage", "ignored-path"];
const REFUSED_LEVEL: &str = "refused-level";
const CREDITS: [&str; 4] = ["behaviour", REFUSED_LEVEL, "storage", "ignored-path"];
const INACCESSIBLE_REASONS: [&str; 5] = [
    "no-behaviour-reader",
    "no-release-reader",
    "no-release-writer",
    "not-exposed-on-service-or-portal",
    "external-system-not-in-stack",
];
const EXTERNAL_SYSTEM: &str = "external-system-not-in-stack";
const EXTERNAL_SYSTEMS: [&str; 3] = ["telephony provider", "SMS provider", "email provider"];
/// The lanes a run may require.
pub const LANES: [&str; 3] = ["core", "stack", "browser"];
const VERDICTS: [&str; 5] = ["PASS", "FAIL", "SKIP", "NOT RUN", "MISSING"];
const ROW_CLASSES: [&str; 9] = [
    "verified",
    "unreachable",
    "known defect",
    "failed",
    "skipped",
    "not run in scope",
    "outside run scope",
    "missing case",
    "no entry",
];
const EVIDENCE_CLASSES: [&str; 5] = [
    "behaviour",
    "admin authoring only",
    "refusal only",
    "read-back only",
    "none",
];
const BEHAVIOUR_LAYERS: [&str; 4] = [
    "portal-behaviour",
    "service-behaviour",
    "tally-behaviour",
    "core-library",
];
/// The one state each row and each finite level ends in.
pub const ROW_STATES: [&str; 17] = [
    "covered",
    "storage contract, behaviour unsupported",
    "storage contract, container",
    "refused, accepted counterpart covered",
    "outside run scope",
    "no evidence",
    "missing case",
    "failed",
    "known defect",
    "skipped",
    "not run in scope",
    "stored only",
    "unsupported, no storage case",
    "refusal only",
    "core only",
    "value gap",
    "binding not verified",
];
const PASSING_STATES: [&str; 5] = [
    "covered",
    "storage contract, behaviour unsupported",
    "storage contract, container",
    "refused, accepted counterpart covered",
    "outside run scope",
];
const FAILING_CLASSES: [&str; 5] = [
    "missing case",
    "failed",
    "known defect",
    "skipped",
    "not run in scope",
];
const SUPPLEMENTARY: &str = "coverage/supplementary.json";

#[allow(clippy::expect_used)]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

static PORTAL_PACKAGES: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^packages/(admin-portal|voting-portal|ui-essentials|ui-core)/"));
static REFUSAL_VALUE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(refused|core-library refusal reason)\b"));
static SOURCE_LINE: LazyLock<Regex> = LazyLock::new(|| regex(r"([\w./-]+\.\w+):(\d+)(?:-(\d+))?"));
static WORD: LazyLock<Regex> = LazyLock::new(|| regex(r"\w"));

/// The branch label of a product in the index.
pub fn branch_of(product: &str) -> &'static str {
    if product == "ovcs" {
        "OVCS"
    } else {
        "10.1"
    }
}

/// Rows, scopes, finite domains and levels of each product's denominator.
pub fn expected_for(product: &str) -> [usize; 4] {
    if product == "ovcs" {
        [246, 38, 113, 268]
    } else {
        [225, 34, 97, 235]
    }
}

/// A path from `scripts/e2e/robot/` on, as coverage.py's `relative`.
pub fn relative(path: &Path) -> String {
    super::relative(path)
}

pub(crate) fn dumps(value: &Json) -> String {
    py::dumps(value)
}

pub(crate) fn repr(value: &Json) -> String {
    py::repr(value)
}

pub(crate) fn py_str(value: &Json) -> String {
    py::str(value)
}

/// A JSON object of these items, in order.
fn object(items: impl IntoIterator<Item = (String, Json)>) -> Json {
    Json::Object(items.into_iter().collect())
}

/// Python's truthiness of a JSON value.
pub(crate) fn truthy(value: &Json) -> bool {
    match value {
        Json::Null => false,
        Json::Bool(flag) => *flag,
        Json::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Json::String(text) => !text.is_empty(),
        Json::Array(items) => !items.is_empty(),
        Json::Object(map) => !map.is_empty(),
    }
}

/// `item.get(key)`: `None` for a missing key and for null.
pub(crate) fn get<'a>(item: &'a Json, key: &str) -> Option<&'a Json> {
    item.as_object()
        .and_then(|map| map.get(key))
        .filter(|value| !value.is_null())
}

/// `str(path)` of a path given on the command line, as Python's `pathlib` writes it.
pub fn py_path(text: &str) -> String {
    if text.is_empty() {
        return ".".into();
    }
    let absolute = text.starts_with('/');
    let leading_two = text.starts_with("//") && !text.starts_with("///");
    let parts: Vec<&str> = text
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let body = parts.join("/");
    match (leading_two, absolute) {
        (true, _) => format!("//{body}"),
        (false, true) => format!("/{body}"),
        (false, false) if body.is_empty() => ".".into(),
        _ => body,
    }
}

fn join(base: &str, name: &str) -> String {
    if base == "." {
        name.to_string()
    } else if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

/// Which lanes this run executed, and which browser cases.
#[derive(Clone, Debug)]
pub struct RunScope {
    /// The lanes.
    pub lanes: Vec<String>,
    /// `all` or `pr`.
    pub browser_set: String,
}

impl RunScope {
    /// A scope of these lanes.
    pub fn new(lanes: &[&str], browser_set: &str) -> Self {
        Self {
            lanes: lanes.iter().map(|lane| (*lane).to_string()).collect(),
            browser_set: browser_set.to_string(),
        }
    }

    /// The run scope, as the report states it.
    pub fn label(&self) -> String {
        let lanes = if self.lanes.is_empty() {
            "none".to_string()
        } else {
            self.lanes.join(", ")
        };
        let browser = self.lanes.iter().any(|lane| lane == "browser");
        if browser && self.browser_set == "pr" {
            return format!("PR subset: lanes {lanes}; browser cases tagged pr only");
        }
        format!(
            "lanes {lanes}{}",
            if browser { "; every browser case" } else { "" }
        )
    }

    /// Whether a case with these tags is inside the scope, for the product `gate` tests.
    pub fn includes(&self, gate: &Gate, tags: &[String]) -> bool {
        if !gate.runs_here(tags) {
            return false;
        }
        let lane = tags.iter().find_map(|tag| tag.strip_prefix("lane-"));
        let Some(lane) = lane else { return false };
        if !self.lanes.iter().any(|known| known == lane) {
            return false;
        }
        lane != "browser" || self.browser_set == "all" || tags.iter().any(|tag| tag == "pr")
    }
}

/// A case's verdict, tags and whether it is in the run scope.
#[derive(Clone, Debug)]
pub struct Case {
    /// PASS, FAIL, SKIP, NOT RUN or MISSING.
    pub verdict: String,
    /// The case's tags.
    pub tags: Vec<String>,
    /// Inside the declared run scope.
    pub in_scope: bool,
}

impl Case {
    fn known_defect(&self) -> bool {
        self.tags.iter().any(|tag| tag == "known-defect")
    }

    fn json(&self) -> Json {
        json!({"verdict": self.verdict, "in_scope": self.in_scope, "known_defect": self.known_defect()})
    }
}

/// Verdicts per (suite, case).
pub type Verdicts = IndexMap<(String, String), String>;

/// The bindings of each index row, by scope and field.
type Bindings = HashMap<(Option<String>, String), Vec<String>>;

/// The cases of one suite file: name to tags.
type SuiteCases = Rc<IndexMap<String, Vec<String>>>;

/// The checkout, product and pinned counts one report is made for.
pub struct Gate {
    /// The checkout.
    pub root: PathBuf,
    /// The field index.
    pub index: PathBuf,
    /// The battery directory.
    pub battery: PathBuf,
    /// Pinned rows, scopes, domains and levels.
    pub expected: [usize; 4],
    /// The product under test.
    pub product: String,
    /// Its branch label in the index.
    pub branch: &'static str,
    /// Compare the index's levels with the committed Rust enum schema.
    pub check_variants: bool,
    suites: RefCell<HashMap<String, Option<SuiteCases>>>,
}

impl Gate {
    /// The gate of a checkout for one product.
    pub fn new(root: &Path, product: &str) -> Self {
        Self {
            root: root.to_path_buf(),
            index: root.join(INDEX),
            battery: root.join(BATTERY),
            expected: expected_for(product),
            product: product.to_string(),
            branch: branch_of(product),
            check_variants: true,
            suites: RefCell::new(HashMap::new()),
        }
    }

    fn other(&self) -> &'static str {
        if self.product == "ovcs" {
            "release-10.1"
        } else {
            "ovcs"
        }
    }

    fn runs_here(&self, tags: &[String]) -> bool {
        let tag = format!("product:{}", self.other());
        !tags.contains(&tag)
    }

    fn for_this_product(&self, item: &Json) -> bool {
        match get(item, "product") {
            None => true,
            Some(product) => product.as_str() == Some(self.product.as_str()),
        }
    }

    /// The problem of an item whose `product` names no product: neither
    /// product's run would check or count it.
    fn unknown_product(item: &Json, place: &str) -> Option<String> {
        let product = get(item, "product")?;
        if product
            .as_str()
            .is_some_and(|name| PRODUCTS.contains(&name))
        {
            return None;
        }
        Some(format!(
            "{place}: product {} is not one of {}",
            repr(product),
            PRODUCTS.join(", ")
        ))
    }

    fn an(&self) -> String {
        if self.branch == "OVCS" {
            format!("an {}", self.branch)
        } else {
            format!("a {}", self.branch)
        }
    }

    /// Test names and tags in a suite file (relative to the checkout or absolute).
    fn suite_cases(&self, suite_path: &str) -> Result<Option<SuiteCases>> {
        if let Some(found) = self.suites.borrow().get(suite_path) {
            return Ok(found.clone());
        }
        let path = self.root.join(suite_path);
        let found = if path.is_file() {
            let cases = crate::tools::robot_data::cases(&path).with_context(|| {
                format!(
                    "reading the suite {}",
                    crate::tools::display_from(&self.root, &path)
                )
            })?;
            let mut map = IndexMap::new();
            for case in cases {
                map.insert(case.name, case.tags);
            }
            Some(Rc::new(map))
        } else {
            None
        };
        self.suites
            .borrow_mut()
            .insert(suite_path.to_string(), found.clone());
        Ok(found)
    }

    /// The case an entry names, or `None` without a suite or a case.
    fn case_of(
        &self,
        suite: Option<&Json>,
        case: Option<&Json>,
        verdicts: &Verdicts,
        scope: &RunScope,
    ) -> Option<Case> {
        let suite = suite.filter(|value| truthy(value))?;
        let case = case.filter(|value| truthy(value))?;
        let missing = Case {
            verdict: "MISSING".into(),
            tags: Vec::new(),
            in_scope: true,
        };
        let (Some(suite), Some(case)) = (suite.as_str(), case.as_str()) else {
            return Some(missing);
        };
        let cases = self.suite_cases(suite).ok().flatten();
        let Some(tags) = cases.as_ref().and_then(|cases| cases.get(case)) else {
            return Some(missing);
        };
        let verdict = verdicts
            .get(&(suite.to_string(), case.to_string()))
            .cloned()
            .unwrap_or_else(|| "NOT RUN".into());
        let in_scope = scope.includes(self, tags) || verdict != "NOT RUN";
        Some(Case {
            verdict,
            tags: tags.clone(),
            in_scope,
        })
    }

    fn case_runs_here(&self, entry: &Entry) -> bool {
        let (Some(suite), Some(case)) = (entry.get("suite"), entry.get("case")) else {
            return true;
        };
        if !truthy(suite) || !truthy(case) {
            return true;
        }
        let (Some(suite), Some(case)) = (suite.as_str(), case.as_str()) else {
            return true;
        };
        match self.suite_cases(suite).ok().flatten() {
            Some(cases) => cases.get(case).is_none_or(|tags| self.runs_here(tags)),
            None => true,
        }
    }
}

/// One evidence entry: its JSON, then the case and class this run gives it.
#[derive(Clone, Debug)]
pub struct Entry {
    data: Map<String, Json>,
    case: Option<Case>,
    class: Option<String>,
}

impl Entry {
    /// An entry of an evidence object, before any run gives it a case.
    pub fn new(data: Json) -> Self {
        Self {
            data: data.as_object().cloned().unwrap_or_default(),
            case: None,
            class: None,
        }
    }

    fn get(&self, key: &str) -> Option<&Json> {
        self.data.get(key).filter(|value| !value.is_null())
    }

    /// A key the schema check proved to be text.
    fn text(&self, key: &str) -> &str {
        self.data
            .get(key)
            .and_then(Json::as_str)
            .unwrap_or_default()
    }

    fn origin(&self) -> String {
        self.data.get("origin").map(py_str).unwrap_or_default()
    }

    fn value_is(&self, value: &str) -> bool {
        self.data.get("value").and_then(Json::as_str) == Some(value)
    }

    fn whole(&self) -> bool {
        self.value_is("") || self.value_is("*")
    }

    fn is(&self, key: &str, value: &str) -> bool {
        self.data.get(key).and_then(Json::as_str) == Some(value)
    }

    fn class_is(&self, class: &str) -> bool {
        self.class.as_deref() == Some(class)
    }

    fn json(&self) -> Json {
        let mut data = self.data.clone();
        data.insert(
            "case_result".into(),
            self.case.as_ref().map_or(Json::Null, Case::json),
        );
        if let Some(class) = &self.class {
            data.insert("class".into(), json!(class));
        }
        Json::Object(data)
    }
}

fn load_evidence(base: &Path) -> Result<(Vec<Entry>, Vec<String>)> {
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    for path in sorted_glob(base, "evidence.json") {
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let data = match py::json_loads(&text) {
            Ok(data) => data,
            Err(error) => {
                let message = error
                    .message
                    .strip_prefix("JSONDecodeError: ")
                    .unwrap_or(&error.message)
                    .to_string();
                errors.push(format!("{}: not JSON ({message})", relative(&path)));
                continue;
            }
        };
        let Json::Array(items) = data else {
            errors.push(format!("{}: must be a JSON list", relative(&path)));
            continue;
        };
        for (n, item) in items.into_iter().enumerate() {
            let Json::Object(mut data) = item else {
                bail!(
                    "{}#{n}: an evidence entry must be a JSON object",
                    relative(&path)
                );
            };
            data.insert("origin".into(), json!(format!("{}#{n}", relative(&path))));
            entries.push(Entry {
                data,
                case: None,
                class: None,
            });
        }
    }
    Ok((entries, errors))
}

/// `sorted(base.glob("*/NAME"))`.
fn sorted_glob(base: &Path, name: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(base)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path().join(name)))
                .filter(|path| path.exists())
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

/// `sorted(base.rglob(pattern))` for files ending in `suffix`.
fn sorted_rglob(base: &Path, suffix: &str) -> Vec<PathBuf> {
    fn walk(dir: &Path, suffix: &str, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(suffix))
            {
                found.push(path.clone());
            }
            if is_dir {
                walk(&path, suffix, found);
            }
        }
    }
    let mut found = Vec::new();
    walk(base, suffix, &mut found);
    found.sort();
    found
}

impl Gate {
    fn entry_errors(
        &self,
        entry: &Entry,
        known: &BTreeSet<(Option<String>, String)>,
        bindings: Option<&Bindings>,
    ) -> Vec<String> {
        let place = entry.origin();
        let mut errors: Vec<String> = [
            "scope",
            "field",
            "value",
            "layer",
            "state",
            "kind",
            "rationale",
        ]
        .iter()
        .filter(|key| !entry.data.get(**key).is_some_and(Json::is_string))
        .map(|key| format!("{place}: {key} must be text"))
        .collect();
        if !errors.is_empty() {
            return errors;
        }
        let key = (
            Some(entry.text("scope").to_string()),
            entry.text("field").to_string(),
        );
        if !known.contains(&key) {
            errors.push(format!(
                "{place}: {}.{} is not {} index row, so it is outside the denominator",
                entry.text("scope"),
                entry.text("field"),
                self.an()
            ));
        }
        if let Some(binding) = entry.get("binding") {
            let name = format!("{}.{}", entry.text("scope"), entry.text("field"));
            match binding.as_str() {
                Some(path) if self.root.join(path).is_file() => {
                    if let Some(bindings) = bindings {
                        if !bindings
                            .get(&key)
                            .is_some_and(|own| own.iter().any(|b| b == path))
                        {
                            errors.push(format!(
                                "{place}: {path} is not {} binding of {name}",
                                self.an()
                            ));
                        }
                    }
                }
                _ => errors.push(format!(
                    "{place}: binding {} is not a file of the repository",
                    repr(binding)
                )),
            }
        }
        let (layer, state, kind) = (entry.text("layer"), entry.text("state"), entry.text("kind"));
        if !LAYERS.contains(&layer) {
            errors.push(format!("{place}: unknown layer {layer}"));
        }
        if !STATES.contains(&state) {
            errors.push(format!("{place}: unknown state {state}"));
        }
        if !KINDS.contains(&kind) {
            errors.push(format!("{place}: unknown kind {kind}"));
        }
        let rationale = entry.text("rationale");
        let value = entry.text("value");
        match entry.get("credit") {
            Some(credit) if !credit.as_str().is_some_and(|c| CREDITS.contains(&c)) => {
                errors.push(format!(
                    "{place}: credit {} is not one of {}",
                    repr(credit),
                    CREDITS.join(", ")
                ));
            }
            Some(credit) if credit == "ignored-path" => {
                if state != "observed" || !WORD.is_match(rationale) {
                    errors.push(format!("{place}: an ignored-path entry is an observed case whose rationale says what did not change"));
                }
            }
            Some(credit) if credit == REFUSED_LEVEL => {
                if state != "observed"
                    || layer != "expected-refusal"
                    || value.is_empty()
                    || value == "*"
                    || REFUSAL_VALUE.is_match(value)
                {
                    errors.push(format!("{place}: a refused-level entry is an observed expected-refusal case of one finite level"));
                }
            }
            Some(credit) if credit == "behaviour" => {
                let mut bare = entry.clone();
                bare.data.insert("credit".into(), Json::Null);
                if strength(&bare) != "behaviour" {
                    errors.push(format!(
                        "{place}: claims behaviour from a storage-only case ({state} {layer} of a {kind} value)"
                    ));
                }
            }
            _ => {}
        }
        if state == "unreachable" {
            let reason = entry.get("reason");
            let reason_text = reason.and_then(Json::as_str);
            if reason_text == Some("no-behaviour-reader")
                && entry
                    .get("reader_search")
                    .filter(|value| truthy(value))
                    .is_none_or(|value| py_str(value).trim().is_empty())
            {
                errors.push(format!(
                    "{place}: a no-behaviour-reader entry needs a reader_search saying what was searched"
                ));
            }
            if !reason_text.is_some_and(|r| INACCESSIBLE_REASONS.contains(&r)) {
                errors.push(format!(
                    "{place}: an unreachable entry needs a reason, one of {}",
                    INACCESSIBLE_REASONS.join(", ")
                ));
            } else if reason_text == Some(EXTERNAL_SYSTEM) {
                if !entry
                    .get("system")
                    .and_then(Json::as_str)
                    .is_some_and(|s| EXTERNAL_SYSTEMS.contains(&s))
                {
                    errors.push(format!(
                        "{place}: an unreachable entry for {EXTERNAL_SYSTEM} names a system, one of {}",
                        EXTERNAL_SYSTEMS.join(", ")
                    ));
                }
                if !WORD.is_match(rationale) {
                    errors.push(format!(
                        "{place}: an unreachable entry for {EXTERNAL_SYSTEM} needs a rationale"
                    ));
                }
            } else {
                errors.extend(evidence_citations(
                    &place,
                    rationale,
                    entry.text("value"),
                    Some(entry.text("field")),
                    &self.root,
                ));
            }
        } else if SOURCE_LINE.is_match(rationale) || QUOTED_CITATION.is_match(rationale) {
            // Any rationale's citations quote the code they point at, as an
            // unreachable entry's must.
            errors.extend(evidence_citations(
                &place,
                rationale,
                entry.text("value"),
                None,
                &self.root,
            ));
        }
        if state != "unreachable"
            && !(entry.get("suite").is_some_and(truthy) && entry.get("case").is_some_and(truthy))
        {
            errors.push(format!("{place}: {state} needs a suite and a case"));
        }
        errors
    }
}

/// The problems of an evidence rationale's citations ([`quoted_citations`]),
/// and two more:
///
/// - a quote that names the entry's `value` only outside the code that
///   handles it: in a comment, a message or a call's argument
///   (`log("PAUSED")`), which says nothing of what the product does with
///   the value. A property's value (`{id: "x"}`) and a JSX `value` prop
///   count as handling it ([`cited_code::Cited::handling_view`]). A quote
///   that does not name the value at all is not one: evidence cites the code
///   that handles the field, which need not spell each value;
/// - for an unreachable entry (`field`), citations none of whose last quotes
///   names the entry's field, in any of its spellings: they cite another
///   field's code.
fn evidence_citations(
    place: &str,
    rationale: &str,
    value: &str,
    field: Option<&str>,
    root: &Path,
) -> Vec<String> {
    let quoted = quoted_citations(place, rationale, root);
    if !quoted.errors.is_empty() {
        return quoted.errors;
    }
    let mut errors = Vec::new();
    if let Some(field) = field.filter(|field| !field.is_empty() && !quoted.quotes.is_empty()) {
        if !variants::mentions(field, quoted.quotes.iter().map(String::as_str)) {
            errors.push(format!(
                "{place}: none of its citations quotes code that names {field}; cite the code that declares, reads or writes it"
            ));
        }
    }
    let token = value
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !token {
        return errors;
    }
    errors.extend(
        quoted
            .cited
            .iter()
            .zip(quoted.quotes.iter().zip(&quoted.handled))
            .filter(|(_, (quote, handled))| {
                variants::mentions(value, [quote.as_str()])
                    && !variants::mentions(value, [handled.as_str()])
            })
            .map(|((citation, _), _)| {
                format!(
                    "{place}: {citation} names {value} only outside its code (in a comment, a message or a call's argument); quote the code that handles it"
                )
            }),
    );
    errors
}

/// The extensions of the source files a quoted citation may cite: code, not
/// prose (no READMEs, documentation or the coverage files themselves).
pub const CITED_SOURCES: [&str; 10] = [
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "sql", "graphql",
];

/// A quoted citation: a repository path, a space and the quoted text of one
/// of its lines in backticks (`` packages/x/src/a.rs `pub field: Option<String>` ``).
/// Text found more than once is narrowed by the text before it, with `>`:
/// `` a.rs `impl Status {` > `self.early = new;` `` is the one `self.early = new;`
/// in the block `impl Status {` opens (or the block it is in:
/// [`cited_code::Cited::bound`]).
/// Text that holds a backtick is quoted as Markdown does, in two backticks
/// and a space: ``` `` source={`presentation.x`} `` ```.
static QUOTED_CITATION: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"([\w./-]+\.\w+) ((?:`` [^\n]+? ``|`[^`\n]+`)(?: > (?:`` [^\n]+? ``|`[^`\n]+`))*)")
});
static QUOTE: LazyLock<Regex> = LazyLock::new(|| regex(r"`` ([^\n]+?) ``|`([^`\n]+)`"));

/// What the quoted citations of one rationale show.
#[derive(Debug, Default)]
pub struct Quoted {
    /// Each citation found, as `(citation, the code of its last quote)`:
    /// the quote with its comments and string literals blanked
    /// ([`cited_code::Cited::code_view`]).
    pub cited: Vec<(String, String)>,
    /// The last quote of each citation in [`Self::cited`], as written.
    pub quotes: Vec<String>,
    /// The last quote of each citation in [`Self::cited`] as the code that
    /// handles a value ([`cited_code::Cited::handling_view`]).
    pub handled: Vec<String>,
    /// One line for each citation that names no file or text found there.
    pub errors: Vec<String>,
}

/// Where a chain of quotes points in `source`: the byte offset of each. The
/// first is in the file once; each next one is once between the one before
/// it and that one's [`cited_code::Cited::bound`].
fn locate(
    source: &cited_code::Cited,
    text: &str,
    quotes: &[&str],
) -> std::result::Result<Vec<usize>, String> {
    let Some((first, rest)) = quotes.split_first() else {
        return Err("quotes nothing".into());
    };
    let found: Vec<usize> = text.match_indices(first).map(|(at, _)| at).collect();
    let mut at = match found.as_slice() {
        [] => return Err(format!("no longer holds the quoted text `{first}`")),
        [only] => *only,
        many => {
            return Err(format!(
                "holds the quoted text `{first}` {} times; quote more of the line, or narrow it with `before` > `{first}`",
                many.len()
            ))
        }
    };
    let mut places = vec![at];
    let mut previous = *first;
    for quote in rest {
        let from = at + previous.len();
        let bound = source
            .bound(at, previous.len())
            .map_err(|why| format!("`{previous}` {why}"))?
            .max(from);
        let found: Vec<usize> = text[from..bound]
            .match_indices(quote)
            .map(|(offset, _)| from + offset)
            .collect();
        match found.as_slice() {
            [only] => at = *only,
            [] => {
                return Err(format!(
                    "no longer holds the quoted text `{quote}` within the block of `{previous}`"
                ))
            }
            many => {
                return Err(format!(
                    "holds the quoted text `{quote}` {} times within the block of `{previous}`; quote more of the line",
                    many.len()
                ))
            }
        }
        places.push(at);
        previous = quote;
    }
    Ok(places)
}

/// What follows a citation when it goes on as a chain the citation syntax does
/// not read (`` `a` >`b` ``, `` `a` → `b` ``, `` `a` -> `b` ``, `` `a` => `b` ``,
/// `` `a` >> `b` ``, `` `a` › `b` ``, `` `a` » `b` ``, `` `a` &gt; `b` ``,
/// `` `a`  >  `b` ``, or a `>` that ends its line): the joiner, or `None`. A
/// chain that stopped there would cite its anchor alone.
fn malformed_chain(after: &str) -> Option<&str> {
    let mut rest = after.trim_start_matches([' ', '\t']);
    let mut arrow = false;
    loop {
        if let Some(next) = rest.strip_prefix("&gt;") {
            (rest, arrow) = (next, true);
            continue;
        }
        let Some(first) = rest.chars().next() else {
            break;
        };
        if !matches!(first, '>' | '-' | '=' | '→' | '›' | '»') {
            break;
        }
        arrow |= first != '-' && first != '=';
        rest = &rest[first.len_utf8()..];
    }
    if !arrow {
        return None;
    }
    let rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
    rest.starts_with('`')
        .then(|| after[..after.len() - rest.len()].trim_end())
}

/// A source file followed by a colon and a quote (`` a.rs: `text` ``): read as
/// no citation at all, so the rationale would cite nothing there.
static COLON_CITATION: LazyLock<Regex> =
    LazyLock::new(|| regex(r"([\w./-]+\.(?:rs|ts|tsx|js|jsx|mjs|cjs|py|sql|graphql)):[ \t]*`"));

/// Why `path` cannot be cited, or `None`: a citation names a source file under
/// `packages/` by its repository path (code, of [`CITED_SOURCES`]), never
/// documentation, a README or the coverage files, nor the harness's own
/// sources, a test, a story or generated code ([`cited_code::refused_path`]).
fn uncitable(path: &str) -> Option<&'static str> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.first() != Some(&"packages") || parts.iter().any(|part| [".", ".."].contains(part)) {
        return Some("which is not a source file under packages/ (cite it by its repository path)");
    }
    let extension = path.rsplit_once('.').map(|(_, extension)| extension);
    if !extension.is_some_and(|extension| CITED_SOURCES.contains(&extension)) {
        return Some("which is not source code (cite the code, not documentation)");
    }
    cited_code::refused_path(path)
}

/// Reads the quoted citations of an `enum-map.json` rationale.
///
/// Each cites a source file under `packages/` ([`uncitable`]). A citation
/// quotes the text it points at instead of giving a line number,
/// so an edit elsewhere in the file cannot break it, and a change of the
/// line itself can: the quoted text must still be in the file, exactly once
/// (or once after the text that narrows it), and each quote must be code:
/// not in a comment nor holding one, not inside a string literal, naming
/// something but keywords, and not in a Rust test-only item
/// ([`cited_code::Cited::refused`]). A `file:line` citation is an
/// error, and so is a rationale without a quote.
pub fn quoted_citations(place: &str, rationale: &str, root: &Path) -> Quoted {
    let mut quoted = Quoted::default();
    for found in SOURCE_LINE.find_iter(rationale) {
        quoted.errors.push(format!(
            "{place}: cites {} by line number, which moves with every edit above it; quote the line instead (path `text`)",
            found.as_str()
        ));
    }
    for found in COLON_CITATION.captures_iter(rationale) {
        quoted.errors.push(format!(
            "{place}: {} is followed by a colon before its quote, which no citation reads: write the path, a space and the quote (path `text`)",
            &found[1]
        ));
    }
    let mut any = false;
    for captures in QUOTED_CITATION.captures_iter(rationale) {
        any = true;
        let path = &captures[1];
        let quotes: Vec<&str> = QUOTE
            .captures_iter(&captures[2])
            .filter_map(|quote| quote.get(1).or_else(|| quote.get(2)).map(|m| m.as_str()))
            .collect();
        if let Some(joiner) = malformed_chain(&rationale[captures.get(0).map_or(0, |m| m.end())..])
        {
            quoted.errors.push(format!(
                "{place}: {path} chains a quote with `{joiner}`, which is not ` > `: write `anchor` > `quote`, with one space on each side of >"
            ));
            continue;
        }
        if let Some(refused) = uncitable(path) {
            quoted
                .errors
                .push(format!("{place}: cites {path}, {refused}"));
            continue;
        }
        let file = root.join(path);
        if !file.is_file() {
            quoted.errors.push(format!(
                "{place}: cites {path}, which is not a file of the repository"
            ));
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap_or_default()).into_owned();
        let extension = path.rsplit_once('.').map_or("", |(_, extension)| extension);
        if extension == "rs" {
            match cited_code::rust_module(root, path) {
                Ok(cited_code::Module::Product) => {}
                Ok(cited_code::Module::TestOnly) => {
                    quoted.errors.push(format!(
                        "{place}: cites {path}, which only a #[cfg(test)] mod declares: a test's code, not the product's"
                    ));
                    continue;
                }
                Ok(cited_code::Module::Undeclared) => {
                    quoted.errors.push(format!(
                        "{place}: cites {path}, which no mod declares: no build compiles it"
                    ));
                    continue;
                }
                Err(error) => {
                    quoted
                        .errors
                        .push(format!("{place}: cites {path}: {error}"));
                    continue;
                }
            }
        }
        let source = cited_code::Cited::new(&text, extension);
        let places = match locate(&source, &text, &quotes) {
            Ok(places) => places,
            Err(error) => {
                quoted.errors.push(format!("{place}: {path} {error}"));
                continue;
            }
        };
        // Every quote of a chain is code, the anchors too.
        let refused = quotes
            .iter()
            .zip(&places)
            .find_map(|(quote, at)| source.refused(*at, quote.len()).map(|why| (quote, why)));
        if let Some((quote, why)) = refused {
            quoted
                .errors
                .push(format!("{place}: {path} `{quote}` is cited, {why}"));
            continue;
        }
        let (quote, at) = (
            quotes.last().copied().unwrap_or_default(),
            places.last().copied().unwrap_or_default(),
        );
        quoted
            .cited
            .push((captures[0].to_string(), source.code_view(at, quote.len())));
        quoted.quotes.push(quote.to_string());
        quoted.handled.push(source.handling_view(at, quote.len()));
    }
    if !any {
        quoted.errors.push(format!(
            "{place}: the rationale needs a citation that quotes a line (path `text`)"
        ));
    }
    quoted
}

/// What one entry can show about its row, whatever its verdict.
fn evidence_class(entry: &Entry) -> &'static str {
    let state = entry.text("state");
    if !CASE_STATES.contains(&state) {
        return "none";
    }
    let value = entry
        .data
        .get("value")
        .map(py_str)
        .unwrap_or_else(|| "None".into());
    if REFUSAL_VALUE.is_match(&value) || entry.is("layer", "expected-refusal") {
        return if state == "observed" {
            "refusal only"
        } else {
            "read-back only"
        };
    }
    let layer = entry.text("layer");
    if state == "observed" && BEHAVIOUR_LAYERS.contains(&layer) {
        return "behaviour";
    }
    if state == "observed" && layer == "admin-authoring" {
        return "admin authoring only";
    }
    "read-back only"
}

/// What one entry can show: behaviour, stored, refusal or nothing.
fn strength(entry: &Entry) -> &'static str {
    let state = entry.text("state");
    if !CASE_STATES.contains(&state) {
        return "none";
    }
    let value = entry
        .data
        .get("value")
        .map(py_str)
        .unwrap_or_else(|| "None".into());
    if REFUSAL_VALUE.is_match(&value) || entry.is("layer", "expected-refusal") {
        return "refusal";
    }
    if entry
        .get("credit")
        .and_then(Json::as_str)
        .is_some_and(|credit| STORAGE_CREDITS.contains(&credit))
    {
        return "stored";
    }
    let layer = entry.text("layer");
    if state == "observed" && (BEHAVIOUR_LAYERS.contains(&layer) || layer == "admin-authoring") {
        return "behaviour";
    }
    "stored"
}

fn entry_lane(entry: &Entry) -> Option<String> {
    entry.case.as_ref().and_then(|case| {
        case.tags
            .iter()
            .find_map(|tag| tag.strip_prefix("lane-").map(str::to_string))
    })
}

fn integration_entries(entries: &[Entry]) -> Vec<Entry> {
    entries
        .iter()
        .filter(|entry| {
            entry.case.as_ref().is_some_and(|case| {
                case.tags.iter().any(|tag| {
                    tag.strip_prefix("lane-")
                        .is_some_and(|lane| INTEGRATION_LANES.contains(&lane))
                })
            })
        })
        .cloned()
        .collect()
}

fn unreachable_conflicts(name: &str, entries: &[Entry]) -> Vec<String> {
    let observed: Vec<&Entry> = entries
        .iter()
        .filter(|e| CASE_STATES.contains(&e.text("state")) && strength(e) == "behaviour")
        .collect();
    let mut problems = Vec::new();
    for entry in entries {
        if !entry.is("state", "unreachable") {
            continue;
        }
        if entry.whole() {
            if !observed.is_empty() {
                problems.push(format!(
                    "{}: {name} is marked unreachable but has behaviour evidence",
                    entry.origin()
                ));
            }
        } else if observed
            .iter()
            .any(|e| e.data.get("value") == entry.data.get("value"))
        {
            problems.push(format!(
                "{}: {name} value {} is marked unreachable but has behaviour evidence",
                entry.origin(),
                entry.data.get("value").map(py_str).unwrap_or_default()
            ));
        }
    }
    problems
}

/// The `unreachable` entry with a known reason that takes a row (or one value) out of the account.
fn inaccessible<'a>(entries: &'a [Entry], value: Option<&str>) -> Option<&'a Entry> {
    entries.iter().find(|entry| {
        entry.is("state", "unreachable")
            && entry
                .get("reason")
                .and_then(Json::as_str)
                .is_some_and(|reason| INACCESSIBLE_REASONS.contains(&reason))
            && (entry.whole() || value.is_some_and(|value| entry.value_is(value)))
    })
}

fn inaccessible_label(entry: Option<&Entry>) -> Json {
    entry.map_or(Json::Null, |entry| {
        json!(format!(
            "{}: {}",
            entry
                .get("reason")
                .map(py_str)
                .unwrap_or_else(|| "None".into()),
            entry.text("rationale")
        ))
    })
}

fn strongest(entries: &[&Entry], passing: bool) -> &'static str {
    let found: BTreeSet<&str> = entries
        .iter()
        .filter(|e| !passing || e.class_is("verified"))
        .map(|e| evidence_class(e))
        .collect();
    EVIDENCE_CLASSES
        .iter()
        .find(|name| found.contains(*name))
        .copied()
        .unwrap_or("none")
}

fn entry_class(entry: &Entry) -> &'static str {
    if entry.is("state", "unreachable") {
        return "unreachable";
    }
    let Some(case) = entry.case.as_ref() else {
        return "no entry";
    };
    if !CASE_STATES.contains(&entry.text("state")) {
        return "no entry";
    }
    if case.verdict == "MISSING" {
        return "missing case";
    }
    if !case.in_scope {
        return "outside run scope";
    }
    match case.verdict.as_str() {
        "PASS" if case.known_defect() => "known defect",
        "PASS" => "verified",
        "FAIL" if case.known_defect() => "known defect",
        "FAIL" => "failed",
        "SKIP" => "skipped",
        _ => "not run in scope",
    }
}

fn row_class(entries: &[&Entry]) -> &'static str {
    let classes: BTreeSet<&str> = entries.iter().map(|e| entry_class(e)).collect();
    ROW_CLASSES
        .iter()
        .find(|name| classes.contains(*name))
        .copied()
        .unwrap_or("no entry")
}

fn passes(entry: &Entry, integration: bool) -> bool {
    if !entry.class_is("verified") {
        return false;
    }
    !integration || entry_lane(entry).is_some_and(|lane| INTEGRATION_LANES.contains(&lane.as_str()))
}

fn covers(entry: &Entry, integration: bool) -> bool {
    strength(entry) == "behaviour" && passes(entry, integration)
}

fn column(entries: &[&Entry], integration: bool, credit: &str) -> &'static str {
    let mine: Vec<&&Entry> = entries.iter().filter(|e| strength(e) == credit).collect();
    let classes: BTreeSet<Option<&str>> = mine.iter().map(|e| e.class.as_deref()).collect();
    if let Some(failing) = FAILING_CLASSES
        .iter()
        .find(|name| classes.contains(&Some(**name)))
    {
        return failing;
    }
    if mine.iter().any(|e| passes(e, integration)) {
        return if credit == "behaviour" {
            "covered"
        } else {
            "contract"
        };
    }
    if classes.contains(&Some("outside run scope")) {
        return "outside run scope";
    }
    if integration && mine.iter().any(|e| passes(e, false)) {
        return "core only";
    }
    "open"
}

fn credits(
    entries: &[&Entry],
    integration: bool,
    unsupported: Option<&Entry>,
    container: bool,
) -> (&'static str, &'static str) {
    let storage = column(entries, integration, "stored");
    let mut behaviour = column(entries, integration, "behaviour");
    if matches!(behaviour, "open" | "core only") && unsupported.is_some() {
        behaviour = "unsupported";
    } else if behaviour == "open"
        && entries
            .iter()
            .any(|e| strength(e) == "refusal" && passes(e, integration))
    {
        behaviour = "refusal only";
    } else if behaviour == "open" && container {
        behaviour = "container";
    }
    (storage, behaviour)
}

fn combined(storage: &str, behaviour: &str) -> &'static str {
    for name in FAILING_CLASSES {
        if name == behaviour || name == storage {
            return name;
        }
    }
    let either = |name: &str| behaviour == name || storage == name;
    match behaviour {
        "covered" => "covered",
        "refused" => "refused, accepted counterpart covered",
        "container" if storage == "contract" => "storage contract, container",
        "unsupported" => match storage {
            "contract" => "storage contract, behaviour unsupported",
            "outside run scope" => "outside run scope",
            _ => "unsupported, no storage case",
        },
        _ if either("outside run scope") => "outside run scope",
        _ if either("core only") => "core only",
        _ if storage == "contract" => "stored only",
        "refusal only" => "refusal only",
        _ => "no evidence",
    }
}

fn binding_verified(row: &Row, entries: &[Entry]) -> bool {
    for entry in entries {
        let Some(binding) = entry.get("binding").and_then(Json::as_str) else {
            continue;
        };
        if !row.bindings.iter().any(|own| own == binding) || !covers(entry, true) {
            continue;
        }
        if !PORTAL_PACKAGES.is_match(binding) || entry_lane(entry).as_deref() == Some("browser") {
            return true;
        }
    }
    false
}

struct RowState {
    state: &'static str,
    values: IndexMap<String, &'static str>,
    reason: Json,
    storage: &'static str,
    behaviour: &'static str,
    value_credits: IndexMap<String, (&'static str, &'static str)>,
}

fn row_state(row: &Row, entries: &[Entry], integration: bool) -> RowState {
    let all: Vec<&Entry> = entries.iter().collect();
    let whole = inaccessible(entries, None).filter(|entry| entry.whole());
    let container = entries
        .iter()
        .any(|entry| entry.is("kind", "container") || entry.is("kind", "alias"));
    let mut value_credits: IndexMap<String, (&'static str, &'static str)> = IndexMap::new();
    for value in &row.discrete {
        let matching: Vec<Entry> = entries
            .iter()
            .filter(|entry| entry.value_is(value))
            .cloned()
            .collect();
        let refs: Vec<&Entry> = matching.iter().collect();
        let unsupported = whole.or_else(|| inaccessible(&matching, Some(value)));
        value_credits.insert(
            value.clone(),
            credits(&refs, integration, unsupported, container),
        );
    }
    let accepted: BTreeSet<String> = value_credits
        .iter()
        .filter(|(_, c)| c.1 == "covered")
        .map(|(value, _)| value.clone())
        .collect();
    let mut values = IndexMap::new();
    for (value, c) in &mut value_credits {
        let always_refused = entries.iter().any(|entry| {
            entry.value_is(value)
                && entry.get("credit").and_then(Json::as_str) == Some(REFUSED_LEVEL)
                && passes(entry, integration)
        });
        if c.1 == "refusal only" && always_refused && accepted.iter().any(|other| other != value) {
            c.1 = "refused";
        }
        values.insert(value.clone(), combined(c.0, c.1));
    }
    let every_level_inert =
        !values.is_empty() && value_credits.values().all(|c| c.1 == "unsupported");
    let unsupported = whole.or_else(|| {
        if every_level_inert {
            inaccessible(entries, None)
        } else {
            None
        }
    });
    let (storage, behaviour) = credits(&all, integration, unsupported, container);
    let mut state = combined(storage, behaviour);
    if PASSING_STATES.contains(&state) && state != "outside run scope" {
        if values.values().any(|v| !PASSING_STATES.contains(v)) {
            state = "value gap";
        } else if values.values().any(|v| *v == "outside run scope") {
            state = "outside run scope";
        } else if state == "covered" && row.binding_changed && !binding_verified(row, entries) {
            state = "binding not verified";
        }
    }
    RowState {
        state,
        values,
        reason: inaccessible_label(unsupported),
        storage,
        behaviour,
        value_credits,
    }
}

impl Gate {
    fn reader_conflicts(&self, row: &Row, entries: &[Entry]) -> Vec<String> {
        if row.readers.is_empty() {
            return Vec::new();
        }
        entries
            .iter()
            .filter(|e| {
                e.is("state", "unreachable")
                    && e.get("reason")
                        .and_then(Json::as_str)
                        .is_some_and(|r| NO_READER.contains(&r))
            })
            .map(|e| {
                format!(
                    "{}: {} has {} runtime reader in the field index ({}), so it cannot be recorded as {}",
                    e.origin(),
                    row.name(),
                    self.an(),
                    row.readers.join(", "),
                    e.text("reason")
                )
            })
            .collect()
    }
}

fn duplicate_problems(entries: &[Entry]) -> Vec<String> {
    let mut seen: HashMap<Vec<String>, String> = HashMap::new();
    let mut problems = Vec::new();
    let shown = |entry: &Entry, key: &str| {
        entry
            .data
            .get(key)
            .map_or_else(|| "None".to_string(), py_str)
    };
    for entry in entries {
        let key: Vec<String> = ["scope", "field", "value", "suite", "case", "state"]
            .iter()
            .map(|k| shown(entry, k))
            .collect();
        if let Some(first) = seen.get(&key) {
            let reprd = |k: &str| entry.data.get(k).map_or_else(|| "None".to_string(), repr);
            problems.push(format!(
                "{}: repeats {first} ({}.{} = {}, case {})",
                entry.origin(),
                shown(entry, "scope"),
                shown(entry, "field"),
                reprd("value"),
                reprd("case")
            ));
        } else {
            seen.insert(key, entry.origin());
        }
    }
    problems
}

fn credits_json(credits: &IndexMap<String, (&'static str, &'static str)>) -> Json {
    Json::Object(
        credits
            .iter()
            .map(|(value, (storage, behaviour))| {
                (
                    value.clone(),
                    json!({"storage": storage, "behaviour": behaviour}),
                )
            })
            .collect(),
    )
}

fn state_record(row: &Row, entries: &[Entry], state: &RowState) -> Map<String, Json> {
    let mut cases = Vec::new();
    for entry in entries {
        let Some(case) = entry.case.as_ref() else {
            continue;
        };
        let credit = match strength(entry) {
            "stored" => "storage",
            other => other,
        };
        let field = |k: &str| entry.data.get(k).cloned().unwrap_or(Json::Null);
        cases.push(json!({
            "case": field("case"),
            "suite": field("suite"),
            "lane": entry_lane(entry),
            "value": field("value"),
            "observation": format!("{} {}", entry.text("state"), entry.text("layer")),
            "credit": credit,
            "verdict": if case.in_scope { case.verdict.clone() } else { "NOT RUN (outside run scope)".into() },
        }));
    }
    let mut record = Map::new();
    record.insert("scope".into(), json!(row.scope));
    record.insert("field".into(), json!(row.field));
    record.insert("state".into(), json!(state.state));
    record.insert("storage".into(), json!(state.storage));
    record.insert("behaviour".into(), json!(state.behaviour));
    record.insert(
        "values".into(),
        object(state.values.iter().map(|(k, v)| (k.clone(), json!(v)))),
    );
    record.insert("value_credits".into(), credits_json(&state.value_credits));
    record.insert("readers".into(), json!(row.readers));
    record.insert("bindings".into(), json!(row.bindings));
    record.insert("binding_changed".into(), json!(row.binding_changed));
    record.insert("cases".into(), Json::Array(cases));
    if !state.reason.is_null() {
        record.insert("reason".into(), state.reason.clone());
    }
    record
}

/// `referenced_cases`: (suite, case) keys named by evidence or a family.
fn referenced_cases(entries: &[Entry], base: &Path) -> BTreeSet<String> {
    let key = |suite: Option<&Json>, case: Option<&Json>| {
        dumps(&json!([
            suite.cloned().unwrap_or(Json::Null),
            case.cloned().unwrap_or(Json::Null)
        ]))
    };
    let mut cases: BTreeSet<String> = entries
        .iter()
        .filter(|e| e.get("suite").is_some_and(truthy) && e.get("case").is_some_and(truthy))
        .map(|e| key(e.get("suite"), e.get("case")))
        .collect();
    for path in sorted_glob(base, "family.json") {
        let Ok(family) = py::json_loads(&std::fs::read_to_string(&path).unwrap_or_default()) else {
            continue;
        };
        let suite = get(&family, "suite");
        for list in ["rows", "open_rules", "refusals"] {
            let items = get(&family, list)
                .filter(|v| truthy(v))
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default();
            for item in &items {
                let own = match item.as_object().and_then(|m| m.get("suite")) {
                    Some(value) => Some(value).filter(|v| !v.is_null()),
                    None => suite,
                };
                cases.insert(key(own, get(item, "case")));
            }
        }
    }
    cases
}

impl Gate {
    fn case_reference_problems(&self, entries: &[Entry], base: &Path) -> Result<Vec<String>> {
        let mut problems = Vec::new();
        let mut cases: Vec<(String, String)> = Vec::new();
        for path in sorted_rglob(base, ".robot") {
            let suite = relative(&path);
            if let Some(found) = self.suite_cases(&suite)? {
                for name in found.keys() {
                    cases.push((suite.clone(), name.clone()));
                }
            }
        }
        let key = |suite: &Json, case: &Json| dumps(&json!([suite, case]));
        let referenced = referenced_cases(entries, base);
        let mut listed: IndexMap<String, (Json, Json)> = IndexMap::new();
        let place = base.join(SUPPLEMENTARY);
        if place.is_file() {
            let items = py::json_loads(&std::fs::read_to_string(&place)?)
                .map_err(|error| anyhow::anyhow!("{}: {}", relative(&place), error.message))?;
            for item in items.as_array().cloned().unwrap_or_default() {
                let suite = get(&item, "suite").cloned().unwrap_or(Json::Null);
                let case = get(&item, "case").cloned().unwrap_or(Json::Null);
                let reason = match item.as_object().and_then(|m| m.get("reason")) {
                    None => String::new(),
                    Some(value) => py_str(value),
                };
                if reason.trim().is_empty() {
                    problems.push(format!(
                        "{}: {} needs a reason",
                        relative(&place),
                        repr(&case)
                    ));
                }
                let id = key(&suite, &case);
                if referenced.contains(&id) {
                    problems.push(format!(
                        "{}: {} is also named by evidence or a family",
                        relative(&place),
                        repr(&case)
                    ));
                }
                listed.insert(id, (suite, case));
            }
        }
        let known: BTreeSet<String> = cases
            .iter()
            .map(|(suite, case)| key(&json!(suite), &json!(case)))
            .collect();
        for (id, (suite, case)) in &listed {
            if !known.contains(id) {
                problems.push(format!(
                    "{}: {} is not in {}",
                    relative(&place),
                    repr(case),
                    py_str(suite)
                ));
            }
        }
        for (suite, case) in &cases {
            let id = key(&json!(suite), &json!(case));
            if !referenced.contains(&id) && !listed.contains_key(&id) {
                problems.push(format!(
                    "{suite}: case {} is named by no evidence or family entry and not listed in {SUPPLEMENTARY}",
                    py::repr_str(case)
                ));
            }
        }
        Ok(problems)
    }

    fn output_problems(
        &self,
        outputs: &[String],
        executed: &IndexMap<String, Executed>,
        scope: &RunScope,
        labels: &HashMap<String, String>,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        if outputs.is_empty() {
            problems.push("No Robot output.xml was given, so no case can be verified".into());
        }
        for (output, count) in executed {
            let place = labels.get(output).cloned().unwrap_or_else(|| {
                format!(
                    "Lane {}",
                    output_lane(output).unwrap_or_else(|| "unknown".into())
                )
            });
            match count {
                Executed::Error(error) => problems.push(format!(
                    "{place}: {output} is unreadable, probably cut off when its run died ({error})"
                )),
                Executed::Count(0) => problems.push(format!(
                    "{place}: {output} holds no executed test (empty or --dryrun)"
                )),
                Executed::Count(_) => {}
            }
        }
        let present: BTreeSet<Option<String>> = outputs.iter().map(|o| output_lane(o)).collect();
        for lane in &scope.lanes {
            if !present.contains(&Some(lane.clone())) {
                problems.push(format!(
                    "Lane {lane} was required in this run but has no output.xml"
                ));
            }
        }
        problems
    }
}

/// Cases the gate itself depends on, by lane: the coverage gate reads the
/// committed Rust enum schema, so a run of the core lane must have run its
/// freshness case and seen it pass; the case is in supplementary.json, which
/// only fails a case that failed or was skipped.
pub const REQUIRED_CASES: [(&str, &str, &str); 1] = [(
    "core",
    "scripts/e2e/robot/battery/election/enum_schema.robot",
    "The committed Rust enum schema is the one sequent-core's types give",
)];

/// A required case of a lane in scope that did not run, or did not pass.
fn required_case_problems(verdicts: &Verdicts, scope: &RunScope) -> Vec<String> {
    REQUIRED_CASES
        .iter()
        .filter(|(lane, _, _)| scope.lanes.iter().any(|name| name == lane))
        .filter_map(|(lane, suite, case)| {
            match verdicts.get(&((*suite).to_string(), (*case).to_string())) {
                Some(verdict) if verdict == "PASS" => None,
                Some(_) => None, // A FAIL or SKIP is already a failure.
                None => Some(format!(
                    "{suite}: {} did not run, but the {lane} lane ran and the gate relies on it",
                    py::repr_str(case)
                )),
            }
        })
        .collect()
}

fn output_lane(path: &str) -> Option<String> {
    let name = Path::new(path)
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())?;
    LANES.contains(&name.as_str()).then_some(name)
}

fn counts_of(names: &[&str], count: impl Fn(&str) -> usize) -> Json {
    Json::Object(
        names
            .iter()
            .map(|name| ((*name).to_string(), json!(count(name))))
            .collect(),
    )
}

/// Options of one report.
#[derive(Default)]
pub struct ReportOptions {
    /// Labels of outputs, by path.
    pub labels: HashMap<String, String>,
    /// Missing outputs and withheld shards.
    pub missing: Vec<String>,
    /// Require stack or browser evidence.
    pub require_integration: bool,
    /// The index to read, if not the checkout's.
    pub index: Option<PathBuf>,
    /// Problems found before the report.
    pub extra_problems: Vec<String>,
}

/// A counter keeping first-seen order, as `collections.Counter`.
#[derive(Default)]
struct Counter(IndexMap<String, usize>);

impl Counter {
    fn add(&mut self, key: &str) {
        *self.0.entry(key.to_string()).or_insert(0) += 1;
    }

    fn get(&self, key: &str) -> usize {
        self.0.get(key).copied().unwrap_or(0)
    }

    fn json(&self) -> Json {
        object(self.0.iter().map(|(k, v)| (k.clone(), json!(v))))
    }
}

impl Gate {
    /// `build_report` of coverage.py.
    ///
    /// # Errors
    /// When the index, evidence or a suite cannot be read.
    pub fn build_report(
        &self,
        outputs: &[String],
        scope: &RunScope,
        base: Option<&Path>,
        options: &ReportOptions,
    ) -> Result<Json> {
        let base = base.unwrap_or(&self.battery);
        let index_path = options.index.clone().unwrap_or_else(|| self.index.clone());
        let mut excluded: IndexMap<Option<String>, usize> = IndexMap::new();
        let mut rows = index_rows(&index_path, Some(&mut excluded), self.branch)?;
        let known: BTreeSet<(Option<String>, String)> = rows
            .iter()
            .map(|row| (row.scope.clone(), row.field.clone()))
            .collect();
        let bindings: Bindings = rows
            .iter()
            .map(|row| ((row.scope.clone(), row.field.clone()), row.bindings.clone()))
            .collect();
        let scopes: BTreeSet<Option<String>> = rows.iter().map(|row| row.scope.clone()).collect();
        let mut problems: Vec<String> = options.extra_problems.clone();
        let mut failures: Vec<String> = Vec::new();
        let domains = rows.iter().filter(|row| !row.discrete.is_empty()).count();
        let levels: usize = rows.iter().map(|row| row.discrete.len()).sum();
        let actual = [rows.len(), scopes.len(), domains, levels];
        if actual != self.expected {
            problems.push(format!(
                "The reviewed index now has {} rows in {} scopes with {} finite domains and {} levels, not {}",
                actual[0],
                actual[1],
                actual[2],
                actual[3],
                self.expected.map(|n| n.to_string()).join(", ")
            ));
        }
        let (verdicts, executed, runs) = read_outputs(outputs);
        failures.extend(options.missing.iter().cloned());
        failures.extend(self.output_problems(outputs, &executed, scope, &options.labels));
        for ((suite, case), verdict) in &verdicts {
            if verdict == "FAIL" || verdict == "SKIP" {
                failures.push(format!("{suite}: {} is {verdict}", py::repr_str(case)));
            }
        }
        failures.extend(required_case_problems(&verdicts, scope));
        for ((suite, case), places) in &runs {
            if places.len() > 1 {
                failures.push(format!(
                    "{suite}: {} ran in {} outputs ({}); each case belongs to one shard",
                    py::repr_str(case),
                    places.len(),
                    places.join(", ")
                ));
            }
        }
        let (every_entry, errors) = load_evidence(base)?;
        problems.extend(errors);
        problems.extend(self.case_reference_problems(&every_entry, base)?);
        let mut entries: Vec<Entry> = Vec::new();
        for entry in every_entry {
            let data = Json::Object(entry.data.clone());
            problems.extend(Self::unknown_product(&data, &entry.origin()));
            if self.for_this_product(&data) && self.case_runs_here(&entry) {
                entries.push(entry);
            }
        }
        problems.extend(duplicate_problems(&entries));
        let mut by_row: HashMap<(Option<String>, String), Vec<Entry>> = HashMap::new();
        for mut entry in entries {
            let entry_problems = self.entry_errors(&entry, &known, Some(&bindings));
            let failed = !entry_problems.is_empty();
            problems.extend(entry_problems);
            if failed {
                continue;
            }
            entry.case = self.case_of(entry.get("suite"), entry.get("case"), &verdicts, scope);
            let class = entry_class(&entry);
            entry.class = Some(class.to_string());
            let case_name = || entry.data.get("case").map_or_else(|| "None".into(), repr);
            if class == "missing case" {
                problems.push(format!(
                    "{}: case {} is not in {}",
                    entry.origin(),
                    case_name(),
                    entry
                        .data
                        .get("suite")
                        .map_or_else(|| "None".into(), py_str)
                ));
            } else if ["failed", "skipped", "not run in scope", "known defect"].contains(&class) {
                failures.push(format!(
                    "{}: {} is {}",
                    entry.origin(),
                    case_name(),
                    entry
                        .case
                        .as_ref()
                        .map(|c| c.verdict.clone())
                        .unwrap_or_default()
                ));
            }
            by_row
                .entry((
                    Some(entry.text("scope").to_string()),
                    entry.text("field").to_string(),
                ))
                .or_default()
                .push(entry);
        }
        let mut report_rows: Vec<Json> = Vec::new();
        let mut row_states: Vec<Json> = Vec::new();
        let mut accounts: Vec<(String, Json, IndexMap<String, Json>)> = Vec::new();
        let mut level_splits: std::collections::BTreeMap<String, Vec<(String, split::Split)>> =
            std::collections::BTreeMap::new();
        let empty = Vec::new();
        for row in &mut rows {
            let mine = by_row
                .get(&(row.scope.clone(), row.field.clone()))
                .unwrap_or(&empty);
            let name = row.name();
            let state = row_state(row, mine, options.require_integration);
            let mut record = state_record(row, mine, &state);
            let levels: Vec<(String, split::Split)> = row
                .discrete
                .iter()
                .map(|level| (level.clone(), split::level_split(mine, level)))
                .collect();
            let whole = split::split_of(mine);
            record.insert("credits".into(), json!(whole.credit_list()));
            record.insert("credit_state".into(), json!(whole.state()));
            record.insert("level_credits".into(), split::levels_json(&levels));
            level_splits.insert(name.clone(), levels);
            problems.extend(self.reader_conflicts(row, mine));
            let assumed: Vec<Entry> = mine
                .iter()
                .map(|entry| {
                    let mut entry = entry.clone();
                    if entry.class.as_deref().is_some_and(|class| {
                        [
                            "not run in scope",
                            "outside run scope",
                            "failed",
                            "skipped",
                            "known defect",
                        ]
                        .contains(&class)
                    }) {
                        entry.class = Some("verified".into());
                    }
                    entry
                })
                .collect();
            let projected = row_state(row, &assumed, options.require_integration);
            let gaps: Map<String, Json> = projected
                .values
                .iter()
                .filter(|(_, c)| !PASSING_STATES.contains(*c))
                .map(|(v, c)| (v.clone(), json!(c)))
                .collect();
            record.insert(
                "if_every_named_case_passed".into(),
                json!({"state": projected.state, "levels": gaps}),
            );
            row_states.push(Json::Object(record));
            if state.state == "binding not verified" {
                failures.push(format!(
                    "{name}: no passing stack or browser case of its {} binding ({}) names it in a `binding` key",
                    self.branch,
                    row.bindings.join(", ")
                ));
            } else if !PASSING_STATES.contains(&state.state)
                && !["no evidence", "missing case"].contains(&state.state)
            {
                let detail = if state.state == "value gap" {
                    format!(
                        " ({})",
                        state
                            .values
                            .iter()
                            .filter(|(_, c)| !PASSING_STATES.contains(*c))
                            .map(|(v, c)| format!("{v}: {c}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                } else {
                    String::new()
                };
                failures.push(format!("{name}: {}{detail}", state.state));
            }
            let refs: Vec<&Entry> = mine.iter().collect();
            let class = row_class(&refs);
            row.class = Some(class.to_string());
            problems.extend(unreachable_conflicts(&name, mine));
            if !mine
                .iter()
                .any(|e| CASE_STATES.contains(&e.text("state")) || e.is("state", "unreachable"))
            {
                problems.push(format!(
                    "{name}: no observed, read-back or unreachable entry"
                ));
            } else if !["verified", "unreachable", "outside run scope"].contains(&class) {
                failures.push(format!("{name}: not verified ({class})"));
            }
            let field_unreachable = mine
                .iter()
                .any(|e| e.is("state", "unreachable") && e.whole());
            let joined = integration_entries(mine);
            let row_inaccessible = inaccessible(mine, None);
            let mut values = Map::new();
            let mut value_evidence = Map::new();
            let mut value_integration: IndexMap<String, Json> = IndexMap::new();
            for value in &row.discrete {
                let matching: Vec<&Entry> = mine.iter().filter(|e| e.value_is(value)).collect();
                let matching_owned: Vec<Entry> = matching.iter().map(|e| (*e).clone()).collect();
                let class = if field_unreachable {
                    "unreachable"
                } else {
                    row_class(&matching)
                };
                values.insert(value.clone(), json!(class));
                value_evidence.insert(
                    value.clone(),
                    json!({"declared": strongest(&matching, false), "verified": strongest(&matching, true)}),
                );
                let closed =
                    row_inaccessible.or_else(|| inaccessible(&matching_owned, Some(value)));
                let joined_value: Vec<&Entry> =
                    joined.iter().filter(|e| e.value_is(value)).collect();
                value_integration.insert(
                    value.clone(),
                    json!({
                        "declared": strongest(&joined_value, false),
                        "verified": strongest(&joined_value, true),
                        "inaccessible": inaccessible_label(closed),
                    }),
                );
                if class == "no entry" {
                    problems.push(format!(
                        "{name}: value {value} has no case, refusal or rationale"
                    ));
                } else if !["verified", "unreachable", "outside run scope"].contains(&class) {
                    failures.push(format!("{name}: value {value} not verified ({class})"));
                }
            }
            let joined_refs: Vec<&Entry> = joined.iter().collect();
            let evidence =
                json!({"declared": strongest(&refs, false), "verified": strongest(&refs, true)});
            let integration = json!({
                "declared": strongest(&joined_refs, false),
                "verified": strongest(&joined_refs, true),
                "inaccessible": inaccessible_label(row_inaccessible),
            });
            let mut record = row.json();
            record.insert(
                "entries".into(),
                Json::Array(mine.iter().map(Entry::json).collect()),
            );
            record.insert("value_classes".into(), Json::Object(values));
            record.insert("evidence".into(), evidence);
            record.insert("value_evidence".into(), Json::Object(value_evidence));
            record.insert("integration".into(), integration.clone());
            record.insert(
                "value_integration".into(),
                object(value_integration.clone()),
            );
            accounts.push((name.clone(), integration, value_integration));
            report_rows.push(Json::Object(record));
        }
        let mut families = Vec::new();
        for path in sorted_glob(base, "family.json") {
            let family = check_family(self, &path, &verdicts, scope);
            for problem in family["errors"].as_array().into_iter().flatten() {
                problems.push(py_str(problem));
            }
            for failure in family["failures"].as_array().into_iter().flatten() {
                failures.push(py_str(failure));
            }
            families.push(family);
        }
        let integration = integration_account(&accounts);
        if options.require_integration {
            let gaps = &integration["gaps"];
            let unmapped: BTreeSet<String> = gaps["declared"]["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(py_str)
                .collect();
            for name in gaps["verified"]["rows"].as_array().into_iter().flatten() {
                let name = py_str(name);
                failures.push(format!(
                    "{name}: {} stack or browser case (integration)",
                    if unmapped.contains(&name) {
                        "has no"
                    } else {
                        "no passing"
                    }
                ));
            }
            let unmapped_values: BTreeSet<String> = gaps["declared"]["values"]
                .as_array()
                .into_iter()
                .flatten()
                .map(dumps)
                .collect();
            for item in gaps["verified"]["values"].as_array().into_iter().flatten() {
                failures.push(format!(
                    "{}: value {} has {} stack or browser case (integration)",
                    py_str(&item[0]),
                    py_str(&item[1]),
                    if unmapped_values.contains(&dumps(item)) {
                        "no"
                    } else {
                        "no passing"
                    }
                ));
            }
        }
        let mut seen = BTreeSet::new();
        failures.retain(|failure| seen.insert(failure.clone()));
        let mut report = summarize(&report_rows, &families, problems, failures, scope);
        let object = report.as_object_mut().context("the report is an object")?;
        object.insert("integration".into(), integration);
        let mut states = Counter::default();
        for record in &row_states {
            states.add(record["state"].as_str().unwrap_or_default());
        }
        object.insert("credit_split".into(), credit_split(&rows, &level_splits));
        if self.check_variants {
            let checked = variants::check(&self.root, base, &self.product, &rows, &level_splits)?;
            object.insert("enum_variants".into(), checked.document);
            object.insert("enum_variant_problems".into(), json!(checked.problems));
        }
        object.insert("row_states".into(), Json::Array(row_states.clone()));
        object.insert("states".into(), states.json());
        let covered = states.get("covered");
        let unsupported = states.get("storage contract, behaviour unsupported");
        let container = states.get("storage contract, container");
        object.insert(
            "credit_totals".into(),
            json!({
                "behaviour covered": covered,
                "storage contract, behaviour unsupported": unsupported,
                "storage contract, container": container,
                "open": row_states.len() - covered - unsupported - container,
            }),
        );
        let mut per_scope: IndexMap<Option<String>, usize> = IndexMap::new();
        for row in &rows {
            *per_scope.entry(row.scope.clone()).or_insert(0) += 1;
        }
        per_scope.sort_keys();
        let per_scope: Map<String, Json> = per_scope
            .into_iter()
            .map(|(scope, n)| (scope.unwrap_or_else(|| "null".into()), json!(n)))
            .collect();
        let index_shown = index_path
            .strip_prefix(&self.root)
            .map(|p| p.to_string_lossy().into_owned())
            .with_context(|| {
                format!(
                    "'{}' is not in the subpath of '{}'",
                    index_path.display(),
                    self.root.display()
                )
            })?;
        object.insert(
            "index".into(),
            json!({
                "path": index_shown,
                "branch": self.branch,
                "release_rows": rows.len(),
                "release_scopes": scopes.len(),
                "finite_domains": domains,
                "release_levels": levels,
                "expected": {"rows": self.expected[0], "scopes": self.expected[1], "domains": self.expected[2], "levels": self.expected[3]},
                "excluded_release_only_rows": excluded.values().sum::<usize>(),
                "rows_per_scope": per_scope,
            }),
        );
        let outputs_json: Map<String, Json> = outputs
            .iter()
            .map(|path| {
                let count = match executed.get(path) {
                    Some(Executed::Count(n)) => json!(n),
                    Some(Executed::Error(error)) => json!(error),
                    None => json!(0),
                };
                (path.clone(), count)
            })
            .collect();
        object.insert("outputs".into(), Json::Object(outputs_json));
        Ok(report)
    }
}

/// Levels per split state, and the levels observed only through the admin
/// form or only by a storage read-back, with their cases.
fn credit_split(
    rows: &[Row],
    splits: &std::collections::BTreeMap<String, Vec<(String, split::Split)>>,
) -> Json {
    let mut counts: IndexMap<&str, usize> = split::SPLIT_STATES.iter().map(|s| (*s, 0)).collect();
    let mut only: IndexMap<&str, Vec<Json>> = IndexMap::new();
    for state in [split::STATE_ADMIN_ONLY, split::STATE_STORAGE_ONLY] {
        only.insert(state, Vec::new());
    }
    for row in rows {
        let name = row.name();
        for (level, split) in splits.get(&name).into_iter().flatten() {
            let state = split.state();
            *counts.entry(state).or_insert(0) += 1;
            if let Some(list) = only.get_mut(state) {
                let cases: Vec<Json> = split
                    .cases
                    .iter()
                    .map(|(suite, case)| json!({"suite": suite, "case": case}))
                    .collect();
                list.push(json!({"row": name, "level": level, "cases": cases}));
            }
        }
    }
    json!({
        "levels": object(counts.into_iter().map(|(k, v)| (k.to_string(), json!(v)))),
        "admin_only": only[split::STATE_ADMIN_ONLY],
        "storage_only": only[split::STATE_STORAGE_ONLY],
    })
}

fn integration_account(rows: &[(String, Json, IndexMap<String, Json>)]) -> Json {
    let total_values: usize = rows.iter().map(|r| r.2.len()).sum();
    let mut inaccessible_rows = Vec::new();
    let mut inaccessible_values = Vec::new();
    for (name, integration, values) in rows {
        if !integration["inaccessible"].is_null() {
            inaccessible_rows.push(json!([name, integration["inaccessible"]]));
        }
        for (value, account) in values {
            if !account["inaccessible"].is_null() && integration["inaccessible"].is_null() {
                inaccessible_values.push(json!([name, value, account["inaccessible"]]));
            }
        }
    }
    let mut rows_with = Map::new();
    let mut values_with = Map::new();
    let mut rows_by = Map::new();
    let mut values_by = Map::new();
    let mut gaps = Map::new();
    for kind in ["declared", "verified"] {
        rows_by.insert(
            kind.into(),
            counts_of(&EVIDENCE_CLASSES, |c| {
                rows.iter().filter(|r| r.1[kind] == c).count()
            }),
        );
        values_by.insert(
            kind.into(),
            counts_of(&EVIDENCE_CLASSES, |c| {
                rows.iter()
                    .flat_map(|r| r.2.values())
                    .filter(|v| v[kind] == c)
                    .count()
            }),
        );
        rows_with.insert(
            kind.into(),
            json!(rows.iter().filter(|r| r.1[kind] != "none").count()),
        );
        values_with.insert(
            kind.into(),
            json!(rows
                .iter()
                .flat_map(|r| r.2.values())
                .filter(|v| v[kind] != "none")
                .count()),
        );
        let gap_rows: Vec<Json> = rows
            .iter()
            .filter(|r| r.1[kind] == "none" && !truthy(&r.1["inaccessible"]))
            .map(|r| json!(r.0))
            .collect();
        let gap_values: Vec<Json> = rows
            .iter()
            .flat_map(|r| {
                r.2.iter()
                    .filter(|(_, v)| v[kind] == "none" && !truthy(&v["inaccessible"]))
                    .map(|(value, _)| json!([r.0, value]))
            })
            .collect();
        gaps.insert(kind.into(), json!({"rows": gap_rows, "values": gap_values}));
    }
    json!({
        "rows": rows.len(),
        "values": total_values,
        "rows_with_integration": rows_with,
        "values_with_integration": values_with,
        "rows_by_evidence": rows_by,
        "values_by_evidence": values_by,
        "gaps": gaps,
        "inaccessible": {"rows": inaccessible_rows, "values": inaccessible_values},
    })
}

fn summarize(
    rows: &[Json],
    families: &[Json],
    problems: Vec<String>,
    failures: Vec<String>,
    scope: &RunScope,
) -> Json {
    let mut by_class = Counter::default();
    let mut by_scope: IndexMap<String, Counter> = IndexMap::new();
    let mut by_state: IndexMap<&str, Counter> =
        STATES.iter().map(|s| (*s, Counter::default())).collect();
    let mut sorted_layers = LAYERS.to_vec();
    sorted_layers.sort_unstable();
    let mut by_layer: IndexMap<&str, Counter> = sorted_layers
        .iter()
        .map(|l| (*l, Counter::default()))
        .collect();
    let mut defects = Vec::new();
    let row_case = |entry: &Json| -> Option<(String, bool, bool)> {
        let case = &entry["case_result"];
        (!case.is_null()).then(|| {
            (
                py_str(&case["verdict"]),
                case["in_scope"].as_bool().unwrap_or(false),
                case["known_defect"].as_bool().unwrap_or(false),
            )
        })
    };
    for row in rows {
        let class = py_str(&row["class"]);
        by_class.add(&class);
        let scope_key = py_str(&row["scope"]);
        let counter = by_scope.entry(scope_key).or_default();
        counter.add("rows");
        counter.add(&class);
        for entry in row["entries"].as_array().into_iter().flatten() {
            let verdict = match row_case(entry) {
                None => "no case".to_string(),
                Some((verdict, true, _)) => verdict,
                Some(_) => "outside run scope".to_string(),
            };
            if let Some(counter) = by_state.get_mut(entry["state"].as_str().unwrap_or_default()) {
                counter.add(&verdict);
            }
            if let Some(counter) = by_layer.get_mut(entry["layer"].as_str().unwrap_or_default()) {
                counter.add(&verdict);
            }
            if let Some((verdict, _, true)) = row_case(entry) {
                if verdict == "FAIL" {
                    defects.push(json!({
                        "scope": entry["scope"], "field": entry["field"], "value": entry["value"],
                        "suite": entry["suite"], "case": entry["case"],
                    }));
                }
            }
        }
    }
    let has_case = rows
        .iter()
        .filter(|r| {
            r["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|e| row_case(e).is_some_and(|(verdict, _, _)| verdict != "MISSING"))
        })
        .count();
    let executed = rows
        .iter()
        .filter(|r| {
            r["entries"].as_array().into_iter().flatten().any(|e| {
                row_case(e).is_some_and(|(verdict, _, _)| {
                    ["PASS", "FAIL", "SKIP"].contains(&verdict.as_str())
                })
            })
        })
        .count();
    let mut scopes: Vec<(&String, &Counter)> = by_scope.iter().collect();
    scopes.sort_by(|a, b| a.0.cmp(b.0));
    let evidence_counts = |unit: &str| -> Json {
        let mut map = Map::new();
        for kind in ["declared", "verified"] {
            map.insert(
                kind.into(),
                counts_of(&EVIDENCE_CLASSES, |name| {
                    if unit == "rows" {
                        rows.iter().filter(|r| r["evidence"][kind] == name).count()
                    } else {
                        rows.iter()
                            .flat_map(|r| {
                                r["value_evidence"]
                                    .as_object()
                                    .into_iter()
                                    .flat_map(|m| m.values())
                            })
                            .filter(|v| v[kind] == name)
                            .count()
                    }
                }),
            );
        }
        Json::Object(map)
    };
    let mut open_rules = Vec::new();
    for family in families {
        for rule in family
            .get("open_rules")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let mut rule = rule.as_object().cloned().unwrap_or_default();
            rule.insert("family".into(), family["family"].clone());
            open_rules.push(Json::Object(rule));
        }
    }
    json!({
        "denominator": rows.len(),
        "scope": scope.label(),
        "totals": {
            "has a case": has_case,
            "case executed": executed,
            "verified (case passed)": by_class.get("verified"),
            "unreachable (rationale only)": by_class.get("unreachable"),
        },
        "rows_by_class": counts_of(&ROW_CLASSES, |name| by_class.get(name)),
        "rows_by_evidence": evidence_counts("rows"),
        "values_by_evidence": evidence_counts("values"),
        "entries_by_state_and_verdict": by_state.iter().map(|(k, c)| ((*k).to_string(), c.json())).collect::<Map<_, _>>(),
        "entries_by_layer_and_verdict": by_layer.iter().map(|(k, c)| ((*k).to_string(), c.json())).collect::<Map<_, _>>(),
        "scopes": scopes.into_iter().map(|(k, c)| (k.clone(), c.json())).collect::<Map<_, _>>(),
        "known_defects": defects,
        "open_rules": open_rules,
        "rows": rows,
        "families": families,
        "problems": problems,
        "failures": failures,
    })
}

/// The scanner rules and files named by a shard's withheld-report summary, or `None`.
fn withheld_report(artifact: &Path) -> Option<String> {
    let marker = artifact.join("withheld.json");
    if !marker.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&marker).unwrap_or_default();
    let Ok(Json::Object(summary)) = py::json_loads(&text) else {
        return Some("its summary is unreadable".into());
    };
    let findings: Vec<Json> = summary
        .get("findings")
        .filter(|v| truthy(v))
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    let named: Vec<String> = findings
        .iter()
        .filter(|item| item.is_object())
        .map(|item| {
            let field = |k: &str| item.get(k).map_or_else(|| "None".to_string(), py_str);
            format!("{} in {}", field("rule"), field("file"))
        })
        .collect();
    Some(if named.is_empty() {
        "no finding recorded".into()
    } else {
        named.join("; ")
    })
}

const USAGE: &str =
    "usage: step-robot coverage [-h] [--strict | --report-only] --report-dir REPORT_DIR
                           [--robot-output ROBOT_OUTPUT]
                           [--require-lanes REQUIRE_LANES]
                           [--browser-set {pr,all}] [--require-integration]
                           [--shards-dir SHARDS_DIR]
                           [--shard-prefix SHARD_PREFIX]
                           [--expect-shard NAME=LANE[,LANE]]";

const HELP: &str = "Join the reviewed field index, the battery evidence maps and Robot verdicts.

options:
  -h, --help            show this help message and exit
  --strict
  --report-only
  --report-dir REPORT_DIR
  --robot-output ROBOT_OUTPUT
  --require-lanes REQUIRE_LANES
                        comma-separated lanes this run executed: core, stack,
                        browser
  --browser-set {pr,all}
  --require-integration
                        fail when a row or finite value has no passing stack
                        or browser case, unless an unreachable entry gives a
                        reason
  --shards-dir SHARDS_DIR
                        directory holding one downloaded artifact directory
                        per shard
  --shard-prefix SHARD_PREFIX
                        artifact name before the shard name
  --expect-shard NAME=LANE[,LANE]
                        a shard whose lanes must each have an output under
                        --shards-dir";

#[derive(Default)]
struct Options {
    strict: bool,
    report_only: bool,
    report_dir: Option<String>,
    robot_output: Vec<String>,
    require_lanes: Option<String>,
    browser_set: Option<String>,
    require_integration: bool,
    shards_dir: Option<String>,
    shard_prefix: String,
    expect_shard: Vec<String>,
}

const FLAGS: [&str; 11] = [
    "--help",
    "--strict",
    "--report-only",
    "--report-dir",
    "--robot-output",
    "--require-lanes",
    "--browser-set",
    "--require-integration",
    "--shards-dir",
    "--shard-prefix",
    "--expect-shard",
];

/// An argparse error: usage and message on stderr, status 2.
fn usage_error(message: &str) -> u8 {
    eprintln!("{USAGE}\nstep-robot coverage: error: {message}");
    2
}

fn parse(args: &[String]) -> std::result::Result<Options, u8> {
    let mut options = Options::default();
    let mut extras: Vec<String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "-h" || arg == "--help" {
            println!("{USAGE}\n\n{HELP}");
            return Err(0);
        }
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_string(), Some(value.to_string()))
            }
            _ => (arg.clone(), None),
        };
        if !flag.starts_with("--") {
            extras.push(arg.clone());
            index += 1;
            continue;
        }
        let matching: Vec<&str> = FLAGS
            .iter()
            .copied()
            .filter(|known| *known == flag || known.starts_with(&flag))
            .collect();
        let name = if matching.contains(&flag.as_str()) {
            flag.clone()
        } else if matching.len() == 1 {
            matching[0].to_string()
        } else if matching.is_empty() {
            extras.push(arg.clone());
            index += 1;
            continue;
        } else {
            return Err(usage_error(&format!(
                "ambiguous option: {flag} could match {}",
                matching.join(", ")
            )));
        };
        if name == "--help" {
            println!("{USAGE}\n\n{HELP}");
            return Err(0);
        }
        let switch = matches!(
            name.as_str(),
            "--strict" | "--report-only" | "--require-integration"
        );
        let value = if switch {
            if inline.is_some() {
                return Err(usage_error(&format!(
                    "argument {name}: ignored explicit argument '{}'",
                    inline.unwrap_or_default()
                )));
            }
            None
        } else if let Some(value) = inline {
            Some(value)
        } else {
            index += 1;
            match args.get(index) {
                Some(value) if !value.starts_with('-') || value == "-" => Some(value.clone()),
                _ => {
                    return Err(usage_error(&format!(
                        "argument {name}: expected one argument"
                    )))
                }
            }
        };
        match name.as_str() {
            "--strict" => {
                if options.report_only {
                    return Err(usage_error(
                        "argument --strict: not allowed with argument --report-only",
                    ));
                }
                options.strict = true;
            }
            "--report-only" => {
                if options.strict {
                    return Err(usage_error(
                        "argument --report-only: not allowed with argument --strict",
                    ));
                }
                options.report_only = true;
            }
            "--require-integration" => options.require_integration = true,
            "--report-dir" => options.report_dir = value,
            "--robot-output" => options.robot_output.extend(value),
            "--require-lanes" => options.require_lanes = value,
            "--browser-set" => {
                let value = value.unwrap_or_default();
                if value != "pr" && value != "all" {
                    return Err(usage_error(&format!(
                        "argument --browser-set: invalid choice: '{value}' (choose from 'pr', 'all')"
                    )));
                }
                options.browser_set = Some(value);
            }
            "--shards-dir" => options.shards_dir = value,
            "--shard-prefix" => options.shard_prefix = value.unwrap_or_default(),
            "--expect-shard" => options.expect_shard.extend(value),
            _ => {}
        }
        index += 1;
    }
    if options.report_dir.is_none() {
        return Err(usage_error(
            "the following arguments are required: --report-dir",
        ));
    }
    if !extras.is_empty() {
        return Err(usage_error(&format!(
            "unrecognized arguments: {}",
            extras.join(" ")
        )));
    }
    Ok(options)
}

/// `step-robot coverage`.
///
/// # Errors
/// When the index, the evidence or a report file cannot be read or written.
pub fn run(args: &[String]) -> Result<u8> {
    let options = match parse(args) {
        Ok(options) => options,
        Err(code) => return Ok(code),
    };
    let root = super::root();
    let product = crate::libraries::product::product_of(&root)
        .map_err(|failure| anyhow::anyhow!("{}", failure.message))?;
    let gate = Gate::new(&root, &product);
    run_with(&gate, &options)
}

fn run_with(gate: &Gate, options: &Options) -> Result<u8> {
    if !options.expect_shard.is_empty() && options.shards_dir.is_none() {
        return Ok(usage_error("--expect-shard needs --shards-dir"));
    }
    let lanes_text = options
        .require_lanes
        .clone()
        .unwrap_or_else(|| LANES.join(","));
    let lanes: Vec<&str> = lanes_text.split(',').filter(|l| !l.is_empty()).collect();
    let mut unknown: Vec<&str> = lanes
        .iter()
        .copied()
        .filter(|lane| !LANES.contains(lane))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !unknown.is_empty() {
        unknown.sort_unstable();
        let listed: Vec<String> = unknown.iter().map(|l| py::repr_str(l)).collect();
        return Ok(usage_error(&format!(
            "unknown lanes [{}]",
            listed.join(", ")
        )));
    }
    let scope = RunScope::new(&lanes, options.browser_set.as_deref().unwrap_or("all"));
    let mut outputs = Vec::new();
    let mut report_options = ReportOptions {
        require_integration: options.require_integration,
        ..ReportOptions::default()
    };
    for path in &options.robot_output {
        let path = py_path(path);
        if Path::new(&path).is_file() {
            outputs.push(path);
        } else {
            report_options
                .missing
                .push(format!("Robot output {path} does not exist"));
        }
    }
    let shards_dir = options.shards_dir.as_deref().map(py_path);
    for expected in &options.expect_shard {
        let (name, shard_lanes) = expected.split_once('=').unwrap_or((expected, ""));
        if name.is_empty() || shard_lanes.is_empty() {
            return Ok(usage_error(&format!(
                "--expect-shard {} is not NAME=LANE[,LANE]",
                py::repr_str(expected)
            )));
        }
        let shards = shards_dir.clone().unwrap_or_default();
        let artifact = join(&shards, &format!("{}{name}", options.shard_prefix));
        if let Some(withheld) = withheld_report(Path::new(&artifact)) {
            report_options.missing.push(format!(
                "Shard {name}: the publication scan withheld its report ({withheld}); its artifact holds only withheld.md and withheld.json"
            ));
            continue;
        }
        for lane in shard_lanes.split(',') {
            let path = py_path(&join(&artifact, &format!("robot/{lane}/output.xml")));
            if Path::new(&path).is_file() {
                report_options
                    .labels
                    .insert(path.clone(), format!("Shard {name}, lane {lane}"));
                outputs.push(path);
            } else {
                report_options.missing.push(format!(
                    "Shard {name}, lane {lane}: no output.xml (expected {path})"
                ));
            }
        }
    }
    if let Some(shards) = shards_dir.as_deref().filter(|s| Path::new(s).is_dir()) {
        let expected: BTreeSet<String> = options
            .expect_shard
            .iter()
            .map(|item| {
                format!(
                    "{}{}",
                    options.shard_prefix,
                    item.split_once('=').map_or(item.as_str(), |(n, _)| n)
                )
            })
            .collect();
        let mut artifacts: Vec<PathBuf> = std::fs::read_dir(shards)?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        artifacts.sort();
        for path in artifacts {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if path.is_dir() && name.starts_with(&options.shard_prefix) && !expected.contains(&name)
            {
                report_options.extra_problems.push(format!(
                    "Shard artifact {name} is not an expected shard; name it with --expect-shard"
                ));
            }
        }
    }
    let report = gate.build_report(&outputs, &scope, None, &report_options)?;
    let report_dir = py_path(options.report_dir.as_deref().unwrap_or("."));
    std::fs::create_dir_all(&report_dir).with_context(|| format!("creating {report_dir}"))?;
    let indented = py::Dumps {
        indent: Some(2),
        ..py::Dumps::DEFAULT
    };
    std::fs::write(
        Path::new(&report_dir).join("coverage.json"),
        indented.write(&report),
    )?;
    std::fs::write(
        Path::new(&report_dir).join("coverage.md"),
        markdown::markdown(&report),
    )?;
    let states = json!({
        "denominator": report["denominator"],
        "credit_totals": report["credit_totals"],
        "states": report["states"],
        "credit_split": report["credit_split"]["levels"],
        "rows": report["row_states"],
    });
    std::fs::write(
        Path::new(&report_dir).join("row-states.json"),
        indented.write(&states),
    )?;
    if !report["enum_variants"].is_null() {
        std::fs::write(
            Path::new(&report_dir).join(variants::OUTPUT),
            indented.write(&report["enum_variants"]),
        )?;
    }
    let counted: Vec<String> = ROW_STATES
        .iter()
        .filter_map(|name| {
            let n = report["states"][*name].as_u64().unwrap_or(0);
            (n > 0).then(|| format!("{n} {name}"))
        })
        .collect();
    let totals: Vec<String> = report["totals"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| format!("{} {name}", py_str(value)))
        .collect();
    let length = |key: &str| report[key].as_array().map_or(0, Vec::len);
    println!(
        "Coverage of {} {} rows ({}): {}; {}; {} structural problems, {} not verified, {} open rules awaiting a product decision. Report: {}",
        py_str(&report["denominator"]),
        gate.branch,
        py_str(&report["scope"]),
        counted.join(", "),
        totals.join(", "),
        length("problems"),
        length("failures"),
        length("open_rules"),
        join(&report_dir, "coverage.md")
    );
    let index = &report["index"];
    let actual: Vec<u64> = [
        "release_rows",
        "release_scopes",
        "finite_domains",
        "release_levels",
    ]
    .iter()
    .map(|k| index[*k].as_u64().unwrap_or(0))
    .collect();
    if actual != gate.expected.map(|n| n as u64) {
        eprintln!("The reviewed index drifted: {}", repr(index));
        return Ok(1);
    }
    if let Some(problems) = report["enum_variant_problems"]
        .as_array()
        .filter(|problems| !problems.is_empty())
    {
        eprintln!(
            "The field index's levels and the Rust enums disagree ({} problems):",
            problems.len()
        );
        for line in problems {
            eprintln!("{}", py_str(line));
        }
        return Ok(1);
    }
    if options.strict && (length("problems") > 0 || length("failures") > 0) {
        for line in report["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(report["failures"].as_array().into_iter().flatten())
        {
            eprintln!("{}", py_str(line));
        }
        return Ok(1);
    }
    Ok(0)
}
