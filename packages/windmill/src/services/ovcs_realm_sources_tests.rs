// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Every source an OVCS (COMELEC) election event realm is built from
//! disapproves an enrollment that matches no voter, with a notice (COMELEC
//! Bid Bulletin 1, Annex B row 3), and takes only the enrollment's own
//! marker as a sign the voter already enrolled.

use crate::services::users::VALIDATE_ID_ATTR_NAME;
use crate::types::application::NoMatchingVoterPolicy;
use regex::Regex;
use sequent_core::election_config::presets::{self, PresetInput};
use sequent_core::election_config::profile::DEFAULT_PROFILE_JSON;
use std::str::FromStr;

/// The janitor's COMELEC election event realm.
const COMELEC_REALM_TEMPLATE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/external-bin/janitor/templates/COMELEC/keycloak.hbs"
));

/// Every value `key` has in the realm `source`, however it is spaced.
fn values_of(source: &str, key: &str) -> Vec<String> {
    Regex::new(&format!(r#""{}"\s*:\s*"([^"]*)""#, regex::escape(key)))
        .unwrap()
        .captures_iter(source)
        .map(|captures| captures[1].to_string())
        .collect()
}

/// Every OVCS realm source: its name and its text.
fn ovcs_realm_sources() -> Vec<(String, String)> {
    let mut sources = vec![
        (
            "janitor COMELEC keycloak.hbs".to_string(),
            COMELEC_REALM_TEMPLATE.to_string(),
        ),
        (
            "sequent-core default_profile.json".to_string(),
            DEFAULT_PROFILE_JSON.to_string(),
        ),
    ];
    for name in presets::names() {
        let patch = presets::get(name)
            .unwrap()
            .build(&PresetInput::new(vec![]));
        sources.push((
            format!("sequent-core preset {name}"),
            serde_json::to_string(&patch.patch).unwrap(),
        ));
    }
    sources
}

#[test]
fn every_ovcs_realm_source_rejects_an_enrollment_matching_no_voter() {
    let mut configured = vec![];
    for (name, source) in ovcs_realm_sources() {
        for value in values_of(&source, "no-matching-voter-policy") {
            let policy = NoMatchingVoterPolicy::from_str(&value)
                .unwrap_or_else(|_| panic!("{name}: unknown policy {value:?}"));
            assert_eq!(policy, NoMatchingVoterPolicy::REJECT, "{name}");
            configured.push(name.clone());
        }
    }
    // The sources that configure the lookup say so explicitly.
    for expected in [
        "janitor COMELEC keycloak.hbs",
        "sequent-core default_profile.json",
        "sequent-core preset biometric_authentication",
    ] {
        assert!(
            configured.iter().any(|name| name == expected),
            "{expected} sets no no-matching-voter-policy"
        );
    }
}

#[test]
fn every_ovcs_realm_source_takes_only_the_enrollment_marker_as_enrolled() {
    for (name, source) in ovcs_realm_sources() {
        for value in values_of(&source, "unset-attributes") {
            assert_eq!(value.replace(char::is_whitespace, ""), VALIDATE_ID_ATTR_NAME, "{name}");
        }
    }
}
