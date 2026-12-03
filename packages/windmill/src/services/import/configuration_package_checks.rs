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

use anyhow::{anyhow, Result};
use sequent_core::election_config::manifest::read_zip;
use serde_json::Value;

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
pub fn event_package_checks(event_zip: &[u8]) -> Result<EventPackageChecks> {
    let members = read_zip(event_zip, "election event").map_err(|p| anyhow!("{p}"))?;
    let mut checks = EventPackageChecks::default();
    let event_prefix = EDocuments::ELECTION_EVENT.to_file_name();
    for member in &members {
        if member.name.contains(event_prefix) && member.name.ends_with(".json") {
            // An unreadable document is the importer's validation's to report.
            if let Ok(document) = serde_json::from_slice::<Value>(&member.bytes) {
                checks.warnings.extend(post_option_problems(&document));
            }
        }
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

#[cfg(test)]
#[path = "configuration_package_checks_tests.rs"]
mod configuration_package_checks_tests;
