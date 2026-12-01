// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a transmission package reads, checked before it is made
//! (sequentech/meta#15538).
//!
//! The package takes the election event, the election and the area from the
//! records as they are now, and the contests and candidates from the completed
//! tally's original archive. Each must carry its MIRU fields. Instead of
//! stopping at the first missing one, the operator gets every problem at once,
//! each naming its level, the record and the field, never a field's value
//! (SBEI users, certificates and destinations are not repeated). Nothing is
//! repaired or inferred: a missing candidate affiliation stays missing.
//!
//! The checks require exactly what the package generator requires, so a
//! package that would have been made still is.

use super::eml_generator::*;

use crate::types::miru_plugin::{MiruCcsServer, MiruSbeiUser};
use sequent_core::ballot::{Annotations, Candidate, Contest};
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::types::hasura::core::{Area, Election, ElectionEvent};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::fmt;
use velvet::pipes::generate_reports::ReportData;

/// Where a problem is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    ElectionEvent,
    Election,
    Area,
    Contest,
    Candidate,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::ElectionEvent => "election event",
            Level::Election => "election",
            Level::Area => "area",
            Level::Contest => "contest (completed tally)",
            Level::Candidate => "candidate (completed tally)",
        })
    }
}

/// What is wrong with a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// The record has no annotations at all.
    NoAnnotations,
    /// The field is absent.
    Missing,
    /// The field is present but not text, as MIRU fields are kept.
    NotText,
    /// The field is text but not what the package needs (`expected`).
    Unreadable { expected: &'static str },
}

/// One field the package needs and cannot read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub level: Level,
    /// The record's name and id, as an operator finds it.
    pub record: String,
    /// The annotation key, or None for the whole annotations object.
    pub field: Option<String>,
    pub issue: Issue,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: ", self.level, self.record)?;
        match (&self.field, &self.issue) {
            (_, Issue::NoAnnotations) => f.write_str("has no MIRU annotations"),
            (Some(field), Issue::Missing) => write!(f, "{field} is missing"),
            (Some(field), Issue::NotText) => write!(f, "{field} is not stored as text"),
            (Some(field), Issue::Unreadable { expected }) => {
                write!(f, "{field} is not {expected}")
            }
            (None, issue) => write!(f, "{issue:?}"),
        }
    }
}

/// What the package task records when the readiness check fails: the
/// task log is the tenant's, so it names no Post, contest or candidate. The
/// details, identifiers and field names only, go to the server log. (Create
/// Transmission Package names the live records' problems to a caller
/// authorized for the Post before any task; the completed tally's contests
/// and candidates are only checked here.)
pub const INCOMPLETE_CONFIGURATION: &str =
    "The transmission package can't be made: MIRU fields of the Post's \
     configuration or of its completed tally are missing or unreadable. \
     An administrator can find which in the server log.";

/// The operator's error for `problems`, or None when there are none.
pub fn readiness_error(problems: &[Problem]) -> Option<String> {
    if problems.is_empty() {
        return None;
    }
    let lines: Vec<String> = problems
        .iter()
        .map(|problem| format!("- {problem}"))
        .collect();
    Some(format!(
        "The transmission package can't be made: {} MIRU field(s) are missing or unreadable. \
         Correct them in the configuration (the contests and candidates come from the \
         completed tally) and import it again:\n{}",
        problems.len(),
        lines.join("\n")
    ))
}

fn record(name: Option<&str>, id: &str) -> String {
    match name.filter(|name| !name.trim().is_empty()) {
        Some(name) => format!("'{name}' ({id})"),
        None => format!("({id})"),
    }
}

/// What a field must be, besides present text.
#[derive(Clone, Copy)]
enum Kind {
    Text,
    Integer,
    Threshold,
    SbeiUsers,
    CcsServers,
    Usernames,
}

fn readable<T, E>(result: Result<T, E>, expected: &'static str) -> Result<(), &'static str> {
    match result {
        Ok(_) => Ok(()),
        Err(_) => Err(expected),
    }
}

fn json<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    deserialize_str::<T>(text).map_err(|error| error.to_string())
}

impl Kind {
    fn readable(self, text: &str) -> Result<(), &'static str> {
        match self {
            Kind::Text => Ok(()),
            Kind::Integer => readable(text.parse::<i64>(), "an integer"),
            Kind::Threshold => readable(parse_area_threshold(text), "an integer"),
            Kind::SbeiUsers => readable(
                json::<Vec<MiruSbeiUser>>(text),
                "a JSON list of SBEI users",
            ),
            Kind::CcsServers => readable(
                json::<Vec<MiruCcsServer>>(text),
                "a JSON list of destinations",
            ),
            Kind::Usernames => readable(
                json::<Vec<String>>(text),
                "a JSON list of usernames",
            ),
        }
    }
}

/// The problems of one record's annotations, given as a JSON object (the
/// event, election and area records) or as text pairs (contest and
/// candidate in the tally archive). `fields` are full keys.
fn check(
    level: Level,
    record: &str,
    annotations: Option<&serde_json::Map<String, Value>>,
    fields: &[(String, Kind)],
) -> Vec<Problem> {
    let problem = |field: Option<&str>, issue: Issue| Problem {
        level,
        record: record.to_string(),
        field: field.map(str::to_string),
        issue,
    };
    let Some(annotations) = annotations else {
        return vec![problem(None, Issue::NoAnnotations)];
    };
    fields
        .iter()
        .filter_map(|(field, kind)| match annotations.get(field) {
            None | Some(Value::Null) => Some(problem(Some(field), Issue::Missing)),
            Some(Value::String(text)) => kind
                .readable(text)
                .err()
                .map(|expected| problem(Some(field), Issue::Unreadable { expected })),
            Some(_) => Some(problem(Some(field), Issue::NotText)),
        })
        .collect()
}

fn miru(fields: &[(&str, Kind)]) -> Vec<(String, Kind)> {
    fields
        .iter()
        .map(|(field, kind)| (prepend_miru_annotation(field), *kind))
        .collect()
}

fn object(value: Option<&Value>) -> Option<&serde_json::Map<String, Value>> {
    value.and_then(Value::as_object)
}

fn text_object(annotations: Option<&Annotations>) -> Option<serde_json::Map<String, Value>> {
    annotations.map(|annotations| {
        annotations
            .iter()
            .map(|(key, value)| (key.clone(), Value::String(value.clone())))
            .collect()
    })
}

pub fn election_event_problems(event: &ElectionEvent) -> Vec<Problem> {
    let fields = miru(&[
        (MIRU_ELECTION_EVENT_ID, Kind::Text),
        (MIRU_ELECTION_EVENT_NAME, Kind::Text),
        (MIRU_SBEI_USERS, Kind::SbeiUsers),
        (MIRU_ROOT_CA, Kind::Text),
        (MIRU_INTERMEDIATE_CAS, Kind::Text),
        (MIRU_USE_ROOT_CA, Kind::Text),
    ]);
    let name = record(event.external_id.as_deref(), &event.id);
    let annotations = object(event.annotations.as_ref());
    check(Level::ElectionEvent, &name, annotations, &fields)
}

pub fn election_problems(election: &Election) -> Vec<Problem> {
    let mut fields = miru(&[
        (MIRU_ELECTION_ID, Kind::Text),
        (MIRU_ELECTION_NAME, Kind::Text),
        (MIRU_GEOGRAPHICAL_REGION, Kind::Text),
        (MIRU_VOTING_CENTER, Kind::Text),
        (MIRU_PRECINCT_CODE, Kind::Text),
    ]);
    // The poll center code is kept without the `miru:` prefix.
    fields.push((MIRU_POLLCENTER_CODE.to_string(), Kind::Text));
    let label = election.permission_label.as_deref();
    let name = record(label.or(election.external_id.as_deref()), &election.id);
    let annotations = object(election.annotations.as_ref());
    check(Level::Election, &name, annotations, &fields)
}

pub fn area_problems(area: &Area) -> Vec<Problem> {
    let fields = miru(&[
        (MIRU_AREA_CCS_SERVERS, Kind::CcsServers),
        (MIRU_AREA_STATION_ID, Kind::Text),
        (MIRU_AREA_STATION_NAME, Kind::Text),
        (MIRU_AREA_THRESHOLD, Kind::Threshold),
        (MIRU_AREA_TRUSTEE_USERS, Kind::Usernames),
        (MIRU_AREA_COUNTRY, Kind::Text),
        (MIRU_AREA_REGISTERED_VOTERS, Kind::Integer),
    ]);
    let name = record(area.name.as_deref(), &area.id);
    let annotations = object(area.annotations.as_ref());
    check(Level::Area, &name, annotations, &fields)
}

pub fn contest_problems(contest: &Contest) -> Vec<Problem> {
    let fields = miru(&[
        (MIRU_CONTEST_NAME, Kind::Text),
        (MIRU_CONTEST_ID, Kind::Text),
    ]);
    let name = record(contest.name.as_deref(), &contest.id);
    let annotations = text_object(contest.annotations.as_ref());
    check(Level::Contest, &name, annotations.as_ref(), &fields)
}

pub fn candidate_problems(candidate: &Candidate) -> Vec<Problem> {
    let fields = miru(&[
        (MIRU_CANDIDATE_ID, Kind::Text),
        (MIRU_CANDIDATE_NAME, Kind::Text),
        (MIRU_CANDIDATE_SETTING, Kind::Text),
        (MIRU_CANDIDATE_AFFILIATION_ID, Kind::Text),
        (MIRU_CANDIDATE_AFFILIATION_REGISTERED_NAME, Kind::Text),
        (MIRU_CANDIDATE_AFFILIATION_PARTY, Kind::Text),
    ]);
    let name = record(candidate.name.as_deref(), &candidate.id);
    let annotations = text_object(candidate.annotations.as_ref());
    check(Level::Candidate, &name, annotations.as_ref(), &fields)
}

/// The problems of the live records one Post/area package reads: the
/// election event, the election and the area.
pub fn live_record_problems(
    event: &ElectionEvent,
    election: &Election,
    area: &Area,
) -> Vec<Problem> {
    let mut problems = election_event_problems(event);
    problems.extend(election_problems(election));
    problems.extend(area_problems(area));
    problems
}

/// Every problem of what one Post/area package reads: the live event,
/// election and area records, and the contests and candidates of the
/// completed tally's reports for that area.
pub fn package_problems(
    event: &ElectionEvent,
    election: &Election,
    area: &Area,
    reports: &[ReportData],
) -> Vec<Problem> {
    let mut problems = live_record_problems(event, election, area);
    for report in reports {
        if let Some(contest) = &report.contest {
            problems.extend(contest_problems(contest));
        }
        if let Some(result) = &report.contest_result {
            for candidate in &result.candidate_result {
                problems.extend(candidate_problems(&candidate.candidate));
            }
        }
    }
    problems
}

#[cfg(test)]
#[path = "../../../tests/support/transmission_readiness_tests.rs"]
mod tests;
