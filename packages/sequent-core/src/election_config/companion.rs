// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Companion events a signed configuration declares beside its own.
//!
//! A configuration may ask the importer to create, from the same verified
//! manifest, a second event: the final test of the official one. The
//! declaration is part of the signed content (`content.companion_events`),
//! so it is covered by the content digest every approver signs and by the
//! final signature. A receiver that doesn't know the field drops it while
//! reading, recomputes another content digest and refuses the package: an
//! old receiver can never import a paired package as a single event.
//!
//! The companion's identity is derived, never chosen: its external id is
//! the configuration's own followed by [`FINAL_TEST_EXTERNAL_ID_SUFFIX`].

use serde::{Deserialize, Serialize};

use super::problem::{Code, Problem};

/// What a final-test companion's external id ends with: the configuration's
/// external id `X` gives the companion `X-tfl`.
pub const FINAL_TEST_EXTERNAL_ID_SUFFIX: &str = "-tfl";

/// What a companion event is for. A role this receiver doesn't know is
/// refused when the manifest is read, so nothing is imported half-understood.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum CompanionRole {
    /// The final test of the official event, compared with it before voting.
    FinalTest,
}

impl CompanionRole {
    pub fn as_str(self) -> &'static str {
        match self {
            CompanionRole::FinalTest => "final-test",
        }
    }

    /// What the companion's external id adds to the configuration's.
    pub fn external_id_suffix(self) -> &'static str {
        match self {
            CompanionRole::FinalTest => FINAL_TEST_EXTERNAL_ID_SUFFIX,
        }
    }
}

/// One companion event, as the signed content declares it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanionEvent {
    pub role: CompanionRole,
    /// The companion's external id: always the configuration's own followed
    /// by [`CompanionRole::external_id_suffix`].
    pub external_id: String,
}

/// Whether a plan's signed package declares companion events. A policy in
/// the plan, so a choice made once survives reopening it.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum CompanionEventsPolicy {
    /// One package, one event: what every plan before this did.
    #[default]
    None,
    /// The official event and its final-test companion, from one package.
    FinalTest,
}

impl CompanionEventsPolicy {
    pub fn is_none(&self) -> bool {
        *self == CompanionEventsPolicy::None
    }
}

/// The companion's external id for `role`, from the configuration's.
pub fn companion_external_id(role: CompanionRole, external_id: &str) -> String {
    format!("{external_id}{}", role.external_id_suffix())
}

/// What a configuration under `policy`, with `external_id`, declares.
pub fn companion_events(
    policy: CompanionEventsPolicy,
    external_id: &str,
) -> Vec<CompanionEvent> {
    match policy {
        CompanionEventsPolicy::None => Vec::new(),
        CompanionEventsPolicy::FinalTest => vec![CompanionEvent {
            role: CompanionRole::FinalTest,
            external_id: companion_external_id(
                CompanionRole::FinalTest,
                external_id,
            ),
        }],
    }
}

/// The companion of `role` the content declares, if any. Only meaningful
/// once [`companion_problems`] found nothing.
pub fn companion_of(
    companions: &[CompanionEvent],
    role: CompanionRole,
) -> Option<&CompanionEvent> {
    companions.iter().find(|companion| companion.role == role)
}

/// Everything wrong with the companions a configuration with `external_id`
/// declares, reported on `path`: at most one per role, each with exactly
/// the derived external id, and none declared by a configuration that is
/// itself a companion's. Empty for a configuration that declares none.
pub fn companion_problems(
    external_id: &str,
    companions: &[CompanionEvent],
    path: &str,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    if companions.is_empty() {
        return problems;
    }
    if external_id.ends_with(FINAL_TEST_EXTERNAL_ID_SUFFIX) {
        problems.push(
            Problem::error(
                Code::InvalidValue,
                path,
                format!(
                    "configuration '{external_id}' ends with \
                     '{FINAL_TEST_EXTERNAL_ID_SUFFIX}', which is how a final \
                     test is named, so it can't declare a companion event"
                ),
            )
            .id("package.companion-of-companion")
            .detail("external_id", external_id),
        );
    }
    let mut seen: Vec<CompanionRole> = Vec::new();
    for (index, companion) in companions.iter().enumerate() {
        let at = format!("{path}[{index}]");
        if seen.contains(&companion.role) {
            problems.push(
                Problem::error(
                    Code::DuplicateId,
                    at.clone(),
                    format!(
                        "the configuration declares more than one {} \
                         companion event",
                        companion.role.as_str()
                    ),
                )
                .id("package.companion-duplicate-role")
                .detail("role", companion.role.as_str()),
            );
        }
        seen.push(companion.role);
        let expected = companion_external_id(companion.role, external_id);
        if companion.external_id != expected {
            problems.push(
                Problem::error(
                    Code::InvalidValue,
                    format!("{at}.external_id"),
                    format!(
                        "the {} companion event of configuration \
                         '{external_id}' must be '{expected}', and the \
                         configuration says '{}'",
                        companion.role.as_str(),
                        companion.external_id
                    ),
                )
                .id("package.companion-external-id")
                .detail("expected", &expected)
                .detail("actual", &companion.external_id),
            );
        }
    }
    problems
}

#[cfg(test)]
#[path = "companion_tests.rs"]
mod companion_tests;
