// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Only presentation-neutral, per-event copy may vary within a signed configuration.
//! In particular, the event's presentation is part of the common ballot design.

use super::companion::{CompanionEvent, CompanionEventsPolicy, CompanionRole};
use super::paths::{set_path, split_path};
use super::problem::{Code, Problem};
use super::schedule_scope::{has_scope, ScheduleTarget, COLUMN};
use super::sheet::Row;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const MEMBER: &str = "scoped_parameters.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopedParameter {
    target: ScheduleTarget,
    key: String,
    value: String,
}

fn companion(target: ScheduleTarget) -> Option<CompanionRole> {
    match target {
        ScheduleTarget::Ert => Some(CompanionRole::Rehearsal),
        ScheduleTarget::Ftl => Some(CompanionRole::FinalTest),
        ScheduleTarget::Live => None,
    }
}

fn supported(key: &str) -> bool {
    if matches!(
        key,
        "election_event.description" | "keycloak_event_realm.displayName"
    ) {
        return true;
    }
    let Some((locale, name)) = key
        .strip_prefix("keycloak_event_realm.localizationTexts.")
        .and_then(|rest| rest.split_once('.'))
    else {
        return false;
    };
    !locale.is_empty()
        && locale.len() <= 35
        && locale.split('-').all(|component| {
            !component.is_empty()
                && component.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        && matches!(
            name,
            "scanovateTipConnection"
                | "scanovateUploadProblemText"
                | "scanovateProblemText"
        )
}

fn check(key: &str, value: &str) -> Result<(), String> {
    if !supported(key) {
        return Err(format!("'{key}' cannot be scoped: choose event description, event realm display name, or supported plain-text Scanovate help"));
    }
    if value.trim().is_empty()
        || value.contains(['<', '>'])
        || value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(format!("'{key}' requires nonempty plain text (no markup or control characters)"));
    }
    Ok(())
}

/// With no scopes the legacy reader is untouched (including legacy duplicate semantics).
pub fn from_rows(
    rows: &[Row],
    companions: Option<CompanionEventsPolicy>,
) -> Result<Vec<ScopedParameter>, Problem> {
    if !rows.iter().any(has_scope) {
        return Ok(Vec::new());
    }
    let shared: BTreeMap<_, _> = rows
        .iter()
        .filter(|r| !has_scope(r) && r.get("value").is_some())
        .filter_map(|r| Some((r.text("key")?.trim(), r.number)))
        .collect();
    let mut seen = BTreeMap::new();
    let mut result = Vec::new();
    for row in rows.iter().filter(|r| has_scope(r)) {
        let fail = |column: &str, message: String| {
            let at = row.origin(Some(column));
            Problem::error(Code::InvalidValue, at.to_string(), message).at(&at)
        };
        let Some(target) = ScheduleTarget::from_row(row)? else {
            continue;
        };
        let key = row.text("key").map(str::trim).unwrap_or_default();
        if row.text("type").is_none_or(|kind| kind.trim() != "event") {
            return Err(fail("type", "only event Parameters may use election_event_type; settings are shared".into()));
        }
        if !supported(key) {
            return Err(fail(
                "key",
                format!("'{key}' is not a supported event-specific parameter"),
            ));
        }
        let value = row.text("value").ok_or_else(|| {
            fail(
                "value",
                "a scoped parameter needs a plain text value".into(),
            )
        })?;
        check(key, value).map_err(|e| fail("value", e))?;
        if let Some(first) =
            shared.get(key).or_else(|| seen.get(&(target, key)))
        {
            return Err(fail(COLUMN, format!("'{key}' is already set by row {first} for {}; a blank scope applies to all events", target.as_str())));
        }
        seen.insert((target, key), row.number);
        if let Some(policy) = companions {
            if companion(target)
                .is_some_and(|role| !policy.roles().contains(&role))
            {
                return Err(fail(
                    COLUMN,
                    format!(
                        "{} is not enabled for this plan",
                        target.as_str().to_ascii_uppercase()
                    ),
                ));
            }
        }
        result.push(ScopedParameter {
            target,
            key: key.into(),
            value: value.into(),
        });
    }
    Ok(result)
}

/// The same data and validation for preview and import. Validate the whole
/// member, not just the selected target, before an event can be created.
pub fn from_archive<'a>(
    members: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    declared: Option<&[CompanionEvent]>,
) -> Result<Vec<ScopedParameter>, String> {
    let mut matches = members
        .into_iter()
        .filter(|(name, _)| name.rsplit('/').next() == Some(MEMBER));
    let Some((name, bytes)) = matches.next() else {
        return Ok(Vec::new());
    };
    let declared = declared.ok_or("Scoped parameters require the complete signed configuration package, not an extracted event archive.")?;
    if name != MEMBER || matches.next().is_some() {
        return Err(format!("Expected exactly one root {MEMBER}"));
    }
    let rows: Vec<ScopedParameter> = serde_json::from_slice(bytes)
        .map_err(|e| format!("Invalid {MEMBER}: {e}"))?;
    if rows.is_empty() {
        return Err(format!("Empty {MEMBER}"));
    }
    let mut seen = BTreeSet::new();
    for row in &rows {
        check(&row.key, &row.value)?;
        if companion(row.target).is_some_and(|role| {
            !declared.iter().any(|event| event.role == role)
        }) {
            return Err(format!("Scoped parameter targets {}, which the signed package does not declare", row.target.as_str()));
        }
        if !seen.insert((row.target, &row.key)) {
            return Err(format!(
                "Duplicate '{}' for {}",
                row.key,
                row.target.as_str()
            ));
        }
    }
    Ok(rows)
}

fn require_root(document: &Value, key: &str) -> Result<(), String> {
    let root = key.split('.').next().unwrap_or_default();
    if !document.get(root).is_some_and(Value::is_object) {
        return Err(format!(
            "Scoped '{key}' requires a configured {root} in the signed event"
        ));
    }
    Ok(())
}

pub fn check_document(
    document: &Value,
    rows: &[ScopedParameter],
) -> Result<(), String> {
    for row in rows {
        require_root(document, &row.key)?;
        // An absent or null localization object can be populated with text; a
        // scalar can't. Check all targets before applying any of them.
        let mut parent = document;
        let path = split_path(&row.key);
        for key in &path[..path.len() - 1] {
            let Some(next) = parent.get(key) else { break };
            if next.is_null() {
                break;
            }
            if !next.is_object() {
                return Err(format!(
                    "Invalid object at '{key}' in '{}'",
                    row.key
                ));
            }
            parent = next;
        }
    }
    Ok(())
}

pub fn apply(
    document: &mut Value,
    rows: &[ScopedParameter],
    target: ScheduleTarget,
) -> Result<(), String> {
    check_document(document, rows)?;
    for row in rows.iter().filter(|row| row.target == target) {
        let root = document
            .as_object_mut()
            .ok_or_else(|| "Invalid signed event document".to_string())?;
        set_path(
            root,
            &split_path(&row.key),
            Value::String(row.value.clone()),
        )
        .map_err(|p| p.to_string())?;
    }
    Ok(())
}
