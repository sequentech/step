// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Checks of a configuration package's event archive that the importer
//! itself doesn't make, run by the Election event section's preview. Pure:
//! they read the archive only, never the target.
//!
//! - A schedule may open enrollment without closing it: enrollment then
//!   stays open, and its close may come even after voting closes
//!   (meta#15588). Not reported.
//! - Every enrollment Post option must name an area of its event, the way
//!   enrollment finds the applicant's area. A Post (area) with several
//!   elections, an official one and a TEST one, is valid and not reported.
//!   A warning: enrollment already refuses an option with no Post.
//! - A TEST election carries its Post's permission label, the label of the
//!   official elections of its areas, never a label of its own such as the
//!   legacy `<LABEL>-TEST` (meta#15602): an administrator of the Post must see
//!   both, and no separate TEST label is ever granted. A blocker.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, Result};
use sequent_core::election_config::{companion::CompanionEvent, manifest::read_zip};
use serde_json::Value;

use crate::services::election_event_status::is_test_copy_annotations;
use crate::services::enrollment_windows::POST_ATTRIBUTE;
use crate::types::documents::EDocuments;

/// What the preview says about the event archive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventPackageChecks {
    /// Reasons the section cannot be applied.
    pub blockers: Vec<String>,
    /// Said in the preview; the section still applies.
    pub warnings: Vec<String>,
}

/// Runs every check on the event archive's event documents.
pub fn event_package_checks(
    event_zip: &[u8],
    declared: Option<&[CompanionEvent]>,
) -> Result<EventPackageChecks> {
    let members = read_zip(event_zip, "election event").map_err(|p| anyhow!("{p}"))?;
    let mut checks = EventPackageChecks::default();
    let parameters = sequent_core::election_config::parameter_scope::from_archive(
        members
            .iter()
            .map(|m| (m.name.as_str(), m.bytes.as_slice())),
        declared,
    );
    let mut has_inline = false;
    let event_prefix = EDocuments::ELECTION_EVENT.to_file_name();
    for member in &members {
        if member.name.contains(event_prefix) && member.name.ends_with(".json") {
            // An unreadable document is the importer's validation's to report.
            if let Ok(document) = serde_json::from_slice::<Value>(&member.bytes) {
                if let Ok(rows) = &parameters {
                    if let Err(reason) =
                        sequent_core::election_config::parameter_scope::check_document(
                            &document, rows,
                        )
                    {
                        checks.blockers.push(reason);
                    }
                }
                has_inline |= super::configuration_package::has_inline_schedule(&document);
                checks.warnings.extend(post_option_problems(&document));
                checks
                    .blockers
                    .extend(test_election_label_problems(&document));
            }
        }
    }
    if let Err(reason) = parameters {
        checks.blockers.push(reason);
    }
    // The same check the event importer makes, but before any earlier
    // tenant-wide section is applied. Selecting Live validates the whole
    // scoped triplet (the other two files are not executed here).
    if let Err(problem) = super::configuration_package::PackageMember::Official.schedule_member(
        members.iter().map(|member| member.name.as_str()),
        declared.is_some(),
        has_inline,
    ) {
        checks.blockers.push(problem);
    }
    Ok(checks)
}

/// The options of the event realm's `embassy` user-profile attribute.
fn post_options(document: &Value) -> Vec<String> {
    let Some(component) = document
        .pointer("/keycloak_event_realm/components/org.keycloak.userprofile.UserProfileProvider/0")
    else {
        return vec![];
    };
    let config = match component.pointer("/config/kc.user.profile.config") {
        Some(Value::Array(items)) => items.first().and_then(Value::as_str),
        Some(Value::String(text)) => Some(text.as_str()),
        _ => None,
    };
    let Some(profile) = config.and_then(|text| serde_json::from_str::<Value>(text).ok()) else {
        return vec![];
    };
    profile["attributes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|attribute| attribute["name"].as_str() == Some(POST_ATTRIBUTE))
        .and_then(|attribute| attribute.pointer("/validations/options/options"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// Whether an area serves the Post option, by the rule enrollment uses
/// (`enrollment_windows::post_elections`): its name or description equals
/// the option, ignoring case, or its description contains it.
fn serves(option: &str, area: &Value) -> bool {
    let needle = option.trim().to_lowercase();
    let name = area["name"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let description = area["description"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    name == needle || description == needle || description.contains(&needle)
}

/// A warning for each Post option of the event's enrollment that no area of
/// the event serves. How many elections the area votes in is not checked: an
/// official and a TEST election on one Post is valid.
pub fn post_option_problems(document: &Value) -> Vec<String> {
    let areas: Vec<&Value> = document["areas"].as_array().into_iter().flatten().collect();
    post_options(document)
        .into_iter()
        .filter(|option| !option.trim().is_empty())
        .filter(|option| !areas.iter().any(|area| serves(option, area)))
        .map(|option| {
            format!(
                "the enrollment Post option '{option}' matches no area of the event, so nobody \
                 can enroll for it; name the Post's area after it or remove the option"
            )
        })
        .collect()
}

/// An election's permission label, trimmed; `None` when blank or absent.
fn election_label(election: &Value) -> Option<String> {
    election["permission_label"]
        .as_str()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_string)
}

/// A blocker for each TEST election (an ERT test twin, by its
/// `test_copy_of` annotation) whose permission label is not its Post's: the
/// label of the official elections that share an area with it. A TEST
/// election labelled `<LABEL>-TEST`, unlabelled, or labelled another Post's
/// label is refused, since the Post's administrators would not see it, or
/// others would (meta#15602). A TEST election that shares no area with an
/// official election names no Post here and is not checked.
pub fn test_election_label_problems(document: &Value) -> Vec<String> {
    let elections: Vec<&Value> = document["elections"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let election_of_contest: BTreeMap<&str, &str> = document["contests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|contest| Some((contest["id"].as_str()?, contest["election_id"].as_str()?)))
        .collect();
    let mut areas_of_election: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for link in document["area_contests"].as_array().into_iter().flatten() {
        let (Some(area), Some(contest)) = (link["area_id"].as_str(), link["contest_id"].as_str())
        else {
            continue;
        };
        if let Some(election) = election_of_contest.get(contest) {
            areas_of_election.entry(election).or_default().insert(area);
        }
    }
    let is_test = |election: &Value| is_test_copy_annotations(Some(&election["annotations"]));
    let mut post_labels_of_area: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    for election in elections.iter().filter(|election| !is_test(election)) {
        let (Some(id), Some(label)) = (election["id"].as_str(), election_label(election)) else {
            continue;
        };
        for area in areas_of_election.get(id).into_iter().flatten() {
            post_labels_of_area
                .entry(area)
                .or_default()
                .insert(label.clone());
        }
    }
    let mut problems = Vec::new();
    for election in elections.iter().filter(|election| is_test(election)) {
        let id = election["id"].as_str().unwrap_or_default();
        let posts: BTreeSet<&String> = areas_of_election
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|area| post_labels_of_area.get(area))
            .flatten()
            .collect();
        if posts.is_empty() {
            continue;
        }
        let label = election_label(election);
        if label.as_ref().is_some_and(|label| posts.contains(label)) {
            continue;
        }
        let name = election["alias"]
            .as_str()
            .or_else(|| election["name"].as_str())
            .unwrap_or(id);
        let expected: Vec<&str> = posts.iter().map(|label| label.as_str()).collect();
        let carried = match &label {
            Some(label) => format!("permission label '{label}'"),
            None => "no permission label".to_string(),
        };
        problems.push(format!(
            "the TEST election '{name}' carries {carried}, but its Post's label is '{}': a TEST \
             election must carry the same permission label as its Post's official election, \
             not a separate TEST label, so the Post's administrators see both",
            expected.join("' or '")
        ));
    }
    problems
}

#[cfg(test)]
#[path = "configuration_package_checks_tests.rs"]
mod configuration_package_checks_tests;
