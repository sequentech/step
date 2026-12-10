// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! One selector for the authoring workbook and the signed event archive.
//! It chooses a set of rows, not an event ID or a permission to run them.

use super::emit::member;
use super::problem::{Code, Problem};
use super::sheet::Row;
use std::collections::BTreeMap;

pub const COLUMN: &str = "election_event_type";
pub const SCOPED_PREFIX: &str = "scoped_dates_";

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleTarget {
    Live,
    Ert,
    Ftl,
}

impl ScheduleTarget {
    pub const ALL: [Self; 3] = [Self::Live, Self::Ert, Self::Ftl];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Ert => "ert",
            Self::Ftl => "ftl",
        }
    }

    pub fn from_row(row: &Row) -> Result<Option<Self>, Problem> {
        if !has_scope(row) {
            return Ok(None);
        }
        let text = row.text(COLUMN).unwrap_or_default().trim();
        Self::ALL
            .into_iter()
            .find(|target| text.eq_ignore_ascii_case(target.as_str()))
            .map(Some)
            .ok_or_else(|| {
                let at = row.origin(Some(COLUMN));
                Problem::error(Code::InvalidValue, at.to_string(),
                    "use live, ert or ftl, or leave the cell blank for all election events")
                    .at(&at)
            })
    }

    pub fn member_name(self, event_id: &str) -> String {
        format!("{SCOPED_PREFIX}{}-{event_id}.csv", self.as_str())
    }

    pub fn from_member_name(name: &str) -> Option<Self> {
        let (kind, id) = name
            .strip_prefix(SCOPED_PREFIX)?
            .strip_suffix(".csv")?
            .split_once('-')?;
        if id.is_empty() || id.contains(['/', '\\']) {
            return None;
        }
        Self::ALL.into_iter().find(|target| kind == target.as_str())
    }
}

pub fn has_scope(row: &Row) -> bool {
    row.get(COLUMN)
        .is_some_and(|v| !v.as_str().is_some_and(|s| s.trim().is_empty()))
}

/// One slot per action/Post in the receiving scheduler. A shared and a
/// target-specific row are not two versions of the same slot: reject the
/// overlap, naming both rows; never discard one or run it twice.
pub fn resolve_rows(
    rows: &[Row],
    target: ScheduleTarget,
) -> Result<Vec<Row>, Vec<Problem>> {
    let mut selected = Vec::new();
    let mut problems = Vec::new();
    let mut seen = BTreeMap::new();
    for row in rows {
        match ScheduleTarget::from_row(row) {
            Err(problem) => {
                problems.push(problem);
                continue;
            }
            Ok(Some(role)) if role != target => continue,
            _ => {}
        }
        let key = (
            row.text("election.external_id").unwrap_or_default().trim(),
            row.text("event_type")
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase()
                .replace([' ', '-'], "_"),
        );
        if let Some(first) = seen.get(&key) {
            let at = row.origin(Some(COLUMN));
            problems.push(Problem::error(Code::DuplicateId, at.to_string(), format!(
                "{} is already scheduled by row {first} for this Post or event in {}; a blank {COLUMN} applies to all events",
                key.1, target.as_str())).at(&at));
        } else {
            seen.insert(key, row.number);
            selected.push(row.clone());
        }
    }
    if problems.is_empty() {
        Ok(selected)
    } else {
        Err(problems)
    }
}

/// Return one member or none for an older package without a schedule.
/// An explicitly scoped package has a complete triplet (empty CSVs are
/// meaningful). A broken or mixed set must not fall back to a common row.
pub fn select_member<'a>(
    names: impl IntoIterator<Item = &'a str>,
    target: ScheduleTarget,
) -> Result<Option<&'a str>, String> {
    let mut legacy = Vec::new();
    let mut scoped = BTreeMap::new();
    let mut suffix = None;
    for name in names {
        if name.contains(member::SCHEDULED_EVENTS) {
            legacy.push(name);
        }
        if name
            .rsplit('/')
            .next()
            .is_some_and(|leaf| leaf.starts_with(SCOPED_PREFIX))
        {
            let role =
                ScheduleTarget::from_member_name(name).ok_or_else(|| {
                    format!("Invalid scoped schedule member: {name}")
                })?;
            let (_, id) = name.split_once('-').expect("checked member name");
            if suffix.replace(id).is_some_and(|seen| seen != id)
                || scoped.insert(role, name).is_some()
            {
                return Err("Scoped schedules must name each event type exactly once for the same event".into());
            }
        }
    }
    if scoped.is_empty() {
        return match legacy.as_slice() {
            [] => Ok(None),
            [one] if one.ends_with(".csv") => Ok(Some(*one)),
            _ => Err(format!("The package's event has {} scheduled-events files; exactly one CSV is expected", legacy.len())),
        };
    }
    if !legacy.is_empty() || scoped.len() != ScheduleTarget::ALL.len() {
        return Err("Expected live, ert and ftl scoped schedules, without a legacy scheduled-events file".into());
    }
    Ok(scoped.get(&target).copied())
}
