// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings paths and literal values as a Robot case writes them, ported from
//! `scripts/e2e/robot/battery/common/settings.py`.
//!
//! A path is dotted: `presentation.grace_period_policy`. A numeric part indexes
//! a list and `candidates[Alice]` picks the list item whose English name is
//! Alice. Some stored settings are JSON text inside JSON (the event's
//! `results_website`); reading or writing below such a value decodes it
//! transparently and keeps it text. `None` stands for Python's `MISSING`.

use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value as Json};

use super::py::{self, Dumps};
use crate::library::Failure;

/// A value as written in a case: JSON when it parses, otherwise plain text.
pub use super::py::literal;

/// The English name: `name`, `name_i18n.en` or `presentation.i18n.en.name`, the first not empty.
pub fn english_name(item: &Json) -> Option<Json> {
    let object = item.as_object()?;
    let truthy = |value: Option<&Json>| value.filter(|v| !is_falsy(v)).cloned();
    let presentation = object.get("presentation").filter(|p| !is_falsy(p));
    let i18n = presentation
        .and_then(|p| p.get("i18n"))
        .filter(|i| !is_falsy(i))
        .and_then(|i| i.get("en"))
        .filter(|e| !is_falsy(e));
    truthy(object.get("name"))
        .or_else(|| {
            truthy(
                object
                    .get("name_i18n")
                    .filter(|n| !is_falsy(n))
                    .and_then(|n| n.get("en")),
            )
        })
        .or_else(|| i18n.and_then(|e| e.get("name")).cloned())
}

/// Python truthiness of a JSON value.
pub fn is_falsy(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::Bool(flag) => !flag,
        Json::Number(number) => number.as_f64() == Some(0.0),
        Json::String(text) => text.is_empty(),
        Json::Array(items) => items.is_empty(),
        Json::Object(map) => map.is_empty(),
    }
}

fn named(item: &Json, name: &str) -> bool {
    english_name(item).is_some_and(|english| english == Json::String(name.to_string()))
}

/// The parts of a path: key and optional `[name]`.
///
/// # Errors
/// When a part cannot be read.
pub fn parts(path: &str) -> Result<Vec<(String, Option<String>)>, Failure> {
    static PART: OnceLock<Regex> = OnceLock::new();
    let pattern = PART.get_or_init(|| {
        Regex::new(r"^(?P<key>[^\[\]]+)(?:\[(?P<name>[^\]]+)\])?$").expect("valid")
    });
    path.split('.')
        .map(|part| {
            let captures = pattern.captures(part).ok_or_else(|| {
                py::value_error(format!("Unreadable settings path {}", py::repr_str(path)))
            })?;
            Ok((
                captures["key"].to_string(),
                captures.name("name").map(|m| m.as_str().to_string()),
            ))
        })
        .collect()
}

fn child(container: &Json, key: &str, name: Option<&str>) -> Option<Json> {
    let decoded;
    let container = match container {
        Json::String(text) => {
            decoded = serde_json::from_str::<Json>(text).ok()?;
            &decoded
        }
        other => other,
    };
    let value = match container {
        Json::Array(items) => {
            if !key.bytes().all(|b| b.is_ascii_digit()) || key.is_empty() {
                return None;
            }
            items.get(key.parse::<usize>().ok()?)?.clone()
        }
        Json::Object(map) => map.get(key)?.clone(),
        _ => return None,
    };
    match name {
        None => Some(value),
        Some(name) => {
            let items = match &value {
                Json::Array(items) => items.clone(),
                Json::Null => Vec::new(),
                _ => return None,
            };
            let matches: Vec<Json> = items.into_iter().filter(|item| named(item, name)).collect();
            (matches.len() == 1).then(|| matches.into_iter().next().expect("one"))
        }
    }
}

/// The value at `path`, or `None` when any part is absent.
///
/// # Errors
/// When the path cannot be read.
pub fn read(document: &Json, path: &str) -> Result<Option<Json>, Failure> {
    let mut value = document.clone();
    for (key, name) in parts(path)? {
        match child(&value, &key, name.as_deref()) {
            Some(next) => value = next,
            None => return Ok(None),
        }
    }
    Ok(Some(value))
}

fn write_parts(
    container: &mut Json,
    parts: &[(String, Option<String>)],
    value: Option<&Json>,
) -> Result<(), Failure> {
    let Some(((key, name), rest)) = parts.split_first() else {
        return Ok(());
    };
    if let Json::String(text) = container {
        let mut decoded: Json = py::json_loads(text)?;
        write_parts(&mut decoded, parts, value)?;
        *container = Json::String(Dumps::COMPACT.write(&decoded));
        return Ok(());
    }
    if let Some(name) = name {
        let list = container
            .get_mut(key.as_str())
            .and_then(Json::as_array_mut)
            .ok_or_else(|| py::key_error(key))?;
        let indexes: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|(_, item)| named(item, name))
            .map(|(i, _)| i)
            .collect();
        if indexes.len() != 1 {
            return Err(Failure::fail(format!(
                "KeyError: {}",
                py::repr_str(&format!("No single {key} item named {name}"))
            )));
        }
        let index = indexes[0];
        if !rest.is_empty() {
            return write_parts(&mut list[index], rest, value);
        }
        match value {
            None => {
                list.remove(index);
            }
            Some(value) => list[index] = value.clone(),
        }
        return Ok(());
    }
    match container {
        Json::Array(items) => {
            let slot: usize = key.parse().map_err(|_| {
                py::value_error(format!(
                    "invalid literal for int() with base 10: {}",
                    py::repr_str(key)
                ))
            })?;
            if slot >= items.len() {
                return Err(Failure::fail("IndexError: list index out of range"));
            }
            if rest.is_empty() {
                match value {
                    None => {
                        items.remove(slot);
                    }
                    Some(value) => items[slot] = value.clone(),
                }
                return Ok(());
            }
            write_parts(&mut items[slot], rest, value)
        }
        Json::Object(map) => {
            if rest.is_empty() {
                match value {
                    None => {
                        map.shift_remove(key);
                    }
                    Some(value) => {
                        map.insert(key.clone(), value.clone());
                    }
                }
                return Ok(());
            }
            let entry = map.entry(key.clone()).or_insert(Json::Null);
            if entry.is_null() {
                *entry = json!({});
            }
            write_parts(entry, rest, value)
        }
        other => Err(Failure::fail(format!(
            "TypeError: cannot set {key} on {}",
            py::repr(other)
        ))),
    }
}

/// Sets `path` to `value`, creating objects on the way; `None` removes it.
///
/// # Errors
/// When the path cannot be written.
pub fn write(document: &mut Json, path: &str, value: Option<&Json>) -> Result<(), Failure> {
    write_parts(document, &parts(path)?, value)
}

/// A value for a message: `absent`, or sorted JSON.
pub fn show(value: Option<&Json>) -> String {
    match value {
        None => "absent".into(),
        Some(value) => Dumps::SORTED.write(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_reach_named_items_and_json_text() {
        let mut document = json!({
            "candidates": [{"name": "Alice", "x": 1}, {"presentation": {"i18n": {"en": {"name": "Bob"}}}, "x": 2}],
            "results_website": "{\"enabled\":false}",
            "list": [10, 20],
        });
        assert_eq!(
            read(&document, "candidates[Bob].x").expect("path"),
            Some(json!(2))
        );
        assert_eq!(
            read(&document, "results_website.enabled").expect("path"),
            Some(json!(false))
        );
        assert_eq!(read(&document, "list.1").expect("path"), Some(json!(20)));
        assert_eq!(read(&document, "list.5").expect("path"), None);
        write(&mut document, "results_website.enabled", Some(&json!(true))).expect("write");
        assert_eq!(document["results_website"], json!("{\"enabled\":true}"));
        write(&mut document, "candidates[Alice]", None).expect("write");
        assert_eq!(document["candidates"].as_array().map(Vec::len), Some(1));
        write(&mut document, "new.deep.key", Some(&json!("v"))).expect("write");
        assert_eq!(
            show(read(&document, "new").expect("path").as_ref()),
            "{\"deep\": {\"key\": \"v\"}}"
        );
    }

    // Ported from BatterySettingsTests in scripts/e2e/test_robot.py. settings.literal
    // is py::literal in the port.

    use crate::libraries::fixtures;
    use crate::libraries::py::literal;

    #[test]
    fn case_values_are_json_when_they_parse() {
        assert_eq!(literal("2"), json!(2));
        assert_eq!(literal("true"), json!(true));
        assert_eq!(literal("null"), Json::Null);
        assert_eq!(literal("\"2\""), json!("2"));
        assert_eq!(literal("no-grace-period"), json!("no-grace-period"));
    }

    #[test]
    fn paths_reach_lists_named_items_and_embedded_json() {
        let mut document =
            fixtures::council_event("http://localhost:3000", "paths").expect("fixture");
        let event = &mut document["election_event"];
        let status = "presentation.results_website.status";
        assert_eq!(read(event, status).expect("path"), Some(json!("disabled")));
        write(event, status, Some(&json!("enabled"))).expect("write");
        assert!(event["presentation"]["results_website"].is_string());
        assert_eq!(read(event, status).expect("path"), Some(json!("enabled")));
        let bob = read(&document, "candidates[Bob]")
            .expect("path")
            .expect("Bob");
        assert_eq!(fixtures::display_name(&bob), Some("Bob"));
        assert_eq!(
            read(&document, "contests.0.max_votes").expect("path"),
            Some(json!(1))
        );
        assert_eq!(read(&document, "contests.5.max_votes").expect("path"), None);
        write(
            &mut document,
            "elections.0.presentation.grace_period_secs",
            None,
        )
        .expect("write");
        assert!(document["elections"][0]["presentation"]
            .get("grace_period_secs")
            .is_none());
    }

    #[test]
    fn writing_below_a_null_creates_the_object() {
        let mut item = json!({"presentation": null});
        write(
            &mut item,
            "presentation.voting_period_end",
            Some(&json!("allowed")),
        )
        .expect("write");
        assert_eq!(
            item,
            json!({"presentation": {"voting_period_end": "allowed"}})
        );
    }
}
