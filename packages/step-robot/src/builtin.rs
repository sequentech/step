// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The parts of Robot's standard `BuiltIn` and `String` libraries the test data uses.

use crate::exec::{Ctx, Frame, Runner};
use crate::library::{
    no_state, Args, Failure, FailureKind, KeywordDef, KwResult, LibraryDef, Scope,
};
use crate::names::normalize;
use crate::value::Value;
use crate::vars::contains_variable;

/// Whether a library is one of the standard ones searched after imported libraries.
pub fn is_standard(name: &str) -> bool {
    matches!(name, "BuiltIn" | "String")
}

fn run_keyword(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    ctx.run_keyword(&name, args.varargs.clone())
}

fn run_keyword_and_ignore_error(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    match ctx.run_keyword(&name, args.varargs.clone()) {
        Ok(value) => Ok(Value::List(vec![Value::str("PASS"), value])),
        Err(failure) if failure.ignorable() => Ok(Value::List(vec![
            Value::str("FAIL"),
            Value::Str(failure.message),
        ])),
        Err(failure) => Err(failure),
    }
}

fn run_keyword_and_return_status(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = args.string("name")?;
    match ctx.run_keyword(&name, args.varargs.clone()) {
        Ok(_) => Ok(Value::Bool(true)),
        Err(failure) if failure.ignorable() => Ok(Value::Bool(false)),
        Err(failure) => Err(failure),
    }
}

fn evaluate(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let expression = args.string("expression")?;
    ctx.evaluate(&expression)
}

fn fatal_error(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let message = args
        .optional("msg")
        .unwrap_or_else(|| "AssertionError".into());
    Err(Failure {
        message,
        kind: FailureKind::Fatal,
    })
}

fn fail(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    Err(Failure::fail(
        args.optional("msg")
            .unwrap_or_else(|| "AssertionError".into()),
    ))
}

fn skip(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let message = args
        .optional("msg")
        .unwrap_or_else(|| "Skipped with Skip keyword.".into());
    Err(Failure {
        message,
        kind: FailureKind::Skip,
    })
}

fn no_operation(_ctx: &mut Ctx<'_>, _args: &Args) -> KwResult {
    Ok(Value::None)
}

fn log(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let message = args.string("message")?;
    match args.string("level")?.to_uppercase().as_str() {
        "WARN" => ctx.warn(message),
        "DEBUG" | "TRACE" => ctx.debug(message),
        _ => ctx.info(message),
    }
    Ok(Value::None)
}

fn log_to_console(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let message = args.string("message")?;
    ctx.console(&message);
    Ok(Value::None)
}

fn set_variable(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    Ok(match args.varargs.len() {
        0 => Value::Str(String::new()),
        1 => args.varargs[0].clone(),
        _ => Value::List(args.varargs.clone()),
    })
}

fn variable_name(args: &Args) -> Result<String, Failure> {
    let name = args.string("name")?;
    let inner = name
        .strip_prefix("${")
        .or_else(|| name.strip_prefix("@{"))
        .or_else(|| name.strip_prefix("&{"))
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(&name);
    Ok(inner.to_string())
}

fn value_of(args: &Args) -> Value {
    match args.varargs.len() {
        0 => Value::Str(String::new()),
        1 => args.varargs[0].clone(),
        _ => Value::List(args.varargs.clone()),
    }
}

fn set_test_variable(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = variable_name(args)?;
    ctx.set_test_variable(&name, value_of(args));
    Ok(Value::None)
}

fn set_suite_variable(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let name = variable_name(args)?;
    ctx.set_suite_variable(&name, value_of(args));
    Ok(Value::None)
}

/// Robot's `type_name`, as its inequality messages show it.
fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Str(_) => "string",
        Value::Int(_) => "integer",
        Value::Float(_) => "float",
        Value::Bool(_) => "boolean",
        Value::None => "None",
        Value::List(_) => "list",
        Value::Dict(_) => "dictionary",
        _ => "object",
    }
}

/// Robot's boolean argument conversion for `values`.
fn robot_bool(text: &str) -> bool {
    let text = text.trim().to_uppercase();
    !matches!(
        text.as_str(),
        "" | "FALSE" | "NO" | "OFF" | "0" | "NONE" | "NO VALUES"
    )
}

/// `Should Be Equal`: Python `==`, then Robot's `_report_inequality` message.
fn should_be_equal(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let first = args.get("first")?;
    let second = args.get("second")?;
    if first.python_eq(second) {
        return Ok(Value::None);
    }
    let values = args.optional("values").is_none_or(|v| robot_bool(&v));
    let (a, b) = (first.to_robot_string(), second.to_robot_string());
    let detail = if a == b {
        format!("{a} ({}) != {b} ({})", type_name(first), type_name(second))
    } else {
        format!("{a} != {b}")
    };
    let message = match args
        .optional("msg")
        .filter(|m| !m.is_empty() && m != "None")
    {
        None => detail,
        Some(msg) if values => format!("{msg}: {detail}"),
        Some(msg) => msg,
    };
    Err(Failure::fail(message))
}

fn should_be_true(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let condition = args.get("condition")?.clone();
    let truthy = match &condition {
        Value::Str(text) => ctx.evaluate(text)?.truthy(),
        other => other.truthy(),
    };
    if truthy {
        Ok(Value::None)
    } else {
        Err(Failure::fail(args.optional("msg").unwrap_or_else(|| {
            format!("'{}' should be true.", condition.to_robot_string())
        })))
    }
}

fn catenate(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let mut items: Vec<String> = args.varargs.iter().map(Value::to_robot_string).collect();
    let mut separator = " ".to_string();
    if let Some(first) = items.first() {
        if let Some(custom) = first.strip_prefix("SEPARATOR=") {
            separator = custom.to_string();
            items.remove(0);
        }
    }
    Ok(Value::Str(items.join(&separator)))
}

fn sleep(ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let duration = crate::select::parse_time(&args.string("time_")?).map_err(Failure::fail)?;
    let duration = match ctx.remaining() {
        Some(remaining) if remaining < duration => {
            std::thread::sleep(remaining);
            return ctx.check_timeout().map(|()| Value::None);
        }
        _ => duration,
    };
    std::thread::sleep(duration);
    Ok(Value::None)
}

fn get_length(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let length = match args.get("item")? {
        Value::Str(text) => text.chars().count(),
        Value::List(items) => items.len(),
        Value::Dict(items) => items.len(),
        other => {
            return Err(Failure::fail(format!(
                "Could not get length of '{}'.",
                other.to_robot_string()
            )))
        }
    };
    Ok(Value::Int(i64::try_from(length).unwrap_or(i64::MAX)))
}

/// The `BuiltIn` library.
pub fn builtin() -> LibraryDef {
    LibraryDef {
        name: "BuiltIn".into(),
        scope: Scope::Global,
        create: no_state,
        keywords: vec![
            KeywordDef::native("Run Keyword", &["name", "*args"], run_keyword),
            KeywordDef::native(
                "Run Keyword And Ignore Error",
                &["name", "*args"],
                run_keyword_and_ignore_error,
            ),
            KeywordDef::native(
                "Run Keyword And Return Status",
                &["name", "*args"],
                run_keyword_and_return_status,
            ),
            KeywordDef::native(
                "Evaluate",
                &["expression", "modules=None", "namespace=None"],
                evaluate,
            ),
            KeywordDef::native("Fatal Error", &["msg=None"], fatal_error),
            KeywordDef::native("Fail", &["msg=None", "*tags"], fail),
            KeywordDef::native("Skip", &["msg=None"], skip),
            KeywordDef::native("No Operation", &[], no_operation),
            KeywordDef::native(
                "Log",
                &["message", "level=INFO", "html=False", "console=False"],
                log,
            ),
            KeywordDef::native(
                "Log To Console",
                &["message", "stream=STDOUT", "no_newline=False", "format="],
                log_to_console,
            ),
            KeywordDef::native("Set Variable", &["*values"], set_variable),
            KeywordDef::native("Set Test Variable", &["name", "*values"], set_test_variable),
            KeywordDef::native(
                "Set Suite Variable",
                &["name", "*values"],
                set_suite_variable,
            ),
            KeywordDef::native(
                "Should Be Equal",
                &["first", "second", "msg=None", "values=True"],
                should_be_equal,
            ),
            KeywordDef::native("Should Be True", &["condition", "msg=None"], should_be_true),
            KeywordDef::native("Catenate", &["*items"], catenate),
            KeywordDef::native("Sleep", &["time_", "reason=None"], sleep),
            KeywordDef::native("Get Length", &["item"], get_length),
        ],
    }
}

fn split_string(_ctx: &mut Ctx<'_>, args: &Args) -> KwResult {
    let text = args.string("string")?;
    let max_split: i64 = args
        .string("max_split")?
        .trim()
        .parse()
        .map_err(|_| Failure::fail("max_split must be an integer"))?;
    let parts: Vec<Value> = match args.optional("separator") {
        None => {
            let mut parts: Vec<String> = Vec::new();
            let mut rest = text.trim_start();
            while !rest.is_empty() {
                if max_split >= 0 && i64::try_from(parts.len()).unwrap_or(i64::MAX) >= max_split {
                    parts.push(rest.to_string());
                    break;
                }
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                parts.push(rest[..end].to_string());
                rest = rest[end..].trim_start();
            }
            parts.into_iter().map(Value::Str).collect()
        }
        Some(separator) if separator.is_empty() => return Err(Failure::fail("empty separator")),
        Some(separator) => match usize::try_from(max_split) {
            Ok(limit) => text
                .splitn(limit + 1, separator.as_str())
                .map(Value::str)
                .collect(),
            Err(_) => text.split(separator.as_str()).map(Value::str).collect(),
        },
    };
    Ok(Value::List(parts))
}

/// The `String` library.
pub fn string() -> LibraryDef {
    LibraryDef {
        name: "String".into(),
        scope: Scope::Global,
        create: no_state,
        keywords: vec![KeywordDef::native(
            "Split String",
            &["string", "separator=None", "max_split=-1"],
            split_string,
        )],
    }
}

/// Whether a keyword runs another keyword named by its first argument, which a dry run also checks.
pub fn runs_children(library: &str, keyword: &str) -> bool {
    library == "BuiltIn"
        && matches!(
            normalize(keyword).as_str(),
            "runkeyword" | "runkeywordandignoreerror" | "runkeywordandreturnstatus"
        )
}

/// In a dry run, keywords that run other keywords also dry-run them, as Robot does.
pub(crate) fn dry_run_children(
    runner: &mut Runner,
    library: &str,
    keyword: &str,
    cells: &[String],
    frame: &Frame,
) {
    if let (true, Some((name, rest))) = (runs_children(library, keyword), cells.split_first()) {
        if !contains_variable(name) {
            runner.dry_run_nested(name, rest, frame);
        }
    }
}
