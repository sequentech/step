// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Election Test Explorer data (schema version 2), made from Robot results.
//!
//! One converter reads Robot's `output.xml` schema 5, whether step-robot or
//! Robot Framework wrote it, so every lane reaches the Explorer the same way.
//! A run also appends one line per finished test to `explorer.jsonl`, so a
//! live Explorer can follow it; `explorer.json` replaces that at the end.
//!
//! Only the story is kept: suites, tests, their Given/When/Then keyword calls
//! with the arguments as written, statuses, failure messages and timings. Log
//! messages and variable values never reach the Explorer.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use roxmltree::{Document, Node};
use serde_json::{json, Map, Value as Json};

use crate::output::{self, TestResult};

/// The data format the Explorer reads.
pub const SCHEMA_VERSION: u32 = 2;
/// Steps kept below a test, at most.
const MAX_STEPS: usize = 4000;
/// Nesting kept below a test's own steps.
const MAX_DEPTH: usize = 8;
/// Characters kept of a message or argument.
const MAX_TEXT: usize = 4000;

fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_TEXT {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(MAX_TEXT).collect();
    clipped.push_str(" [...]");
    clipped
}

fn child<'a, 'input>(node: Node<'a, 'input>, tag: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|c| c.has_tag_name(tag))
}

fn text(node: Node<'_, '_>) -> String {
    node.text().unwrap_or_default().to_string()
}

fn texts(node: Node<'_, '_>, tag: &str) -> Vec<String> {
    node.children()
        .filter(|c| c.has_tag_name(tag))
        .map(|c| clip(&text(c)))
        .collect()
}

/// Status, message, start and duration from an element's `<status>`.
struct State {
    status: String,
    message: String,
    start: Option<String>,
    duration_ms: Option<u64>,
}

fn state(node: Node<'_, '_>) -> State {
    let Some(status) = child(node, "status") else {
        return State {
            status: "NOT RUN".into(),
            message: String::new(),
            start: None,
            duration_ms: None,
        };
    };
    let duration_ms = status
        .attribute("elapsed")
        .and_then(|e| e.parse::<f64>().ok())
        .filter(|e| e.is_finite() && *e >= 0.0)
        .map(|e| (e * 1000.0).round() as u64);
    State {
        status: status.attribute("status").unwrap_or("NOT RUN").to_string(),
        message: clip(&text(status)),
        start: status.attribute("start").map(str::to_string),
        duration_ms,
    }
}

/// The Explorer's status names.
fn status_name(status: &str) -> &'static str {
    match status {
        "PASS" => "passed",
        "FAIL" => "failed",
        "SKIP" => "skipped",
        _ => "not-run",
    }
}

struct Budget(usize);

fn step(node: Node<'_, '_>, depth: usize, budget: &mut Budget) -> Option<Json> {
    let tag = node.tag_name().name();
    let (title, kind, args) = match tag {
        "kw" => {
            let name = node.attribute("name").unwrap_or_default();
            let assign = texts(node, "var");
            let title = if assign.is_empty() {
                name.to_string()
            } else {
                format!("{} = {name}", assign.join(", "))
            };
            (
                title,
                node.attribute("type").map(str::to_string),
                texts(node, "arg"),
            )
        }
        "for" => {
            let vars = texts(node, "var").join("    ");
            let flavor = node.attribute("flavor").unwrap_or("IN");
            let values = texts(node, "value").join("    ");
            (
                format!("FOR    {vars}    {flavor}    {values}"),
                Some("FOR".into()),
                Vec::new(),
            )
        }
        "iter" => {
            let vars: Vec<String> = node
                .children()
                .filter(|c| c.has_tag_name("var"))
                .map(|c| {
                    format!(
                        "{} = {}",
                        c.attribute("name").unwrap_or("?"),
                        clip(&text(c))
                    )
                })
                .collect();
            (vars.join("    "), Some("ITERATION".into()), Vec::new())
        }
        "if" | "try" | "while" | "group" => {
            (tag.to_uppercase(), Some(tag.to_uppercase()), Vec::new())
        }
        "branch" => {
            let kind = node.attribute("type").unwrap_or("IF");
            let title = match node.attribute("condition") {
                Some(condition) => format!("{kind}    {condition}"),
                None => kind.to_string(),
            };
            (title, Some(kind.to_string()), Vec::new())
        }
        "return" => (
            format!("RETURN    {}", texts(node, "value").join("    ")),
            Some("RETURN".into()),
            Vec::new(),
        ),
        "break" | "continue" | "error" => {
            (tag.to_uppercase(), Some(tag.to_uppercase()), Vec::new())
        }
        _ => return None,
    };
    if budget.0 == 0 {
        return None;
    }
    budget.0 -= 1;
    let state = state(node);
    let mut out = Map::new();
    out.insert("title".into(), Json::String(clip(&title)));
    if let Some(kind) = kind {
        out.insert("kind".into(), Json::String(kind));
    }
    if !args.is_empty() {
        out.insert("args".into(), json!(args));
    }
    out.insert("status".into(), json!(status_name(&state.status)));
    if !state.message.is_empty() {
        out.insert("message".into(), Json::String(state.message));
    }
    if let Some(ms) = state.duration_ms {
        out.insert("durationMs".into(), json!(ms));
    }
    if depth < MAX_DEPTH {
        let steps = steps(node, depth + 1, budget);
        if !steps.is_empty() {
            out.insert("steps".into(), Json::Array(steps));
        }
    } else if node.children().any(|c| step_tag(c.tag_name().name())) {
        out.insert("truncated".into(), json!(true));
    }
    Some(Json::Object(out))
}

fn step_tag(tag: &str) -> bool {
    matches!(
        tag,
        "kw" | "for"
            | "iter"
            | "if"
            | "branch"
            | "try"
            | "while"
            | "group"
            | "return"
            | "break"
            | "continue"
            | "error"
    )
}

fn steps(node: Node<'_, '_>, depth: usize, budget: &mut Budget) -> Vec<Json> {
    node.children()
        .filter(|c| c.is_element() && step_tag(c.tag_name().name()))
        .filter_map(|c| step(c, depth, budget))
        .collect()
}

/// A source path relative to the repository, as the Explorer shows it.
fn relative_source(source: &str) -> String {
    for marker in ["scripts/e2e/", "packages/"] {
        if let Some(index) = source.find(marker) {
            return source[index..].to_string();
        }
    }
    Path::new(source)
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().to_string())
}

fn test(node: Node<'_, '_>, suite: &str, source: &str) -> Json {
    let state = state(node);
    let name = node.attribute("name").unwrap_or_default();
    let mut budget = Budget(MAX_STEPS);
    let mut out = Map::new();
    out.insert("id".into(), json!(format!("{suite}.{name}")));
    out.insert("suite".into(), json!(suite));
    out.insert("name".into(), json!(name));
    // Robot's own id (`s1-s2-t3`), which names the test's evidence folder.
    if let Some(id) = node.attribute("id") {
        out.insert("robotId".into(), json!(id));
    }
    if !source.is_empty() {
        out.insert("source".into(), json!(source));
    }
    if let Some(line) = node.attribute("line").and_then(|l| l.parse::<u64>().ok()) {
        out.insert("line".into(), json!(line));
    }
    if let Some(doc) = child(node, "doc") {
        out.insert("doc".into(), json!(clip(&text(doc))));
    }
    out.insert("tags".into(), json!(texts(node, "tag")));
    out.insert("status".into(), json!(status_name(&state.status)));
    if !state.message.is_empty() {
        out.insert("message".into(), json!(state.message));
    }
    if let Some(start) = state.start {
        out.insert("start".into(), json!(start));
    }
    if let Some(ms) = state.duration_ms {
        out.insert("durationMs".into(), json!(ms));
    }
    out.insert("steps".into(), Json::Array(steps(node, 0, &mut budget)));
    if budget.0 == 0 {
        out.insert("truncated".into(), json!(true));
    }
    Json::Object(out)
}

fn suite(node: Node<'_, '_>, parent: &str, source: &str, raw: bool, tests: &mut Vec<Json>) {
    let name = node.attribute("name").unwrap_or_default();
    let long = if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}.{name}")
    };
    let source = node
        .attribute("source")
        .map_or_else(|| source.to_string(), relative_source);
    let first = tests.len();
    for item in node.children().filter(Node::is_element) {
        match item.tag_name().name() {
            "suite" => suite(item, &long, &source, raw, tests),
            "test" => tests.push(test(item, &long, &source)),
            _ => {}
        }
    }
    // As Robot reads results back: a failed or skipped suite teardown marks every
    // test below it (robot.result.SuiteTeardownFailureHandler), unless Rebot already did.
    let teardown = node
        .children()
        .find(|c| raw && c.has_tag_name("kw") && c.attribute("type") == Some("TEARDOWN"));
    if let Some(teardown) = teardown {
        let state = state(teardown);
        let text = state.message;
        for test in tests.iter_mut().skip(first) {
            let message = test["message"].as_str().unwrap_or_default().to_string();
            match state.status.as_str() {
                "FAIL" => {
                    if test["status"] != "skipped" {
                        test["status"] = json!("failed");
                    }
                    test["message"] = json!(if message.is_empty() {
                        format!("Parent suite teardown failed:\n{text}")
                    } else {
                        format!("{message}\n\nAlso parent suite teardown failed:\n{text}")
                    });
                }
                "SKIP" => {
                    test["status"] = json!("skipped");
                    test["message"] = json!(if message.is_empty() {
                        format!("Skipped in parent suite teardown:\n{text}")
                    } else {
                        format!("Skipped in parent suite teardown:\n{text}\n\nEarlier message:\n{message}")
                    });
                }
                _ => {}
            }
        }
    }
}

/// Explorer data for one `output.xml`.
///
/// # Errors
/// When the XML is not Robot output.
pub fn from_output_xml(xml: &str) -> Result<Json> {
    let document = Document::parse(xml).context("parsing output.xml")?;
    let robot = document.root_element();
    if !robot.has_tag_name("robot") {
        bail!("not a Robot output.xml");
    }
    let Some(root) = child(robot, "suite") else {
        bail!("output.xml has no suite");
    };
    let mut tests = Vec::new();
    let raw = robot
        .attribute("generator")
        .and_then(|g| g.split_whitespace().next())
        .is_some_and(|word| word.eq_ignore_ascii_case("robot"));
    suite(root, "", "", raw, &mut tests);
    let state = state(root);
    let mut counts = json!({"passed": 0, "failed": 0, "skipped": 0, "not-run": 0});
    for test in &tests {
        let key = test["status"].as_str().unwrap_or("not-run");
        counts[key] = json!(counts[key].as_u64().unwrap_or(0) + 1);
    }
    let metadata: Map<String, Json> = root
        .children()
        .filter(|c| c.has_tag_name("meta"))
        .map(|c| {
            (
                c.attribute("name").unwrap_or_default().to_string(),
                json!(clip(&text(c))),
            )
        })
        .collect();
    let errors: Vec<String> = child(robot, "errors")
        .map(|errors| texts(errors, "msg"))
        .unwrap_or_default();
    Ok(json!({
        "schemaVersion": SCHEMA_VERSION,
        "generator": robot.attribute("generator").unwrap_or_default(),
        "generated": robot.attribute("generated").unwrap_or_default(),
        "name": root.attribute("name").unwrap_or_default(),
        "status": status_name(&state.status),
        "complete": true,
        "durationMs": state.duration_ms,
        "metadata": metadata,
        "counts": counts,
        "errors": errors,
        "tests": tests,
    }))
}

fn write_json(path: &Path, value: &Json) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let partial = path.with_extension("json.partial");
    fs::write(&partial, serde_json::to_vec(value)?)
        .with_context(|| format!("writing {}", partial.display()))?;
    fs::rename(&partial, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Writes `DIR/explorer.json` for one `output.xml` and drops the live file.
///
/// # Errors
/// When the XML is not Robot output or the file cannot be written.
pub fn write_from_xml(xml: &str, dir: &Path) -> Result<()> {
    write_json(&dir.join("explorer.json"), &from_output_xml(xml)?)?;
    match fs::remove_file(dir.join("explorer.jsonl")) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).context("removing explorer.jsonl")
        }
        _ => Ok(()),
    }
}

/// Appends finished tests to `explorer.jsonl` while a run goes on.
pub struct Live {
    path: PathBuf,
    file: Option<File>,
}

impl Live {
    /// Starts `DIR/explorer.jsonl` with the run's header line.
    ///
    /// # Errors
    /// When the file cannot be created.
    pub fn start(dir: &Path, name: &str, metadata: &[(String, String)]) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let _ = fs::remove_file(dir.join("explorer.json"));
        let path = dir.join("explorer.jsonl");
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)
            .with_context(|| format!("creating {}", path.display()))?;
        let metadata: Map<String, Json> = metadata
            .iter()
            .map(|(k, v)| (k.clone(), json!(clip(v))))
            .collect();
        let header = json!({
            "schemaVersion": SCHEMA_VERSION,
            "kind": "run",
            "generator": crate::output::GENERATOR,
            "generated": chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.6f").to_string(),
            "name": name,
            "metadata": metadata,
        });
        writeln!(file, "{header}")?;
        Ok(Self {
            path,
            file: Some(file),
        })
    }

    /// Appends one finished test. Errors stop the live file, not the run.
    pub fn test(&mut self, suite_long: &str, source: Option<&str>, result: &TestResult) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let xml = output::test_xml(result);
        let line = Document::parse(&xml)
            .map_err(anyhow::Error::from)
            .map(|doc| {
                let mut record = test(
                    doc.root_element(),
                    suite_long,
                    &source.map(relative_source).unwrap_or_default(),
                );
                record["kind"] = json!("test");
                record
            })
            .and_then(|record| Ok(writeln!(file, "{record}")?));
        if let Err(error) = line {
            eprintln!("[ WARN ] {} stopped: {error:#}", self.path.display());
            self.file = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<robot generator="Robot 7.4.2 (Python 3.11.2 on linux)" generated="2026-12-15T10:00:00.000000" rpa="false" schemaversion="5">
<suite id="s1" name="Core lane" source="/workspaces/step/scripts/e2e/robot/battery">
<suite id="s1-s1" name="Ballot" source="/workspaces/step/scripts/e2e/robot/battery/ballot/ballot-meaning.robot">
<test id="s1-s1-t1" name="Bo marks Mayor invalid" line="14">
<kw name="Given the Town Hall ballot" owner="BatteryElection">
<arg>Mayor</arg>
<msg time="2026-12-15T10:00:00.100000" level="INFO">secret-looking log text</msg>
<kw name="Inner" owner="BuiltIn"><status status="PASS" start="2026-12-15T10:00:00.000000" elapsed="0.001000"/></kw>
<status status="PASS" start="2026-12-15T10:00:00.000000" elapsed="0.250000"/>
</kw>
<for flavor="IN">
<iter><var name="${x}">1</var><kw name="Log"><arg>${x}</arg><status status="PASS" start="2026-12-15T10:00:00.000000" elapsed="0.000000"/></kw><status status="PASS" start="2026-12-15T10:00:00.000000" elapsed="0.000000"/></iter>
<var>${x}</var><value>1</value>
<status status="PASS" start="2026-12-15T10:00:00.000000" elapsed="0.000000"/>
</for>
<kw name="Then the screen requires a change"><status status="FAIL" start="2026-12-15T10:00:00.300000" elapsed="0.100000">Expected a change</status></kw>
<tag>lane-core</tag>
<status status="FAIL" start="2026-12-15T10:00:00.000000" elapsed="0.400000">Expected a change</status>
</test>
<status status="FAIL" start="2026-12-15T10:00:00.000000" elapsed="0.400000"/>
</suite>
<meta name="Background seed">1</meta>
<status status="FAIL" start="2026-12-15T10:00:00.000000" elapsed="0.500000"/>
</suite>
<errors/>
</robot>"#;

    #[test]
    fn converts_the_story_without_log_messages() {
        let data = from_output_xml(XML).unwrap();
        assert_eq!(data["schemaVersion"], 2);
        assert_eq!(data["counts"]["failed"], 1);
        assert_eq!(data["metadata"]["Background seed"], "1");
        let test = &data["tests"][0];
        assert_eq!(test["id"], "Core lane.Ballot.Bo marks Mayor invalid");
        assert_eq!(test["robotId"], "s1-s1-t1");
        assert_eq!(
            test["source"],
            "scripts/e2e/robot/battery/ballot/ballot-meaning.robot"
        );
        assert_eq!(test["line"], 14);
        assert_eq!(test["status"], "failed");
        assert_eq!(test["durationMs"], 400);
        assert_eq!(test["steps"][0]["title"], "Given the Town Hall ballot");
        assert_eq!(test["steps"][0]["args"][0], "Mayor");
        assert_eq!(test["steps"][0]["steps"][0]["title"], "Inner");
        assert_eq!(test["steps"][1]["kind"], "FOR");
        assert_eq!(test["steps"][1]["steps"][0]["title"], "${x} = 1");
        assert_eq!(test["steps"][2]["message"], "Expected a change");
        assert!(!data.to_string().contains("secret-looking"));
    }

    #[test]
    fn live_lines_match_the_final_conversion() {
        let dir = tempfile::tempdir().unwrap();
        let mut live = Live::start(dir.path(), "Core lane", &[]).unwrap();
        let result = TestResult {
            id: "s1-t1".into(),
            name: "A story".into(),
            line: 3,
            setup: None,
            body: Vec::new(),
            teardown: None,
            doc: None,
            tags: vec!["lane-core".into()],
            timeout: None,
            status: output::Status::Pass,
            message: String::new(),
            timing: output::Timing::start(),
        };
        live.test("Core lane", Some("/x/scripts/e2e/robot/a.robot"), &result);
        let text = fs::read_to_string(dir.path().join("explorer.jsonl")).unwrap();
        let lines: Vec<Json> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines[0]["kind"], "run");
        assert_eq!(lines[1]["id"], "Core lane.A story");
        assert_eq!(lines[1]["source"], "scripts/e2e/robot/a.robot");
        assert_eq!(lines[1]["status"], "passed");
        write_from_xml(XML, dir.path()).unwrap();
        assert!(!dir.path().join("explorer.jsonl").exists());
        assert!(dir.path().join("explorer.json").exists());
    }
}
