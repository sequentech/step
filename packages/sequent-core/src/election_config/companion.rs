// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Companion events a signed configuration declares beside its own.
//!
//! A configuration may ask the importer to create, from the same verified
//! manifest, more events: the final test of the official one (FTL), and its
//! readiness rehearsal (ERT). The
//! declaration is part of the signed content (`content.companion_events`),
//! so it is covered by the content digest every approver signs and by the
//! final signature. A receiver that doesn't know the field drops it while
//! reading, recomputes another content digest and refuses the package: an
//! old receiver can never import a paired package as a single event.
//!
//! The companion's identity is derived, never chosen: its external id is
//! the configuration's own followed by its role's suffix
//! ([`FINAL_TEST_EXTERNAL_ID_SUFFIX`], [`REHEARSAL_EXTERNAL_ID_SUFFIX`]). That
//! is the event's operational id only: the canonical signed external id, the
//! one the manifest's configuration names and readiness compares, stays the
//! configuration's.
//!
//! A rehearsal also carries, in the same signed declaration, the suffix its
//! display name takes ([`REHEARSAL_DISPLAY_NAME_SUFFIX`]) and the census it
//! is imported with: a member of the package, bound by its own SHA-256, which
//! is never the official roster. The shared verified ballot JSON is never
//! rewritten for it.

use serde::{Deserialize, Serialize};

use super::problem::{Code, Problem};

/// What a final-test companion's external id ends with: the configuration's
/// external id `X` gives the companion `X-tfl`.
pub const FINAL_TEST_EXTERNAL_ID_SUFFIX: &str = "-tfl";

/// What a rehearsal companion's operational external id ends with: the
/// configuration's external id `X` gives the companion `X-ert`.
pub const REHEARSAL_EXTERNAL_ID_SUFFIX: &str = "-ert";

/// The stem of the ERT census member's name inside the event zip:
/// `ert_census-<event id>.csv`. It never contains the official census's
/// `export_voters`, so the official import never reads it.
pub const ERT_CENSUS_MEMBER_STEM: &str = "ert_census";

/// What a rehearsal companion's display name is followed by.
pub const REHEARSAL_DISPLAY_NAME_SUFFIX: &str = "ERT";

/// The election annotation naming the election an ERT test twin copies.
pub const TEST_COPY_OF_ANNOTATION: &str = "test_copy_of";

/// The election an ERT test twin copies, as its `annotations` name it: a
/// `test_copy_of` text that is not blank, trimmed. `None` for an official
/// election. The one reading of the marker; never the election's name.
pub fn test_copy_of(annotations: Option<&serde_json::Value>) -> Option<&str> {
    annotations?
        .get(TEST_COPY_OF_ANNOTATION)?
        .as_str()
        .map(str::trim)
        .filter(|original| !original.is_empty())
}

/// Whether an election's `annotations` mark it an ERT test twin, whose
/// ballots are test votes and never votes.
pub fn is_test_election(annotations: Option<&serde_json::Value>) -> bool {
    test_copy_of(annotations).is_some()
}

/// Every companion role's external id suffix: a configuration whose external
/// id ends with one of them is itself a companion's.
const COMPANION_EXTERNAL_ID_SUFFIXES: [&str; 2] =
    [FINAL_TEST_EXTERNAL_ID_SUFFIX, REHEARSAL_EXTERNAL_ID_SUFFIX];

/// What a companion event is for. A role this receiver doesn't know is
/// refused when the manifest is read, so nothing is imported half-understood.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum CompanionRole {
    /// The final test of the official event, compared with it before voting.
    FinalTest,
    /// The readiness rehearsal (ERT): the same approved content, voted on
    /// with its own synthetic test census, never the official roster.
    #[serde(rename = "ert")]
    Rehearsal,
}

impl CompanionRole {
    pub fn as_str(self) -> &'static str {
        match self {
            CompanionRole::FinalTest => "final-test",
            CompanionRole::Rehearsal => "ert",
        }
    }

    /// What the companion's external id adds to the configuration's.
    pub fn external_id_suffix(self) -> &'static str {
        match self {
            CompanionRole::FinalTest => FINAL_TEST_EXTERNAL_ID_SUFFIX,
            CompanionRole::Rehearsal => REHEARSAL_EXTERNAL_ID_SUFFIX,
        }
    }

    /// What the companion's display name is followed by, if anything.
    pub fn display_name_suffix(self) -> Option<&'static str> {
        match self {
            CompanionRole::FinalTest => None,
            CompanionRole::Rehearsal => Some(REHEARSAL_DISPLAY_NAME_SUFFIX),
        }
    }

    /// Whether the companion is imported with its own census member.
    pub fn has_own_census(self) -> bool {
        matches!(self, CompanionRole::Rehearsal)
    }
}

/// A census member of the package, bound by the digest of its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanionCensus {
    /// The member's path inside the package.
    pub member: String,
    /// The lowercase hex SHA-256 of the member's bytes.
    pub sha256: String,
}

/// One companion event, as the signed content declares it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompanionEvent {
    pub role: CompanionRole,
    /// The companion's external id: always the configuration's own followed
    /// by [`CompanionRole::external_id_suffix`].
    pub external_id: String,
    /// What its display name is followed by: exactly
    /// [`CompanionRole::display_name_suffix`]. Absent for a final test, so
    /// a final test's declaration is written as it always was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name_suffix: Option<String>,
    /// The census it is imported with, for a role that has its own
    /// ([`CompanionRole::has_own_census`]); absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub census: Option<CompanionCensus>,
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
    /// The official event and its ERT (rehearsal) companion.
    #[serde(rename = "ert")]
    Rehearsal,
    /// The official event, its final test and its ERT companion.
    #[serde(rename = "final-test-and-ert")]
    FinalTestAndRehearsal,
}

impl CompanionEventsPolicy {
    pub fn is_none(&self) -> bool {
        *self == CompanionEventsPolicy::None
    }

    /// The companion roles the policy declares, in their declared order.
    pub fn roles(self) -> &'static [CompanionRole] {
        match self {
            CompanionEventsPolicy::None => &[],
            CompanionEventsPolicy::FinalTest => &[CompanionRole::FinalTest],
            CompanionEventsPolicy::Rehearsal => &[CompanionRole::Rehearsal],
            CompanionEventsPolicy::FinalTestAndRehearsal => {
                &[CompanionRole::FinalTest, CompanionRole::Rehearsal]
            }
        }
    }

    /// The same policy with an ERT companion: what a profile that always
    /// rehearses makes of whatever the plan chose about its final test.
    pub fn with_rehearsal(self) -> Self {
        match self {
            CompanionEventsPolicy::None | CompanionEventsPolicy::Rehearsal => {
                CompanionEventsPolicy::Rehearsal
            }
            CompanionEventsPolicy::FinalTest
            | CompanionEventsPolicy::FinalTestAndRehearsal => {
                CompanionEventsPolicy::FinalTestAndRehearsal
            }
        }
    }
}

/// The companion's external id for `role`, from the configuration's.
pub fn companion_external_id(role: CompanionRole, external_id: &str) -> String {
    format!("{external_id}{}", role.external_id_suffix())
}

/// What a configuration under `policy`, with `external_id`, declares, before
/// any census is bound: an ERT companion comes out without one, which
/// [`companion_problems`] refuses until [`companion_events_with_census`]
/// binds it.
pub fn companion_events(
    policy: CompanionEventsPolicy,
    external_id: &str,
) -> Vec<CompanionEvent> {
    companion_events_with_census(policy, external_id, None)
}

/// What a configuration under `policy`, with `external_id`, declares, the
/// ERT companion with `census` as its own census.
pub fn companion_events_with_census(
    policy: CompanionEventsPolicy,
    external_id: &str,
    census: Option<CompanionCensus>,
) -> Vec<CompanionEvent> {
    policy
        .roles()
        .iter()
        .map(|role| CompanionEvent {
            role: *role,
            external_id: companion_external_id(*role, external_id),
            display_name_suffix: role.display_name_suffix().map(str::to_string),
            census: if role.has_own_census() {
                census.clone()
            } else {
                None
            },
        })
        .collect()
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
    if let Some(suffix) = COMPANION_EXTERNAL_ID_SUFFIXES
        .iter()
        .find(|suffix| external_id.ends_with(**suffix))
    {
        problems.push(
            Problem::error(
                Code::InvalidValue,
                path,
                format!(
                    "configuration '{external_id}' ends with '{suffix}', \
                     which is how a companion event is named, so it can't \
                     declare a companion event"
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
        let role = companion.role.as_str();
        let suffix = companion.role.display_name_suffix();
        if companion.display_name_suffix.as_deref() != suffix {
            problems.push(
                Problem::error(
                    Code::InvalidValue,
                    format!("{at}.display_name_suffix"),
                    match suffix {
                        Some(suffix) => format!(
                            "the {role} companion event's display name must \
                             be followed by '{suffix}'"
                        ),
                        None => format!(
                            "the {role} companion event's display name takes \
                             no suffix"
                        ),
                    },
                )
                .id("package.companion-display-name")
                .detail("role", role),
            );
        }
        match (&companion.census, companion.role.has_own_census()) {
            (None, true) => problems.push(
                Problem::error(
                    Code::MissingField,
                    format!("{at}.census"),
                    format!(
                        "the {role} companion event needs its own census \
                         member; it is never imported with the official \
                         roster"
                    ),
                )
                .id("package.companion-census-missing")
                .detail("role", role),
            ),
            (Some(_), false) => problems.push(
                Problem::error(
                    Code::InvalidValue,
                    format!("{at}.census"),
                    format!(
                        "the {role} companion event is imported with the \
                         official event's census, so it can't name its own"
                    ),
                )
                .id("package.companion-census-unexpected")
                .detail("role", role),
            ),
            (Some(census), true) => {
                let member = census.member.trim();
                if member.is_empty()
                    || member != census.member
                    || member.starts_with('/')
                    || member
                        .split('/')
                        .any(|part| part == ".." || part.is_empty())
                {
                    problems.push(
                        Problem::error(
                            Code::InvalidValue,
                            format!("{at}.census.member"),
                            format!(
                                "the {role} companion event's census member \
                                 '{}' is not a relative path inside the \
                                 package",
                                census.member
                            ),
                        )
                        .id("package.companion-census-member")
                        .detail("member", &census.member),
                    );
                }
                let digest = &census.sha256;
                if digest.len() != 64
                    || !digest
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                {
                    problems.push(
                        Problem::error(
                            Code::InvalidValue,
                            format!("{at}.census.sha256"),
                            format!(
                                "the {role} companion event's census digest \
                                 must be 64 lowercase hex digits"
                            ),
                        )
                        .id("package.companion-census-digest")
                        .detail("sha256", digest),
                    );
                }
            }
            (None, false) => {}
        }
    }
    problems
}

/// Whether each companion's census is a file the signed content lists, once,
/// with the same digest. The listed files' bytes are checked against their
/// digests when the package is read, so this binds the census to the
/// approved bytes: a companion can never be imported with another roster.
/// Behind the manifest's feature, like every verifier that calls it.
#[cfg(feature = "election_config_archive")]
pub fn companion_census_problems(
    companions: &[CompanionEvent],
    files: &[super::manifest::FileEntry],
    path: &str,
) -> Vec<Problem> {
    fn find<'a>(
        files: &'a [super::manifest::FileEntry],
        member: &str,
        found: &mut Vec<&'a super::manifest::FileEntry>,
    ) {
        for file in files {
            if file.path == member {
                found.push(file);
            }
            find(&file.members, member, found);
        }
    }
    let mut problems = Vec::new();
    for (index, companion) in companions.iter().enumerate() {
        let Some(census) = &companion.census else {
            continue;
        };
        let mut found = Vec::new();
        find(files, &census.member, &mut found);
        let at = format!("{path}[{index}].census");
        match found.as_slice() {
            [file] if file.sha256 == census.sha256 => {}
            [_] => problems.push(
                Problem::error(
                    Code::InvalidValue,
                    format!("{at}.sha256"),
                    format!(
                        "the {} companion event's census '{}' has another \
                         digest in the signed files",
                        companion.role.as_str(),
                        census.member
                    ),
                )
                .id("package.companion-census-digest-mismatch")
                .detail("member", &census.member),
            ),
            [] => problems.push(
                Problem::error(
                    Code::DanglingReference,
                    format!("{at}.member"),
                    format!(
                        "the {} companion event's census '{}' is not a \
                         signed file of the package",
                        companion.role.as_str(),
                        census.member
                    ),
                )
                .id("package.companion-census-absent")
                .detail("member", &census.member),
            ),
            _ => problems.push(
                Problem::error(
                    Code::DuplicateId,
                    format!("{at}.member"),
                    format!(
                        "the {} companion event's census '{}' names more \
                         than one signed file",
                        companion.role.as_str(),
                        census.member
                    ),
                )
                .id("package.companion-census-ambiguous")
                .detail("member", &census.member),
            ),
        }
    }
    problems
}

#[cfg(test)]
#[path = "companion_tests.rs"]
mod companion_tests;
