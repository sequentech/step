// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The result tree and its `output.xml`, in Robot Framework's schema version 5.
//!
//! Tools that read Robot results (the coverage check, the selection check,
//! the artifact scanner and the Election Test Explorer) read this file
//! unchanged.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use indexmap::IndexMap;

use crate::names::normalize;

/// A result status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Passed.
    Pass,
    /// Failed.
    Fail,
    /// Skipped.
    Skip,
    /// Not run: dry run, or an untaken branch.
    NotRun,
}

impl Status {
    /// The status as written in `output.xml`.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Skip => "SKIP",
            Status::NotRun => "NOT RUN",
        }
    }
}

/// When an item started and how long it took.
#[derive(Clone, Debug)]
pub struct Timing {
    /// Start time.
    pub start: DateTime<Local>,
    /// Elapsed seconds.
    pub elapsed: f64,
}

impl Timing {
    /// Starts timing now.
    pub fn start() -> Self {
        Self {
            start: Local::now(),
            elapsed: 0.0,
        }
    }

    /// Records the elapsed time until now.
    pub fn stop(&mut self) {
        let elapsed = Local::now() - self.start;
        self.elapsed = elapsed
            .num_microseconds()
            .map_or(0.0, |micros| micros as f64 / 1e6);
    }
}

/// A logged message.
#[derive(Clone, Debug)]
pub struct Message {
    /// When it was logged.
    pub time: DateTime<Local>,
    /// `INFO`, `WARN`, `ERROR`, `DEBUG`, `TRACE` or `FAIL`.
    pub level: &'static str,
    /// The text.
    pub text: String,
}

/// An item in a body.
#[derive(Clone, Debug)]
pub enum Item {
    /// A keyword call.
    Keyword(KeywordResult),
    /// A FOR loop.
    For(ForResult),
    /// An IF structure.
    If(IfResult),
    /// A RETURN.
    Return(ReturnResult),
    /// A logged message.
    Message(Message),
    /// An invalid statement.
    Error(ErrorResult),
}

/// A keyword call's result.
#[derive(Clone, Debug)]
pub struct KeywordResult {
    /// The name as called.
    pub name: String,
    /// The library or resource it came from; none for the suite's own keywords.
    pub owner: Option<String>,
    /// The declared name when it has embedded arguments.
    pub source_name: Option<String>,
    /// `SETUP` or `TEARDOWN`.
    pub kind: Option<&'static str>,
    /// Assigned variables.
    pub assign: Vec<String>,
    /// Arguments as written.
    pub args: Vec<String>,
    /// Short documentation.
    pub doc: Option<String>,
    /// Keyword tags.
    pub tags: Vec<String>,
    /// Timeout, as written.
    pub timeout: Option<String>,
    /// Child items.
    pub body: Vec<Item>,
    /// Status.
    pub status: Status,
    /// Failure message.
    pub message: String,
    /// Timing.
    pub timing: Timing,
}

/// One iteration of a FOR loop.
#[derive(Clone, Debug)]
pub struct Iteration {
    /// Loop variables and their values as text.
    pub variables: Vec<(String, String)>,
    /// The iteration body.
    pub body: Vec<Item>,
    /// Status.
    pub status: Status,
    /// Failure message.
    pub message: String,
    /// Timing.
    pub timing: Timing,
}

/// A FOR loop's result.
#[derive(Clone, Debug)]
pub struct ForResult {
    /// `IN` and friends.
    pub flavor: String,
    /// Loop variables as written.
    pub variables: Vec<String>,
    /// Values as written.
    pub values: Vec<String>,
    /// Iterations.
    pub iterations: Vec<Iteration>,
    /// Status.
    pub status: Status,
    /// Failure message.
    pub message: String,
    /// Timing.
    pub timing: Timing,
}

/// One IF branch's result.
#[derive(Clone, Debug)]
pub struct BranchResult {
    /// `IF`, `ELSE IF` or `ELSE`.
    pub kind: &'static str,
    /// The condition, if any.
    pub condition: Option<String>,
    /// The branch body.
    pub body: Vec<Item>,
    /// Status.
    pub status: Status,
    /// Failure message.
    pub message: String,
    /// Timing.
    pub timing: Timing,
}

/// An IF structure's result.
#[derive(Clone, Debug)]
pub struct IfResult {
    /// Branches in order.
    pub branches: Vec<BranchResult>,
    /// Status.
    pub status: Status,
    /// Failure message.
    pub message: String,
    /// Timing.
    pub timing: Timing,
}

/// A RETURN's result.
#[derive(Clone, Debug)]
pub struct ReturnResult {
    /// Values as written.
    pub values: Vec<String>,
    /// Status.
    pub status: Status,
    /// Timing.
    pub timing: Timing,
}

/// An invalid statement's result.
#[derive(Clone, Debug)]
pub struct ErrorResult {
    /// Why it is invalid.
    pub message: String,
    /// Timing.
    pub timing: Timing,
}

/// A test's result.
#[derive(Clone, Debug)]
pub struct TestResult {
    /// `s1-s1-t1`.
    pub id: String,
    /// Test name.
    pub name: String,
    /// Source line.
    pub line: usize,
    /// Setup keyword, if any.
    pub setup: Option<KeywordResult>,
    /// Body items.
    pub body: Vec<Item>,
    /// Teardown keyword, if any.
    pub teardown: Option<KeywordResult>,
    /// Documentation.
    pub doc: Option<String>,
    /// Final tags, sorted.
    pub tags: Vec<String>,
    /// Timeout as written.
    pub timeout: Option<String>,
    /// Status.
    pub status: Status,
    /// Failure message.
    pub message: String,
    /// Timing.
    pub timing: Timing,
}

/// A suite's result.
#[derive(Clone, Debug)]
pub struct SuiteResult {
    /// `s1-s1`.
    pub id: String,
    /// Suite name.
    pub name: String,
    /// Source file or directory.
    pub source: Option<String>,
    /// Setup keyword, if any.
    pub setup: Option<KeywordResult>,
    /// Child suites.
    pub suites: Vec<SuiteResult>,
    /// Tests.
    pub tests: Vec<TestResult>,
    /// Teardown keyword, if any.
    pub teardown: Option<KeywordResult>,
    /// Documentation.
    pub doc: Option<String>,
    /// Metadata.
    pub metadata: Vec<(String, String)>,
    /// Status.
    pub status: Status,
    /// Failure message.
    pub message: String,
    /// Timing.
    pub timing: Timing,
}

/// Pass, fail and skip counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Passed tests.
    pub pass: usize,
    /// Failed tests.
    pub fail: usize,
    /// Skipped tests.
    pub skip: usize,
}

impl Counts {
    fn add(&mut self, status: Status) {
        match status {
            Status::Pass => self.pass += 1,
            Status::Fail => self.fail += 1,
            Status::Skip | Status::NotRun => self.skip += 1,
        }
    }
}

impl SuiteResult {
    /// Counts of all tests in this suite and its children.
    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        self.visit_tests(&mut |test| counts.add(test.status));
        counts
    }

    /// Calls `visit` for every test, depth first in report order.
    pub fn visit_tests(&self, visit: &mut dyn FnMut(&TestResult)) {
        for suite in &self.suites {
            suite.visit_tests(visit);
        }
        for test in &self.tests {
            visit(test);
        }
    }

    /// The result as Robot reads it back: a failed or skipped suite teardown marks
    /// every test below it, as `robot.result.SuiteTeardownFailureHandler` does.
    pub fn with_suite_teardown_failures(&self) -> SuiteResult {
        let mut suite = self.clone();
        suite.apply_suite_teardown_failures();
        suite
    }

    fn apply_suite_teardown_failures(&mut self) {
        for child in &mut self.suites {
            child.apply_suite_teardown_failures();
        }
        let Some(teardown) = &self.teardown else {
            return;
        };
        let text = teardown.message.clone();
        match teardown.status {
            Status::Fail => self.visit_tests_mut(&mut |test| {
                if test.status != Status::Skip {
                    test.status = Status::Fail;
                }
                if test.message.is_empty() {
                    test.message = format!("Parent suite teardown failed:\n{text}");
                } else {
                    test.message
                        .push_str(&format!("\n\nAlso parent suite teardown failed:\n{text}"));
                }
            }),
            Status::Skip => self.visit_tests_mut(&mut |test| {
                test.status = Status::Skip;
                test.message = if test.message.is_empty() {
                    format!("Skipped in parent suite teardown:\n{text}")
                } else {
                    format!(
                        "Skipped in parent suite teardown:\n{text}\n\nEarlier message:\n{}",
                        test.message
                    )
                };
            }),
            _ => {}
        }
    }

    /// Calls `visit` for every test mutably.
    pub fn visit_tests_mut(&mut self, visit: &mut dyn FnMut(&mut TestResult)) {
        for suite in &mut self.suites {
            suite.visit_tests_mut(visit);
        }
        for test in &mut self.tests {
            visit(test);
        }
    }
}

/// The prefix of a message whose text is HTML, as Robot's logger writes it.
pub const HTML_PREFIX: &str = "*HTML*";

/// Escapes text for XML content and attributes.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\t' | '\r' => out.push(character),
            c if (c as u32) < 0x20 => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

fn time(stamp: &DateTime<Local>) -> String {
    stamp.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
}

struct Xml {
    out: String,
}

impl Xml {
    fn line(&mut self, text: &str) {
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn status(&mut self, status: Status, message: &str, timing: &Timing) {
        let attributes = format!(
            "status=\"{}\" start=\"{}\" elapsed=\"{:.6}\"",
            status.as_str(),
            time(&timing.start),
            timing.elapsed
        );
        if message.is_empty() {
            self.line(&format!("<status {attributes}/>"));
        } else {
            self.line(&format!(
                "<status {attributes}>{}</status>",
                escape(message)
            ));
        }
    }

    fn simple(&mut self, tag: &str, text: &str) {
        self.line(&format!("<{tag}>{}</{tag}>", escape(text)));
    }

    fn body(&mut self, items: &[Item]) {
        for item in items {
            match item {
                Item::Keyword(keyword) => self.keyword(keyword),
                Item::For(for_loop) => self.for_loop(for_loop),
                Item::If(if_result) => self.if_structure(if_result),
                Item::Return(ret) => {
                    self.line("<return>");
                    for value in &ret.values {
                        self.simple("value", value);
                    }
                    self.status(ret.status, "", &ret.timing);
                    self.line("</return>");
                }
                Item::Message(message) => self.message(message),
                Item::Error(error) => {
                    self.line("<error>");
                    self.status(Status::Fail, &error.message, &error.timing);
                    self.line("</error>");
                }
            }
        }
    }

    fn message(&mut self, message: &Message) {
        // Robot's `*HTML*` prefix (`logger.info(..., html=True)`): the text is
        // HTML, flagged so log viewers render it.
        let (html, text) = match message.text.strip_prefix(HTML_PREFIX) {
            Some(text) => (" html=\"true\"", text),
            None => ("", message.text.as_str()),
        };
        self.line(&format!(
            "<msg time=\"{}\" level=\"{}\"{html}>{}</msg>",
            time(&message.time),
            message.level,
            escape(text)
        ));
    }

    fn keyword(&mut self, keyword: &KeywordResult) {
        let mut open = format!("<kw name=\"{}\"", escape(&keyword.name));
        if let Some(owner) = &keyword.owner {
            let _ = write!(open, " owner=\"{}\"", escape(owner));
        }
        if let Some(source_name) = &keyword.source_name {
            let _ = write!(open, " source_name=\"{}\"", escape(source_name));
        }
        if let Some(kind) = keyword.kind {
            let _ = write!(open, " type=\"{kind}\"");
        }
        open.push('>');
        self.line(&open);
        // Robot's XmlLogger writes the body as it runs, the rest at the end.
        self.body(&keyword.body);
        for variable in &keyword.assign {
            self.simple("var", variable);
        }
        for arg in &keyword.args {
            self.simple("arg", arg);
        }
        for tag in &keyword.tags {
            self.simple("tag", tag);
        }
        if let Some(doc) = &keyword.doc {
            self.simple("doc", doc);
        }
        if let Some(timeout) = &keyword.timeout {
            self.line(&format!("<timeout value=\"{}\"/>", escape(timeout)));
        }
        self.status(keyword.status, &keyword.message, &keyword.timing);
        self.line("</kw>");
    }

    fn for_loop(&mut self, for_loop: &ForResult) {
        self.line(&format!("<for flavor=\"{}\">", escape(&for_loop.flavor)));
        for iteration in &for_loop.iterations {
            self.line("<iter>");
            self.body(&iteration.body);
            for (name, value) in &iteration.variables {
                if value.is_empty() {
                    self.line(&format!("<var name=\"{}\"/>", escape(name)));
                } else {
                    self.line(&format!(
                        "<var name=\"{}\">{}</var>",
                        escape(name),
                        escape(value)
                    ));
                }
            }
            self.status(iteration.status, &iteration.message, &iteration.timing);
            self.line("</iter>");
        }
        for variable in &for_loop.variables {
            self.simple("var", variable);
        }
        for value in &for_loop.values {
            self.simple("value", value);
        }
        self.status(for_loop.status, &for_loop.message, &for_loop.timing);
        self.line("</for>");
    }

    fn if_structure(&mut self, result: &IfResult) {
        self.line("<if>");
        for branch in &result.branches {
            let mut open = format!("<branch type=\"{}\"", branch.kind);
            if let Some(condition) = &branch.condition {
                let _ = write!(open, " condition=\"{}\"", escape(condition));
            }
            open.push('>');
            self.line(&open);
            self.body(&branch.body);
            self.status(branch.status, &branch.message, &branch.timing);
            self.line("</branch>");
        }
        self.status(result.status, &result.message, &result.timing);
        self.line("</if>");
    }

    fn test(&mut self, test: &TestResult) {
        // Tests a library adds have no source line.
        let line = if test.line > 0 {
            format!(" line=\"{}\"", test.line)
        } else {
            String::new()
        };
        self.line(&format!(
            "<test id=\"{}\" name=\"{}\"{line}>",
            escape(&test.id),
            escape(&test.name)
        ));
        if let Some(setup) = &test.setup {
            self.keyword(setup);
        }
        self.body(&test.body);
        if let Some(teardown) = &test.teardown {
            self.keyword(teardown);
        }
        if let Some(doc) = &test.doc {
            self.simple("doc", doc);
        }
        for tag in &test.tags {
            self.simple("tag", tag);
        }
        if let Some(timeout) = &test.timeout {
            self.line(&format!("<timeout value=\"{}\"/>", escape(timeout)));
        }
        self.status(test.status, &test.message, &test.timing);
        self.line("</test>");
    }

    fn suite(&mut self, suite: &SuiteResult) {
        let mut open = format!(
            "<suite id=\"{}\" name=\"{}\"",
            escape(&suite.id),
            escape(&suite.name)
        );
        if let Some(source) = &suite.source {
            let _ = write!(open, " source=\"{}\"", escape(source));
        }
        open.push('>');
        self.line(&open);
        if let Some(setup) = &suite.setup {
            self.keyword(setup);
        }
        for child in &suite.suites {
            self.suite(child);
        }
        for test in &suite.tests {
            self.test(test);
        }
        if let Some(teardown) = &suite.teardown {
            self.keyword(teardown);
        }
        if let Some(doc) = &suite.doc {
            self.simple("doc", doc);
        }
        for (name, value) in &suite.metadata {
            self.line(&format!(
                "<meta name=\"{}\">{}</meta>",
                escape(name),
                escape(value)
            ));
        }
        self.status(suite.status, &suite.message, &suite.timing);
        self.line("</suite>");
    }

    fn stat(&mut self, counts: Counts, attributes: &str, label: &str) {
        self.line(&format!(
            "<stat pass=\"{}\" fail=\"{}\" skip=\"{}\"{attributes}>{}</stat>",
            counts.pass,
            counts.fail,
            counts.skip,
            escape(label)
        ));
    }

    /// Statistics of the result as Robot reads it back, suite teardown failures
    /// applied, so they agree with the exit status and the console summary.
    fn statistics(&mut self, root: &SuiteResult) {
        let root = &root.with_suite_teardown_failures();
        self.line("<statistics>");
        self.line("<total>");
        self.stat(root.counts(), "", "All Tests");
        self.line("</total>");
        self.line("<tag>");
        let mut tags: IndexMap<String, (String, Counts)> = IndexMap::new();
        root.visit_tests(&mut |test| {
            for tag in &test.tags {
                let entry = tags
                    .entry(normalize(tag))
                    .or_insert_with(|| (tag.clone(), Counts::default()));
                entry.1.add(test.status);
            }
        });
        tags.sort_by(|a, _, b, _| a.cmp(b));
        for (_, (tag, counts)) in tags {
            self.stat(counts, "", &tag);
        }
        self.line("</tag>");
        self.line("<suite>");
        self.suite_stats(root, "");
        self.line("</suite>");
        self.line("</statistics>");
    }

    fn suite_stats(&mut self, suite: &SuiteResult, parent: &str) {
        let long = if parent.is_empty() {
            suite.name.clone()
        } else {
            format!("{parent}.{}", suite.name)
        };
        self.stat(
            suite.counts(),
            &format!(
                " name=\"{}\" id=\"{}\"",
                escape(&suite.name),
                escape(&suite.id)
            ),
            &long,
        );
        for child in &suite.suites {
            self.suite_stats(child, &long);
        }
    }
}

/// The `generator` attribute. Robot's result readers apply suite teardown failures
/// only to files whose generator's first word is `Robot`, as for Robot's own runs;
/// anything else is taken for already-processed Rebot output.
pub const GENERATOR: &str = concat!(
    "Robot 7.4.2 (step-robot ",
    env!("CARGO_PKG_VERSION"),
    ", Rust)"
);

/// Renders one test's `<test>` element, as `output.xml` has it.
pub fn test_xml(test: &TestResult) -> String {
    let mut xml = Xml { out: String::new() };
    xml.test(test);
    xml.out
}

/// Renders the whole `output.xml`.
pub fn render(root: &SuiteResult, errors: &[Message], generated: &DateTime<Local>) -> String {
    let mut xml = Xml { out: String::new() };
    xml.line("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    xml.line(&format!(
        "<robot generator=\"{}\" generated=\"{}\" rpa=\"false\" schemaversion=\"5\">",
        GENERATOR,
        time(generated)
    ));
    xml.suite(root);
    xml.statistics(root);
    xml.line("<errors>");
    for error in errors {
        xml.message(error);
    }
    xml.line("</errors>");
    xml.line("</robot>");
    xml.out
}

/// Writes `output.xml`.
///
/// # Errors
/// When the file cannot be written.
pub fn write(
    path: &Path,
    root: &SuiteResult,
    errors: &[Message],
    generated: &DateTime<Local>,
) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let mut file =
        std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    file.write_all(render(root, errors, generated).as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statistics_apply_suite_teardown_failures_as_the_exit_status_does() {
        let run = crate::exec::tests::run_files(
            &[(
                "teardown.robot",
                "*** Settings ***\nSuite Teardown    Fail    teardown failed\n\n\
                 *** Test Cases ***\nPasses\n    No Operation\n",
            )],
            false,
        );
        assert_eq!(run.result.with_suite_teardown_failures().counts().fail, 1);
        let xml = render(&run.result, &[], &Local::now());
        let statistics = &xml[xml.find("<statistics>").expect("statistics")..];
        assert!(
            statistics.contains("<stat pass=\"0\" fail=\"1\" skip=\"0\">All Tests</stat>"),
            "{statistics}"
        );
        assert!(
            statistics.contains("<stat pass=\"0\" fail=\"1\" skip=\"0\" name=\"Teardown\""),
            "{statistics}"
        );
        // The test itself keeps its own status, as in Robot's output.xml.
        assert!(xml.contains("<status status=\"PASS\""), "{xml}");
    }
}
