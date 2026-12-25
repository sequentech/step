// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Variable scopes and the replacement of `${scalar}`, `@{list}` and `&{dict}` in data.

use indexmap::IndexMap;

use crate::names::{is_escaped, matching_brace, normalize};
use crate::value::Value;

/// One scope of variables, keyed by normalized name.
#[derive(Clone, Default, Debug)]
pub struct Scope {
    values: IndexMap<String, Value>,
}

impl Scope {
    /// Sets a variable by its bare name (without decoration).
    pub fn set(&mut self, name: &str, value: Value) {
        self.values.insert(normalize(name), value);
    }

    /// Looks a bare name up.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(&normalize(name))
    }

    /// Whether the scope holds a bare name.
    pub fn contains(&self, name: &str) -> bool {
        self.values.contains_key(&normalize(name))
    }
}

/// The variable scopes visible to the running step.
#[derive(Clone, Default, Debug)]
pub struct Variables {
    /// Command-line and built-in variables.
    pub global: Scope,
    /// One scope per running suite, innermost last.
    pub suites: Vec<Scope>,
    /// The running test's scope (`Set Test Variable`).
    pub test: Option<Scope>,
    /// One scope per running test body or user keyword, innermost last.
    pub locals: Vec<Scope>,
}

/// A data cell after variable replacement in an argument list.
#[derive(Clone, Debug)]
pub enum Arg {
    /// A positional value.
    Positional(Value),
    /// A named value, from `&{dict}` expansion.
    Named(String, Value),
}

/// The decoration of a variable reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Scalar,
    List,
    Dict,
    Env,
}

/// One variable reference found in a string.
#[derive(Debug)]
struct Match {
    start: usize,
    end: usize,
    kind: Kind,
    name: String,
    items: Vec<String>,
}

/// Finds the first unescaped variable reference at or after `from`.
fn find_variable(text: &str, from: usize) -> Option<Match> {
    let bytes = text.as_bytes();
    let mut index = from;
    while index + 1 < bytes.len() {
        let kind = match bytes[index] {
            b'$' => Some(Kind::Scalar),
            b'@' => Some(Kind::List),
            b'&' => Some(Kind::Dict),
            b'%' => Some(Kind::Env),
            _ => None,
        };
        if let Some(kind) = kind {
            if bytes[index + 1] == b'{' && !is_escaped(text, index) {
                if let Some(close) = matching_brace(text, index + 1) {
                    let name = text[index + 2..close].to_string();
                    let mut end = close + 1;
                    let mut items = Vec::new();
                    if kind != Kind::Env {
                        while text.as_bytes().get(end) == Some(&b'[') {
                            let Some(item_end) = find_item_end(text, end) else {
                                break;
                            };
                            items.push(text[end + 1..item_end].to_string());
                            end = item_end + 1;
                        }
                    }
                    return Some(Match {
                        start: index,
                        end,
                        kind,
                        name,
                        items,
                    });
                }
            }
        }
        index += 1;
    }
    None
}

fn find_item_end(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, character) in text[open..].char_indices() {
        match character {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Robot's backslash unescaping of a data cell.
pub fn unescape(text: &str) -> String {
    if !text.contains('\\') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match chars.next() {
            None => {}
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(kind @ ('x' | 'u' | 'U')) => {
                let width = match kind {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let digits: String = chars.clone().take(width).collect();
                match (digits.len() == width)
                    .then(|| {
                        u32::from_str_radix(&digits, 16)
                            .ok()
                            .and_then(char::from_u32)
                    })
                    .flatten()
                {
                    Some(decoded) => {
                        out.push(decoded);
                        for _ in 0..width {
                            chars.next();
                        }
                    }
                    None => out.push(kind),
                }
            }
            Some(other) => out.push(other),
        }
    }
    out
}

/// A built-in variable that needs no scope: numbers and literals.
fn literal(name: &str) -> Option<Value> {
    let trimmed = name.trim();
    let normalized = normalize(trimmed);
    match normalized.as_str() {
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        "none" => return Some(Value::None),
        "empty" => return Some(Value::Str(String::new())),
        "space" => return Some(Value::Str(" ".into())),
        "\\n" => return Some(Value::Str("\n".into())),
        _ => {}
    }
    let (negative, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed),
    };
    let lower = digits.to_ascii_lowercase().replace('_', "");
    let parsed = if let Some(hex) = lower.strip_prefix("0x") {
        i64::from_str_radix(hex, 16).ok()
    } else if let Some(octal) = lower.strip_prefix("0o") {
        i64::from_str_radix(octal, 8).ok()
    } else if let Some(binary) = lower.strip_prefix("0b") {
        i64::from_str_radix(binary, 2).ok()
    } else {
        lower.parse::<i64>().ok()
    };
    if let Some(number) = parsed {
        return Some(Value::Int(if negative { -number } else { number }));
    }
    if !lower.is_empty()
        && lower
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '+' | '-'))
    {
        if let Ok(number) = lower.parse::<f64>() {
            return Some(Value::Float(if negative { -number } else { number }));
        }
    }
    None
}

impl Variables {
    /// Looks up a bare variable name in all visible scopes.
    pub fn get(&self, name: &str) -> Option<Value> {
        if let Some(value) = self.locals.last().and_then(|scope| scope.get(name)) {
            return Some(value.clone());
        }
        if let Some(value) = self.test.as_ref().and_then(|scope| scope.get(name)) {
            return Some(value.clone());
        }
        if let Some(value) = self.suites.last().and_then(|scope| scope.get(name)) {
            return Some(value.clone());
        }
        if let Some(value) = self.global.get(name) {
            return Some(value.clone());
        }
        literal(name)
    }

    /// Sets a variable in the innermost local scope.
    pub fn set_local(&mut self, name: &str, value: Value) {
        match self.locals.last_mut() {
            Some(scope) => scope.set(name, value),
            None => match self.suites.last_mut() {
                Some(scope) => scope.set(name, value),
                None => self.global.set(name, value),
            },
        }
    }

    /// The value of a reference, with item access applied.
    fn resolve(&self, found: &Match) -> Result<Value, String> {
        if found.kind == Kind::Env {
            let (name, default) = match found.name.split_once('=') {
                Some((name, default)) => (name, Some(default)),
                None => (found.name.as_str(), None),
            };
            return match (std::env::var(name), default) {
                (Ok(value), _) => Ok(Value::Str(value)),
                (Err(_), Some(default)) => Ok(Value::Str(self.replace_string(default)?)),
                (Err(_), None) => Err(format!("Environment variable '%{{{name}}}' not found.")),
            };
        }
        // Inline Python evaluation: ${{expression}}.
        if let Some(expression) = found
            .name
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            let decorated = match found.kind {
                Kind::List => format!("@{{{}}}", found.name),
                Kind::Dict => format!("&{{{}}}", found.name),
                _ => format!("${{{}}}", found.name),
            };
            let mut value = crate::expr::evaluate(expression, self)
                .map_err(|error| format!("Resolving variable '{decorated}' failed: {error}"))?;
            for item in &found.items {
                let key = self.replace_scalar(item)?;
                value = item_of(&value, &key, &decorated)?;
            }
            return Ok(value);
        }
        // A name may itself contain variables, e.g. ${greeting ${name}}.
        let name = if found.name.contains('{') {
            self.replace_string(&found.name)?
        } else {
            found.name.clone()
        };
        let decorated = match found.kind {
            Kind::Scalar => format!("${{{name}}}"),
            Kind::List => format!("@{{{name}}}"),
            Kind::Dict => format!("&{{{name}}}"),
            Kind::Env => unreachable!("handled above"),
        };
        let mut value = match self.get(&name) {
            Some(value) => value,
            None => {
                // `@{EMPTY}` and `&{EMPTY}` are empty containers.
                if normalize(&name) == "empty" {
                    match found.kind {
                        Kind::List => Value::List(Vec::new()),
                        Kind::Dict => Value::Dict(IndexMap::new()),
                        _ => Value::Str(String::new()),
                    }
                } else {
                    return Err(format!("Variable '{decorated}' not found."));
                }
            }
        };
        for item in &found.items {
            let key = self.replace_scalar(item)?;
            value = item_of(&value, &key, &decorated)?;
        }
        Ok(value)
    }

    /// Replaces variables in a cell. A cell that is exactly one variable keeps the value's type.
    ///
    /// # Errors
    /// When a variable is not found.
    pub fn replace_scalar(&self, text: &str) -> Result<Value, String> {
        if let Some(found) = find_variable(text, 0) {
            if found.start == 0 && found.end == text.len() {
                let value = self.resolve(&found)?;
                return Ok(match (found.kind, value) {
                    (Kind::List, value @ Value::List(_)) => value,
                    (Kind::List, other) => {
                        return Err(format!(
                            "Value of variable '@{{{}}}' is not list or list-like: {}",
                            found.name,
                            other.repr()
                        ))
                    }
                    (_, value) => value,
                });
            }
        }
        self.replace_string(text).map(Value::Str)
    }

    /// Replaces every variable in `text` with its string form and unescapes the rest.
    ///
    /// # Errors
    /// When a variable is not found.
    pub fn replace_string(&self, text: &str) -> Result<String, String> {
        let mut out = String::new();
        let mut position = 0;
        while let Some(found) = find_variable(text, position) {
            out.push_str(&unescape(&text[position..found.start]));
            let value = self.resolve(&found)?;
            out.push_str(&value.to_robot_string());
            position = found.end;
        }
        out.push_str(&unescape(&text[position..]));
        Ok(out)
    }

    /// Replaces variables in a list of argument cells, expanding `@{list}` and `&{dict}`.
    ///
    /// # Errors
    /// When a variable is not found or has the wrong type.
    pub fn replace_args(&self, cells: &[String]) -> Result<Vec<Arg>, String> {
        let mut out = Vec::with_capacity(cells.len());
        for cell in cells {
            if let Some(found) = find_variable(cell, 0) {
                if found.start == 0 && found.end == cell.len() {
                    match found.kind {
                        Kind::List => {
                            match self.resolve(&found)? {
                                Value::List(items) => {
                                    out.extend(items.into_iter().map(Arg::Positional))
                                }
                                other => {
                                    return Err(format!(
                                        "Value of variable '@{{{}}}' is not list or list-like: {}",
                                        found.name,
                                        other.repr()
                                    ))
                                }
                            }
                            continue;
                        }
                        Kind::Dict => {
                            match self.resolve(&found)? {
                                Value::Dict(items) => {
                                    out.extend(items.into_iter().map(|(key, value)| Arg::Named(key, value)));
                                }
                                other => {
                                    return Err(format!(
                                        "Value of variable '&{{{}}}' is not dictionary or dictionary-like: {}",
                                        found.name,
                                        other.repr()
                                    ))
                                }
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
            }
            out.push(Arg::Positional(self.replace_scalar(cell)?));
        }
        Ok(out)
    }
}

/// Whether a cell is exactly one `@{list}` or `&{dict}` reference.
pub fn is_collection_reference(cell: &str) -> bool {
    find_variable(cell, 0).is_some_and(|found| {
        found.start == 0 && found.end == cell.len() && matches!(found.kind, Kind::List | Kind::Dict)
    })
}

/// Whether text contains any variable reference.
pub fn contains_variable(text: &str) -> bool {
    find_variable(text, 0).is_some()
}

/// The bare name of a decorated variable such as `${name}`, and its decoration.
pub fn bare_name(decorated: &str) -> Option<(char, &str)> {
    let decoration = decorated.chars().next()?;
    let inner = decorated.get(2..decorated.len().checked_sub(1)?)?;
    (matches!(decoration, '$' | '@' | '&')
        && decorated.get(1..2) == Some("{")
        && decorated.ends_with('}'))
    .then_some((decoration, inner))
}

fn item_of(value: &Value, key: &Value, decorated: &str) -> Result<Value, String> {
    match value {
        Value::List(items) => {
            let text = key.to_robot_string();
            let index: i64 = text
                .trim()
                .parse()
                .map_err(|_| format!("List '{decorated}' used with invalid index '{text}'."))?;
            let length = i64::try_from(items.len()).unwrap_or(i64::MAX);
            let position = if index < 0 { length + index } else { index };
            usize::try_from(position)
                .ok()
                .and_then(|position| items.get(position))
                .cloned()
                .ok_or_else(|| format!("List '{decorated}' has no item in index {index}."))
        }
        Value::Dict(items) => {
            let text = key.to_robot_string();
            items
                .get(&text)
                .cloned()
                .ok_or_else(|| format!("Dictionary '{decorated}' has no key '{text}'."))
        }
        Value::Str(text) => {
            let key = key.to_robot_string();
            let index: i64 = key
                .trim()
                .parse()
                .map_err(|_| format!("String '{decorated}' used with invalid index '{key}'."))?;
            let chars: Vec<char> = text.chars().collect();
            let length = i64::try_from(chars.len()).unwrap_or(i64::MAX);
            let position = if index < 0 { length + index } else { index };
            usize::try_from(position)
                .ok()
                .and_then(|position| chars.get(position))
                .map(|c| Value::Str(c.to_string()))
                .ok_or_else(|| format!("String '{decorated}' has no item in index {index}."))
        }
        other => Err(format!(
            "Variable '{decorated}' is {} and has no items.",
            other.repr()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables() -> Variables {
        let mut variables = Variables::default();
        variables.global.set("name", Value::str("Alice"));
        variables.global.set("Period End", Value::str("allowed"));
        variables
            .global
            .set("list", Value::List(vec![Value::str("a"), Value::str("b")]));
        let mut dict = IndexMap::new();
        dict.insert("Mayor".to_string(), Value::str("A"));
        variables.global.set("Ada", Value::Dict(dict));
        variables
    }

    #[test]
    fn replaces_scalars_lists_and_items() {
        let variables = variables();
        assert_eq!(
            variables
                .replace_string("Hi ${NAME}, ${period_end}")
                .expect("ok"),
            "Hi Alice, allowed"
        );
        assert!(matches!(
            variables.replace_scalar("${list}").expect("ok"),
            Value::List(_)
        ));
        assert_eq!(variables.replace_string("${list}[1]").expect("ok"), "b");
        assert_eq!(variables.replace_string("${Ada}[Mayor]").expect("ok"), "A");
        assert_eq!(
            variables.replace_string(r"\${name} a\=b").expect("ok"),
            "${name} a=b"
        );
        assert_eq!(
            variables.replace_string("${EMPTY}x${SPACE}").expect("ok"),
            "x "
        );
        assert!(matches!(
            variables.replace_scalar("${42}").expect("ok"),
            Value::Int(42)
        ));
        assert!(variables.replace_string("${missing}").is_err());
    }

    #[test]
    fn evaluates_inline_python_expressions() {
        // publication_stack.robot: "alias": "${{'a' * 121}}".
        let variables = variables();
        assert_eq!(
            variables
                .replace_string(r#"{"alias": "${{'a' * 3}}"}"#)
                .expect("ok"),
            r#"{"alias": "aaa"}"#
        );
        assert!(matches!(
            variables
                .replace_scalar("${{len('d' * 1001)}}")
                .expect("ok"),
            Value::Int(1001)
        ));
        assert_eq!(
            variables.replace_string("${{$name * 2}}").expect("ok"),
            "AliceAlice"
        );
        assert!(variables.replace_string("${{1 + 1}}").is_err());
    }

    #[test]
    fn expands_collections_in_arguments() {
        let variables = variables();
        let args = variables
            .replace_args(&["@{list}".into(), "&{Ada}".into(), "x".into()])
            .expect("ok");
        assert_eq!(args.len(), 4);
        assert!(matches!(&args[2], Arg::Named(key, _) if key == "Mayor"));
    }
}
