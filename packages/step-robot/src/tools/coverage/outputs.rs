// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The verdicts of Robot outputs, read as Robot's `ExecutionResult` reads
//! them: a test's status after its parent suites' teardown failures (for
//! outputs Robot itself generated), and whether any library keyword below it
//! really ran, so a `--dryrun` output verifies nothing.

use std::path::Path;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use roxmltree::{Document, Node};

use super::relative;

/// Keyword types a library call can have.
const KEYWORD_TYPES: [&str; 3] = ["KEYWORD", "SETUP", "TEARDOWN"];
/// Robot's standard libraries: a passing call of theirs is not evidence.
const STANDARD_LIBRARIES: [&str; 10] = [
    "BuiltIn",
    "Collections",
    "DateTime",
    "Dialogs",
    "OperatingSystem",
    "Process",
    "Screenshot",
    "String",
    "Telnet",
    "XML",
];
/// The `output.xml` elements that are body items with a status.
const BODY: [&str; 13] = [
    "kw", "for", "iter", "if", "branch", "try", "while", "group", "variable", "return", "continue",
    "break", "error",
];

#[allow(clippy::expect_used)]
static DRY_RUN_EXECUTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(Run Keyword.*|Run Keywords|Repeat Keyword|Wait Until Keyword Succeeds|Import (Library|Resource|Variables)|Set Library Search Order|Keyword Should Exist)$",
    )
    .expect("valid pattern")
});

/// What one output held: each test's (suite, name) and verdict, in order, or
/// the reason it could not be read.
pub enum Read {
    /// The tests: (suite source as the reports name it, name, verdict).
    Tests(Vec<(String, String, String)>),
    /// Robot's `DataError`, first line.
    Unreadable(String),
}

fn status(node: Node) -> String {
    node.children()
        .rfind(|child| child.has_tag_name("status"))
        .and_then(|child| child.attribute("status"))
        .unwrap_or("FAIL")
        .to_string()
}

fn kw_type<'a>(node: Node<'a, 'a>) -> &'a str {
    node.attribute("type").unwrap_or("KEYWORD")
}

/// The body items of a node with a status: for a keyword its body only (its
/// own setup and teardown are apart, as in Robot's model).
fn children<'a>(node: Node<'a, 'a>, keyword: bool) -> Vec<Node<'a, 'a>> {
    node.children()
        .filter(|child| child.is_element() && BODY.contains(&child.tag_name().name()))
        .filter(|child| {
            !(keyword
                && child.has_tag_name("kw")
                && matches!(kw_type(*child), "SETUP" | "TEARDOWN"))
        })
        .collect()
}

fn any_leaf_ran(items: &[Node]) -> bool {
    for item in items {
        let keyword = item.has_tag_name("kw");
        let body = children(*item, keyword);
        if !body.is_empty() {
            if any_leaf_ran(&body) {
                return true;
            }
        } else if keyword && KEYWORD_TYPES.contains(&kw_type(*item)) && leaf_ran(*item) {
            return true;
        }
    }
    false
}

fn leaf_ran(keyword: Node) -> bool {
    let owner = keyword
        .attribute("owner")
        .or_else(|| keyword.attribute("library"))
        .unwrap_or_default();
    let name = keyword.attribute("name").unwrap_or_default();
    if owner.is_empty() || (owner == "BuiltIn" && DRY_RUN_EXECUTED.is_match(name)) {
        return false;
    }
    let status = status(keyword);
    if STANDARD_LIBRARIES.contains(&owner) {
        return matches!(status.as_str(), "FAIL" | "SKIP");
    }
    matches!(status.as_str(), "PASS" | "FAIL" | "SKIP")
}

/// The teardown of a suite, if it has one.
fn suite_teardown<'a>(suite: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    suite
        .children()
        .find(|child| child.has_tag_name("kw") && kw_type(*child) == "TEARDOWN")
}

struct Test {
    source: String,
    name: String,
    status: String,
    ran: bool,
}

fn visit(suite: Node, by_robot: bool, tests: &mut Vec<Test>) {
    let start = tests.len();
    let source = suite
        .attribute("source")
        .map_or_else(|| "None".to_string(), |source| relative(Path::new(source)));
    for child in suite.children().filter(Node::is_element) {
        if child.has_tag_name("suite") {
            visit(child, by_robot, tests);
        } else if child.has_tag_name("test") {
            let steps = children(child, false);
            tests.push(Test {
                source: source.clone(),
                name: child.attribute("name").unwrap_or_default().to_string(),
                status: status(child),
                ran: any_leaf_ran(&steps),
            });
        }
    }
    // Robot's SuiteTeardownFailureHandler: every test below a failed or skipped teardown.
    if let (true, Some(teardown)) = (by_robot, suite_teardown(suite)) {
        match status(teardown).as_str() {
            "FAIL" => {
                for test in &mut tests[start..] {
                    if test.status != "SKIP" {
                        test.status = "FAIL".into();
                    }
                }
            }
            "SKIP" => {
                for test in &mut tests[start..] {
                    test.status = "SKIP".into();
                }
            }
            _ => {}
        }
    }
}

/// A line and column as expat counts them: lines from 1, characters from 0.
fn expat_position(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let mut line = 1;
    let mut column = 0;
    let mut chars = before.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                line += 1;
                column = 0;
            }
            '\n' => {
                line += 1;
                column = 0;
            }
            _ => column += 1,
        }
    }
    (line, column)
}

/// Where a cut-off document stops being XML, as expat reports it at the end of the input:
/// an unfinished tag, comment or reference is an unclosed token where it starts; open
/// elements (or none at all) leave no element found at the end.
fn cut_off(text: &str) -> Option<(&'static str, usize)> {
    let bytes = text.as_bytes();
    let find = |from: usize, needle: &str| text[from..].find(needle).map(|at| from + at);
    let mut depth = 0usize;
    let mut seen_root = false;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'<' => {
                let rest = &text[at..];
                let close = if rest.starts_with("<!--") {
                    find(at + 4, "-->").map(|end| end + 3)
                } else if rest.starts_with("<![CDATA[") {
                    find(at + 9, "]]>").map(|end| end + 3)
                } else if rest.starts_with("<?") {
                    find(at + 2, "?>").map(|end| end + 2)
                } else if rest.starts_with("<!") {
                    let mut nested = 0i32;
                    let mut end = None;
                    for (n, byte) in rest.bytes().enumerate().skip(2) {
                        match byte {
                            b'[' => nested += 1,
                            b']' => nested -= 1,
                            b'>' if nested <= 0 => {
                                end = Some(at + n + 1);
                                break;
                            }
                            _ => {}
                        }
                    }
                    end
                } else {
                    let mut quote = None;
                    let mut end = None;
                    for (n, byte) in rest.bytes().enumerate().skip(1) {
                        match (quote, byte) {
                            (Some(open), _) if open == byte => quote = None,
                            (Some(_), _) => {}
                            (None, b'"' | b'\'') => quote = Some(byte),
                            (None, b'>') => {
                                end = Some(at + n + 1);
                                break;
                            }
                            _ => {}
                        }
                    }
                    if let Some(end) = end {
                        let tag = &text[at..end];
                        if tag.starts_with("</") {
                            depth = depth.saturating_sub(1);
                        } else if !tag.ends_with("/>") {
                            depth += 1;
                            seen_root = true;
                        } else {
                            seen_root = true;
                        }
                    }
                    end
                };
                match close {
                    Some(end) => at = end,
                    None => return Some(("unclosed token", at)),
                }
            }
            b'&' => match find(at, ";") {
                Some(end) => at = end + 1,
                None => return Some(("unclosed token", at)),
            },
            _ => at += 1,
        }
    }
    (depth > 0 || !seen_root).then_some(("no element found", text.len()))
}

/// The first line of the error Python's ElementTree gives for text that is not XML.
fn xml_error(text: &str, error: &roxmltree::Error) -> String {
    let (message, (line, column)) = match cut_off(text) {
        Some((message, offset)) => (message, expat_position(text, offset)),
        None => {
            let position = error.pos();
            (
                "not well-formed (invalid token)",
                (
                    position.row as usize,
                    (position.col as usize).saturating_sub(1),
                ),
            )
        }
    };
    format!("ParseError: {message}: line {line}, column {column}")
}

/// Reads one output as Robot's `ExecutionResult` would.
pub fn read(path: &str) -> Read {
    let text = match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            let reason = error.to_string();
            let reason = reason
                .rsplit_once(" (os error ")
                .map_or(reason.as_str(), |(reason, _)| reason);
            return Read::Unreadable(format!("Reading XML source '{path}' failed: {reason}"));
        }
    };
    let document = match Document::parse(&text) {
        Ok(document) => document,
        Err(error) => {
            return Read::Unreadable(format!(
                "Reading XML source '{path}' failed: {}",
                xml_error(&text, &error)
            ))
        }
    };
    let root = document.root_element();
    if !root.has_tag_name("robot") {
        return Read::Unreadable(format!(
            "Reading XML source '{path}' failed: Incompatible root element '{}'.",
            root.tag_name().name()
        ));
    }
    let by_robot = root
        .attribute("generator")
        .unwrap_or("unknown")
        .split_whitespace()
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("robot"));
    let mut tests = Vec::new();
    if let Some(suite) = root.children().find(|child| child.has_tag_name("suite")) {
        visit(suite, by_robot, &mut tests);
    }
    Read::Tests(
        tests
            .into_iter()
            .map(|test| {
                // A FAIL or SKIP stands even when no library keyword ran (a failed parent
                // setup, an unknown first keyword): only a PASS needs executed keywords.
                let verdict = if test.ran || matches!(test.status.as_str(), "FAIL" | "SKIP") {
                    test.status
                } else {
                    "NOT RUN".to_string()
                };
                (test.source, test.name, verdict)
            })
            .collect(),
    )
}

/// The rank of a verdict: a case found in several outputs keeps the worst.
fn rank(verdict: &str) -> usize {
    ["FAIL", "SKIP", "PASS", "NOT RUN"]
        .iter()
        .position(|known| *known == verdict)
        .unwrap_or(usize::MAX)
}

/// How many tests an output executed, or why it could not be read.
#[derive(Clone, Debug)]
pub enum Executed {
    /// Executed tests.
    Count(usize),
    /// The reading error.
    Error(String),
}

/// Verdicts per (suite, case), executed counts per output, and the outputs that
/// executed each case.
pub type Outputs = (
    IndexMap<(String, String), String>,
    IndexMap<String, Executed>,
    IndexMap<(String, String), Vec<String>>,
);

/// `read_outputs` of coverage.py.
pub fn read_outputs(outputs: &[String]) -> Outputs {
    let mut verdicts: IndexMap<(String, String), String> = IndexMap::new();
    let mut executed = IndexMap::new();
    let mut runs: IndexMap<(String, String), Vec<String>> = IndexMap::new();
    for output in outputs {
        let tests = match read(output) {
            Read::Tests(tests) => tests,
            Read::Unreadable(error) => {
                let first = crate::libraries::py::splitlines(&error)
                    .first()
                    .copied()
                    .unwrap_or_default()
                    .to_string();
                executed.insert(
                    output.clone(),
                    Executed::Error(crate::libraries::py::head(&first, 300)),
                );
                continue;
            }
        };
        let mut count = 0;
        for (source, name, status) in tests {
            let real = matches!(status.as_str(), "PASS" | "FAIL" | "SKIP");
            count += usize::from(real);
            let key = (source, name);
            if real {
                runs.entry(key.clone()).or_default().push(output.clone());
            }
            match verdicts.get(&key) {
                Some(earlier) if rank(&status) >= rank(earlier) => {}
                _ => {
                    verdicts.insert(key, status);
                }
            }
        }
        executed.insert(output.clone(), Executed::Count(count));
    }
    (verdicts, executed, runs)
}
