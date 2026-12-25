// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The reviewed field index: the rows of one branch, their finite levels and
//! the reader and writer files each branch links.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Map, Value as Json};

#[allow(clippy::expect_used)]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

static BRANCH_LINK: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"\[(OVCS|10\.1)\]\(https://github\.com/sequentech/step/blob/\w+/([^)#\s]+)(?:#L\d+)?\)")
});
static LEVEL: LazyLock<Regex> = LazyLock::new(|| regex(r"`([^`]+)`"));
static SCOPE: LazyLock<Regex> = LazyLock::new(|| regex(r"^Scope `([^`]+)`"));
static BRANCH_PREFIX: LazyLock<Regex> = LazyLock::new(|| regex(r"^(10\.1|OVCS)\s*"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| regex(r"\s+"));

/// One row of the index.
#[derive(Clone, Debug)]
pub struct Row {
    /// Its scope (`None` before any `Scope` line).
    pub scope: Option<String>,
    /// The field.
    pub field: String,
    /// The "Declared values" cell.
    pub values: String,
    /// The branch's finite levels.
    pub discrete: Vec<String>,
    /// Prose beside the levels.
    pub partition_note: String,
    /// The source cell.
    pub source: String,
    /// The branch's reader and writer files.
    pub bindings: Vec<String>,
    /// A row of both branches whose files differ.
    pub binding_changed: bool,
    /// The branch's runtime readers.
    pub readers: Vec<String>,
    /// The row class, once evidence is read.
    pub class: Option<String>,
}

impl Row {
    /// `scope.field`, as the reports name a row.
    pub fn name(&self) -> String {
        format!("{}.{}", self.scope.as_deref().unwrap_or("None"), self.field)
    }

    /// The row as coverage.json writes it.
    pub fn json(&self) -> Map<String, Json> {
        let mut map = Map::new();
        map.insert("scope".into(), json!(self.scope));
        map.insert("field".into(), json!(self.field));
        map.insert("values".into(), json!(self.values));
        map.insert("discrete".into(), json!(self.discrete));
        map.insert("partition_note".into(), json!(self.partition_note));
        map.insert("source".into(), json!(self.source));
        map.insert("bindings".into(), json!(self.bindings));
        map.insert("binding_changed".into(), json!(self.binding_changed));
        map.insert("readers".into(), json!(self.readers));
        if let Some(class) = &self.class {
            map.insert("class".into(), json!(class));
        }
        map
    }
}

/// Python's `str.strip(chars)`.
fn strip_chars<'a>(text: &'a str, chars: &[char]) -> &'a str {
    text.trim_matches(|c| chars.contains(&c))
}

/// Every backticked level of one branch in a "Declared values" cell, however
/// few: a row with fewer than two has no finite levels ([`branch_levels`]),
/// but the variant check still compares them with the field's enum.
pub fn branch_tokens(cell: &str, branch: &str) -> Vec<String> {
    let ovcs = branch == "OVCS";
    let mut part = cell;
    if let Some((before, after)) = cell.split_once("/ OVCS") {
        part = if ovcs { after } else { before };
    } else if cell.starts_with("OVCS") {
        if let Some((before, after)) = cell.split_once("/ 10.1") {
            part = if ovcs { before } else { after };
        }
    }
    let part = BRANCH_PREFIX.replace(part.trim(), "").into_owned();
    LEVEL
        .captures_iter(&part)
        .map(|found| found[1].to_string())
        .collect()
}

/// The finite levels of one branch in a "Declared values" cell, and any prose beside them.
pub fn branch_levels(cell: &str, branch: &str) -> (Vec<String>, String) {
    let ovcs = branch == "OVCS";
    let mut part = cell;
    if let Some((before, after)) = cell.split_once("/ OVCS") {
        part = if ovcs { after } else { before };
    } else if cell.starts_with("OVCS") {
        if let Some((before, after)) = cell.split_once("/ 10.1") {
            part = if ovcs { before } else { after };
        }
    }
    let part = BRANCH_PREFIX.replace(part.trim(), "").into_owned();
    let levels: Vec<String> = LEVEL
        .captures_iter(&part)
        .map(|found| found[1].to_string())
        .collect();
    if levels.len() < 2 {
        return (Vec::new(), String::new());
    }
    let note = LEVEL.replace_all(&part, "").replace(',', " ");
    let note = strip_chars(&note, &[' ', '(', ')']);
    (levels, SPACES.replace_all(note, " ").into_owned())
}

/// The rows of one branch; rows of the other branch only are counted into `excluded` per scope.
///
/// # Errors
/// When the index cannot be read.
pub fn index_rows(
    path: &Path,
    mut excluded: Option<&mut IndexMap<Option<String>, usize>>,
    branch: &str,
) -> Result<Vec<Row>> {
    let other = if branch == "OVCS" { "10.1" } else { "OVCS" };
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading {}", path.display()))?
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut rows = Vec::new();
    let mut scope: Option<String> = None;
    for line in crate::libraries::py::splitlines(&text) {
        if let Some(found) = SCOPE.captures(line) {
            scope = Some(found[1].to_string());
            continue;
        }
        if !line.starts_with("| `") {
            continue;
        }
        let trimmed = strip_chars(line.trim(), &['|']);
        let cells: Vec<&str> = trimmed.split('|').map(str::trim).collect();
        let cell = |n: usize| cells.get(n).copied().unwrap_or_default();
        if !cell(3).contains(&format!("[{branch}]")) {
            if let Some(excluded) = excluded.as_deref_mut() {
                *excluded.entry(scope.clone()).or_insert(0) += 1;
            }
            continue;
        }
        let values = cell(1).to_string();
        let (discrete, note) = branch_levels(&values, branch);
        let joined = cells
            .get(4..cells.len().min(7))
            .unwrap_or_default()
            .join(" ");
        let links: Vec<(String, String)> = BRANCH_LINK
            .captures_iter(&joined)
            .map(|found| (found[1].to_string(), found[2].to_string()))
            .collect();
        let of = |name: &str| -> Vec<String> {
            links
                .iter()
                .filter(|(owner, _)| owner == name)
                .map(|(_, path)| path.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        let mine = of(branch);
        let theirs = of(other);
        let shared = cell(3).contains(&format!("[{other}]"));
        let readers: Vec<String> = BRANCH_LINK
            .captures_iter(cell(4))
            .filter(|found| &found[1] == branch)
            .map(|found| found[2].to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        rows.push(Row {
            scope: scope.clone(),
            field: strip_chars(cell(0), &['`']).to_string(),
            values,
            discrete,
            partition_note: note,
            source: cell(3).to_string(),
            binding_changed: shared && !mine.is_empty() && mine != theirs,
            bindings: mine,
            readers,
            class: None,
        });
    }
    Ok(rows)
}
