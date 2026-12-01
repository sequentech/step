// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The publication check of an event imported from a signed configuration
//! package compares the ballots it publishes with the approved designs. Two
//! event presentation fields change after signing without a new approval;
//! [`check_approved_designs`] allows for exactly those, and nothing else.
//!
//! It lives here, beside its only caller, rather than in sequent-core: the
//! digest itself (V1 or V2) is sequent-core's and is used unchanged.

use sequent_core::ballot::{BallotStyle, Enrollment, LockedDown};
use sequent_core::election_config::design::{
    ballot_design_digests_with_algorithm, mismatches, BallotDesign, DesignDigest,
    DesignDigestAlgorithm, DesignKeys, DesignMismatch,
};
use sequent_core::election_config::problem::Problem;
use serde::{Deserialize, Serialize};

/// The event presentation fields the platform itself writes after a package
/// is signed, with no new approval, and that every ballot style embeds:
///
/// - `enrollment`: a scheduled START_ENROLLMENT_PERIOD or END_ENROLLMENT_PERIOD
///   (windmill `tasks::manage_election_event_enrollment`).
/// - `locked_down`: a scheduled START_LOCKDOWN_PERIOD or END_LOCKDOWN_PERIOD
///   (windmill `tasks::manage_election_event_lockdown`).
///
/// Nothing else is: the signing and ceremony policies, the electoral options
/// and the voter-facing design stay bound to the signed digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBaseline {
    pub enrollment: Option<Enrollment>,
    pub locked_down: Option<LockedDown>,
}

const ENROLLMENT_VALUES: [Option<Enrollment>; 3] =
    [None, Some(Enrollment::ENABLED), Some(Enrollment::DISABLED)];
const LOCKED_DOWN_VALUES: [Option<LockedDown>; 3] = [
    None,
    Some(LockedDown::LOCKED_DOWN),
    Some(LockedDown::NOT_LOCKED_DOWN),
];

impl RuntimeBaseline {
    /// Every value the two fields can hold together.
    fn candidates() -> impl Iterator<Item = RuntimeBaseline> {
        ENROLLMENT_VALUES.into_iter().flat_map(|enrollment| {
            LOCKED_DOWN_VALUES
                .into_iter()
                .map(move |locked_down| RuntimeBaseline {
                    enrollment: enrollment.clone(),
                    locked_down,
                })
        })
    }

    /// The styles with these values put in, or `None` when that changes none.
    fn restore(&self, styles: &[BallotStyle]) -> Option<Vec<BallotStyle>> {
        let mut changed = false;
        let restored: Vec<BallotStyle> = styles
            .iter()
            .cloned()
            .map(|mut style| {
                if let Some(presentation) = style.election_event_presentation.as_mut() {
                    if presentation.enrollment != self.enrollment
                        || presentation.locked_down != self.locked_down
                    {
                        presentation.enrollment = self.enrollment.clone();
                        presentation.locked_down = self.locked_down.clone();
                        changed = true;
                    }
                }
                style
            })
            .collect();
        changed.then_some(restored)
    }
}

/// What [`check_approved_designs`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedDesignCheck {
    /// Each style's digest: as published, or, when [`Self::restored`] is set,
    /// with the runtime fields back at their signed values, which are then
    /// exactly the approved digests.
    pub digests: Vec<DesignDigest>,
    /// Empty when every style is an approved design.
    pub mismatches: Vec<DesignMismatch>,
    /// The runtime fields as the designs were signed, when the published ones
    /// differ and putting them back made every style the approved design.
    pub restored: Option<RuntimeBaseline>,
}

/// Checks published ballot styles against the approved designs, allowing
/// only for the documented runtime changes of [`RuntimeBaseline`].
///
/// The digests themselves (V1 or V2, as the manifest says) are computed as
/// always. When they differ from the approved ones, the runtime fields of
/// every style are set to one same pair of values (the event has one
/// presentation), for each pair they can hold; the first that makes every
/// digest the approved one is what the signers approved, and the styles pass.
/// The approved digest covers those fields as signed, so nothing else can be
/// made to match: a change to any other field, a ballot the manifest never
/// approved, or styles that would need different values remain mismatches,
/// reported with their digests as published. Only the comparison is changed:
/// what is published, and every gate that reads the event's presentation
/// (the lockdown among them), keep the event's actual values.
pub fn check_approved_designs(
    styles: &[BallotStyle],
    keys: &DesignKeys,
    algorithm: DesignDigestAlgorithm,
    approved: &[BallotDesign],
) -> Result<ApprovedDesignCheck, Problem> {
    let digests = ballot_design_digests_with_algorithm(styles, keys, algorithm)?;
    let found = mismatches(approved, &digests);
    if found.is_empty() {
        return Ok(ApprovedDesignCheck {
            digests,
            mismatches: found,
            restored: None,
        });
    }
    for baseline in RuntimeBaseline::candidates() {
        let Some(restored) = baseline.restore(styles) else {
            continue;
        };
        let candidate = ballot_design_digests_with_algorithm(&restored, keys, algorithm)?;
        if mismatches(approved, &candidate).is_empty() {
            return Ok(ApprovedDesignCheck {
                digests: candidate,
                mismatches: Vec::new(),
                restored: Some(baseline),
            });
        }
    }
    Ok(ApprovedDesignCheck {
        digests,
        mismatches: found,
        restored: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::election_config::design::versioned;
    use serde_json::{json, Value};

    fn row<T: serde::de::DeserializeOwned>(id: &str, fields: Value) -> T {
        let mut row = json!({
            "id": id,
            "tenant_id": "t",
            "election_event_id": "ev",
            "election_id": "e1",
            "name": "A name voters read"
        });
        for (field, value) in fields.as_object().unwrap() {
            row[field.as_str()] = value.clone();
        }
        serde_json::from_value(row).unwrap()
    }

    fn style(id: &str, area: &str, election: &str) -> BallotStyle {
        serde_json::from_value(json!({
            "id": id,
            "tenant_id": format!("tenant-of-{id}"),
            "election_event_id": "ev",
            "election_id": election,
            "area_id": area,
            "contests": []
        }))
        .unwrap()
    }

    /// A style as the signed package built it: the event's presentation with the
    /// enrollment flag it was approved with.
    fn signed_style(id: &str, area: &str, enrollment: Option<Enrollment>) -> BallotStyle {
        let mut style = style(id, area, "e1");
        style.election_event_presentation = Some(sequent_core::ballot::ElectionEventPresentation {
            enrollment,
            ..Default::default()
        });
        style
    }

    fn with_enrollment(mut style: BallotStyle, enrollment: Option<Enrollment>) -> BallotStyle {
        style
            .election_event_presentation
            .as_mut()
            .expect("a presentation")
            .enrollment = enrollment;
        style
    }

    fn approved_of(
        styles: &[BallotStyle],
        keys: &DesignKeys,
        algorithm: DesignDigestAlgorithm,
    ) -> Vec<BallotDesign> {
        versioned(
            &[],
            ballot_design_digests_with_algorithm(styles, keys, algorithm).unwrap(),
        )
    }

    fn two_area_keys() -> DesignKeys {
        DesignKeys::of_entities(
            &[
                row("a1", json!({"name": "North"})),
                row("a2", json!({"name": "South"})),
            ],
            &[row("e1", json!({"external_id": "officers"}))],
            &[],
            &[],
        )
        .unwrap()
    }

    #[test]
    fn scheduled_enrollment_after_signing_still_matches_the_approved_design() {
        let keys = two_area_keys();
        for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
            for (signed, runtime) in [
                (None, Some(Enrollment::ENABLED)),
                (None, Some(Enrollment::DISABLED)),
                (Some(Enrollment::DISABLED), Some(Enrollment::ENABLED)),
                (Some(Enrollment::ENABLED), Some(Enrollment::DISABLED)),
            ] {
                let signed_styles = [
                    signed_style("s1", "a1", signed.clone()),
                    signed_style("s2", "a2", signed.clone()),
                ];
                let approved = approved_of(&signed_styles, &keys, algorithm);
                let published: Vec<BallotStyle> = signed_styles
                    .iter()
                    .cloned()
                    .map(|style| with_enrollment(style, runtime.clone()))
                    .collect();

                // The digest itself is unchanged: the published style hashes
                // differently from the approved one under either algorithm.
                assert!(!mismatches(
                    &approved,
                    &ballot_design_digests_with_algorithm(&published, &keys, algorithm).unwrap()
                )
                .is_empty());

                let check =
                    check_approved_designs(&published, &keys, algorithm, &approved).unwrap();
                assert!(check.mismatches.is_empty(), "{algorithm:?} {check:?}");
                assert_eq!(
                    check.restored,
                    Some(RuntimeBaseline {
                        enrollment: signed.clone(),
                        locked_down: None,
                    })
                );
                // What the log records is exactly what the manifest approved.
                assert_eq!(
                    check.digests.iter().map(|d| &d.sha256).collect::<Vec<_>>(),
                    approved.iter().map(|d| &d.sha256).collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn an_unchanged_design_needs_nothing_restored() {
        let keys = two_area_keys();
        let styles = [signed_style("s1", "a1", Some(Enrollment::ENABLED))];
        let approved = approved_of(&styles, &keys, DesignDigestAlgorithm::V2);
        let check =
            check_approved_designs(&styles, &keys, DesignDigestAlgorithm::V2, &approved).unwrap();
        assert!(check.mismatches.is_empty());
        assert_eq!(check.restored, None);
    }

    #[test]
    fn an_unsigned_design_edit_is_refused_even_with_enrollment_changed() {
        let keys = two_area_keys();
        for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
            let signed = [signed_style("s1", "a1", None)];
            let approved = approved_of(&signed, &keys, algorithm);

            // Enrollment opened and a voter-facing annotation edited.
            let mut edited = with_enrollment(signed[0].clone(), Some(Enrollment::ENABLED));
            edited.election_event_annotations = Some(
                [("voter-facing-annotation".to_string(), "edited".to_string())]
                    .into_iter()
                    .collect(),
            );
            // Or another presentation field than the enrollment flag.
            let mut other_field = signed[0].clone();
            other_field
                .election_event_presentation
                .as_mut()
                .unwrap()
                .custom_urls = Some(sequent_core::ballot::CustomUrls {
                login: Some("https://elsewhere.invalid".to_string()),
                enrollment: None,
                saml: None,
            });

            for published in [edited, other_field] {
                let as_published = ballot_design_digests_with_algorithm(
                    std::slice::from_ref(&published),
                    &keys,
                    algorithm,
                )
                .unwrap();
                let check = check_approved_designs(
                    std::slice::from_ref(&published),
                    &keys,
                    algorithm,
                    &approved,
                )
                .unwrap();
                assert_eq!(check.mismatches.len(), 1, "{algorithm:?}");
                assert_eq!(check.restored, None);
                // Reported as published, not as restored.
                assert_eq!(check.digests, as_published);
                assert_eq!(check.mismatches[0].actual, as_published[0].sha256);
            }
        }
    }

    #[test]
    fn styles_that_need_different_enrollment_flags_are_refused() {
        let keys = two_area_keys();
        let signed = [
            signed_style("s1", "a1", Some(Enrollment::ENABLED)),
            signed_style("s2", "a2", Some(Enrollment::DISABLED)),
        ];
        let approved = approved_of(&signed, &keys, DesignDigestAlgorithm::V2);
        // One event presentation: both styles carry the same runtime flag, and
        // no single signed value restores both.
        let published = [
            with_enrollment(signed[0].clone(), None),
            with_enrollment(signed[1].clone(), None),
        ];
        let check = check_approved_designs(&published, &keys, DesignDigestAlgorithm::V2, &approved)
            .unwrap();
        assert_eq!(check.mismatches.len(), 2);
        assert_eq!(check.restored, None);
    }

    #[test]
    fn a_ballot_the_manifest_never_approved_stays_refused() {
        let keys = two_area_keys();
        let approved = approved_of(
            &[signed_style("s1", "a1", None)],
            &keys,
            DesignDigestAlgorithm::V2,
        );
        let published = [
            with_enrollment(signed_style("s1", "a1", None), Some(Enrollment::ENABLED)),
            signed_style("s2", "a2", Some(Enrollment::ENABLED)),
        ];
        let check = check_approved_designs(&published, &keys, DesignDigestAlgorithm::V2, &approved)
            .unwrap();
        assert_eq!(check.restored, None);
        assert!(check
            .mismatches
            .iter()
            .any(|mismatch| mismatch.area == "South" && mismatch.expected.is_none()));
    }

    fn with_lockdown(mut style: BallotStyle, locked_down: Option<LockedDown>) -> BallotStyle {
        style
            .election_event_presentation
            .as_mut()
            .expect("a presentation")
            .locked_down = locked_down;
        style
    }

    #[test]
    fn scheduled_lockdown_and_enrollment_after_signing_still_match() {
        let keys = two_area_keys();
        for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
            let signed = [
                signed_style("s1", "a1", None),
                signed_style("s2", "a2", None),
            ];
            let approved = approved_of(&signed, &keys, algorithm);
            // Locked down by the schedule, then enrollment opened.
            let published: Vec<BallotStyle> = signed
                .iter()
                .cloned()
                .map(|style| {
                    with_enrollment(
                        with_lockdown(style, Some(LockedDown::LOCKED_DOWN)),
                        Some(Enrollment::ENABLED),
                    )
                })
                .collect();
            let check = check_approved_designs(&published, &keys, algorithm, &approved).unwrap();
            assert!(check.mismatches.is_empty(), "{algorithm:?} {check:?}");
            assert_eq!(
                check.restored,
                Some(RuntimeBaseline {
                    enrollment: None,
                    locked_down: None,
                })
            );
            // The comparison works on copies: the styles to publish keep the
            // event's actual lockdown, which the lockdown gate reads.
            for style in &published {
                assert_eq!(
                    style
                        .election_event_presentation
                        .as_ref()
                        .unwrap()
                        .locked_down,
                    Some(LockedDown::LOCKED_DOWN)
                );
            }
        }
    }

    #[test]
    fn a_lockdown_change_does_not_cover_another_edit() {
        let keys = two_area_keys();
        let signed = [signed_style("s1", "a1", None)];
        let approved = approved_of(&signed, &keys, DesignDigestAlgorithm::V2);
        let mut published = with_lockdown(signed[0].clone(), Some(LockedDown::NOT_LOCKED_DOWN));
        published.election_event_presentation.as_mut().unwrap().otp = Some(Default::default());
        let check = check_approved_designs(
            std::slice::from_ref(&published),
            &keys,
            DesignDigestAlgorithm::V2,
            &approved,
        )
        .unwrap();
        assert_eq!(check.mismatches.len(), 1);
        assert_eq!(check.restored, None);
        assert!(
            check.mismatches[0]
                .to_string()
                .contains("new configuration revision"),
            "{}",
            check.mismatches[0]
        );
    }
}
