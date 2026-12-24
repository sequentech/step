// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The interface Rust keyword libraries implement.
//!
//! A library is a [`LibraryDef`]: a name the test data imports, a scope, a
//! constructor and its keywords. Keyword functions receive the running
//! [`Ctx`](crate::exec::Ctx) and their bound [`Args`].

use std::any::Any;
use std::fmt;

use indexmap::IndexMap;

use crate::exec::Ctx;
use crate::names::{normalize, Embedded};
use crate::value::Value;
use crate::vars::Arg;

/// How long a library instance lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// A new instance for every test.
    Test,
    /// One instance per suite that imports the library.
    Suite,
    /// One instance for the whole run.
    Global,
}

impl Scope {
    /// The scope's name as libdoc writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Test => "TEST",
            Scope::Suite => "SUITE",
            Scope::Global => "GLOBAL",
        }
    }
}

/// Why a keyword did not pass.
#[derive(Clone, Debug)]
pub struct Failure {
    /// The message shown in the report.
    pub message: String,
    /// What kind of failure it is.
    pub kind: FailureKind,
}

/// The kind of a [`Failure`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// An ordinary failure.
    Fail,
    /// A test or keyword timeout expired; cannot be ignored.
    Timeout,
    /// Stops the whole run, like `Fatal Error`.
    Fatal,
    /// Marks the test skipped.
    Skip,
    /// The test data is invalid: an unknown keyword or wrong arguments.
    Syntax,
}

impl Failure {
    /// An ordinary failure.
    pub fn fail(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: FailureKind::Fail,
        }
    }

    /// A failure that stops the run.
    pub fn fatal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: FailureKind::Fatal,
        }
    }

    /// A failure caused by invalid test data.
    pub fn syntax(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: FailureKind::Syntax,
        }
    }

    /// Whether `Run Keyword And Ignore Error` may swallow this failure. A skip
    /// is not: in Robot it propagates through the keywords that ignore errors.
    pub fn ignorable(&self) -> bool {
        self.kind == FailureKind::Fail
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Failure::fail(format!("{error:#}"))
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Failure::fail(message)
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Failure::fail(message)
    }
}

/// What a keyword returns.
pub type KwResult = Result<Value, Failure>;

/// A keyword implemented in Rust.
pub type KwFn = fn(&mut Ctx<'_>, &Args) -> KwResult;

/// How a keyword is implemented.
#[derive(Clone)]
pub enum Implementation {
    /// Native Rust.
    Native(KwFn),
    /// Known from the catalogued signature (`pending.json`), not ported.
    Pending,
}

/// A keyword's argument specification, in Robot's notation.
///
/// Entries are `name`, `name=default`, `*varargs`, `**kwargs`, or a bare `*`
/// that makes the following names named-only.
#[derive(Clone, Debug, Default)]
pub struct ArgSpec {
    /// Positional-or-named parameters and their defaults.
    pub positional: Vec<(String, Option<String>)>,
    /// Name of the `*varargs` parameter.
    pub varargs: Option<String>,
    /// Named-only parameters and their defaults.
    pub named_only: Vec<(String, Option<String>)>,
    /// Name of the `**kwargs` parameter.
    pub kwargs: Option<String>,
}

impl ArgSpec {
    /// Parses Robot-notation entries such as `["expected", "*rest", "**named"]`.
    pub fn parse<S: AsRef<str>>(entries: &[S]) -> Self {
        let mut spec = ArgSpec::default();
        let mut named_only = false;
        for entry in entries {
            let entry = entry.as_ref();
            if let Some(name) = entry.strip_prefix("**") {
                spec.kwargs = Some(name.to_string());
            } else if let Some(name) = entry.strip_prefix('*') {
                if !name.is_empty() {
                    spec.varargs = Some(name.to_string());
                }
                named_only = true;
            } else {
                let (name, default) = match entry.split_once('=') {
                    Some((name, default)) => (name.to_string(), Some(default.to_string())),
                    None => (entry.to_string(), None),
                };
                if named_only {
                    spec.named_only.push((name, default));
                } else {
                    spec.positional.push((name, default));
                }
            }
        }
        spec
    }

    fn accepts_named(&self, name: &str) -> bool {
        self.kwargs.is_some()
            || self.positional.iter().any(|(known, _)| known == name)
            || self.named_only.iter().any(|(known, _)| known == name)
    }

    /// The text Robot uses when the argument count is wrong.
    pub fn expected(&self) -> String {
        let minimum = self
            .positional
            .iter()
            .filter(|(_, default)| default.is_none())
            .count();
        let maximum = self.positional.len();
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        if self.varargs.is_some() {
            format!("at least {minimum} argument{}", plural(minimum))
        } else if minimum == maximum {
            format!("{minimum} argument{}", plural(minimum))
        } else {
            format!("{minimum} to {maximum} arguments")
        }
    }
}

/// Arguments bound to a keyword's [`ArgSpec`].
#[derive(Clone, Debug, Default)]
pub struct Args {
    /// Named parameters, positional ones first, in the spec's order.
    pub values: IndexMap<String, Value>,
    /// Values collected by `*varargs`.
    pub varargs: Vec<Value>,
    /// Values collected by `**kwargs`, in call order.
    pub kwargs: IndexMap<String, Value>,
}

impl Args {
    /// A bound parameter.
    ///
    /// # Errors
    /// When the keyword has no such parameter: a bug in the keyword.
    pub fn get(&self, name: &str) -> Result<&Value, Failure> {
        self.values.get(name).ok_or_else(|| {
            Failure::fail(format!(
                "Keyword implementation asked for unknown argument '{name}'"
            ))
        })
    }

    /// A bound parameter as a string.
    ///
    /// # Errors
    /// When the keyword has no such parameter.
    pub fn string(&self, name: &str) -> Result<String, Failure> {
        Ok(self.get(name)?.to_robot_string())
    }

    /// A bound parameter that is not `None`, as a string.
    pub fn optional(&self, name: &str) -> Option<String> {
        self.values
            .get(name)
            .filter(|value| !matches!(value, Value::None))
            .map(Value::to_robot_string)
    }
}

/// Splits `name=value` when the name part is a parameter the keyword accepts.
fn named_split<'a>(raw: &'a str, spec: &ArgSpec) -> Option<(&'a str, &'a str)> {
    let mut search = 0;
    while let Some(found) = raw.get(search..).and_then(|tail| tail.find('=')) {
        let index = search + found;
        if !crate::names::is_escaped(raw, index) {
            let (name, value) = (&raw[..index], &raw[index + 1..]);
            // With free named arguments the name may even contain a variable.
            let accepted = if crate::vars::contains_variable(name) {
                spec.kwargs.is_some()
            } else {
                spec.accepts_named(name)
            };
            if !name.is_empty() && accepted {
                return Some((name, value));
            }
            return None;
        }
        search = index + 1;
    }
    None
}

/// The raw cells of a call, sorted into positional and named before variables are replaced.
pub enum RawArg<'a> {
    /// A positional cell.
    Positional(&'a str),
    /// `name=value`.
    Named(&'a str, &'a str),
}

/// Sorts raw cells into positional and named, following Robot's rules.
pub fn split_raw<'a>(cells: &'a [String], spec: &ArgSpec) -> Vec<RawArg<'a>> {
    cells
        .iter()
        .map(|cell| match named_split(cell, spec) {
            Some((name, value)) => RawArg::Named(name, value),
            None => RawArg::Positional(cell),
        })
        .collect()
}

/// Checks the argument count of a call without values, as a dry run does.
///
/// # Errors
/// When the call cannot bind to the spec.
pub fn check_count(
    owner: &str,
    keyword: &str,
    cells: &[String],
    spec: &ArgSpec,
) -> Result<(), String> {
    if cells
        .iter()
        .any(|cell| crate::vars::is_collection_reference(cell))
    {
        return Ok(());
    }
    let mut positional = 0usize;
    let mut named = Vec::new();
    for raw in split_raw(cells, spec) {
        match raw {
            RawArg::Positional(_) if !named.is_empty() => {
                return Err(format!(
                    "Keyword '{owner}.{keyword}' got positional argument after named arguments."
                ))
            }
            RawArg::Positional(_) => positional += 1,
            RawArg::Named(name, _) => named.push(name.to_string()),
        }
    }
    let provided_positional_names: Vec<&str> = spec
        .positional
        .iter()
        .take(positional)
        .map(|(name, _)| name.as_str())
        .collect();
    if spec.varargs.is_none() && positional > spec.positional.len() {
        return Err(format!(
            "Keyword '{owner}.{keyword}' expected {}, got {positional}.",
            spec.expected()
        ));
    }
    for (name, default) in &spec.positional {
        if default.is_none()
            && !provided_positional_names.contains(&name.as_str())
            && !named.contains(name)
        {
            let filled = positional
                + named
                    .iter()
                    .filter(|n| spec.positional.iter().any(|(p, _)| p == *n))
                    .count();
            return Err(format!(
                "Keyword '{owner}.{keyword}' expected {}, got {filled}.",
                spec.expected()
            ));
        }
    }
    for (name, default) in &spec.named_only {
        if default.is_none() && !named.contains(name) {
            return Err(format!(
                "Keyword '{owner}.{keyword}' missing named-only argument '{name}'."
            ));
        }
    }
    Ok(())
}

/// Binds replaced arguments to a spec; a missing argument takes its default as
/// a Python literal (`None`, `True`, `False`, an integer or a string), as a Rust
/// library's signature gives it.
///
/// # Errors
/// When the arguments do not fit the spec.
pub fn bind(
    owner: &str,
    keyword: &str,
    args: Vec<(Option<String>, Value)>,
    spec: &ArgSpec,
) -> Result<Args, String> {
    bind_with(owner, keyword, args, spec, &mut |default| {
        Ok(default_value(default))
    })
}

/// Binds replaced arguments to a spec; a missing argument takes the value
/// `default` gives for its default's text.
///
/// # Errors
/// When the arguments do not fit the spec or a default cannot be resolved.
pub fn bind_with(
    owner: &str,
    keyword: &str,
    args: Vec<(Option<String>, Value)>,
    spec: &ArgSpec,
    resolve_default: &mut dyn FnMut(&str) -> Result<Value, String>,
) -> Result<Args, String> {
    let mut bound = Args::default();
    let mut positional = Vec::new();
    let mut named: IndexMap<String, Value> = IndexMap::new();
    for (name, value) in args {
        match name {
            Some(name) => {
                if !spec.accepts_named(&name) {
                    // Without **kwargs an unknown `name=value` is positional text.
                    if !named.is_empty() {
                        return Err(format!("Keyword '{owner}.{keyword}' got positional argument after named arguments."));
                    }
                    positional.push(Value::Str(format!("{name}={}", value.to_robot_string())));
                    continue;
                }
                if named.contains_key(&name) {
                    return Err(format!(
                        "Keyword '{owner}.{keyword}' got multiple values for argument '{name}'."
                    ));
                }
                named.insert(name, value);
            }
            None => {
                if !named.is_empty() {
                    return Err(format!("Keyword '{owner}.{keyword}' got positional argument after named arguments."));
                }
                positional.push(value);
            }
        }
    }
    if spec.varargs.is_none() && positional.len() > spec.positional.len() {
        return Err(format!(
            "Keyword '{owner}.{keyword}' expected {}, got {}.",
            spec.expected(),
            positional.len()
        ));
    }
    let mut positional = positional.into_iter();
    for (name, default) in &spec.positional {
        if let Some(value) = positional.next() {
            if named.contains_key(name) {
                return Err(format!(
                    "Keyword '{owner}.{keyword}' got multiple values for argument '{name}'."
                ));
            }
            bound.values.insert(name.clone(), value);
        } else if let Some(value) = named.shift_remove(name) {
            bound.values.insert(name.clone(), value);
        } else if let Some(text) = default {
            bound.values.insert(name.clone(), resolve_default(text)?);
        } else {
            let given = bound.values.len();
            return Err(format!(
                "Keyword '{owner}.{keyword}' expected {}, got {given}.",
                spec.expected()
            ));
        }
    }
    bound.varargs = positional.collect();
    for (name, default) in &spec.named_only {
        if let Some(value) = named.shift_remove(name) {
            bound.values.insert(name.clone(), value);
        } else if let Some(text) = default {
            bound.values.insert(name.clone(), resolve_default(text)?);
        } else {
            return Err(format!(
                "Keyword '{owner}.{keyword}' missing named-only argument '{name}'."
            ));
        }
    }
    if spec.kwargs.is_some() {
        bound.kwargs = named;
    } else if let Some((name, _)) = named.first() {
        return Err(format!(
            "Keyword '{owner}.{keyword}' got unexpected named argument '{name}'."
        ));
    }
    Ok(bound)
}

fn default_value(default: &str) -> Value {
    match default {
        "None" => Value::None,
        "True" => Value::Bool(true),
        "False" => Value::Bool(false),
        other => other.parse::<i64>().map(Value::Int).unwrap_or_else(|_| {
            Value::Str(other.trim_matches(|c| c == '\'' || c == '"').to_string())
        }),
    }
}

/// Converts replaced arguments into `(name, value)` pairs for [`bind`].
pub fn pairs(raw: &[RawArg<'_>], replaced: Vec<Vec<Arg>>) -> Vec<(Option<String>, Value)> {
    let mut out = Vec::new();
    for (raw, args) in raw.iter().zip(replaced) {
        match raw {
            RawArg::Named(name, _) => {
                for arg in args {
                    match arg {
                        Arg::Positional(value) => out.push((Some((*name).to_string()), value)),
                        Arg::Named(key, value) => out.push((Some(key), value)),
                    }
                }
            }
            RawArg::Positional(_) => {
                for arg in args {
                    match arg {
                        Arg::Positional(value) => out.push((None, value)),
                        Arg::Named(key, value) => out.push((Some(key), value)),
                    }
                }
            }
        }
    }
    out
}

/// A keyword of a library.
#[derive(Clone)]
pub struct KeywordDef {
    /// The name, possibly with embedded arguments.
    pub name: String,
    /// The argument spec in Robot notation.
    pub args: ArgSpec,
    /// Documentation, shown in the report.
    pub doc: String,
    /// The implementation.
    pub implementation: Implementation,
    /// Parsed embedded arguments, when the name has them.
    pub embedded: Option<Embedded>,
}

impl KeywordDef {
    /// A native keyword.
    ///
    /// # Panics
    /// When the name has an invalid embedded pattern: a bug in the library.
    #[allow(clippy::panic)]
    pub fn native(name: &str, args: &[&str], run: KwFn) -> Self {
        let embedded = Embedded::parse(name).unwrap_or_else(|error| panic!("{error}"));
        Self {
            name: name.to_string(),
            args: ArgSpec::parse(args),
            doc: String::new(),
            implementation: Implementation::Native(run),
            embedded,
        }
    }

    /// Adds documentation.
    pub fn doc(mut self, doc: &str) -> Self {
        self.doc = doc.to_string();
        self
    }

    /// The normalized name, for exact lookups.
    pub fn normalized(&self) -> String {
        normalize(&self.name)
    }
}

/// Hooks a library may implement, like Robot's library listeners.
pub trait Library: Any {
    /// The instance as `Any`, for downcasting.
    fn as_any(&mut self) -> &mut dyn Any;

    /// Called when a suite that imports the library starts. May add tests.
    fn start_suite(&mut self, _suite: &mut crate::exec::SuiteStart<'_>) {}

    /// Called after each test of a suite that imports the library.
    fn end_test(&mut self, _ctx: &mut Ctx<'_>) {}

    /// Called when the instance goes out of scope.
    fn close(&mut self) {}
}

/// Implements [`Library::as_any`] for a type with no hooks.
#[macro_export]
macro_rules! plain_library {
    ($type:ty) => {
        impl $crate::library::Library for $type {
            fn as_any(&mut self) -> &mut dyn std::any::Any {
                self
            }
        }
    };
}

/// A library the test data can import.
#[derive(Clone)]
pub struct LibraryDef {
    /// The name, as imported (`BatteryElection` for `BatteryElection.py`).
    pub name: String,
    /// Instance lifetime.
    pub scope: Scope,
    /// Creates an instance.
    pub create: fn() -> Box<dyn Library>,
    /// The keywords.
    pub keywords: Vec<KeywordDef>,
}

/// A library instance for pending-only libraries.
pub struct NoState;
plain_library!(NoState);

/// Creates a [`NoState`].
pub fn no_state() -> Box<dyn Library> {
    Box::new(NoState)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(entries: &[&str]) -> ArgSpec {
        ArgSpec::parse(entries)
    }

    #[test]
    fn counts_arguments_like_a_dry_run() {
        let one = spec(&["expected"]);
        assert!(check_count("L", "K", &["a".into()], &one).is_ok());
        assert_eq!(
            check_count("L", "K", &["a".into(), "b".into()], &one).expect_err("too many"),
            "Keyword 'L.K' expected 1 argument, got 2."
        );
        let kwargs = spec(&["**assignments"]);
        assert!(check_count("L", "K", &["a.b=c".into(), "d=e".into()], &kwargs).is_ok());
        assert!(check_count("L", "K", &["plain".into()], &kwargs).is_err());
        let varargs = spec(&["*expected"]);
        assert!(check_count("L", "K", &["a".into(), "b".into()], &varargs).is_ok());
        assert!(check_count("L", "K", &["@{many}".into()], &one).is_ok());
    }

    #[test]
    fn binds_named_and_default_values() {
        let keyword = spec(&["first", "second=two", "**rest"]);
        let bound = bind(
            "L",
            "K",
            vec![(None, Value::str("1")), (Some("x".into()), Value::str("y"))],
            &keyword,
        )
        .expect("binds");
        assert_eq!(bound.string("second").expect("bound"), "two");
        assert_eq!(
            bound.kwargs.get("x").map(Value::to_robot_string).as_deref(),
            Some("y")
        );
        let without_kwargs = spec(&["text"]);
        let bound = bind(
            "L",
            "K",
            vec![(Some("a.b".into()), Value::str("c"))],
            &without_kwargs,
        )
        .expect("binds");
        assert_eq!(bound.string("text").expect("bound"), "a.b=c");
    }
}
