// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Runs a suite tree and records the results.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Local;
use indexmap::IndexMap;

use crate::expr;
use crate::library::{
    bind, bind_with, check_count, pairs, split_raw, ArgSpec, Failure, FailureKind, Implementation,
    KwResult, Library, LibraryDef, Scope as LibraryScope,
};
use crate::model::{BranchKind, Call, File, FileKind, Fixture, ForLoop, Import, Step, UserKeyword};
use crate::names::{normalize, strip_bdd_prefix, Embedded};
use crate::output::{
    BranchResult, ErrorResult, ForResult, IfResult, Item, Iteration, KeywordResult, Message,
    ReturnResult, Status, SuiteResult, TestResult, Timing,
};
use crate::parser::{parse_file, resolve_relative, RETURN_OUTSIDE_KEYWORD};
use crate::registry::Registry;
use crate::select::{format_time, parse_time};
use crate::suite::{normalize_tags, SuiteNode, TestCase};
use crate::value::Value;
use crate::vars::{bare_name, contains_variable, Arg, Scope, Variables};

/// Set by SIGINT or SIGTERM: like Robot, stop gracefully at the next keyword outside a
/// teardown, fail the running test and the rest, still run the teardowns of the running
/// test and suites, and write the results.
pub fn stop_requested() -> &'static Arc<AtomicBool> {
    static FLAG: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();
    FLAG.get_or_init(Default::default)
}

/// How a run is configured.
#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    /// Validate the data without running library keywords.
    pub dry_run: bool,
    /// `--variable NAME:value` pairs.
    pub variables: Vec<(String, String)>,
    /// `--metadata NAME:value` pairs for the top suite.
    pub metadata: Vec<(String, String)>,
    /// Where outputs go.
    pub output_dir: PathBuf,
    /// The `output.xml` path, if one is written.
    pub output_file: Option<PathBuf>,
    /// Fail a dry run that uses keywords not yet ported to Rust.
    pub require_ported: bool,
    /// Print one line per test.
    pub verbose_console: bool,
}

/// A user keyword file indexed for lookup.
struct FileKeywords {
    file: Rc<File>,
    /// The owner Robot reports: the resource name, or none for the suite file.
    owner: Option<String>,
    entries: Vec<(String, Option<Embedded>)>,
}

/// What a suite file can see: its resources and libraries.
struct Namespace {
    suite: Rc<FileKeywords>,
    resources: Vec<Rc<FileKeywords>>,
    libraries: Vec<Rc<LibraryDef>>,
    standard: Vec<Rc<LibraryDef>>,
}

/// Where a running step is: its namespace and the file its keyword lives in.
#[derive(Clone)]
pub(crate) struct Frame {
    namespace: Rc<Namespace>,
    file: PathBuf,
}

/// The keyword a name resolved to.
#[derive(Clone)]
enum Target {
    User {
        keywords: Rc<FileKeywords>,
        index: usize,
    },
    Library {
        library: Rc<LibraryDef>,
        index: usize,
    },
}

#[derive(Clone)]
struct Resolved {
    target: Target,
    /// Captured embedded argument text.
    embedded: Option<Vec<String>>,
    /// Found after stripping a BDD prefix from the called name.
    bdd: bool,
}

impl Resolved {
    fn owner(&self) -> Option<String> {
        match &self.target {
            Target::User { keywords, .. } => keywords.owner.clone(),
            Target::Library { library, .. } => Some(library.name.clone()),
        }
    }

    fn declared_name(&self) -> String {
        match &self.target {
            Target::User { keywords, index } => keywords.file.keywords[*index].name.clone(),
            Target::Library { library, index } => library.keywords[*index].name.clone(),
        }
    }
}

/// How the arguments of a call are given.
enum CallArgs<'a> {
    /// Cells from the data; variables still to be replaced.
    Raw(&'a [String]),
    /// Values from a keyword such as `Run Keyword`.
    Values(Vec<Value>),
}

/// Why a body stopped early.
enum Stop {
    Failed(Failure),
    Return(Value),
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Stop::Failed(failure)
    }
}

/// The running test.
struct TestState {
    id: String,
    deadline: Option<(Instant, String)>,
}

type Instance = Rc<RefCell<Box<dyn Library>>>;

/// A run listener, like Robot's `--listener`.
pub trait RunListener {
    /// A suite with tests starts. Returning a message stops the run with a fatal error.
    fn start_suite(&mut self, _long_name: &str) -> Option<String> {
        None
    }
    /// A test ended; `source` is its suite file.
    fn end_test(&mut self, _suite_long_name: &str, _source: Option<&str>, _result: &TestResult) {}
    /// A suite with tests ended.
    fn end_suite(&mut self, _long_name: &str) {}
    /// The run ended.
    fn close(&mut self) {}
}

/// Runs suites and records results.
pub struct Runner {
    registry: Rc<Registry>,
    options: RunOptions,
    vars: Variables,
    instances: HashMap<(String, String), Instance>,
    files: HashMap<PathBuf, Rc<FileKeywords>>,
    errors: Vec<Message>,
    recording: Vec<Vec<Item>>,
    suite_ids: Vec<String>,
    test: Option<TestState>,
    keyword_deadlines: Vec<(Instant, String)>,
    fatal: Option<String>,
    depth: usize,
    /// Teardowns being run: inside one, failures do not stop the steps after them.
    teardown_depth: usize,
    listeners: Vec<Box<dyn RunListener>>,
    /// Requests a graceful stop: [`stop_requested`], or a test's own flag.
    stop: Arc<AtomicBool>,
    /// Pending keywords the run reached, as `Library.Keyword`.
    pub pending_used: BTreeSet<String>,
}

/// What a library's `start_suite` hook can do.
pub struct SuiteStart<'a> {
    tests: &'a mut Vec<TestCase>,
    metadata: &'a mut Vec<(String, String)>,
    variables: &'a Variables,
    messages: &'a mut Vec<Message>,
}

impl SuiteStart<'_> {
    /// A variable's value, by bare name.
    pub fn variable(&self, name: &str) -> Option<Value> {
        self.variables.get(name)
    }

    /// Sets suite metadata.
    pub fn set_metadata(&mut self, name: &str, value: &str) {
        self.metadata.retain(|(existing, _)| existing != name);
        self.metadata.push((name.to_string(), value.to_string()));
    }

    /// Adds a test that calls one keyword.
    pub fn add_test(&mut self, name: String, tags: Vec<String>, keyword: &str, args: Vec<String>) {
        self.tests.push(TestCase {
            name,
            line: 0,
            doc: None,
            tags: normalize_tags(tags),
            setup: Fixture::Unset,
            teardown: Fixture::Unset,
            template: None,
            timeout: None,
            body: vec![Step::Call(Call {
                line: 0,
                assign: Vec::new(),
                name: keyword.to_string(),
                args,
            })],
        });
    }

    /// Logs an informational message to the suite: the console shows it, and so
    /// does the suite setup in output.xml when the suite has one.
    pub fn info(&mut self, text: impl Into<String>) {
        self.messages.push(now_message("INFO", text.into()));
    }

    /// Logs a warning: it goes to the run's errors, as a listener's warning does.
    pub fn warn(&mut self, text: impl Into<String>) {
        self.messages.push(now_message("WARN", text.into()));
    }

    /// Logs an error: it goes to the run's errors and fails the suite before its
    /// setup, so none of its tests run.
    pub fn error(&mut self, text: impl Into<String>) {
        self.messages.push(now_message("ERROR", text.into()));
    }
}

/// The running keyword's view of the runner.
pub struct Ctx<'a> {
    runner: &'a mut Runner,
    frame: Frame,
    library: Option<Rc<LibraryDef>>,
}

impl Ctx<'_> {
    /// Runs `f` with this keyword's own library instance.
    ///
    /// # Errors
    /// When the instance is in use or of another type.
    pub fn with_this<T: 'static, R>(
        &mut self,
        f: impl FnOnce(&mut T, &mut Ctx<'_>) -> R,
    ) -> Result<R, Failure> {
        let library = self
            .library
            .clone()
            .ok_or_else(|| Failure::fail("No library is running"))?;
        self.with_library(&library.name, f)
    }

    /// Runs a keyword body with this keyword's own library instance.
    ///
    /// # Errors
    /// When the instance is unavailable or the body fails.
    pub fn on<T: 'static>(&mut self, f: impl FnOnce(&mut T, &mut Ctx<'_>) -> KwResult) -> KwResult {
        self.with_this(f)?
    }

    /// Runs `f` with the instance of another imported library, as
    /// `BuiltIn().get_library_instance()` does.
    ///
    /// # Errors
    /// When the library is not imported, the instance is in use, or of another type.
    pub fn with_library<T: 'static, R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut T, &mut Ctx<'_>) -> R,
    ) -> Result<R, Failure> {
        let library = self
            .frame
            .namespace
            .libraries
            .iter()
            .chain(self.frame.namespace.standard.iter())
            .find(|library| normalize(&library.name) == normalize(name))
            .cloned()
            .or_else(|| self.runner.registry.find(name))
            .ok_or_else(|| Failure::fail(format!("No library '{name}' found.")))?;
        let instance = self.runner.instance(&library);
        let mut guard = instance.try_borrow_mut().map_err(|_| {
            Failure::fail(format!(
                "Library '{name}' is already in use by the running keyword"
            ))
        })?;
        let this = guard.as_any().downcast_mut::<T>().ok_or_else(|| {
            Failure::fail(format!("Library '{name}' is not of the expected type"))
        })?;
        Ok(f(this, self))
    }

    /// Logs a message at `INFO`.
    pub fn info(&mut self, text: impl Into<String>) {
        self.runner.log("INFO", text.into());
    }

    /// Logs HTML at `INFO`, as Robot's `logger.info(html, html=True)`.
    pub fn info_html(&mut self, html: impl Into<String>) {
        self.runner.log(
            "INFO",
            format!("{}{}", crate::output::HTML_PREFIX, html.into()),
        );
    }

    /// Logs a message at `WARN`; it also goes to the run's errors.
    pub fn warn(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.runner.errors.push(Message {
            time: Local::now(),
            level: "WARN",
            text: text.clone(),
        });
        self.runner.log("WARN", text);
    }

    /// Logs a message at `DEBUG`.
    pub fn debug(&mut self, text: impl Into<String>) {
        self.runner.log("DEBUG", text.into());
    }

    /// Writes a line to the console, as `logger.console` does.
    pub fn console(&mut self, text: &str) {
        let _ = writeln!(std::io::stdout(), "{text}");
    }

    /// A variable's value by bare name.
    pub fn variable(&self, name: &str) -> Option<Value> {
        self.runner.vars.get(name)
    }

    /// Replaces variables in text, as `BuiltIn().replace_variables()` does.
    ///
    /// # Errors
    /// When a variable is not found.
    pub fn replace_variables(&self, text: &str) -> Result<String, Failure> {
        self.runner.vars.replace_string(text).map_err(Failure::fail)
    }

    /// Sets a test-scoped variable by bare name.
    /// Robot sets it in every scope from the running keyword up to the test, so a
    /// local of the same name takes the new value too.
    pub fn set_test_variable(&mut self, name: &str, value: Value) {
        if self.runner.vars.test.is_none() {
            return self.set_suite_variable(name, value);
        }
        for scope in &mut self.runner.vars.locals {
            scope.set(name, value.clone());
        }
        if let Some(scope) = self.runner.vars.test.as_mut() {
            scope.set(name, value);
        }
    }

    /// Sets a suite-scoped variable by bare name, and in every scope below the
    /// suite, as Robot does.
    pub fn set_suite_variable(&mut self, name: &str, value: Value) {
        for scope in &mut self.runner.vars.locals {
            scope.set(name, value.clone());
        }
        if let Some(scope) = self.runner.vars.test.as_mut() {
            scope.set(name, value.clone());
        }
        if let Some(scope) = self.runner.vars.suites.last_mut() {
            scope.set(name, value);
        }
    }

    /// Sets a variable in the caller's local scope.
    pub fn set_local_variable(&mut self, name: &str, value: Value) {
        self.runner.vars.set_local(name, value);
    }

    /// Evaluates a Python-style expression with the supported subset.
    ///
    /// # Errors
    /// When the expression is not supported or fails.
    pub fn evaluate(&self, expression: &str) -> KwResult {
        expr::evaluate(expression, &self.runner.vars).map_err(Failure::fail)
    }

    /// Runs another keyword by name with already-resolved arguments.
    ///
    /// # Errors
    /// When the keyword fails.
    pub fn run_keyword(&mut self, name: &str, args: Vec<Value>) -> KwResult {
        let frame = self.frame.clone();
        self.runner
            .call(name, CallArgs::Values(args), &[], None, &frame)
    }

    /// Time left before the test or keyword timeout, if one is set.
    pub fn remaining(&self) -> Option<Duration> {
        self.runner
            .deadline()
            .map(|(deadline, _)| deadline.saturating_duration_since(Instant::now()))
    }

    /// Fails if a timeout has passed. Long-running keywords call this between steps.
    ///
    /// # Errors
    /// When the timeout has passed.
    pub fn check_timeout(&self) -> Result<(), Failure> {
        self.runner.check_deadline()
    }

    /// The output directory.
    pub fn output_dir(&self) -> &Path {
        &self.runner.options.output_dir
    }

    /// Whether this is a dry run.
    pub fn dry_run(&self) -> bool {
        self.runner.options.dry_run
    }

    /// The running test's name, if a test is running.
    pub fn test_name(&self) -> Option<String> {
        self.runner
            .vars
            .get("TEST NAME")
            .map(|value| value.to_robot_string())
    }

    /// The running test's status in a teardown, and its final status in an `end_test` hook.
    pub fn test_status(&self) -> Option<String> {
        self.runner
            .vars
            .get("TEST STATUS")
            .map(|value| value.to_robot_string())
    }

    /// The running test's id (`s1-s2-t3`), as output.xml and the Explorer give it.
    pub fn test_id(&self) -> Option<String> {
        self.runner.test.as_ref().map(|test| test.id.clone())
    }

    /// The file of the suite whose test, keyword or hook is running.
    pub fn suite_source(&self) -> &Path {
        &self.frame.file
    }
}

fn now_message(level: &'static str, text: String) -> Message {
    Message {
        time: Local::now(),
        level,
        text,
    }
}

/// A test's failures by phase, as Robot's `robot.running.status.Failure`.
#[derive(Default)]
struct TestOutcome {
    setup: Option<String>,
    setup_skipped: Option<String>,
    test: Option<String>,
    test_skipped: Option<String>,
    teardown: Option<String>,
    teardown_skipped: Option<String>,
    skipped: bool,
    /// A fatal failure stops the rest of the run.
    fatal: bool,
}

impl TestOutcome {
    fn is_empty(&self) -> bool {
        self.setup.is_none()
            && self.setup_skipped.is_none()
            && self.test.is_none()
            && self.test_skipped.is_none()
            && self.teardown.is_none()
            && self.teardown_skipped.is_none()
    }

    fn record_setup(&mut self, failure: Failure) {
        self.fatal |= failure.kind == FailureKind::Fatal;
        if failure.kind == FailureKind::Skip {
            self.setup_skipped = Some(failure.message);
            self.skipped = true;
        } else {
            self.setup = Some(failure.message);
        }
    }

    fn record_test(&mut self, failure: Failure) {
        self.fatal |= failure.kind == FailureKind::Fatal;
        if failure.kind == FailureKind::Skip {
            self.test_skipped = Some(failure.message);
            self.skipped = true;
        } else {
            self.test = Some(failure.message);
        }
    }

    fn record_teardown(&mut self, failure: Failure) {
        self.fatal |= failure.kind == FailureKind::Fatal;
        if failure.kind == FailureKind::Skip {
            self.teardown_skipped = Some(failure.message);
            self.skipped = true;
        } else {
            self.teardown = Some(failure.message);
        }
    }

    fn status(&self) -> Status {
        if self.skipped {
            Status::Skip
        } else if self.setup.is_some() || self.test.is_some() || self.teardown.is_some() {
            Status::Fail
        } else {
            Status::Pass
        }
    }

    /// Robot's `TestMessage.message`.
    fn message(&self) -> String {
        let before = if let Some(skipped) = &self.setup_skipped {
            skipped.clone()
        } else if let Some(setup) = &self.setup {
            format!("Setup failed:\n{setup}")
        } else {
            self.test_skipped
                .clone()
                .or_else(|| self.test.clone())
                .unwrap_or_default()
        };
        match (&self.teardown, &self.teardown_skipped) {
            (None, None) => before,
            (Some(teardown), _) if before.is_empty() => format!("Teardown failed:\n{teardown}"),
            (None, Some(skipped)) if before.is_empty() => skipped.clone(),
            (Some(teardown), _) => format!("{before}\n\nAlso teardown failed:\n{teardown}"),
            (None, Some(skipped)) => {
                format!("Skipped in teardown:\n{skipped}\n\nEarlier message:\n{before}")
            }
        }
    }
}

/// The kind several failures take together: fatal, then skip, timeout, syntax, fail.
fn dominant(kinds: impl IntoIterator<Item = FailureKind>) -> FailureKind {
    let kinds: Vec<FailureKind> = kinds.into_iter().collect();
    [
        FailureKind::Fatal,
        FailureKind::Skip,
        FailureKind::Timeout,
        FailureKind::Syntax,
    ]
    .into_iter()
    .find(|kind| kinds.contains(kind))
    .unwrap_or(FailureKind::Fail)
}

/// Several failures as one, as Robot's `ExecutionFailures`.
fn combine(failures: Vec<Failure>) -> Option<Failure> {
    match failures.len() {
        0 => None,
        1 => failures.into_iter().next(),
        _ => {
            let kind = dominant(failures.iter().map(|f| f.kind));
            let mut messages: Vec<&str> = failures.iter().map(|f| f.message.as_str()).collect();
            let mut prefix = "Several failures occurred:".to_string();
            if let Some(index) = failures.iter().position(|f| f.kind == FailureKind::Skip) {
                let skip = messages.remove(index);
                if messages.len() == 1 {
                    return Some(Failure {
                        message: format!("{skip}\n\nAlso failure occurred:\n{}", messages[0]),
                        kind,
                    });
                }
                prefix = format!("{skip}\n\nAlso failures occurred:");
            }
            let parts: Vec<String> = messages
                .iter()
                .enumerate()
                .map(|(index, message)| format!("{}) {message}", index + 1))
                .collect();
            Some(Failure {
                message: format!("{prefix}\n\n{}", parts.join("\n\n")),
                kind,
            })
        }
    }
}

/// `[Arguments]` of a user keyword as an [`ArgSpec`] of bare names.
fn user_spec(arguments: &[String]) -> (ArgSpec, Vec<String>) {
    let mut entries = Vec::new();
    let mut decorated = Vec::new();
    for argument in arguments {
        let (variable, default) = match argument.split_once('=') {
            Some((variable, default)) => (variable.trim_end(), Some(default)),
            None => (argument.as_str(), None),
        };
        let Some((decoration, name)) = bare_name(variable) else {
            continue;
        };
        decorated.push(variable.to_string());
        entries.push(match (decoration, default) {
            ('@', _) if name.is_empty() => "*".to_string(),
            ('@', _) => format!("*{name}"),
            ('&', _) => format!("**{name}"),
            (_, Some(default)) => format!("{name}={default}"),
            (_, None) => name.to_string(),
        });
    }
    (ArgSpec::parse(&entries), decorated)
}

impl Runner {
    /// A runner with the given libraries and options.
    pub fn new(registry: Rc<Registry>, options: RunOptions) -> Self {
        let mut vars = Variables::default();
        let output_dir = options.output_dir.to_string_lossy().to_string();
        let globals = [
            (
                "TEMPDIR",
                std::env::temp_dir().to_string_lossy().to_string(),
            ),
            (
                "EXECDIR",
                std::env::current_dir()
                    .map(|d| d.to_string_lossy().to_string())
                    .unwrap_or_default(),
            ),
            ("OUTPUT DIR", output_dir),
            (
                "OUTPUT FILE",
                options
                    .output_file
                    .as_ref()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_else(|| "NONE".into()),
            ),
            ("LOG LEVEL", "INFO".into()),
            ("/", std::path::MAIN_SEPARATOR.to_string()),
            (":", ":".into()),
        ];
        for (name, value) in globals {
            vars.global.set(name, Value::Str(value));
        }
        vars.global.set("OPTIONS", Value::Dict(IndexMap::new()));
        for (name, value) in &options.variables {
            vars.global.set(name, Value::Str(value.clone()));
        }
        Self {
            registry,
            options,
            vars,
            instances: HashMap::new(),
            files: HashMap::new(),
            errors: Vec::new(),
            recording: Vec::new(),
            suite_ids: Vec::new(),
            test: None,
            keyword_deadlines: Vec::new(),
            fatal: None,
            depth: 0,
            teardown_depth: 0,
            listeners: Vec::new(),
            stop: stop_requested().clone(),
            pending_used: BTreeSet::new(),
        }
    }

    /// Adds a run listener.
    pub fn add_listener(&mut self, listener: Box<dyn RunListener>) {
        self.listeners.push(listener);
    }

    /// Errors and warnings collected during the run.
    pub fn errors(&self) -> &[Message] {
        &self.errors
    }

    fn log(&mut self, level: &'static str, text: String) {
        if let Some(body) = self.recording.last_mut() {
            body.push(Item::Message(now_message(level, text)));
        }
    }

    fn error(&mut self, text: String) {
        self.errors.push(now_message("ERROR", text));
    }

    // ----- Namespaces -------------------------------------------------------------------------

    fn keywords_of(&mut self, file: Rc<File>, owner: Option<String>) -> Rc<FileKeywords> {
        if let Some(existing) = self.files.get(&file.path) {
            return existing.clone();
        }
        let mut entries = Vec::new();
        for keyword in &file.keywords {
            let embedded = match Embedded::parse(&keyword.name) {
                Ok(embedded) => embedded,
                Err(error) => {
                    self.error(format!("{}: {error}", file.path.display()));
                    None
                }
            };
            entries.push((normalize(&keyword.name), embedded));
        }
        let indexed = Rc::new(FileKeywords {
            file: file.clone(),
            owner,
            entries,
        });
        self.files.insert(file.path.clone(), indexed.clone());
        indexed
    }

    fn resource(&mut self, path: &Path) -> Option<Rc<FileKeywords>> {
        if let Some(existing) = self.files.get(path) {
            return Some(existing.clone());
        }
        match parse_file(path, FileKind::Resource) {
            Ok(file) => {
                for error in &file.errors {
                    self.error(error.clone());
                }
                let owner = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().to_string());
                Some(self.keywords_of(Rc::new(file), owner))
            }
            Err(error) => {
                self.error(format!(
                    "Resource file '{}' does not exist or cannot be read: {error:#}",
                    path.display()
                ));
                None
            }
        }
    }

    fn namespace(&mut self, file: Rc<File>) -> Namespace {
        let suite = self.keywords_of(file.clone(), None);
        let mut resources: Vec<Rc<FileKeywords>> = Vec::new();
        let mut libraries: Vec<Rc<LibraryDef>> = Vec::new();
        let mut queue = vec![file];
        let mut seen = std::collections::HashSet::new();
        while let Some(current) = queue.pop() {
            if !seen.insert(current.path.clone()) {
                continue;
            }
            for import in &current.settings.imports {
                match import {
                    Import::Resource { path, line } => {
                        let replaced = self
                            .vars
                            .replace_string(path)
                            .unwrap_or_else(|_| path.clone());
                        let resolved = resolve_relative(&current.path, &replaced);
                        let resolved = std::fs::canonicalize(&resolved).unwrap_or(resolved);
                        match self.resource(&resolved) {
                            Some(resource) => {
                                if !resources
                                    .iter()
                                    .any(|known| known.file.path == resource.file.path)
                                {
                                    queue.push(resource.file.clone());
                                    resources.push(resource);
                                }
                            }
                            None => self.error(format!(
                                "{}:{line}: importing resource '{path}' failed",
                                current.path.display()
                            )),
                        }
                    }
                    Import::Library {
                        name, line, alias, ..
                    } => {
                        if alias.is_some() {
                            self.error(format!(
                                "{}:{line}: library aliases are not supported",
                                current.path.display()
                            ));
                        }
                        match self.registry.find(name) {
                            Some(library) => {
                                if !libraries.iter().any(|known| known.name == library.name) {
                                    libraries.push(library);
                                }
                            }
                            None => self.error(format!(
                                "Error in file '{}' on line {line}: Importing library '{name}' failed: no Rust library \
                                 of that name is registered with step-robot.",
                                current.path.display()
                            )),
                        }
                    }
                    Import::Variables { path, line } => self.error(format!(
                        "{}:{line}: variable files ('{path}') are not supported",
                        current.path.display()
                    )),
                }
            }
        }
        // Standard libraries are searched after the imported ones.
        let mut standard = Vec::new();
        if let Some(builtin) = self.registry.find("BuiltIn") {
            standard.push(builtin);
        }
        let (standard_imports, custom): (Vec<_>, Vec<_>) = libraries
            .into_iter()
            .partition(|library| crate::builtin::is_standard(&library.name));
        standard.extend(standard_imports);
        Namespace {
            suite,
            resources,
            libraries: custom,
            standard,
        }
    }

    // ----- Keyword resolution -----------------------------------------------------------------

    /// Exact matches if any, else the best embedded matches, as Robot selects them.
    fn matches_in<T: Clone>(
        name: &str,
        candidates: &[(T, &str, &String, Option<&Embedded>)],
    ) -> Vec<(T, Option<Vec<String>>)> {
        let normalized = normalize(name);
        let exact: Vec<_> = candidates
            .iter()
            .filter(|(_, _, key, embedded)| embedded.is_none() && **key == normalized)
            .map(|(target, ..)| (target.clone(), None))
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        let embedded: Vec<(usize, Vec<String>)> = candidates
            .iter()
            .enumerate()
            .filter_map(|(index, (_, _, _, embedded))| {
                embedded.and_then(|e| e.captures(name)).map(|c| (index, c))
            })
            .collect();
        if embedded.len() <= 1 {
            return embedded
                .into_iter()
                .map(|(index, captured)| (candidates[index].0.clone(), Some(captured)))
                .collect();
        }
        let better = |a: usize, b: usize| {
            let (_, a_name, _, a_embedded) = &candidates[a];
            let (_, b_name, _, b_embedded) = &candidates[b];
            let (Some(a_embedded), Some(b_embedded)) = (a_embedded, b_embedded) else {
                return false;
            };
            b_embedded.matches(a_name) && !a_embedded.matches(b_name)
        };
        let best: Vec<_> = embedded
            .iter()
            .filter(|(candidate, _)| {
                !embedded.iter().any(|(other, _)| {
                    other != candidate && better(*other, *candidate) && !better(*candidate, *other)
                })
            })
            .cloned()
            .collect();
        let chosen = if best.is_empty() { embedded } else { best };
        chosen
            .into_iter()
            .map(|(index, captured)| (candidates[index].0.clone(), Some(captured)))
            .collect()
    }

    fn find_user(name: &str, files: &[Rc<FileKeywords>]) -> Vec<(Target, Option<Vec<String>>)> {
        let mut candidates = Vec::new();
        for keywords in files {
            for (index, (key, embedded)) in keywords.entries.iter().enumerate() {
                candidates.push((
                    Target::User {
                        keywords: keywords.clone(),
                        index,
                    },
                    keywords.file.keywords[index].name.as_str(),
                    key,
                    embedded.as_ref(),
                ));
            }
        }
        Self::matches_in(name, &candidates)
    }

    fn find_library(
        name: &str,
        libraries: &[Rc<LibraryDef>],
    ) -> Vec<(Target, Option<Vec<String>>)> {
        let mut keys = Vec::new();
        for library in libraries {
            for keyword in &library.keywords {
                keys.push(keyword.normalized());
            }
        }
        let mut candidates = Vec::new();
        let mut position = 0;
        for library in libraries {
            for (index, keyword) in library.keywords.iter().enumerate() {
                candidates.push((
                    Target::Library {
                        library: library.clone(),
                        index,
                    },
                    keyword.name.as_str(),
                    &keys[position],
                    keyword.embedded.as_ref(),
                ));
                position += 1;
            }
        }
        Self::matches_in(name, &candidates)
    }

    fn describe(target: &Target) -> String {
        match target {
            Target::User { keywords, index } => {
                let name = &keywords.file.keywords[*index].name;
                match &keywords.owner {
                    Some(owner) => format!("{owner}.{name}"),
                    None => name.clone(),
                }
            }
            Target::Library { library, index } => {
                format!("{}.{}", library.name, library.keywords[*index].name)
            }
        }
    }

    fn pick(
        name: &str,
        mut found: Vec<(Target, Option<Vec<String>>)>,
        caller: &Path,
    ) -> Result<Option<Resolved>, Failure> {
        if found.len() > 1 {
            // Prefer the keyword defined in the caller's own file.
            let own: Vec<_> = found
                .iter()
                .filter(|(target, _)| matches!(target, Target::User { keywords, .. } if keywords.file.path == caller))
                .cloned()
                .collect();
            if own.len() == 1 {
                found = own;
            }
        }
        match found.len() {
            0 => Ok(None),
            1 => {
                let (target, embedded) = found.remove(0);
                Ok(Some(Resolved {
                    target,
                    embedded,
                    bdd: false,
                }))
            }
            _ => {
                let names: Vec<String> = found
                    .iter()
                    .map(|(target, _)| format!("    {}", Self::describe(target)))
                    .collect();
                Err(Failure::syntax(format!(
                    "Multiple keywords matching name '{name}' found:\n{}",
                    names.join("\n")
                )))
            }
        }
    }

    fn resolve_once(name: &str, frame: &Frame) -> Result<Option<Resolved>, Failure> {
        let namespace = &frame.namespace;
        let suite = Self::find_user(name, std::slice::from_ref(&namespace.suite));
        if let Some(found) = Self::pick(name, suite, &frame.file)? {
            return Ok(Some(found));
        }
        let resources = Self::find_user(name, &namespace.resources);
        if let Some(found) = Self::pick(name, resources, &frame.file)? {
            return Ok(Some(found));
        }
        let libraries = Self::find_library(name, &namespace.libraries);
        if let Some(found) = Self::pick(name, libraries, &frame.file)? {
            return Ok(Some(found));
        }
        let standard = Self::find_library(name, &namespace.standard);
        Self::pick(name, standard, &frame.file)
    }

    fn resolve(&self, name: &str, frame: &Frame) -> Result<Resolved, Failure> {
        if name.trim().is_empty() {
            return Err(Failure::syntax("Keyword name cannot be empty."));
        }
        // Like Robot, a BDD prefix is stripped before the full name is tried.
        if let Some(stripped) = strip_bdd_prefix(name) {
            if let Some(found) = Self::resolve_once(stripped, frame)? {
                return Ok(Resolved { bdd: true, ..found });
            }
        }
        if let Some(found) = Self::resolve_once(name, frame)? {
            return Ok(found);
        }
        if contains_variable(name) && !self.options.dry_run {
            if let Ok(replaced) = self.vars.replace_string(name) {
                if replaced != name {
                    return self.resolve(&replaced, frame);
                }
            }
        }
        Err(Failure::syntax(format!(
            "No keyword with name '{name}' found."
        )))
    }

    // ----- Libraries ---------------------------------------------------------------------------

    fn scope_key(&self, scope: LibraryScope) -> String {
        match scope {
            LibraryScope::Global => String::new(),
            LibraryScope::Suite => self.suite_ids.last().cloned().unwrap_or_default(),
            LibraryScope::Test => match &self.test {
                Some(test) => test.id.clone(),
                None => self.suite_ids.last().cloned().unwrap_or_default(),
            },
        }
    }

    fn instance(&mut self, library: &LibraryDef) -> Instance {
        let key = (library.name.clone(), self.scope_key(library.scope));
        self.instances
            .entry(key)
            .or_insert_with(|| Rc::new(RefCell::new((library.create)())))
            .clone()
    }

    fn close_instances(&mut self, scope_key: &str) {
        let keys: Vec<_> = self
            .instances
            .keys()
            .filter(|(_, scope)| scope == scope_key)
            .cloned()
            .collect();
        for key in keys {
            if let Some(instance) = self.instances.remove(&key) {
                if let Ok(mut instance) = instance.try_borrow_mut() {
                    instance.close();
                }
            }
        }
    }

    // ----- Timeouts ----------------------------------------------------------------------------

    fn deadline(&self) -> Option<(Instant, String)> {
        let test = self.test.as_ref().and_then(|test| test.deadline.clone());
        self.keyword_deadlines
            .iter()
            .cloned()
            .chain(test)
            .min_by_key(|(deadline, _)| *deadline)
    }

    fn check_deadline(&self) -> Result<(), Failure> {
        if self.options.dry_run {
            return Ok(());
        }
        match self.deadline() {
            Some((deadline, message)) if Instant::now() >= deadline => Err(Failure {
                message,
                kind: FailureKind::Timeout,
            }),
            _ => Ok(()),
        }
    }

    // ----- Running keywords --------------------------------------------------------------------

    /// Runs a call by name, recording a keyword result.
    fn call(
        &mut self,
        name: &str,
        args: CallArgs<'_>,
        assign: &[String],
        kind: Option<&'static str>,
        frame: &Frame,
    ) -> KwResult {
        let teardown = kind == Some("TEARDOWN");
        if teardown {
            self.teardown_depth += 1;
        }
        let result = self.call_inner(name, args, assign, kind, frame);
        if teardown {
            self.teardown_depth -= 1;
        }
        result
    }

    /// Whether the steps after `failure` still run, as Robot's `ExecutionFailed.can_continue`.
    fn can_continue(&self, failure: &Failure, templated: bool) -> bool {
        if self.options.dry_run {
            return true;
        }
        if matches!(
            failure.kind,
            FailureKind::Syntax | FailureKind::Fatal | FailureKind::Timeout
        ) {
            return false;
        }
        if templated {
            return true;
        }
        if failure.kind == FailureKind::Skip {
            return false;
        }
        self.teardown_depth > 0
    }

    fn call_inner(
        &mut self,
        name: &str,
        args: CallArgs<'_>,
        assign: &[String],
        kind: Option<&'static str>,
        frame: &Frame,
    ) -> KwResult {
        // As Robot's signal handler: a keyword in a teardown still runs.
        if self.fatal.is_none() && self.teardown_depth == 0 && self.stop.load(Ordering::Relaxed) {
            return Err(Failure::fatal("Execution terminated by signal"));
        }
        let mut timing = Timing::start();
        let raw_args: Vec<String> = match &args {
            CallArgs::Raw(cells) => cells.to_vec(),
            CallArgs::Values(values) => values.iter().map(Value::to_robot_string).collect(),
        };
        let resolved = self
            .check_deadline()
            .and_then(|()| self.resolve(name, frame));
        let mut record = KeywordResult {
            name: name.to_string(),
            owner: None,
            source_name: None,
            kind,
            assign: assign.to_vec(),
            args: raw_args,
            doc: None,
            tags: Vec::new(),
            timeout: None,
            body: Vec::new(),
            status: Status::Fail,
            message: String::new(),
            timing: Timing::start(),
        };
        self.recording.push(Vec::new());
        let mut is_library = false;
        let result = match resolved {
            Ok(resolved) => {
                is_library = match &resolved.target {
                    Target::Library { library, index } => !crate::builtin::runs_children(
                        &library.name,
                        &library.keywords[*index].name,
                    ),
                    Target::User { .. } => false,
                };
                record.owner = resolved.owner();
                // Robot records the name as called only for embedded and BDD-prefixed calls.
                if resolved.embedded.is_some() {
                    record.source_name = Some(resolved.declared_name());
                } else if !resolved.bdd {
                    record.name = resolved.declared_name();
                }
                match &resolved.target {
                    Target::User { keywords, index } => {
                        let keyword = &keywords.file.keywords[*index];
                        record.doc = keyword.documentation.as_deref().map(short_doc);
                        record.tags = keyword.tags.clone();
                        record.timeout = keyword.timeout.clone();
                    }
                    Target::Library { library, index } => {
                        let doc = &library.keywords[*index].doc;
                        if !doc.is_empty() {
                            record.doc = Some(short_doc(doc));
                        }
                    }
                }
                let result = self.execute(&resolved, args, frame);
                // A keyword that returns after the test or keyword timeout fails as
                // Robot's would have when the timeout interrupted it.
                // Only a pass or an ordinary failure gives way: a timeout, a fatal
                // error, a skip or invalid data keeps its own kind.
                match (result, self.check_deadline()) {
                    (Err(failure), _) if failure.kind != FailureKind::Fail => Err(failure),
                    (_, Err(timeout)) => Err(timeout),
                    (result, Ok(())) => result,
                }
            }
            Err(failure) => Err(failure),
        };
        let result = match result {
            Ok(value) => match self.assign(assign, value.clone()) {
                Ok(()) => Ok(value),
                Err(failure) => Err(failure),
            },
            Err(failure) => Err(failure),
        };
        let mut body = self.recording.pop().unwrap_or_default();
        let dry_library = self.options.dry_run && result.is_ok() && is_library;
        match &result {
            Ok(_) if dry_library => record.status = Status::NotRun,
            Ok(_) => record.status = Status::Pass,
            Err(failure) => {
                let level = if failure.kind == FailureKind::Skip {
                    "SKIP"
                } else {
                    "FAIL"
                };
                body.push(Item::Message(now_message(level, failure.message.clone())));
                record.status = if failure.kind == FailureKind::Skip {
                    Status::Skip
                } else {
                    Status::Fail
                };
                record.message = failure.message.clone();
            }
        }
        record.body = body;
        timing.stop();
        record.timing = timing;
        if let Some(parent) = self.recording.last_mut() {
            parent.push(Item::Keyword(record));
        }
        result
    }

    fn assign(&mut self, assign: &[String], value: Value) -> Result<(), Failure> {
        if assign.is_empty() || self.options.dry_run {
            return Ok(());
        }
        if let [single] = assign {
            let (decoration, name) = bare_name(single)
                .ok_or_else(|| Failure::syntax(format!("Invalid variable name '{single}'.")))?;
            let value = match (decoration, value) {
                ('@', list @ Value::List(_)) => list,
                ('@', other) => {
                    return Err(Failure::fail(format!(
                        "Cannot set variable '{single}': Expected list-like value, got {}.",
                        other.repr()
                    )))
                }
                ('&', dict @ Value::Dict(_)) => dict,
                ('&', other) => {
                    return Err(Failure::fail(format!(
                        "Cannot set variable '{single}': Expected dictionary-like value, got {}.",
                        other.repr()
                    )))
                }
                (_, value) => value,
            };
            self.vars.set_local(name, value);
            return Ok(());
        }
        let Value::List(items) = value else {
            return Err(Failure::fail(format!(
                "Cannot set variables: Expected list-like value, got {}.",
                value.repr()
            )));
        };
        let has_list = assign.last().is_some_and(|last| last.starts_with('@'));
        let fixed = if has_list {
            assign.len() - 1
        } else {
            assign.len()
        };
        if (!has_list && items.len() != fixed) || (has_list && items.len() < fixed) {
            return Err(Failure::fail(format!(
                "Cannot set variables: Expected {}{} return values, got {}.",
                if has_list { "at least " } else { "" },
                fixed,
                items.len()
            )));
        }
        let mut items = items.into_iter();
        for variable in assign.iter().take(fixed) {
            let (_, name) = bare_name(variable)
                .ok_or_else(|| Failure::syntax(format!("Invalid variable name '{variable}'.")))?;
            self.vars
                .set_local(name, items.next().unwrap_or(Value::None));
        }
        if has_list {
            if let Some((_, name)) = assign.last().and_then(|last| bare_name(last)) {
                self.vars.set_local(name, Value::List(items.collect()));
            }
        }
        Ok(())
    }

    fn execute(&mut self, resolved: &Resolved, args: CallArgs<'_>, frame: &Frame) -> KwResult {
        match &resolved.target {
            Target::User { keywords, index } => {
                let keyword = keywords.file.keywords[*index].clone();
                let inner = Frame {
                    namespace: frame.namespace.clone(),
                    file: keywords.file.path.clone(),
                };
                self.run_user_keyword(&keyword, resolved, args, &inner)
            }
            Target::Library { library, index } => {
                let library = library.clone();
                self.run_library_keyword(&library, *index, resolved, args, frame)
            }
        }
    }

    /// Embedded values, with variables replaced and custom patterns checked.
    fn embedded_values(
        &self,
        resolved: &Resolved,
        embedded: &Embedded,
    ) -> Result<Vec<(String, Value)>, Failure> {
        let captured = resolved.embedded.clone().unwrap_or_default();
        let mut values = Vec::new();
        for ((name, text), pattern) in embedded.names.iter().zip(captured).zip(&embedded.patterns) {
            let value = self.vars.replace_scalar(&text).map_err(Failure::fail)?;
            if let Some(pattern) = pattern {
                let shown = value.to_robot_string();
                if !pattern.is_match(&shown) {
                    return Err(Failure::fail(format!(
                        "Embedded argument '{name}' got value {} that does not match custom pattern '{}'.",
                        value.repr(),
                        pattern.as_str().trim_start_matches("^(?:").trim_end_matches(")$")
                    )));
                }
            }
            values.push((name.clone(), value));
        }
        Ok(values)
    }

    /// Replaces variables in raw cells and pairs them for binding.
    fn replaced_pairs(
        &self,
        cells: &[String],
        spec: &ArgSpec,
    ) -> Result<Vec<(Option<String>, Value)>, Failure> {
        let raw = split_raw(cells, spec);
        let mut out = Vec::with_capacity(raw.len());
        for part in &raw {
            match part {
                crate::library::RawArg::Named(name, value) => {
                    let name = self.vars.replace_string(name).map_err(Failure::fail)?;
                    out.push((
                        Some(name),
                        self.vars.replace_scalar(value).map_err(Failure::fail)?,
                    ));
                }
                crate::library::RawArg::Positional(text) => {
                    let replaced = self
                        .vars
                        .replace_args(std::slice::from_ref(&text.to_string()))
                        .map_err(Failure::fail)?;
                    out.extend(pairs(std::slice::from_ref(part), vec![replaced]));
                }
            }
        }
        Ok(out)
    }

    fn value_pairs(values: Vec<Value>, spec: &ArgSpec) -> Vec<(Option<String>, Value)> {
        values
            .into_iter()
            .map(|value| {
                if let Value::Str(text) = &value {
                    if let Some(crate::library::RawArg::Named(name, rest)) =
                        split_raw(std::slice::from_ref(text), spec)
                            .into_iter()
                            .next()
                    {
                        return (Some(name.to_string()), Value::Str(rest.to_string()));
                    }
                }
                (None, value)
            })
            .collect()
    }

    fn run_library_keyword(
        &mut self,
        library: &Rc<LibraryDef>,
        index: usize,
        resolved: &Resolved,
        args: CallArgs<'_>,
        frame: &Frame,
    ) -> KwResult {
        let keyword = library.keywords[index].clone();
        if self.options.dry_run {
            if let CallArgs::Raw(cells) = &args {
                check_count(&library.name, &keyword.name, cells, &keyword.args)
                    .map_err(Failure::syntax)?;
                if matches!(keyword.implementation, Implementation::Pending) {
                    self.pending_used
                        .insert(format!("{}.{}", library.name, keyword.name));
                    if self.options.require_ported {
                        return Err(Failure::syntax(format!(
                            "Keyword '{}.{}' has not been ported to Rust yet.",
                            library.name, keyword.name
                        )));
                    }
                }
                crate::builtin::dry_run_children(self, &library.name, &keyword.name, cells, frame);
            }
            return Ok(Value::None);
        }
        let Implementation::Native(run) = keyword.implementation else {
            self.pending_used
                .insert(format!("{}.{}", library.name, keyword.name));
            return Err(Failure::fail(format!(
                "Keyword '{}.{}' has not been ported to Rust yet. Port it into packages/step-robot \
                 with the signature pending.json records.",
                library.name, keyword.name
            )));
        };
        let mut bound = match &keyword.embedded {
            Some(embedded) => {
                let mut extra = match args {
                    CallArgs::Raw(cells) => {
                        let pairs = self.replaced_pairs(cells, &keyword.args)?;
                        bind(&library.name, &keyword.name, pairs, &keyword.args)
                            .map_err(Failure::syntax)?
                    }
                    CallArgs::Values(values) => {
                        let pairs = Self::value_pairs(values, &keyword.args);
                        bind(&library.name, &keyword.name, pairs, &keyword.args)
                            .map_err(Failure::syntax)?
                    }
                };
                for (name, value) in self.embedded_values(resolved, embedded)? {
                    extra.values.insert(name, value);
                }
                extra
            }
            None => {
                let pairs = match args {
                    CallArgs::Raw(cells) => self.replaced_pairs(cells, &keyword.args)?,
                    CallArgs::Values(values) => Self::value_pairs(values, &keyword.args),
                };
                bind(&library.name, &keyword.name, pairs, &keyword.args).map_err(Failure::syntax)?
            }
        };
        bound.values.sort_keys();
        let mut ctx = Ctx {
            runner: self,
            frame: frame.clone(),
            library: Some(library.clone()),
        };
        // A bug in a Rust keyword fails its test, as an unexpected Python exception
        // would, instead of aborting the run without output.xml or teardowns.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut ctx, &bound))) {
            Ok(result) => result,
            Err(payload) => {
                let why = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()))
                    .unwrap_or_else(|| "unknown panic".into());
                Err(Failure::fail(format!(
                    "Internal error in {}.{}: {why}",
                    library.name, keyword.name
                )))
            }
        }
    }

    fn run_user_keyword(
        &mut self,
        keyword: &UserKeyword,
        resolved: &Resolved,
        args: CallArgs<'_>,
        inner: &Frame,
    ) -> KwResult {
        self.depth += 1;
        if self.depth > 100 {
            self.depth -= 1;
            return Err(Failure::fail(
                "Maximum limit of started keywords and control structures exceeded.",
            ));
        }
        // Bind arguments in the caller's scope, then run in a fresh local scope.
        let mut bindings: Vec<(String, Value)> = Vec::new();
        let binding = (|| -> Result<(), Failure> {
            if let Some(embedded) = Embedded::parse(&keyword.name).ok().flatten() {
                if self.options.dry_run {
                    return Ok(());
                }
                for (name, value) in self.embedded_values(resolved, &embedded)? {
                    bindings.push((format!("${{{name}}}"), value));
                }
                return Ok(());
            }
            let (spec, decorated) = user_spec(&keyword.arguments);
            if self.options.dry_run {
                if let CallArgs::Raw(cells) = &args {
                    let owner = resolved.owner().unwrap_or_else(|| "".into());
                    let owner = if owner.is_empty() {
                        "".to_string()
                    } else {
                        owner
                    };
                    check_count(&owner, &keyword.name, cells, &spec).map_err(|message| {
                        Failure::syntax(message.replace("Keyword '.", "Keyword '"))
                    })?;
                }
                return Ok(());
            }
            let pairs = match &args {
                CallArgs::Raw(cells) => self.replaced_pairs(cells, &spec)?,
                CallArgs::Values(values) => Self::value_pairs(values.clone(), &spec),
            };
            let owner = resolved.owner().unwrap_or_default();
            // Defaults are written as Robot data: `${f}=False` binds the string
            // 'False', and a default resolves its variables like any cell.
            let vars = &self.vars;
            let mut bound = bind_with(&owner, &keyword.name, pairs, &spec, &mut |default| {
                vars.replace_scalar(default)
            })
            .map_err(|message| Failure::syntax(message.replace("Keyword '.", "Keyword '")))?;
            let mut decorated = decorated.into_iter();
            for (name, _) in spec.positional.iter().chain(spec.named_only.iter()) {
                let variable = decorated.next().unwrap_or_else(|| format!("${{{name}}}"));
                let value = bound.values.shift_remove(name).unwrap_or(Value::None);
                bindings.push((variable, value));
            }
            if let Some(name) = &spec.varargs {
                bindings.push((
                    format!("@{{{name}}}"),
                    Value::List(std::mem::take(&mut bound.varargs)),
                ));
            }
            if let Some(name) = &spec.kwargs {
                bindings.push((
                    format!("&{{{name}}}"),
                    Value::Dict(std::mem::take(&mut bound.kwargs)),
                ));
            }
            Ok(())
        })();
        if let Err(failure) = binding {
            self.depth -= 1;
            return Err(failure);
        }
        let mut scope = Scope::default();
        for (variable, value) in bindings {
            if let Some((_, name)) = bare_name(&variable) {
                scope.set(name, value);
            }
        }
        self.vars.locals.push(scope);
        let pushed_timeout = match keyword
            .timeout
            .as_deref()
            .map(|t| self.vars.replace_string(t))
        {
            Some(Ok(text)) => match parse_time(&text) {
                Ok(duration) => {
                    self.keyword_deadlines.push((
                        Instant::now() + duration,
                        format!("Keyword timeout {} exceeded.", format_time(duration)),
                    ));
                    true
                }
                Err(_) => false,
            },
            _ => false,
        };
        // Robot 7's keyword setup: when it fails, the body does not run, the teardown does.
        let setup = match keyword.setup.call() {
            Some(setup) => {
                let setup = setup.clone();
                self.call(
                    &setup.name,
                    CallArgs::Raw(&setup.args),
                    &[],
                    Some("SETUP"),
                    inner,
                )
                .err()
            }
            None => None,
        };
        let outcome = match setup {
            Some(failure) => Err(Stop::Failed(failure)),
            None => self.run_body(&keyword.body, inner, false),
        };
        let mut result = match outcome {
            Ok(()) => {
                if keyword.legacy_return.is_empty() {
                    Ok(Value::None)
                } else {
                    self.return_value(&keyword.legacy_return)
                }
            }
            Err(Stop::Return(value)) => Ok(value),
            Err(Stop::Failed(failure)) => Err(failure),
        };
        if let Some(teardown) = keyword.teardown.call() {
            let teardown = teardown.clone();
            if let Err(failure) = self.call(
                &teardown.name,
                CallArgs::Raw(&teardown.args),
                &[],
                Some("TEARDOWN"),
                inner,
            ) {
                let message = match &result {
                    Ok(_) => format!("Keyword teardown failed:\n{}", failure.message),
                    Err(original) => format!(
                        "{}\n\nAlso keyword teardown failed:\n{}",
                        original.message, failure.message
                    ),
                };
                // The more severe kind wins: a fatal body failure stays fatal.
                let kind = match &result {
                    Ok(_) => failure.kind,
                    Err(original) => dominant([original.kind, failure.kind]),
                };
                result = Err(Failure { message, kind });
            }
        }
        if pushed_timeout {
            self.keyword_deadlines.pop();
        }
        self.vars.locals.pop();
        self.depth -= 1;
        result
    }

    fn return_value(&self, cells: &[String]) -> KwResult {
        if self.options.dry_run {
            return Ok(Value::None);
        }
        let mut values: Vec<Value> = Vec::new();
        for arg in self.vars.replace_args(cells).map_err(Failure::fail)? {
            match arg {
                Arg::Positional(value) => values.push(value),
                Arg::Named(key, value) => {
                    values.push(Value::Str(format!("{key}={}", value.to_robot_string())))
                }
            }
        }
        Ok(match values.len() {
            0 => Value::None,
            1 => values.remove(0),
            _ => Value::List(values),
        })
    }

    // ----- Bodies and control structures -------------------------------------------------------

    /// Runs a body; `templated` is true in a templated test, where every row runs.
    fn run_body(&mut self, steps: &[Step], frame: &Frame, templated: bool) -> Result<(), Stop> {
        let mut failures = Vec::new();
        let mut ran = 0;
        for step in steps {
            ran += 1;
            match self.run_step(step, frame, templated) {
                Ok(()) => {}
                Err(Stop::Return(value)) => {
                    if let Some(failure) = combine(failures) {
                        return Err(Stop::Failed(failure));
                    }
                    return Err(Stop::Return(value));
                }
                Err(Stop::Failed(failure)) => {
                    let stop_now = !self.can_continue(&failure, templated);
                    failures.push(failure);
                    if stop_now {
                        break;
                    }
                }
            }
        }
        // Robot's BodyRunner._handle_skip_with_templates: skipped rows do not fail a
        // templated test, unless every row skipped.
        if templated && ran >= 2 && failures.iter().any(|f| f.kind == FailureKind::Skip) {
            if failures.len() == ran && failures.iter().all(|f| f.kind == FailureKind::Skip) {
                return Err(Stop::Failed(Failure {
                    message: "All iterations skipped.".into(),
                    kind: FailureKind::Skip,
                }));
            }
            failures.retain(|f| f.kind != FailureKind::Skip);
        }
        match combine(failures) {
            Some(failure) => Err(Stop::Failed(failure)),
            None => Ok(()),
        }
    }

    fn run_step(
        &mut self,
        step: &Step,
        frame: &Frame,
        continue_on_failure: bool,
    ) -> Result<(), Stop> {
        match step {
            Step::Call(call) => {
                self.call(
                    &call.name,
                    CallArgs::Raw(&call.args),
                    &call.assign,
                    None,
                    frame,
                )?;
                Ok(())
            }
            Step::Row { args, .. } => {
                let template = self
                    .vars
                    .get("__template__")
                    .map(|value| value.to_robot_string())
                    .ok_or_else(|| {
                        Stop::Failed(Failure::syntax("Template row outside a templated test"))
                    })?;
                let (name, args) = template_call(&template, args);
                self.call(&name, CallArgs::Raw(&args), &[], None, frame)?;
                Ok(())
            }
            Step::For(for_loop) => self.run_for(for_loop, frame, continue_on_failure),
            Step::If { branches, .. } => self.run_if(branches, frame, continue_on_failure),
            Step::Return { values, .. } => {
                let mut timing = Timing::start();
                let value = self.return_value(values)?;
                timing.stop();
                if let Some(body) = self.recording.last_mut() {
                    body.push(Item::Return(ReturnResult {
                        values: values.clone(),
                        status: Status::Pass,
                        timing,
                    }));
                }
                if self.options.dry_run {
                    return Ok(());
                }
                Err(Stop::Return(value))
            }
            Step::Invalid { message, .. } => {
                let mut timing = Timing::start();
                timing.stop();
                if let Some(body) = self.recording.last_mut() {
                    body.push(Item::Error(ErrorResult {
                        message: message.clone(),
                        timing,
                    }));
                }
                Err(Stop::Failed(Failure::syntax(message.clone())))
            }
        }
    }

    fn run_for(
        &mut self,
        for_loop: &ForLoop,
        frame: &Frame,
        continue_on_failure: bool,
    ) -> Result<(), Stop> {
        let mut timing = Timing::start();
        let mut result = ForResult {
            flavor: for_loop.flavor.clone(),
            variables: for_loop.variables.clone(),
            values: for_loop.values.clone(),
            iterations: Vec::new(),
            status: Status::Pass,
            message: String::new(),
            timing: Timing::start(),
        };
        let rounds: Result<Vec<Vec<(String, Value)>>, Failure> = if self.options.dry_run {
            Ok(vec![for_loop
                .variables
                .iter()
                .map(|v| (v.clone(), Value::None))
                .collect()])
        } else {
            self.for_rounds(for_loop)
        };
        let mut outcome = Ok(());
        match rounds {
            Err(failure) => {
                result.status = Status::Fail;
                result.message = failure.message.clone();
                outcome = Err(Stop::Failed(failure));
            }
            Ok(rounds) => {
                let mut failures = Vec::new();
                for round in rounds {
                    let mut iteration_timing = Timing::start();
                    for (variable, value) in &round {
                        if let Some((_, name)) = bare_name(variable) {
                            if !self.options.dry_run {
                                self.vars.set_local(name, value.clone());
                            }
                        }
                    }
                    self.recording.push(Vec::new());
                    let body_result = self.run_body(&for_loop.body, frame, continue_on_failure);
                    let body = self.recording.pop().unwrap_or_default();
                    iteration_timing.stop();
                    let shown: Vec<(String, String)> = round
                        .iter()
                        .map(|(variable, value)| {
                            (
                                variable.clone(),
                                if self.options.dry_run {
                                    String::new()
                                } else {
                                    value.to_robot_string()
                                },
                            )
                        })
                        .collect();
                    let (status, message) = match &body_result {
                        Ok(()) => (Status::Pass, String::new()),
                        Err(Stop::Failed(failure)) => (Status::Fail, failure.message.clone()),
                        Err(Stop::Return(_)) => (Status::Pass, String::new()),
                    };
                    result.iterations.push(Iteration {
                        variables: shown,
                        body,
                        status,
                        message,
                        timing: iteration_timing,
                    });
                    match body_result {
                        Ok(()) => {}
                        Err(Stop::Return(value)) => {
                            outcome = Err(Stop::Return(value));
                            break;
                        }
                        Err(Stop::Failed(failure)) => {
                            let stop_now = !self.can_continue(&failure, continue_on_failure);
                            failures.push(failure);
                            if stop_now {
                                break;
                            }
                        }
                    }
                }
                // Robot's ForInRunner: a templated loop whose iterations all skipped.
                if continue_on_failure
                    && failures.len() > 1
                    && failures.iter().all(|f| f.kind == FailureKind::Skip)
                {
                    failures = vec![Failure {
                        message: "All iterations skipped.".into(),
                        kind: FailureKind::Skip,
                    }];
                }
                if let Some(failure) = combine(failures) {
                    result.status = Status::Fail;
                    result.message = failure.message.clone();
                    outcome = Err(Stop::Failed(failure));
                }
            }
        }
        timing.stop();
        result.timing = timing;
        if let Some(body) = self.recording.last_mut() {
            body.push(Item::For(result));
        }
        outcome
    }

    fn for_rounds(&self, for_loop: &ForLoop) -> Result<Vec<Vec<(String, Value)>>, Failure> {
        let variables = &for_loop.variables;
        if variables.is_empty() {
            return Err(Failure::syntax("FOR loop has no loop variables."));
        }
        let flavor = for_loop
            .flavor
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let args = self
            .vars
            .replace_args(&for_loop.values)
            .map_err(Failure::fail)?;
        let mut values = Vec::new();
        let mut items = Vec::new();
        for arg in args {
            match arg {
                Arg::Positional(value) => values.push(value),
                Arg::Named(key, value) => items.push((key, value)),
            }
        }
        match flavor.as_str() {
            "IN" => {
                if !items.is_empty() {
                    if variables.len() != 2 || !values.is_empty() {
                        return Err(Failure::fail(
                            "FOR loop over a dictionary needs exactly two loop variables.",
                        ));
                    }
                    return Ok(items
                        .into_iter()
                        .map(|(key, value)| {
                            vec![
                                (variables[0].clone(), Value::Str(key)),
                                (variables[1].clone(), value),
                            ]
                        })
                        .collect());
                }
                if values.len() % variables.len() != 0 {
                    return Err(Failure::fail(format!(
                        "Number of FOR loop values should be multiple of its variables. Got {} variables but {} values.",
                        variables.len(),
                        values.len()
                    )));
                }
                Ok(values
                    .chunks(variables.len())
                    .map(|chunk| {
                        variables
                            .iter()
                            .cloned()
                            .zip(chunk.iter().cloned())
                            .collect()
                    })
                    .collect())
            }
            "IN RANGE" => {
                let numbers: Result<Vec<i64>, Failure> = values
                    .iter()
                    .map(|value| {
                        let text = value.to_robot_string();
                        text.trim().parse::<i64>().map_err(|_| {
                            Failure::fail(format!("Invalid FOR IN RANGE argument '{text}'."))
                        })
                    })
                    .collect();
                let numbers = numbers?;
                let (start, end, step) = match numbers.as_slice() {
                    [end] => (0, *end, 1),
                    [start, end] => (*start, *end, 1),
                    [start, end, step] if *step != 0 => (*start, *end, *step),
                    _ => {
                        return Err(Failure::fail(
                            "FOR IN RANGE expects one to three arguments.",
                        ))
                    }
                };
                let mut rounds = Vec::new();
                let mut current = start;
                while (step > 0 && current < end) || (step < 0 && current > end) {
                    rounds.push(vec![(variables[0].clone(), Value::Int(current))]);
                    current += step;
                }
                Ok(rounds)
            }
            other => Err(Failure::syntax(format!(
                "FOR loop flavor '{other}' is not supported by step-robot."
            ))),
        }
    }

    fn run_if(
        &mut self,
        branches: &[crate::model::Branch],
        frame: &Frame,
        continue_on_failure: bool,
    ) -> Result<(), Stop> {
        let mut timing = Timing::start();
        let mut results = Vec::new();
        let mut outcome = Ok(());
        let mut taken = false;
        for branch in branches {
            let mut branch_timing = Timing::start();
            let kind = match branch.kind {
                BranchKind::If => "IF",
                BranchKind::ElseIf => "ELSE IF",
                BranchKind::Else => "ELSE",
            };
            let condition = branch
                .condition
                .as_deref()
                .filter(|condition| !condition.trim().is_empty());
            let run_this = if branch.kind != BranchKind::Else && condition.is_none() {
                // Robot raises a DataError, in a dry run too.
                if outcome.is_ok() {
                    outcome = Err(Stop::Failed(Failure::syntax(format!(
                        "{kind} must have a condition."
                    ))));
                }
                false
            } else if self.options.dry_run {
                true
            } else if taken || outcome.is_err() {
                false
            } else {
                match condition {
                    None => true,
                    Some(condition) => match expr::evaluate(condition, &self.vars) {
                        Ok(value) => value.truthy(),
                        Err(message) => {
                            // Robot raises a DataError: the test stops even when templated.
                            outcome = Err(Stop::Failed(Failure::syntax(format!(
                                "Invalid IF condition: {message}"
                            ))));
                            false
                        }
                    },
                }
            };
            let mut status = Status::NotRun;
            let mut message = String::new();
            self.recording.push(Vec::new());
            if run_this {
                taken = true;
                match self.run_body(&branch.body, frame, continue_on_failure) {
                    Ok(()) => status = Status::Pass,
                    Err(Stop::Failed(failure)) => {
                        status = Status::Fail;
                        message = failure.message.clone();
                        outcome = Err(Stop::Failed(failure));
                    }
                    Err(Stop::Return(value)) => {
                        status = Status::Pass;
                        outcome = Err(Stop::Return(value));
                    }
                }
            }
            let body = self.recording.pop().unwrap_or_default();
            branch_timing.stop();
            results.push(BranchResult {
                kind,
                condition: branch.condition.clone(),
                body,
                status,
                message,
                timing: branch_timing,
            });
        }
        timing.stop();
        let (status, message) = match &outcome {
            Err(Stop::Failed(failure)) => (Status::Fail, failure.message.clone()),
            _ => (Status::Pass, String::new()),
        };
        if let Some(body) = self.recording.last_mut() {
            body.push(Item::If(IfResult {
                branches: results,
                status,
                message,
                timing,
            }));
        }
        outcome
    }

    fn fixture(
        &mut self,
        fixture: &Fixture,
        kind: &'static str,
        frame: &Frame,
    ) -> (Option<KeywordResult>, Option<Failure>) {
        let Some(call) = fixture.call() else {
            return (None, None);
        };
        let call = call.clone();
        self.recording.push(Vec::new());
        let result = self.call(
            &call.name,
            CallArgs::Raw(&call.args),
            &[],
            Some(kind),
            frame,
        );
        let mut body = self.recording.pop().unwrap_or_default();
        let record = body.pop().and_then(|item| match item {
            Item::Keyword(keyword) => Some(keyword),
            _ => None,
        });
        (record, result.err())
    }

    // ----- Suites and tests --------------------------------------------------------------------

    /// Runs the tree and returns its result.
    pub fn run(&mut self, root: &mut SuiteNode) -> SuiteResult {
        let metadata = self.options.metadata.clone();
        let mut result = self.run_suite(root, "s1", "", None);
        for (name, value) in metadata {
            result.metadata.push((name, value));
        }
        self.close_instances("");
        for listener in &mut self.listeners {
            listener.close();
        }
        result
    }

    fn suite_frame(&self, namespace: Rc<Namespace>, file: &Path) -> Frame {
        Frame {
            namespace,
            file: file.to_path_buf(),
        }
    }

    fn run_suite(
        &mut self,
        node: &mut SuiteNode,
        id: &str,
        parent_long: &str,
        parent_failure: Option<String>,
    ) -> SuiteResult {
        let mut timing = Timing::start();
        let long = if parent_long.is_empty() {
            node.name.clone()
        } else {
            format!("{parent_long}.{}", node.name)
        };
        let mut result = SuiteResult {
            id: id.to_string(),
            name: node.name.clone(),
            source: node
                .source
                .as_ref()
                .map(|path| path.to_string_lossy().to_string()),
            setup: None,
            suites: Vec::new(),
            tests: Vec::new(),
            teardown: None,
            doc: node
                .file
                .as_ref()
                .and_then(|file| file.settings.documentation.clone()),
            metadata: node
                .file
                .as_ref()
                .map(|file| file.settings.metadata.clone())
                .unwrap_or_default(),
            status: Status::Pass,
            message: String::new(),
            timing: Timing::start(),
        };
        self.suite_ids.push(id.to_string());
        let mut scope = self.vars.suites.last().cloned().unwrap_or_default();
        scope.set("SUITE NAME", Value::str(long.clone()));
        scope.set(
            "SUITE SOURCE",
            Value::str(
                node.source
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default(),
            ),
        );
        scope.set(
            "SUITE DOCUMENTATION",
            Value::str(result.doc.clone().unwrap_or_default()),
        );
        self.vars.suites.push(scope);
        let _ = writeln!(std::io::stdout(), "{long}");
        // After a fatal error or a graceful stop, a suite that has not started yet runs
        // neither its setup nor its teardown, and its tests are failed without running.
        let started = self.fatal.is_none();

        let mut namespace = None;
        let mut suite_messages = Vec::new();
        if let Some(file) = node.file.clone() {
            let built = Rc::new(self.namespace(file.clone()));
            self.suite_variables(&file, &built);
            // Library listeners may add tests or metadata.
            let mut messages = Vec::new();
            for library in built
                .libraries
                .iter()
                .filter(|l| l.scope != LibraryScope::Test)
            {
                let instance = self.instance(library);
                let mut hook = SuiteStart {
                    tests: &mut node.tests,
                    metadata: &mut result.metadata,
                    variables: &self.vars,
                    messages: &mut messages,
                };
                if let Ok(mut instance) = instance.try_borrow_mut() {
                    instance.start_suite(&mut hook);
                };
            }
            suite_messages = messages;
            namespace = Some(built);
        }

        let mut failure = parent_failure.clone();
        // What library `start_suite` hooks logged: the console shows it, warnings and
        // errors go to the run's errors, and an error fails the suite before its setup.
        let mut start_error = None;
        for message in &suite_messages {
            match message.level {
                "WARN" | "ERROR" => self.errors.push(message.clone()),
                _ => {
                    let _ = writeln!(std::io::stdout(), "{}", message.text);
                }
            }
            if message.level == "ERROR" && start_error.is_none() {
                start_error = Some(message.text.clone());
            }
        }
        let mut teardown_allowed = started;
        if let Some(text) = start_error {
            if failure.is_none() && started {
                result.message = format!("Suite setup failed:\n{text}");
                failure = Some(format!("Parent suite setup failed:\n{text}"));
                teardown_allowed = false;
            }
        }
        let has_tests = !node.tests.is_empty();
        if has_tests && parent_failure.is_none() && self.fatal.is_none() {
            let mut stop = None;
            for listener in &mut self.listeners {
                if let Some(message) = listener.start_suite(&long) {
                    stop = Some(message);
                    break;
                }
            }
            if let Some(message) = stop {
                self.error(message.clone());
                result.message = format!("Suite setup failed:\n{message}");
                failure = Some(format!("Parent suite setup failed:\n{message}"));
                self.fatal = Some(message);
            }
        }
        if failure.is_none() && started {
            if let (Some(namespace), Some(file)) = (&namespace, &node.file) {
                let frame = self.suite_frame(namespace.clone(), &file.path);
                let (mut setup, setup_failure) =
                    self.fixture(&file.settings.suite_setup, "SETUP", &frame);
                if let Some(setup) = setup.as_mut() {
                    let logged = suite_messages
                        .iter()
                        .filter(|message| message.level == "INFO")
                        .cloned()
                        .map(Item::Message);
                    setup.body.splice(0..0, logged);
                }
                result.setup = setup;
                if let Some(setup_failure) = setup_failure {
                    result.message = format!("Suite setup failed:\n{}", setup_failure.message);
                    failure = Some(format!(
                        "Parent suite setup failed:\n{}",
                        setup_failure.message
                    ));
                    if setup_failure.kind == FailureKind::Fatal {
                        self.fatal = Some(setup_failure.message);
                    }
                }
            }
        }

        for (index, child) in node.children.iter_mut().enumerate() {
            let child_id = format!("{id}-s{}", index + 1);
            let child_result = self.run_suite(child, &child_id, &long, failure.clone());
            result.suites.push(child_result);
        }
        if let Some(namespace) = &namespace {
            let tests = node.tests.clone();
            let file = node.file.clone();
            for (index, test) in tests.iter().enumerate() {
                let test_id = format!("{id}-t{}", index + 1);
                let frame = self.suite_frame(
                    namespace.clone(),
                    &file.as_ref().map(|f| f.path.clone()).unwrap_or_default(),
                );
                let test_result = self.run_test(test, &test_id, failure.as_deref(), &frame);
                for listener in &mut self.listeners {
                    listener.end_test(&long, result.source.as_deref(), &test_result);
                }
                result.tests.push(test_result);
            }
        }

        if parent_failure.is_none() && teardown_allowed {
            if let (Some(namespace), Some(file)) = (&namespace, &node.file) {
                let frame = self.suite_frame(namespace.clone(), &file.path);
                let (teardown, teardown_failure) =
                    self.fixture(&file.settings.suite_teardown, "TEARDOWN", &frame);
                result.teardown = teardown;
                if let Some(teardown_failure) = teardown_failure {
                    let text = teardown_failure.message;
                    result.message = if result.message.is_empty() {
                        format!("Suite teardown failed:\n{text}")
                    } else {
                        format!("{}\n\nAlso suite teardown failed:\n{text}", result.message)
                    };
                    // Tests keep their own status in output.xml; readers apply the
                    // suite teardown failure, as Robot's SuiteTeardownFailureHandler does.
                }
            }
        }

        self.close_instances(id);
        if has_tests {
            for listener in &mut self.listeners {
                listener.end_suite(&long);
            }
        }
        self.vars.suites.pop();
        self.suite_ids.pop();
        let counts = result.counts();
        result.status = if counts.fail > 0 || !result.message.is_empty() {
            Status::Fail
        } else if counts.pass == 0 && counts.skip > 0 {
            Status::Skip
        } else {
            Status::Pass
        };
        timing.stop();
        result.timing = timing;
        result
    }

    fn suite_variables(&mut self, file: &File, namespace: &Namespace) {
        let mut definitions: Vec<crate::model::VariableDef> = file.variables.clone();
        for resource in &namespace.resources {
            definitions.extend(resource.file.variables.iter().cloned());
        }
        for definition in definitions {
            let Some((decoration, name)) = bare_name(&definition.name) else {
                self.error(format!(
                    "{}:{}: invalid variable name '{}'",
                    file.path.display(),
                    definition.line,
                    definition.name
                ));
                continue;
            };
            // Command-line variables win over the data, and the first definition wins.
            if self.vars.global.contains(name)
                || self
                    .vars
                    .suites
                    .last()
                    .is_some_and(|scope| scope.contains(name) && !is_builtin_suite_variable(name))
            {
                continue;
            }
            let value = match decoration {
                '@' => self.vars.replace_args(&definition.values).map(|args| {
                    Value::List(
                        args.into_iter()
                            .map(|arg| match arg {
                                Arg::Positional(value) => value,
                                Arg::Named(key, value) => {
                                    Value::Str(format!("{key}={}", value.to_robot_string()))
                                }
                            })
                            .collect(),
                    )
                }),
                '&' => self.dict_value(&definition.values),
                _ => {
                    if definition.values.len() == 1 {
                        self.vars.replace_scalar(&definition.values[0])
                    } else {
                        definition
                            .values
                            .iter()
                            .map(|cell| self.vars.replace_string(cell))
                            .collect::<Result<Vec<_>, _>>()
                            .map(|parts| Value::Str(parts.join(" ")))
                    }
                }
            };
            match value {
                Ok(value) => {
                    if let Some(scope) = self.vars.suites.last_mut() {
                        scope.set(name, value);
                    }
                }
                Err(message) => self.error(format!(
                    "Error in file '{}' on line {}: Setting variable '{}' failed: {message}",
                    file.path.display(),
                    definition.line,
                    definition.name
                )),
            }
        }
    }

    fn dict_value(&self, cells: &[String]) -> Result<Value, String> {
        let mut dict = IndexMap::new();
        for cell in cells {
            if crate::vars::is_collection_reference(cell) && cell.starts_with('&') {
                if let Value::Dict(items) = self.vars.replace_scalar(cell)? {
                    dict.extend(items);
                }
                continue;
            }
            let mut search = 0;
            let mut split = None;
            while let Some(found) = cell.get(search..).and_then(|tail| tail.find('=')) {
                let index = search + found;
                if !crate::names::is_escaped(cell, index) {
                    split = Some(index);
                    break;
                }
                search = index + 1;
            }
            let Some(index) = split else {
                return Err(format!("Invalid dictionary variable item '{cell}'. Items must use 'name=value' syntax or be dictionary variables themselves."));
            };
            let key = self.vars.replace_string(&cell[..index])?;
            let value = self.vars.replace_scalar(&cell[index + 1..])?;
            dict.insert(key, value);
        }
        Ok(Value::Dict(dict))
    }

    fn run_test(
        &mut self,
        test: &TestCase,
        id: &str,
        parent_failure: Option<&str>,
        frame: &Frame,
    ) -> TestResult {
        let timing = Timing::start();
        let mut result = TestResult {
            id: id.to_string(),
            name: test.name.clone(),
            line: test.line,
            setup: None,
            body: Vec::new(),
            teardown: None,
            doc: test.doc.clone(),
            tags: test.tags.clone(),
            timeout: test.timeout.clone(),
            status: Status::Pass,
            message: String::new(),
            timing: Timing::start(),
        };
        let finish =
            |mut result: TestResult, mut timing: Timing, status: Status, message: String| {
                result.status = status;
                result.message = message;
                timing.stop();
                result.timing = timing;
                result
            };
        if self.fatal.is_some() {
            let result = finish(
                result,
                timing,
                Status::Fail,
                "Test execution stopped due to a fatal error.".into(),
            );
            self.console_test(&result);
            return result;
        }
        if let Some(parent) = parent_failure {
            let result = finish(result, timing, Status::Fail, parent.to_string());
            self.console_test(&result);
            return result;
        }

        let mut test_scope = Scope::default();
        test_scope.set("TEST NAME", Value::str(test.name.clone()));
        test_scope.set(
            "TEST TAGS",
            Value::List(test.tags.iter().cloned().map(Value::Str).collect()),
        );
        test_scope.set(
            "TEST DOCUMENTATION",
            Value::str(test.doc.clone().unwrap_or_default()),
        );
        self.vars.test = Some(test_scope);
        let mut local = Scope::default();
        if let Some(template) = &test.template {
            local.set("__template__", Value::str(template.clone()));
        }
        self.vars.locals.push(local);

        let mut deadline = None;
        let mut failure: Option<Failure> = None;
        if let Some(timeout) = &test.timeout {
            match self
                .vars
                .replace_string(timeout)
                .map_err(Failure::fail)
                .and_then(|t| {
                    // Robot treats an empty value or NONE as no timeout.
                    if t.trim().is_empty() || t.trim().eq_ignore_ascii_case("NONE") {
                        Ok(std::time::Duration::ZERO)
                    } else {
                        parse_time(&t).map_err(Failure::fail)
                    }
                }) {
                Ok(duration) if !duration.is_zero() => {
                    deadline = Some((
                        Instant::now() + duration,
                        format!("Test timeout {} exceeded.", format_time(duration)),
                    ));
                }
                Ok(_) => {}
                Err(error) => {
                    failure = Some(Failure::syntax(format!(
                        "Setting test timeout failed: {}",
                        error.message
                    )))
                }
            }
        }
        self.test = Some(TestState {
            id: id.to_string(),
            deadline,
        });

        // Robot's TestStatus: what failed or skipped where, then one message from it.
        let mut outcome = TestOutcome::default();
        if let Some(early) = failure.take() {
            outcome.record_test(early);
        }
        // Robot fails a test without a body before its setup, in a dry run too, and
        // runs neither its setup nor its teardown.
        let empty = test.body.is_empty();
        if empty && outcome.is_empty() {
            outcome.record_test(Failure::syntax("Test cannot be empty."));
        }
        if outcome.is_empty() {
            let (setup, setup_failure) = self.fixture(&test.setup, "SETUP", frame);
            result.setup = setup;
            if let Some(setup_failure) = setup_failure {
                outcome.record_setup(setup_failure);
            }
        }
        if outcome.is_empty() {
            self.recording.push(Vec::new());
            let templated = test.template.is_some();
            let body = self.run_body(&test.body, frame, templated);
            result.body = self.recording.pop().unwrap_or_default();
            match body {
                Ok(()) => {}
                Err(Stop::Return(_)) => {
                    outcome.record_test(Failure::syntax(RETURN_OUTSIDE_KEYWORD));
                }
                Err(Stop::Failed(body_failure)) => outcome.record_test(body_failure),
            }
        }

        if let Some(scope) = self.vars.test.as_mut() {
            scope.set("TEST STATUS", Value::str(outcome.status().as_str()));
            scope.set("TEST MESSAGE", Value::str(outcome.message()));
        }
        if test.teardown.call().is_some() && !empty {
            // A timeout does not stop the teardown.
            if let Some(state) = self.test.as_mut() {
                state.deadline = None;
            }
            let (teardown, teardown_failure) = self.fixture(&test.teardown, "TEARDOWN", frame);
            result.teardown = teardown;
            if let Some(teardown_failure) = teardown_failure {
                outcome.record_teardown(teardown_failure);
            }
        }
        let status = outcome.status();
        let message = outcome.message();
        let failure = outcome.fatal;

        // Library listeners see the finished test: its final status, as Robot's
        // `end_test(data, result)` does, and no test timeout.
        if let Some(scope) = self.vars.test.as_mut() {
            scope.set("TEST STATUS", Value::str(status.as_str()));
            scope.set("TEST MESSAGE", Value::str(message.clone()));
        }
        if let Some(state) = self.test.as_mut() {
            state.deadline = None;
        }
        let libraries: Vec<Rc<LibraryDef>> = frame.namespace.libraries.clone();
        for library in libraries {
            let key = (library.name.clone(), self.scope_key(library.scope));
            if let Some(instance) = self.instances.get(&key).cloned() {
                if let Ok(mut instance) = instance.try_borrow_mut() {
                    let mut ctx = Ctx {
                        runner: self,
                        frame: frame.clone(),
                        library: Some(library.clone()),
                    };
                    instance.end_test(&mut ctx);
                }
            }
        }

        self.close_instances(id);
        self.vars.locals.pop();
        self.vars.test = None;
        self.test = None;
        if failure {
            self.fatal = Some(message.clone());
        }
        let result = finish(result, timing, status, message);
        self.console_test(&result);
        result
    }

    fn console_test(&self, result: &TestResult) {
        if !self.options.verbose_console {
            return;
        }
        let mut stdout = std::io::stdout();
        let name: String = result.name.chars().take(70).collect();
        let _ = writeln!(stdout, "{name:<70} | {} |", result.status.as_str());
        if result.status == Status::Fail && !result.message.is_empty() {
            let _ = writeln!(
                stdout,
                "{}",
                result
                    .message
                    .lines()
                    .take(6)
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
    }

    /// Dry-runs a nested call recorded as a child of the running keyword.
    pub(crate) fn dry_run_nested(&mut self, name: &str, args: &[String], frame: &Frame) {
        let _ = self.call(name, CallArgs::Raw(args), &[], None, frame);
    }
}

fn is_builtin_suite_variable(name: &str) -> bool {
    matches!(
        normalize(name).as_str(),
        "suitename" | "suitesource" | "suitedocumentation"
    )
}

/// The first line of documentation, as Robot shows it for a keyword.
fn short_doc(doc: &str) -> String {
    doc.split("\n\n")
        .next()
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A template call for a data row: embedded templates take row values in place of their arguments.
fn template_call(template: &str, row: &[String]) -> (String, Vec<String>) {
    match Embedded::parse(template).ok().flatten() {
        Some(embedded) if !row.is_empty() => {
            let mut name = template.to_string();
            let mut rest = row.iter();
            for argument in &embedded.names {
                let Some(value) = rest.next() else { break };
                let needle_start = name.find(&format!("${{{argument}"));
                if let Some(start) = needle_start {
                    if let Some(end) = crate::names::matching_brace(&name, start + 1) {
                        name.replace_range(start..=end, value);
                    }
                }
            }
            (name, rest.cloned().collect())
        }
        _ => (template.to_string(), row.to_vec()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::library::{KeywordDef, Library, LibraryDef, Scope as LibraryScope};

    /// What a hook saw: the test id, the test status and the suite file's name.
    type Seen = (Option<String>, Option<String>, String);

    thread_local! {
        static SEEN: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
    }

    #[derive(Default)]
    struct Probe;

    impl Library for Probe {
        fn as_any(&mut self) -> &mut dyn std::any::Any {
            self
        }

        fn end_test(&mut self, ctx: &mut Ctx<'_>) {
            let seen = (
                ctx.test_id(),
                ctx.test_status(),
                ctx.suite_source()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            SEEN.with(|all| all.borrow_mut().push(seen));
        }
    }

    #[test]
    fn library_hooks_see_the_test_id_its_suite_file_and_the_final_status() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let suite = directory.path().join("probe.robot");
        std::fs::write(
            &suite,
            "*** Settings ***\nLibrary    Probe\n\n*** Test Cases ***\nPasses\n    Touch Probe\n\n\
             Fails in its teardown\n    Touch Probe\n    [Teardown]    Fail    teardown\n",
        )
        .expect("suite");
        let probe = LibraryDef {
            name: "Probe".into(),
            scope: LibraryScope::Test,
            create: || Box::new(Probe),
            keywords: vec![KeywordDef::native("Touch Probe", &[], |ctx, _| {
                ctx.on::<Probe>(|_, _| Ok(Value::None))
            })],
        };
        let registry = Rc::new(Registry::standard(vec![probe]));
        let mut errors = crate::suite::BuildErrors::default();
        let mut root = crate::suite::build(std::slice::from_ref(&suite), None, &mut errors)
            .expect("suite builds");
        let mut runner = Runner::new(
            registry,
            RunOptions {
                dry_run: false,
                variables: Vec::new(),
                metadata: Vec::new(),
                output_dir: directory.path().to_path_buf(),
                output_file: None,
                require_ported: false,
                verbose_console: false,
            },
        );
        runner.run(&mut root);
        let seen = SEEN.with(|all| all.borrow().clone());
        assert_eq!(
            seen,
            [
                (
                    Some("s1-t1".into()),
                    Some("PASS".into()),
                    "probe.robot".into()
                ),
                (
                    Some("s1-t2".into()),
                    Some("FAIL".into()),
                    "probe.robot".into()
                ),
            ]
        );
    }

    /// A run of `.robot` files written under one directory, the top suite.
    pub(crate) struct Run {
        pub result: SuiteResult,
        pub errors: Vec<Message>,
    }

    impl Run {
        /// Every test in report order.
        pub fn tests(&self) -> Vec<TestResult> {
            let mut tests = Vec::new();
            self.result
                .visit_tests(&mut |test| tests.push(test.clone()));
            tests
        }

        /// The test of that name.
        #[allow(clippy::panic)]
        pub fn test(&self, name: &str) -> TestResult {
            self.tests()
                .into_iter()
                .find(|test| test.name == name)
                .unwrap_or_else(|| panic!("no test '{name}'"))
        }
    }

    fn block(_ctx: &mut Ctx<'_>, args: &crate::library::Args) -> KwResult {
        let millis: u64 = args.string("ms")?.parse().map_err(|_| "not a number")?;
        // A blocking keyword that never looks at the timeout.
        std::thread::sleep(Duration::from_millis(millis));
        Ok(Value::None)
    }

    fn block_then_stop(ctx: &mut Ctx<'_>, args: &crate::library::Args) -> KwResult {
        block(ctx, args)?;
        Err(Failure::fatal("stopped after the block"))
    }

    fn block_then_skip(ctx: &mut Ctx<'_>, args: &crate::library::Args) -> KwResult {
        block(ctx, args)?;
        Err(Failure {
            message: "skipped after the block".into(),
            kind: FailureKind::Skip,
        })
    }

    fn request_stop(ctx: &mut Ctx<'_>, _args: &crate::library::Args) -> KwResult {
        ctx.runner.stop.store(true, Ordering::Relaxed);
        Ok(Value::None)
    }

    /// Logs from its `start_suite` hook: an error when the suite sets `${HOOK ERROR}`.
    #[derive(Default)]
    struct Hooked;

    impl Library for Hooked {
        fn as_any(&mut self) -> &mut dyn std::any::Any {
            self
        }

        fn start_suite(&mut self, suite: &mut SuiteStart<'_>) {
            match suite.variable("HOOK ERROR") {
                Some(error) => suite.error(error.to_robot_string()),
                None => suite.info("hooked"),
            }
            suite.warn("a warning from the hook");
        }
    }

    fn steps() -> Vec<LibraryDef> {
        vec![
            LibraryDef {
                name: "Steps".into(),
                scope: LibraryScope::Global,
                create: crate::library::no_state,
                keywords: vec![
                    KeywordDef::native("Block", &["ms"], block),
                    KeywordDef::native("Request Stop", &[], request_stop),
                    KeywordDef::native("Block Then Stop", &["ms"], block_then_stop),
                    KeywordDef::native("Block Then Skip", &["ms"], block_then_skip),
                ],
            },
            LibraryDef {
                name: "Hooked".into(),
                scope: LibraryScope::Suite,
                create: || Box::new(Hooked),
                keywords: Vec::new(),
            },
        ]
    }

    /// Runs `files` (`name.robot` and its text) from one directory with BuiltIn,
    /// `Steps` and `Hooked`; the stop flag is the run's own.
    #[allow(clippy::expect_used)]
    pub(crate) fn run_files(files: &[(&str, &str)], dry_run: bool) -> Run {
        let directory = tempfile::tempdir().expect("temporary directory");
        let mut paths = Vec::new();
        for (name, text) in files {
            let path = directory.path().join(name);
            std::fs::write(&path, text).expect("suite file");
            paths.push(path);
        }
        let target = if paths.len() == 1 {
            paths.remove(0)
        } else {
            directory.path().to_path_buf()
        };
        let registry = Rc::new(Registry::standard(steps()));
        let mut build_errors = crate::suite::BuildErrors::default();
        let mut root = crate::suite::build(&[target], None, &mut build_errors).expect("builds");
        let mut runner = Runner::new(
            registry,
            RunOptions {
                dry_run,
                output_dir: directory.path().to_path_buf(),
                ..RunOptions::default()
            },
        );
        runner.stop = Arc::new(AtomicBool::new(false));
        let result = runner.run(&mut root);
        Run {
            result,
            errors: runner.errors().to_vec(),
        }
    }

    fn statuses(run: &Run) -> Vec<(String, Status, String)> {
        run.tests()
            .into_iter()
            .map(|test| (test.name, test.status, test.message))
            .collect()
    }

    #[test]
    fn a_test_without_a_body_fails_as_empty_without_its_setup_or_teardown() {
        let suite = "*** Test Cases ***\nName Only\nOnly Tags\n    [Tags]    x\n\
                     Commented Out\n    # Log    x\nNo Rows\n    [Template]    Log\n\
                     Only Fixtures\n    [Setup]    Fail    setup ran\n    [Teardown]    Fail    teardown ran\n\
                     Has A Step\n    No Operation\n";
        for dry_run in [false, true] {
            let run = run_files(&[("empty.robot", suite)], dry_run);
            let empty = (Status::Fail, "Test cannot be empty.".to_string());
            for name in [
                "Name Only",
                "Only Tags",
                "Commented Out",
                "No Rows",
                "Only Fixtures",
            ] {
                let test = run.test(name);
                assert_eq!(
                    (test.status, test.message),
                    empty,
                    "{name}, dry run {dry_run}"
                );
            }
            let fixtures = run.test("Only Fixtures");
            assert!(fixtures.setup.is_none() && fixtures.teardown.is_none());
            assert_eq!(run.test("Has A Step").status, Status::Pass);
        }
    }

    #[test]
    fn a_return_in_a_test_fails_it_and_stops_its_steps() {
        let suite = "*** Test Cases ***\nReturns\n    Log    before\n    RETURN\n    Fail    not reached\n\
                     Returns In An If\n    IF    True\n        RETURN    value\n    END\n    Fail    not reached\n\
                     A Keyword Returns\n    ${value}=    Give\n    Should Be Equal    ${value}    given\n\n\
                     *** Keywords ***\nGive\n    RETURN    given\n    Fail    not reached\n";
        for dry_run in [false, true] {
            let run = run_files(&[("return.robot", suite)], dry_run);
            for name in ["Returns", "Returns In An If"] {
                let test = run.test(name);
                assert_eq!(
                    (test.status, test.message.as_str()),
                    (Status::Fail, RETURN_OUTSIDE_KEYWORD),
                    "{name}, dry run {dry_run}"
                );
            }
            assert_eq!(run.test("A Keyword Returns").status, Status::Pass);
        }
    }

    #[test]
    fn a_graceful_stop_runs_the_running_teardowns_and_starts_nothing_more() {
        let first = "*** Settings ***\nLibrary    Steps\nSuite Setup    Log    first setup\n\
                     Suite Teardown    Log    first teardown\n\n*** Test Cases ***\n\
                     Stopped\n    Request Stop\n    Log    not reached\n    [Teardown]    Log    teardown ran\n\
                     Not Started\n    [Setup]    Log    setup\n    Log    body\n    [Teardown]    Log    teardown\n";
        let second = "*** Settings ***\nSuite Setup    Log    second setup\n\
                      Suite Teardown    Log    second teardown\n\n*** Test Cases ***\nLater\n    Log    body\n";
        let run = run_files(
            &[("a_first.robot", first), ("b_second.robot", second)],
            false,
        );
        let stopped = "Test execution stopped due to a fatal error.".to_string();
        assert_eq!(
            statuses(&run),
            [
                (
                    "Stopped".into(),
                    Status::Fail,
                    "Execution terminated by signal".into()
                ),
                ("Not Started".into(), Status::Fail, stopped.clone()),
                ("Later".into(), Status::Fail, stopped),
            ]
        );
        let running = run.test("Stopped");
        assert_eq!(
            running.teardown.map(|teardown| teardown.status),
            Some(Status::Pass),
            "the running test's teardown runs"
        );
        let not_started = run.test("Not Started");
        assert!(not_started.setup.is_none() && not_started.teardown.is_none());
        let first = &run.result.suites[0];
        assert_eq!(first.setup.as_ref().map(|k| k.status), Some(Status::Pass));
        assert_eq!(
            first.teardown.as_ref().map(|k| k.status),
            Some(Status::Pass),
            "the running suite's teardown runs"
        );
        let second = &run.result.suites[1];
        assert!(
            second.setup.is_none() && second.teardown.is_none(),
            "a suite that had not started runs neither its setup nor its teardown"
        );
    }

    #[test]
    fn a_skip_is_not_ignored_by_the_keywords_that_ignore_errors() {
        let suite = "*** Test Cases ***\nIgnore Error\n    Run Keyword And Ignore Error    Skip    first\n    Fail    not reached\n\
                     Return Status\n    Run Keyword And Return Status    Skip    second\n    Fail    not reached\n\
                     Failure Ignored\n    ${status}    ${message}=    Run Keyword And Ignore Error    Fail    ignored\n\
                     \x20   Should Be Equal    ${status}    FAIL\n";
        let run = run_files(&[("skip.robot", suite)], false);
        assert_eq!(
            statuses(&run),
            [
                ("Ignore Error".into(), Status::Skip, "first".into()),
                ("Return Status".into(), Status::Skip, "second".into()),
                ("Failure Ignored".into(), Status::Pass, String::new()),
            ]
        );
    }

    #[test]
    fn a_keyword_that_returns_after_the_timeout_fails_the_test() {
        let suite = "*** Settings ***\nLibrary    Steps\n\n*** Test Cases ***\n\
                     Test Timeout\n    [Timeout]    0.1 s\n    Block    300\n\
                     Keyword Timeout\n    Slow\n\
                     In Time\n    [Timeout]    10 s\n    Block    1\n\n\
                     *** Keywords ***\nSlow\n    [Timeout]    0.1 s\n    Block    300\n";
        let run = run_files(&[("timeout.robot", suite)], false);
        assert_eq!(
            statuses(&run),
            [
                (
                    "Test Timeout".into(),
                    Status::Fail,
                    "Test timeout 100 milliseconds exceeded.".into()
                ),
                (
                    "Keyword Timeout".into(),
                    Status::Fail,
                    "Keyword timeout 100 milliseconds exceeded.".into()
                ),
                ("In Time".into(), Status::Pass, String::new()),
            ]
        );
    }

    #[test]
    fn a_fatal_error_or_a_skip_after_the_timeout_keeps_its_kind() {
        let suite = "*** Settings ***\nLibrary    Steps\n\n*** Test Cases ***\n\
                     Skipped Late\n    [Timeout]    0.1 s\n    Block Then Skip    300\n\
                     Stopped Late\n    [Timeout]    0.1 s\n    Block Then Stop    300\n\
                     Not Started\n    Log    body\n";
        let run = run_files(&[("late.robot", suite)], false);
        assert_eq!(
            statuses(&run),
            [
                (
                    "Skipped Late".into(),
                    Status::Skip,
                    "skipped after the block".into()
                ),
                (
                    "Stopped Late".into(),
                    Status::Fail,
                    "stopped after the block".into()
                ),
                (
                    "Not Started".into(),
                    Status::Fail,
                    "Test execution stopped due to a fatal error.".into()
                ),
            ]
        );
    }

    #[test]
    fn start_suite_messages_are_logged_and_an_error_fails_the_suite() {
        let failing = "*** Settings ***\nLibrary    Hooked\nSuite Setup    Log    setup\n\
                       Suite Teardown    Log    teardown\n\n*** Variables ***\n${HOOK ERROR}    invalid seed\n\n\
                       *** Test Cases ***\nCase\n    No Operation\n";
        let passing = "*** Settings ***\nLibrary    Hooked\nSuite Setup    Log    setup\n\n\
                       *** Test Cases ***\nOther Case\n    No Operation\n";
        let run = run_files(
            &[("a_failing.robot", failing), ("b_passing.robot", passing)],
            false,
        );
        let failed = &run.result.suites[0];
        assert_eq!(failed.message, "Suite setup failed:\ninvalid seed");
        assert!(failed.setup.is_none() && failed.teardown.is_none());
        assert_eq!(
            statuses(&run),
            [
                (
                    "Case".into(),
                    Status::Fail,
                    "Parent suite setup failed:\ninvalid seed".into()
                ),
                ("Other Case".into(), Status::Pass, String::new()),
            ]
        );
        let logged: Vec<(&str, &str)> = run
            .errors
            .iter()
            .map(|message| (message.level, message.text.as_str()))
            .collect();
        assert_eq!(
            logged,
            [
                ("ERROR", "invalid seed"),
                ("WARN", "a warning from the hook"),
                ("WARN", "a warning from the hook"),
            ]
        );
        let setup = run.result.suites[1].setup.as_ref().expect("the setup ran");
        assert!(
            matches!(&setup.body[0], Item::Message(m) if m.level == "INFO" && m.text == "hooked"),
            "the hook's info is in the suite setup: {:?}",
            setup.body
        );
    }

    #[test]
    fn a_keyword_setup_runs_before_its_body_and_a_failing_one_skips_the_body() {
        let suite = "*** Test Cases ***\nReady\n    With Setup\n\
                     Setup Fails\n    Failing Setup\n\
                     After\n    No Operation\n\n\
                     *** Keywords ***\nWith Setup\n    [Setup]    Set Test Variable    \\${ready}    yes\n\
                     \x20   Should Be Equal    ${ready}    yes\n\
                     Failing Setup\n    [Setup]    Fail    setup failed\n    Fatal Error    the body ran\n\
                     \x20   [Teardown]    Log    teardown\n";
        let run = run_files(&[("setup.robot", suite)], false);
        assert_eq!(
            statuses(&run),
            [
                ("Ready".into(), Status::Pass, String::new()),
                ("Setup Fails".into(), Status::Fail, "setup failed".into()),
                ("After".into(), Status::Pass, String::new()),
            ]
        );
        let Item::Keyword(keyword) = &run.test("Setup Fails").body[0] else {
            panic!("a keyword")
        };
        let kinds: Vec<Option<&str>> = keyword
            .body
            .iter()
            .filter_map(|item| match item {
                Item::Keyword(child) => Some(child.kind),
                _ => None,
            })
            .collect();
        assert_eq!(kinds, [Some("SETUP"), Some("TEARDOWN")]);
        let dry = run_files(&[("setup.robot", suite)], true);
        assert!(dry.tests().iter().all(|test| test.status == Status::Pass));
    }

    #[test]
    fn argument_defaults_bind_the_text_robot_data_gives() {
        let suite = "*** Test Cases ***\nDefaults\n    Defaults\n\
                     Given\n    Given    ${7}\n\n\
                     *** Keywords ***\nDefaults\n    [Arguments]    ${flag}=False    ${count}=5    ${empty}=${EMPTY}\n\
                     \x20   Should Be Equal    ${flag}    False\n\
                     \x20   Should Be Equal    ${count}    5\n\
                     \x20   Should Be Equal    ${empty}    ${EMPTY}\n\
                     Given\n    [Arguments]    ${count}=5\n    Should Be Equal    ${count}    ${7}\n";
        let run = run_files(&[("defaults.robot", suite)], false);
        assert_eq!(
            statuses(&run),
            [
                ("Defaults".into(), Status::Pass, String::new()),
                ("Given".into(), Status::Pass, String::new()),
            ]
        );
    }

    #[test]
    fn a_failing_keyword_teardown_keeps_a_fatal_body_failure_fatal() {
        let suite = "*** Test Cases ***\nFatal\n    Fatal Body\nNext\n    No Operation\n\n\
                     *** Keywords ***\nFatal Body\n    Fatal Error    boom\n    [Teardown]    Fail    teardown failed\n";
        let run = run_files(&[("fatal.robot", suite)], false);
        assert_eq!(
            statuses(&run),
            [
                (
                    "Fatal".into(),
                    Status::Fail,
                    "boom\n\nAlso keyword teardown failed:\nteardown failed".into()
                ),
                (
                    "Next".into(),
                    Status::Fail,
                    "Test execution stopped due to a fatal error.".into()
                ),
            ]
        );
    }

    #[test]
    fn an_if_without_a_condition_is_a_syntax_error() {
        let suite = "*** Test Cases ***\nNo Condition\n    IF\n        Log    x\n    END\n    Log    not reached\n\
                     No Else If Condition\n    IF    False\n        Log    x\n    ELSE IF\n        Log    y\n    END\n\
                     With Else\n    IF    False\n        Fail    no\n    ELSE\n        Log    yes\n    END\n";
        for dry_run in [false, true] {
            let run = run_files(&[("if.robot", suite)], dry_run);
            assert_eq!(
                statuses(&run),
                [
                    (
                        "No Condition".into(),
                        Status::Fail,
                        "IF must have a condition.".into()
                    ),
                    (
                        "No Else If Condition".into(),
                        Status::Fail,
                        "ELSE IF must have a condition.".into()
                    ),
                    ("With Else".into(), Status::Pass, String::new()),
                ],
                "dry run {dry_run}"
            );
        }
    }
}
