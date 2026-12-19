// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The credit split: which kinds of named case each row and level has.
//!
//! A level can be observed at runtime (a portal, service, tally or core-library
//! case), only through the admin form, only by a storage read-back, by a
//! refusal, or be unreachable. The split never changes a row state; it shows
//! where behaviour rests on the admin form or on storage alone. It counts every
//! case the evidence names that its suite has and that did not fail or skip in
//! this run: a case not run here still names how the level is observed, but a
//! failed or skipped one observed nothing.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value as Json};

use super::{strength, Entry};

/// Observed in a portal, service, tally or core-library case.
pub const RUNTIME: &str = "runtime";
/// Observed only in the admin form.
pub const ADMIN: &str = "admin";
/// Written and read back, or shown to change nothing.
pub const STORAGE: &str = "storage";
/// Refused by the product.
pub const REFUSAL: &str = "refusal";
/// The credit kinds, in report order.
pub const CREDIT_KINDS: [&str; 4] = [RUNTIME, ADMIN, STORAGE, REFUSAL];

/// The state of a level with runtime behaviour.
pub const STATE_RUNTIME: &str = "runtime";
/// The state of a level the product refuses.
pub const STATE_REFUSED: &str = "refused";
/// The state of a level with an unreachable record.
pub const STATE_UNREACHABLE: &str = "unreachable";
/// The state of a level observed only through the admin form.
pub const STATE_ADMIN_ONLY: &str = "admin-only";
/// The state of a level only read back from storage.
pub const STATE_STORAGE_ONLY: &str = "storage-only";
/// The state of a level without any case or record.
pub const STATE_MISSING: &str = "missing";
/// The states, strongest first.
pub const SPLIT_STATES: [&str; 6] = [
    STATE_RUNTIME,
    STATE_REFUSED,
    STATE_UNREACHABLE,
    STATE_ADMIN_ONLY,
    STATE_STORAGE_ONLY,
    STATE_MISSING,
];

const ADMIN_LAYER: &str = "admin-authoring";
/// The entry classes that earn no credit: a case its suite lacks, and a case
/// that failed or was skipped in this run.
const NO_CREDIT: [&str; 3] = ["missing case", "failed", "skipped"];

/// What the named cases of one row or level show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Split {
    /// The credit kinds, from [`CREDIT_KINDS`].
    pub credits: BTreeSet<&'static str>,
    /// An unreachable record's rationale, if any.
    pub unreachable: Option<String>,
    /// The named cases: suite and name.
    pub cases: BTreeSet<(String, String)>,
}

impl Split {
    /// Adds another row's or entry's split, as for an enum mapped by two rows.
    pub fn merge(&mut self, other: &Split) {
        self.credits.extend(other.credits.iter().copied());
        if self.unreachable.is_none() {
            self.unreachable.clone_from(&other.unreachable);
        }
        self.cases.extend(other.cases.iter().cloned());
    }

    /// The strongest state, from [`SPLIT_STATES`].
    pub fn state(&self) -> &'static str {
        if self.credits.contains(RUNTIME) {
            STATE_RUNTIME
        } else if self.credits.contains(REFUSAL) {
            STATE_REFUSED
        } else if self.unreachable.is_some() {
            STATE_UNREACHABLE
        } else if self.credits.contains(ADMIN) {
            STATE_ADMIN_ONLY
        } else if self.credits.contains(STORAGE) {
            STATE_STORAGE_ONLY
        } else {
            STATE_MISSING
        }
    }

    /// The credit kinds in report order.
    pub fn credit_list(&self) -> Vec<&'static str> {
        CREDIT_KINDS
            .iter()
            .copied()
            .filter(|kind| self.credits.contains(kind))
            .collect()
    }

    /// The split as row-states.json writes it.
    pub fn json(&self) -> Json {
        json!({"credits": self.credit_list(), "state": self.state()})
    }
}

/// The credit kind of one entry naming a case, or `None` for an unreachable
/// record, a case its suite does not have, or a case that failed or was
/// skipped in this run.
pub fn credit_kind(entry: &Entry) -> Option<&'static str> {
    if entry.case.is_none() || NO_CREDIT.iter().any(|class| entry.class_is(class)) {
        return None;
    }
    match strength(entry) {
        "refusal" => Some(REFUSAL),
        "stored" => Some(STORAGE),
        "behaviour" if entry.is("layer", ADMIN_LAYER) => Some(ADMIN),
        "behaviour" => Some(RUNTIME),
        _ => None,
    }
}

/// The split of the entries that apply: for a level, its own entries and a
/// whole-row unreachable record; for a row, every entry.
pub fn split_of<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Split {
    let mut split = Split::default();
    for entry in entries {
        if entry.is("state", "unreachable") {
            if split.unreachable.is_none() {
                split.unreachable = Some(entry.text("rationale").to_string());
            }
            continue;
        }
        let Some(kind) = credit_kind(entry) else {
            continue;
        };
        split.credits.insert(kind);
        if let (Some(suite), Some(case)) = (
            entry.get("suite").and_then(Json::as_str),
            entry.get("case").and_then(Json::as_str),
        ) {
            split.cases.insert((suite.to_string(), case.to_string()));
        }
    }
    split
}

/// The split of one finite level of a row.
pub fn level_split(entries: &[Entry], level: &str) -> Split {
    split_of(entries.iter().filter(|entry| {
        entry.value_is(level) || (entry.whole() && entry.is("state", "unreachable"))
    }))
}

/// Each level's split, as row-states.json's `level_credits`.
pub fn levels_json(splits: &[(String, Split)]) -> Json {
    Json::Object(
        splits
            .iter()
            .map(|(level, split)| (level.clone(), split.json()))
            .collect::<Map<String, Json>>(),
    )
}
