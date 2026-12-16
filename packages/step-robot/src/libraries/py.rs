// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The Python behaviour the ported libraries relied on, for JSON documents:
//! `json.loads` with a text fallback, `==` across numbers and booleans, and
//! `repr`, so failure messages read as they did.

use serde_json::{Map, Value as Json};

use crate::library::{Args, Failure};
use crate::value::Value;

/// `json.loads(text)`, or the text itself when it is not JSON.
pub fn literal(text: &str) -> Json {
    serde_json::from_str(text).unwrap_or_else(|_| Json::String(text.to_string()))
}

fn number(value: &Json) -> Option<f64> {
    match value {
        Json::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
        Json::Number(number) => number.as_f64(),
        _ => None,
    }
}

/// Python's `==` for JSON values: `1 == 1.0 == True`.
pub fn eq(left: &Json, right: &Json) -> bool {
    match (left, right) {
        (Json::Array(a), Json::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| eq(x, y))
        }
        (Json::Object(a), Json::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, x)| b.get(key).is_some_and(|y| eq(x, y)))
        }
        (Json::Number(_) | Json::Bool(_), Json::Number(_) | Json::Bool(_)) => match (left, right) {
            (Json::Number(a), Json::Number(b)) if a.is_i64() && b.is_i64() => {
                a.as_i64() == b.as_i64()
            }
            (Json::Number(a), Json::Number(b)) if a.is_u64() && b.is_u64() => {
                a.as_u64() == b.as_u64()
            }
            _ => number(left) == number(right),
        },
        _ => left == right,
    }
}

/// Python's `repr` of a string.
pub fn repr_str(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Python's `repr` of a float: the shortest digits that read back, in
/// positional notation for exponents from -4 to 15 and in scientific notation
/// (`1e-05`, `1.5e+16`) otherwise.
pub fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.into();
    }
    // `{:e}` gives the shortest round-trip digits: "-1.2345e17", "1e-5", "0e0".
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .unwrap_or((scientific.as_str(), "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let body = if (-4..16).contains(&exponent) {
        if exponent >= 0 {
            let whole = exponent as usize + 1;
            if digits.len() <= whole {
                format!("{digits}{}.0", "0".repeat(whole - digits.len()))
            } else {
                format!("{}.{}", &digits[..whole], &digits[whole..])
            }
        } else {
            format!("0.{}{digits}", "0".repeat((-exponent - 1) as usize))
        }
    } else {
        let (first, rest) = digits.split_at(1);
        let fraction = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        format!(
            "{first}{fraction}e{exponent_sign}{:02}",
            exponent.unsigned_abs()
        )
    };
    format!("{sign}{body}")
}

/// Python's `repr` of a JSON value.
pub fn repr(value: &Json) -> String {
    match value {
        Json::Null => "None".into(),
        Json::Bool(true) => "True".into(),
        Json::Bool(false) => "False".into(),
        Json::Number(number) => match (number.as_i64(), number.as_u64(), number.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (None, Some(u), _) => u.to_string(),
            (_, _, Some(f)) => float_repr(f),
            _ => number.to_string(),
        },
        Json::String(text) => repr_str(text),
        Json::Array(items) => format!(
            "[{}]",
            items.iter().map(repr).collect::<Vec<_>>().join(", ")
        ),
        Json::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, value)| format!("{}: {}", repr_str(key), repr(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Python's `str` of a JSON value: strings bare, everything else as `repr`.
pub fn str(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        other => repr(other),
    }
}

/// `repr` of a list of strings.
pub fn repr_list<S: AsRef<str>>(items: &[S]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|item| repr_str(item.as_ref()))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Python's `text[:n]`, by characters.
pub fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// Python's `text[-n:]`, by characters.
pub fn tail(text: &str, n: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(n)).collect()
}

/// A random UUID, as `str(uuid.uuid4())`.
pub fn uuid4() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// `uuid.uuid4().hex[:n]`.
pub fn uuid_hex(n: usize) -> String {
    head(&uuid::Uuid::new_v4().simple().to_string(), n)
}

/// How `json.dumps` writes: separators and key order. Non-ASCII text is
/// always escaped, as Python's default `ensure_ascii` does.
#[derive(Clone, Copy)]
pub struct Dumps {
    /// Between items: `", "` by default, `","` compact.
    pub item: &'static str,
    /// Between a key and its value: `": "` by default, `":"` compact.
    pub key: &'static str,
    /// `sort_keys=True`.
    pub sort_keys: bool,
    /// `indent=N`: one item per line; the item separator then ends the line.
    pub indent: Option<usize>,
}

impl Dumps {
    /// `json.dumps(value)`.
    pub const DEFAULT: Self = Self {
        item: ", ",
        key: ": ",
        sort_keys: false,
        indent: None,
    };
    /// `json.dumps(value, separators=(",", ":"))`.
    pub const COMPACT: Self = Self {
        item: ",",
        key: ":",
        sort_keys: false,
        indent: None,
    };
    /// `json.dumps(value, sort_keys=True)`.
    pub const SORTED: Self = Self {
        item: ", ",
        key: ": ",
        sort_keys: true,
        indent: None,
    };

    /// The JSON text.
    pub fn write(self, value: &Json) -> String {
        let mut out = String::new();
        self.into(&mut out, value, 0);
        out
    }

    fn separate(self, out: &mut String, index: usize, depth: usize) {
        match self.indent {
            Some(indent) => {
                if index > 0 {
                    out.push_str(self.item.trim_end());
                }
                out.push('\n');
                out.push_str(&" ".repeat(indent * depth));
            }
            None if index > 0 => out.push_str(self.item),
            None => {}
        }
    }

    fn close(self, out: &mut String, empty: bool, depth: usize) {
        if let (Some(indent), false) = (self.indent, empty) {
            out.push('\n');
            out.push_str(&" ".repeat(indent * depth));
        }
    }

    fn into(self, out: &mut String, value: &Json, depth: usize) {
        match value {
            Json::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    self.separate(out, index, depth + 1);
                    self.into(out, item, depth + 1);
                }
                self.close(out, items.is_empty(), depth);
                out.push(']');
            }
            Json::Object(map) => {
                let mut entries: Vec<(&String, &Json)> = map.iter().collect();
                if self.sort_keys {
                    entries.sort_by(|a, b| a.0.cmp(b.0));
                }
                out.push('{');
                let empty = entries.is_empty();
                for (index, (key, item)) in entries.into_iter().enumerate() {
                    self.separate(out, index, depth + 1);
                    ascii_string(out, key);
                    out.push_str(self.key);
                    self.into(out, item, depth + 1);
                }
                self.close(out, empty, depth);
                out.push('}');
            }
            Json::String(text) => ascii_string(out, text),
            Json::Number(number) => match (number.as_i64(), number.as_u64(), number.as_f64()) {
                (Some(i), _, _) => out.push_str(&i.to_string()),
                (None, Some(u), _) => out.push_str(&u.to_string()),
                (_, _, Some(f)) => out.push_str(&float_repr(f)),
                _ => out.push_str(&number.to_string()),
            },
            other => out.push_str(&other.to_string()),
        }
    }
}

fn ascii_string(out: &mut String, text: &str) {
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
            ' '..='~' => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
}

/// `json.dumps(value)`.
pub fn dumps(value: &Json) -> String {
    Dumps::DEFAULT.write(value)
}

/// The object at `value`, or a failure naming `what`.
///
/// # Errors
/// When `value` is not an object.
pub fn object<'a>(value: &'a mut Json, what: &str) -> Result<&'a mut Map<String, Json>, Failure> {
    value
        .as_object_mut()
        .ok_or_else(|| Failure::fail(format!("{what} is not an object")))
}

/// The Python type name of a JSON value: `dict`, `list`, `str`, `int`, `float`, `bool`, `NoneType`.
pub fn type_name(value: &Json) -> &'static str {
    match value {
        Json::Object(_) => "dict",
        Json::Array(_) => "list",
        Json::String(_) => "str",
        Json::Number(number) if number.is_f64() => "float",
        Json::Number(_) => "int",
        Json::Bool(_) => "bool",
        Json::Null => "NoneType",
    }
}

/// Python's `TypeError` for `value[key]` with a string key on a value that is not a dict.
fn not_subscriptable(value: &Json) -> Failure {
    Failure::fail(match value {
        Json::Array(_) => "TypeError: list indices must be integers or slices, not str".to_string(),
        Json::String(_) => "TypeError: string indices must be integers, not 'str'".to_string(),
        other => format!(
            "TypeError: '{}' object is not subscriptable",
            type_name(other)
        ),
    })
}

/// `value[key]` on an object, failing like Python's `KeyError` (or `TypeError`
/// when `value` is not a dict).
///
/// # Errors
/// When `value` is not an object or has no `key`.
pub fn at<'a>(value: &'a Json, key: &str) -> Result<&'a Json, Failure> {
    match value {
        Json::Object(map) => map.get(key).ok_or_else(|| key_error(key)),
        other => Err(not_subscriptable(other)),
    }
}

/// `value[key]` for writing, failing like Python's `KeyError` (or `TypeError`
/// when `value` is not a dict).
///
/// # Errors
/// When `value` is not an object or has no `key`.
pub fn at_mut<'a>(value: &'a mut Json, key: &str) -> Result<&'a mut Json, Failure> {
    match value {
        Json::Object(map) => map.get_mut(key).ok_or_else(|| key_error(key)),
        other => Err(not_subscriptable(other)),
    }
}

/// `value[key] = item`, failing like Python's `TypeError` when `value` is not a dict.
///
/// # Errors
/// When `value` is not an object.
pub fn set(value: &mut Json, key: &str, item: Json) -> Result<(), Failure> {
    match value {
        Json::Object(map) => {
            map.insert(key.to_string(), item);
            Ok(())
        }
        Json::Array(_) => Err(not_subscriptable(value)),
        other => Err(Failure::fail(format!(
            "TypeError: '{}' object does not support item assignment",
            type_name(other)
        ))),
    }
}

/// `value[index]` on a list, failing like Python's `IndexError` (or `KeyError`
/// on a dict, `TypeError` on anything else).
///
/// # Errors
/// When `value` is not a list long enough.
pub fn index(value: &Json, index: usize) -> Result<&Json, Failure> {
    match value {
        Json::Array(items) => items
            .get(index)
            .ok_or_else(|| Failure::fail("IndexError: list index out of range")),
        Json::Object(_) => Err(Failure::fail(format!("KeyError: {index}"))),
        other => Err(Failure::fail(format!(
            "TypeError: '{}' object is not subscriptable",
            type_name(other)
        ))),
    }
}

/// `value[index]` for writing; see [`index`].
///
/// # Errors
/// When `value` is not a list long enough.
pub fn index_mut(value: &mut Json, index: usize) -> Result<&mut Json, Failure> {
    match value {
        Json::Array(items) => items
            .get_mut(index)
            .ok_or_else(|| Failure::fail("IndexError: list index out of range")),
        Json::Object(_) => Err(Failure::fail(format!("KeyError: {index}"))),
        other => Err(Failure::fail(format!(
            "TypeError: '{}' object is not subscriptable",
            type_name(other)
        ))),
    }
}

/// The items of a list, failing like Python's `TypeError` when iterating
/// something that is not one (dicts iterate their keys; here they are refused too).
///
/// # Errors
/// When `value` is not a list.
pub fn list(value: &Json) -> Result<&Vec<Json>, Failure> {
    value.as_array().ok_or_else(|| not_iterable(value))
}

/// [`list`] for writing.
///
/// # Errors
/// When `value` is not a list.
pub fn list_mut(value: &mut Json) -> Result<&mut Vec<Json>, Failure> {
    match value {
        Json::Array(items) => Ok(items),
        other => Err(not_iterable(other)),
    }
}

fn not_iterable(value: &Json) -> Failure {
    Failure::fail(format!(
        "TypeError: '{}' object is not iterable",
        type_name(value)
    ))
}

/// Python 3.11's message when unpacking `got` items into `expected` names
/// (`(a,) = items`, `[a] = items`, `a, b = items`).
pub fn unpack_message(expected: usize, got: usize) -> String {
    if got < expected {
        format!("not enough values to unpack (expected {expected}, got {got})")
    } else {
        format!("too many values to unpack (expected {expected})")
    }
}

/// The single item of a list, as Python's `(item,) = items` unpacking requires.
///
/// # Errors
/// When there is not exactly one item: Python's `ValueError`.
pub fn single<T>(mut items: Vec<T>) -> Result<T, Failure> {
    match items.len() {
        1 => Ok(items.remove(0)),
        n => Err(value_error(unpack_message(1, n))),
    }
}

/// Python's `str.splitlines()`: lines split at `\n`, `\r`, `\r\n`, `\v`, `\f`,
/// `\x1c`-`\x1e`, `\x85`, `\u2028` and `\u2029`, without the breaks.
pub fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        let breaks = matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !breaks {
            continue;
        }
        lines.push(&text[start..index]);
        start = index + c.len_utf8();
        if c == '\r' {
            if let Some(&(next, '\n')) = chars.peek() {
                chars.next();
                start = next + 1;
            }
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// `json.loads(text)`, failing with Python's `JSONDecodeError` text.
///
/// # Errors
/// When the text is not one JSON document.
pub fn json_loads(text: &str) -> Result<Json, Failure> {
    serde_json::from_str(text).map_err(|error| json_decode_error(text, &error))
}

/// `json.loads(bytes)`: the bytes read as UTF-8, then parsed.
///
/// # Errors
/// When the bytes are not one JSON document.
pub fn json_loads_bytes(bytes: &[u8]) -> Result<Json, Failure> {
    json_loads(&String::from_utf8_lossy(bytes))
}

/// Python's `json.JSONDecodeError` for `text`, as Robot reports it:
/// `JSONDecodeError: Expecting value: line 1 column 1 (char 0)`.
pub fn json_decode_error(text: &str, error: &serde_json::Error) -> Failure {
    Failure::fail(format!(
        "JSONDecodeError: {}",
        json_decode_message(text, error)
    ))
}

fn json_decode_message(text: &str, error: &serde_json::Error) -> String {
    let detail = error.to_string();
    let reason = detail
        .rsplit_once(" at line ")
        .map_or(detail.as_str(), |(reason, _)| reason);
    let eof = error.is_eof();
    let object_comma = reason.starts_with("trailing comma") && {
        let line_start: usize = text
            .split_inclusive('\n')
            .take(error.line().max(1) - 1)
            .map(str::len)
            .sum();
        text.get(line_start + error.column().saturating_sub(1)..)
            .is_some_and(|rest| rest.starts_with('}'))
    };
    let message = if object_comma {
        "Expecting property name enclosed in double quotes"
    } else if reason.starts_with("trailing characters") {
        "Extra data"
    } else if reason.starts_with("key must be a string") {
        "Expecting property name enclosed in double quotes"
    } else if reason.starts_with("expected `:`") {
        "Expecting ':' delimiter"
    } else if reason.starts_with("expected `,` or") {
        "Expecting ',' delimiter"
    } else if reason.starts_with("EOF while parsing a string") {
        "Unterminated string starting at"
    } else if reason.starts_with("control character") {
        "Invalid control character at"
    } else if reason.starts_with("invalid escape") || reason.starts_with("invalid unicode") {
        "Invalid \\escape"
    } else if reason.starts_with("EOF while parsing an object") {
        "Expecting property name enclosed in double quotes"
    } else {
        "Expecting value"
    };
    // serde counts columns in bytes from 1 and points at the last byte read
    // at the end of the text; Python counts characters from 0.
    let line = error.line().max(1);
    let line_start: usize = text
        .split_inclusive('\n')
        .take(line - 1)
        .map(str::len)
        .sum();
    let mut byte = if eof {
        text.len()
    } else {
        (line_start + error.column().saturating_sub(1)).min(text.len())
    };
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    // Python points at the start of what it could not read: the token, the
    // string's opening quote, the escape's backslash.
    match message {
        "Expecting value" => {
            while let Some(previous) = text[..byte].chars().next_back() {
                if !(previous.is_alphanumeric() || matches!(previous, '-' | '+' | '.')) {
                    break;
                }
                byte -= previous.len_utf8();
            }
        }
        "Unterminated string starting at" => byte = text[..byte].rfind('"').unwrap_or(byte),
        "Invalid \\escape" => byte = text[..byte].rfind('\\').unwrap_or(byte),
        _ => {}
    }
    let position = text[..byte].chars().count();
    let line_number = text[..byte].matches('\n').count() + 1;
    let column = match text[..byte].rfind('\n') {
        Some(newline) => text[newline + 1..byte].chars().count() + 1,
        None => position + 1,
    };
    format!("{message}: line {line_number} column {column} (char {position})")
}

/// A Robot value as JSON, as `json.dumps` would write the Python object.
pub fn from_value(value: &Value) -> Json {
    match value {
        Value::None => Json::Null,
        Value::Bool(flag) => Json::Bool(*flag),
        Value::Int(number) => Json::from(*number),
        Value::Float(number) => {
            serde_json::Number::from_f64(*number).map_or(Json::Null, Json::Number)
        }
        Value::Str(text) => Json::String(text.clone()),
        Value::List(items) => Json::Array(items.iter().map(from_value).collect()),
        Value::Dict(items) => Json::Object(
            items
                .iter()
                .map(|(key, value)| (key.clone(), from_value(value)))
                .collect(),
        ),
        other => Json::String(other.to_robot_string()),
    }
}

/// A JSON value as the Python object a keyword returns to Robot.
pub fn to_value(value: &Json) -> Value {
    match value {
        Json::Null => Value::None,
        Json::Bool(flag) => Value::Bool(*flag),
        Json::Number(number) => number.as_i64().map_or_else(
            || Value::Float(number.as_f64().unwrap_or(f64::NAN)),
            Value::Int,
        ),
        Json::String(text) => Value::Str(text.clone()),
        Json::Array(items) => Value::List(items.iter().map(to_value).collect()),
        Json::Object(map) => Value::Dict(
            map.iter()
                .map(|(key, value)| (key.clone(), to_value(value)))
                .collect(),
        ),
    }
}

/// `literal(value)` of the Python libraries: strings parsed as JSON when they are JSON.
pub fn literal_value(value: &Value) -> Json {
    match value {
        Value::Str(text) => literal(text),
        other => from_value(other),
    }
}

/// `int(value)`.
///
/// # Errors
/// When the value is not an integer.
pub fn int(value: &Value) -> Result<i64, Failure> {
    match value {
        Value::Int(number) => Ok(*number),
        Value::Bool(flag) => Ok(i64::from(*flag)),
        Value::Float(number) => Ok(number.trunc() as i64),
        other => {
            let text = other.to_robot_string();
            text.trim().replace('_', "").parse::<i64>().map_err(|_| {
                Failure::fail(format!(
                    "ValueError: invalid literal for int() with base 10: {}",
                    repr_str(&text)
                ))
            })
        }
    }
}

/// A keyword's `**kwargs` as text values, in call order.
pub fn kwargs_text(args: &Args) -> Vec<(String, String)> {
    args.kwargs
        .iter()
        .map(|(key, value)| (key.clone(), value.to_robot_string()))
        .collect()
}

/// The Python exception classes the ported libraries raise under their own name.
/// Robot shows these as `Name: message`; the generic ones (`AssertionError`,
/// `RuntimeError`, `Exception`, `Error`) it shows bare.
const NAMED_EXCEPTIONS: &[&str] = &[
    "AttributeError",
    "CalledProcessError",
    "ConnectionError",
    "ConnectionRefusedError",
    "DatabaseError",
    "FileExistsError",
    "FileNotFoundError",
    "GraphQLError",
    "HTTPError",
    "IndexError",
    "IsADirectoryError",
    "JSONDecodeError",
    "KeyError",
    "LoginError",
    "NotADirectoryError",
    "NotImplementedError",
    "OSError",
    "OperationalError",
    "PasswordGrantError",
    "PermissionError",
    "RecursionError",
    "StepCliError",
    "SystemExit",
    "TimeoutError",
    "TimeoutExpired",
    "TypeError",
    "URLError",
    "UnicodeDecodeError",
    "ValueError",
    "ZeroDivisionError",
];

/// The exception a failure stands for, as `(type(error).__name__, str(error))`.
///
/// The kind carries a Robot timeout (`TimeoutExceeded`); a failure the libraries
/// raised under a class name shows it as Robot does; anything else is an
/// `AssertionError`, the class of every bare failure message they raise.
pub fn exception_parts(failure: &Failure) -> (&str, &str) {
    if failure.kind == crate::library::FailureKind::Timeout {
        return ("TimeoutExceeded", failure.message.as_str());
    }
    if let Some((name, message)) = failure.message.split_once(": ") {
        if NAMED_EXCEPTIONS.contains(&name) {
            return (name, message);
        }
    }
    ("AssertionError", failure.message.as_str())
}

/// `f"{type(error).__name__}: {str(error)[:limit]}"` for a failure.
pub fn described(failure: &Failure, limit: usize) -> String {
    let (name, message) = exception_parts(failure);
    format!("{name}: {}", head(message, limit))
}

/// A `Failure` for a Python `AssertionError` with this message.
pub fn assertion(message: impl Into<String>) -> Failure {
    Failure::fail(message)
}

/// A `Failure` for a Python `ValueError`, as Robot reports it.
pub fn value_error(message: impl std::fmt::Display) -> Failure {
    Failure::fail(format!("ValueError: {message}"))
}

/// A `Failure` for a Python `KeyError`, as Robot reports it.
pub fn key_error(key: &str) -> Failure {
    Failure::fail(format!("KeyError: {}", repr_str(key)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reprs_read_like_python() {
        assert_eq!(
            repr(&json!({"a": [1, 2.5, true, null], "b": "it's"})),
            "{'a': [1, 2.5, True, None], 'b': \"it's\"}"
        );
        assert_eq!(repr(&json!(3.0)), "3.0");
        assert_eq!(dumps(&json!({"a": [1, "x"]})), "{\"a\": [1, \"x\"]}");
        assert_eq!(
            Dumps::SORTED.write(&json!({"b": "é\n", "a": 1.0})),
            "{\"a\": 1.0, \"b\": \"\\u00e9\\n\"}"
        );
        assert_eq!(Dumps::COMPACT.write(&json!({"a": [1, 2]})), "{\"a\":[1,2]}");
        assert_eq!(dumps(&json!("\u{7f}\u{1f}~")), "\"\\u007f\\u001f~\"");
    }

    #[test]
    fn floats_read_like_python() {
        for (value, text) in [
            (1e-05, "1e-05"),
            (1e16, "1e+16"),
            (1.5e-7, "1.5e-07"),
            (123_456_789_012_345_678.0, "1.2345678901234568e+17"),
            (1e22, "1e+22"),
            (0.0001, "0.0001"),
            (12345.678, "12345.678"),
            (1e15, "1000000000000000.0"),
            (9.999e15, "9999000000000000.0"),
            (-0.0, "-0.0"),
            (0.0, "0.0"),
            (2.5, "2.5"),
            (-3.0, "-3.0"),
            (0.1, "0.1"),
            (2.5e-310, "2.5e-310"),
            (1.797_693_134_862_315_7e308, "1.7976931348623157e+308"),
            (f64::NAN, "nan"),
            (f64::NEG_INFINITY, "-inf"),
        ] {
            assert_eq!(float_repr(value), text, "{value}");
        }
        assert_eq!(repr(&json!(1e-05)), "1e-05");
        assert_eq!(dumps(&json!([1e16])), "[1e+16]");
    }

    #[test]
    fn unpacking_fails_like_python_3_11() {
        assert_eq!(
            single(Vec::<i32>::new()).unwrap_err().message,
            "ValueError: not enough values to unpack (expected 1, got 0)"
        );
        assert_eq!(
            single(vec![1, 2, 3]).unwrap_err().message,
            "ValueError: too many values to unpack (expected 1)"
        );
        assert_eq!(single(vec![7]).ok(), Some(7));
        assert_eq!(
            unpack_message(2, 1),
            "not enough values to unpack (expected 2, got 1)"
        );
    }

    #[test]
    fn lines_split_like_python() {
        assert_eq!(
            splitlines("a\r\nb\rc\nd\u{b}e\u{2028}f\n"),
            ["a", "b", "c", "d", "e", "f"]
        );
        assert_eq!(splitlines("a\n\nb"), ["a", "", "b"]);
        assert!(splitlines("").is_empty());
        assert_eq!(splitlines("\r"), [""]);
    }

    #[test]
    fn json_errors_read_like_python() {
        for (text, message) in [
            ("", "Expecting value: line 1 column 1 (char 0)"),
            ("abc", "Expecting value: line 1 column 1 (char 0)"),
            ("  ", "Expecting value: line 1 column 3 (char 2)"),
            ("[1,", "Expecting value: line 1 column 4 (char 3)"),
            ("[1 2]", "Expecting ',' delimiter: line 1 column 4 (char 3)"),
            (
                "{\"a\" 1}",
                "Expecting ':' delimiter: line 1 column 6 (char 5)",
            ),
            (
                "{",
                "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
            ),
            (
                "{\"a\": 1,}",
                "Expecting property name enclosed in double quotes: line 1 column 9 (char 8)",
            ),
            ("[1] x", "Extra data: line 1 column 5 (char 4)"),
            (
                "\"abc",
                "Unterminated string starting at: line 1 column 1 (char 0)",
            ),
            ("\"a\\qb\"", "Invalid \\escape: line 1 column 3 (char 2)"),
            ("nul", "Expecting value: line 1 column 1 (char 0)"),
            ("tx", "Expecting value: line 1 column 1 (char 0)"),
            (
                "{\"a\":\n  tru}",
                "Expecting value: line 2 column 3 (char 8)",
            ),
            ("[\"é\", x]", "Expecting value: line 1 column 7 (char 6)"),
            ("1.5.3", "Extra data: line 1 column 4 (char 3)"),
            ("-", "Expecting value: line 1 column 1 (char 0)"),
        ] {
            assert_eq!(
                json_loads(text).unwrap_err().message,
                format!("JSONDecodeError: {message}"),
                "{text:?}"
            );
        }
    }

    #[test]
    fn equality_crosses_numbers_and_booleans() {
        assert!(eq(&json!(1), &json!(1.0)));
        assert!(eq(&json!(true), &json!(1)));
        assert!(!eq(&json!("1"), &json!(1)));
        assert!(eq(&json!({"a": [1]}), &json!({"a": [1.0]})));
        assert_eq!(literal("[1, 2]"), json!([1, 2]));
        assert_eq!(literal("hello"), json!("hello"));
    }
}
