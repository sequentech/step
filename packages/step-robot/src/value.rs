// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Values held by Robot variables and passed to keywords.
//!
//! Robot Framework variables hold Python objects. The test data in this
//! repository only uses strings, lists, dictionaries, numbers, booleans and
//! `None`, plus objects that a library hands back to itself. `Opaque` carries
//! the latter without the runner knowing their type.

use std::any::Any;
use std::fmt;
use std::rc::Rc;

use indexmap::IndexMap;

/// A Robot variable value.
#[derive(Clone)]
pub enum Value {
    /// Python `None`.
    None,
    /// `${TRUE}` or `${FALSE}`.
    Bool(bool),
    /// An integer such as `${42}`.
    Int(i64),
    /// A float such as `${1.5}`.
    Float(f64),
    /// Any string.
    Str(String),
    /// A list, from `@{name}` or returned by a keyword.
    List(Vec<Value>),
    /// A dictionary, from `&{name}` or returned by a keyword. Order is kept.
    Dict(IndexMap<String, Value>),
    /// A library object the runner passes through unchanged.
    Opaque(Rc<dyn Any>),
}

impl Value {
    /// A string value.
    pub fn str(text: impl Into<String>) -> Self {
        Value::Str(text.into())
    }

    /// The value as Python's `str()` would render it.
    pub fn to_robot_string(&self) -> String {
        match self {
            Value::None => "None".into(),
            Value::Bool(true) => "True".into(),
            Value::Bool(false) => "False".into(),
            Value::Int(number) => number.to_string(),
            Value::Float(number) => python_float(*number),
            Value::Str(text) => text.clone(),
            Value::List(items) => {
                let items: Vec<String> = items.iter().map(Value::repr).collect();
                format!("[{}]", items.join(", "))
            }
            Value::Dict(items) => {
                let items: Vec<String> = items
                    .iter()
                    .map(|(key, value)| format!("{}: {}", python_repr(key), value.repr()))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            Value::Opaque(_) => "<object>".into(),
        }
    }

    /// The value as Python's `repr()` would render it.
    pub fn repr(&self) -> String {
        match self {
            Value::Str(text) => python_repr(text),
            other => other.to_robot_string(),
        }
    }

    /// Python truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Value::None => false,
            Value::Bool(flag) => *flag,
            Value::Int(number) => *number != 0,
            Value::Float(number) => *number != 0.0,
            Value::Str(text) => !text.is_empty(),
            Value::List(items) => !items.is_empty(),
            Value::Dict(items) => !items.is_empty(),
            Value::Opaque(_) => true,
        }
    }

    /// The string inside, if this is a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(text) => Some(text),
            _ => None,
        }
    }

    /// Python equality for the types the test data uses.
    pub fn python_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::None, Value::None) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            #[allow(clippy::cast_precision_loss)]
            (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => {
                (*a as f64) == *b
            }
            (Value::Bool(a), Value::Int(b)) | (Value::Int(b), Value::Bool(a)) => {
                i64::from(*a) == *b
            }
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::List(a), Value::List(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.python_eq(y))
            }
            (Value::Dict(a), Value::Dict(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .all(|(key, x)| b.get(key).is_some_and(|y| x.python_eq(y)))
            }
            (Value::Opaque(a), Value::Opaque(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.repr())
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Value::Str(text.into())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Value::Str(text)
    }
}

impl From<bool> for Value {
    fn from(flag: bool) -> Self {
        Value::Bool(flag)
    }
}

impl From<i64> for Value {
    fn from(number: i64) -> Self {
        Value::Int(number)
    }
}

/// Python's `repr()` of a string: single quotes unless the text holds one and no double quote.
pub fn python_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for character in text.chars() {
        match character {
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

/// Python's `str()` of a float.
fn python_float(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() < 1e16 {
        format!("{number:.1}")
    } else if number.is_nan() {
        "nan".into()
    } else if number.is_infinite() {
        if number > 0.0 {
            "inf".into()
        } else {
            "-inf".into()
        }
    } else {
        format!("{number}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_like_python() {
        let list = Value::List(vec![Value::str("a"), Value::Int(1), Value::None]);
        assert_eq!(list.to_robot_string(), "['a', 1, None]");
        assert_eq!(python_repr("it's"), "\"it's\"");
        assert_eq!(Value::Float(2.0).to_robot_string(), "2.0");
        assert_eq!(Value::Bool(true).to_robot_string(), "True");
    }
}
