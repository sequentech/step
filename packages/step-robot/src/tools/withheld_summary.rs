// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot withheld-summary`: what a shard ran, for when the publication
//! scan withholds its report. Ported from `scripts/e2e/withheld_summary.py`.
//!
//! ```text
//! step-robot withheld-summary --shard NAME --results DIR --scanned DIR --out DIR
//! ```
//!
//! Writes withheld.json and withheld.md under --out: each case's name and
//! status with the first line of its failure message redacted, and each
//! scanner finding as the rule and the file it fired in, never the matched
//! text. The summary is scanned in turn; if it is still refused, the reasons
//! go, and then the case names, until only the counts are left.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _, Result};
use clap::Parser;
use indexmap::IndexMap;
use quick_xml::events::Event;
use serde_json::{json, Value as Json};

use super::scan_artifacts::{self, Secrets};
use crate::libraries::journeys::diagnostics;
use crate::libraries::py::{splitlines, Dumps};

/// The summary's file name.
pub const MARKER: &str = "withheld.json";
/// A reason is cut to this many characters.
pub const REASON_LIMIT: usize = 200;
/// The detail levels, most detailed first.
pub const DETAIL: [&str; 3] = [
    "cases and first reasons",
    "cases without reasons",
    "counts only",
];

/// The lanes run-battery.sh runs by default, each with its own output directory under robot/.
///
/// # Errors
/// A script that cannot be read or declares no default lanes.
pub fn lanes(script: &Path) -> Result<Vec<String>> {
    let text =
        std::fs::read_to_string(script).with_context(|| format!("reading {}", script.display()))?;
    let declared = text
        .split('\n')
        .find_map(|line| line.strip_prefix("lanes="))
        .filter(|lanes| {
            !lanes.is_empty() && lanes.bytes().all(|b| b.is_ascii_lowercase() || b == b',')
        });
    match declared {
        Some(lanes) => Ok(lanes.split(',').map(String::from).collect()),
        None => bail!("{} declares no default lanes", script.display()),
    }
}

/// One case a lane ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub lane: String,
    pub suite: String,
    pub case: String,
    pub status: String,
    pub reason: String,
}

/// A `<test>` being read: its name, its depth, and its last `<status>` child so far.
struct Test {
    name: String,
    depth: usize,
    status: Option<(String, String)>,
}

/// A `<status>` being read: its depth, its status attribute, its text before
/// any child, and whether a child ended that text.
struct Status {
    depth: usize,
    value: String,
    text: String,
    closed: bool,
}

/// The reading of one output.xml.
#[derive(Default)]
struct Reading {
    open: Vec<Vec<u8>>,
    suites: Vec<String>,
    tests: Vec<Test>,
    status: Option<Status>,
    root_done: bool,
}

impl Reading {
    /// A `<status>` element ended: it becomes its test's status when the test is its parent.
    fn end_status(&mut self) {
        let Some(status) = self.status.take() else {
            return;
        };
        if let Some(test) = self.tests.last_mut() {
            if test.depth + 1 == status.depth {
                test.status = Some((status.value, status.text));
            }
        }
    }

    fn end(&mut self, name: &[u8], lane: &str, found: &mut Vec<Case>) {
        match name {
            b"suite" => {
                self.suites.pop();
            }
            b"status" => self.end_status(),
            b"test" => {
                if let Some(test) = self.tests.pop() {
                    found.push(case(lane, &self.suites, test));
                }
            }
            _ => {}
        }
        if self.open.is_empty() {
            self.root_done = true;
        }
    }

    fn text(&mut self, text: &str) -> Result<(), ()> {
        if self.open.is_empty() && !text.trim_matches([' ', '\t', '\r', '\n']).is_empty() {
            return Err(());
        }
        let depth = self.open.len();
        if let Some(status) = self.status.as_mut() {
            if !status.closed && status.depth + 1 == depth {
                status.text.push_str(text);
            }
        }
        Ok(())
    }

    fn start(
        &mut self,
        element: &quick_xml::events::BytesStart<'_>,
        empty: bool,
        lane: &str,
        found: &mut Vec<Case>,
    ) -> Result<(), ()> {
        if self.root_done {
            return Err(());
        }
        let depth = self.open.len();
        // A child of the status element ends its text.
        if let Some(status) = self.status.as_mut() {
            if status.depth < depth {
                status.closed = true;
            }
        }
        let name = element.name().as_ref().to_vec();
        let named = attribute(element, "name")?;
        match name.as_slice() {
            b"suite" => self.suites.push(named),
            b"test" => self.tests.push(Test {
                name: named,
                depth,
                status: None,
            }),
            b"status" => {
                self.status = Some(Status {
                    depth,
                    value: attribute(element, "status")?,
                    text: String::new(),
                    closed: false,
                });
            }
            _ => {}
        }
        if empty {
            self.end(&name, lane, found);
        } else {
            self.open.push(name);
        }
        Ok(())
    }
}

/// An attribute's value as expat gives it, "" when absent.
fn attribute(element: &quick_xml::events::BytesStart<'_>, name: &str) -> Result<String, ()> {
    let mut value = String::new();
    for attribute in element.attributes() {
        let attribute = attribute.map_err(|_| ())?;
        if attribute.key.as_ref() == name.as_bytes() {
            value = attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|_| ())?
                .into_owned();
        }
    }
    Ok(value)
}

/// What a general reference stands for: a character or one of XML's five entities.
fn reference(reference: &quick_xml::events::BytesRef<'_>) -> Result<String, ()> {
    match reference.resolve_char_ref() {
        Ok(Some(character)) => Ok(character.to_string()),
        Ok(None) => match reference.decode().as_deref() {
            Ok("lt") => Ok("<".into()),
            Ok("gt") => Ok(">".into()),
            Ok("amp") => Ok("&".into()),
            Ok("apos") => Ok("'".into()),
            Ok("quot") => Ok("\"".into()),
            _ => Err(()),
        },
        Err(_) => Err(()),
    }
}

/// The cases of one output.xml as `ElementTree.iterparse` reads them: those
/// that ended before any error, and whether the file was unreadable.
fn read_output(lane: &str, data: &[u8], found: &mut Vec<Case>) -> bool {
    let mut reader = quick_xml::Reader::from_reader(data);
    reader.config_mut().check_end_names = true;
    let mut buffer = Vec::new();
    let mut reading = Reading::default();
    loop {
        buffer.clear();
        let Ok(event) = reader.read_event_into(&mut buffer) else {
            return true;
        };
        let step = match event {
            Event::Eof => return !(reading.root_done && reading.open.is_empty()),
            Event::Start(element) => reading.start(&element, false, lane, found),
            Event::Empty(element) => reading.start(&element, true, lane, found),
            Event::End(element) => {
                if reading.open.pop().as_deref() == Some(element.name().as_ref()) {
                    reading.end(element.name().as_ref(), lane, found);
                    Ok(())
                } else {
                    Err(())
                }
            }
            Event::Text(text) => text
                .xml10_content()
                .map_err(|_| ())
                .and_then(|text| reading.text(&text)),
            Event::CData(data) => data
                .xml10_content()
                .map_err(|_| ())
                .and_then(|text| reading.text(&text)),
            Event::GeneralRef(named) => reference(&named).and_then(|text| reading.text(&text)),
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) | Event::DocType(_) => Ok(()),
        };
        if step.is_err() {
            return true;
        }
    }
}

fn case(lane: &str, suites: &[String], test: Test) -> Case {
    let (status, text) = test.status.unwrap_or_default();
    let message = splitlines(text.trim());
    let reason: String = diagnostics::redact(message.first().copied().unwrap_or(""))
        .chars()
        .take(REASON_LIMIT)
        .collect();
    Case {
        lane: lane.to_string(),
        suite: suites.last().cloned().unwrap_or_default(),
        case: test.name,
        status,
        reason,
    }
}

/// The cases of each lane's output.xml, and the lanes whose output.xml is unreadable.
///
/// Only lane directories count: robot/combined holds the same cases merged by rebot.
///
/// # Errors
/// run-battery.sh declaring no lanes.
pub fn cases(results: &Path, lanes: &[String]) -> Result<(Vec<Case>, Vec<String>)> {
    let (mut found, mut unreadable) = (Vec::new(), Vec::new());
    for lane in lanes {
        let output = results.join("robot").join(lane).join("output.xml");
        if !output.is_file() {
            continue;
        }
        let data =
            std::fs::read(&output).with_context(|| format!("reading {}", output.display()))?;
        if read_output(lane, &data, &mut found) {
            unreadable.push(lane.clone());
        }
    }
    Ok((found, unreadable))
}

/// Where a finding fired, relative to the scanned directory.
fn relative(place: &str, scanned: &Path) -> String {
    let prefix = format!("{}/", scanned.display().to_string().trim_end_matches('/'));
    place.strip_prefix(&prefix).unwrap_or(place).to_string()
}

/// What the summary holds at one detail level.
#[allow(clippy::too_many_arguments)]
fn summary(
    shard: &str,
    found: &[Case],
    unreadable: &[String],
    findings: &BTreeSet<(String, String)>,
    level: usize,
) -> Json {
    let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for case in found {
        *counts.entry((&case.lane, &case.status)).or_default() += 1;
    }
    let mut report: IndexMap<&str, Json> = IndexMap::new();
    report.insert("shard", json!(shard));
    report.insert("withheld", json!(true));
    report.insert("detail", json!(DETAIL[level]));
    report.insert(
        "findings",
        findings
            .iter()
            .map(|(file, rule)| json!({"file": file, "rule": rule}))
            .collect(),
    );
    report.insert("unreadable_lanes", json!(unreadable));
    report.insert(
        "counts",
        counts
            .iter()
            .map(|((lane, status), n)| json!({"lane": lane, "status": status, "cases": n}))
            .collect(),
    );
    if level < 2 {
        report.insert(
            "cases",
            found
                .iter()
                .map(|case| {
                    let mut item = json!({"lane": case.lane, "suite": case.suite, "case": case.case, "status": case.status});
                    if level == 0 {
                        item["reason"] = json!(case.reason);
                    }
                    item
                })
                .collect(),
        );
    }
    Json::Object(
        report
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
    )
}

fn field(item: &Json, key: &str) -> String {
    match &item[key] {
        Json::String(text) => text.clone(),
        Json::Null => String::new(),
        other => other.to_string(),
    }
}

/// The summary as withheld.md.
pub fn markdown(report: &Json) -> String {
    let mut lines = vec![
        format!(
            "# Shard {}: report withheld by the publication scan",
            field(report, "shard")
        ),
        String::new(),
        format!("Detail: {}.", field(report, "detail")),
        String::new(),
        "## Scanner findings".into(),
        String::new(),
    ];
    let findings: Vec<String> = report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| format!("- `{}`: {}", field(item, "file"), field(item, "rule")))
        .collect();
    if findings.is_empty() {
        lines.push("- none recorded".into());
    } else {
        lines.extend(findings);
    }
    lines.extend(
        [
            "",
            "## Cases",
            "",
            "| Lane | Status | Cases |",
            "| --- | --- | --- |",
        ]
        .map(String::from),
    );
    for item in report["counts"].as_array().into_iter().flatten() {
        lines.push(format!(
            "| {} | {} | {} |",
            field(item, "lane"),
            field(item, "status"),
            field(item, "cases")
        ));
    }
    let unreadable: Vec<String> = report["unreadable_lanes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|lane| field(&json!({"x": lane}), "x"))
        .collect();
    if !unreadable.is_empty() {
        lines.push(String::new());
        lines.push(format!("Unreadable output.xml: {}", unreadable.join(", ")));
    }
    if let Some(cases) = report.get("cases").and_then(Json::as_array) {
        lines.extend(
            [
                "",
                "| Lane | Suite | Case | Status | First reason |",
                "| --- | --- | --- | --- | --- |",
            ]
            .map(String::from),
        );
        for c in cases {
            lines.push(
                format!(
                    "| {} | {} | {} | {} | {} |",
                    field(c, "lane"),
                    field(c, "suite"),
                    field(c, "case"),
                    field(c, "status"),
                    field(c, "reason")
                )
                .replace('\n', " "),
            );
        }
    }
    lines.join("\n") + "\n"
}

/// The scan's checkout configuration: the secrets and the service names.
pub struct Scanner {
    pub secrets: Secrets,
    pub services: BTreeSet<String>,
}

/// Writes the most detailed summary the scanner accepts; returns its detail level.
///
/// # Errors
/// run-battery.sh declaring no lanes, or a file that cannot be written.
pub fn write(
    shard: &str,
    results: &Path,
    scanned: &Path,
    out: &Path,
    lanes: &[String],
    scanner: &Scanner,
) -> Result<Option<usize>> {
    std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    let findings: BTreeSet<(String, String)> =
        scan_artifacts::findings(scanned, &scanner.secrets, &scanner.services)
            .into_iter()
            .map(|(place, rule)| (relative(&place, scanned), rule))
            .collect();
    let (found, unreadable) = cases(results, lanes)?;
    let indented = Dumps {
        item: ",",
        key: ": ",
        sort_keys: false,
        indent: Some(2),
    };
    for level in 0..DETAIL.len() {
        let report = summary(shard, &found, &unreadable, &findings, level);
        std::fs::write(out.join(MARKER), indented.write(&report))?;
        std::fs::write(out.join("withheld.md"), markdown(&report))?;
        if scan_artifacts::findings(out, &scanner.secrets, &scanner.services).is_empty() {
            return Ok(Some(level));
        }
    }
    for entry in std::fs::read_dir(out)? {
        std::fs::remove_file(entry?.path())?;
    }
    Ok(None)
}

#[derive(Parser)]
#[command(
    name = "step-robot withheld-summary",
    about = "What a shard ran, for when the publication scan withholds its report."
)]
struct Args {
    #[arg(long)]
    shard: String,
    #[arg(long)]
    results: PathBuf,
    #[arg(long)]
    scanned: PathBuf,
    #[arg(long)]
    out: PathBuf,
}

/// `step-robot withheld-summary ARGS...`.
///
/// # Errors
/// run-battery.sh declaring no lanes, or a file that cannot be written.
pub fn run(arguments: &[String]) -> Result<u8> {
    let args = match Args::try_parse_from(
        std::iter::once("step-robot withheld-summary".to_string()).chain(arguments.iter().cloned()),
    ) {
        Ok(args) => args,
        Err(error) => {
            let _ = error.print();
            return Ok(if error.use_stderr() { 2 } else { 0 });
        }
    };
    let root = super::root();
    let (secrets, services) = scan_artifacts::checkout_secrets(&root)?;
    let named = crate::libraries::product::product_of(&root)
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let lanes = lanes(&root.join(super::product::runner_script(&named)))?;
    let scanner = Scanner { secrets, services };
    match write(
        &args.shard,
        &args.results,
        &args.scanned,
        &args.out,
        &lanes,
        &scanner,
    )? {
        Some(level) => {
            println!(
                "Withheld-report summary for {}: {} ({})",
                args.shard,
                DETAIL[level],
                args.out.join(MARKER).display()
            );
            Ok(0)
        }
        None => {
            eprintln!(
                "Even the counts were refused by the publication scan; no summary is written"
            );
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests;
