// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The publication check of an event imported from a signed configuration
//! package compares the ballots it publishes with the approved designs. Three
//! presentation fields change after signing without a new approval (two of
//! the event, one of each election); [`DesignComparison`] allows for
//! exactly those, and nothing else.
//!
//! It lives here, beside its only caller, rather than in sequent-core: the
//! digest itself (V1 or V2) is sequent-core's and is used unchanged.

use anyhow::anyhow;
use sequent_core::ballot::{BallotStyle, Enrollment, LockedDown, VotingPeriodEnd};
use sequent_core::election_config::design::{
    mismatches, BallotDesign, DesignDigest, DesignMismatch,
};
use sequent_core::election_config::problem::Problem;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::style_reader::StyleSource;

/// The presentation fields the platform itself writes after a package is
/// signed, with no new approval, and that every ballot style embeds:
///
/// - `enrollment` (event presentation): a scheduled START_ENROLLMENT_PERIOD or
///   END_ENROLLMENT_PERIOD (windmill `tasks::manage_election_event_enrollment`).
/// - `locked_down` (event presentation): a scheduled START_LOCKDOWN_PERIOD or
///   END_LOCKDOWN_PERIOD (windmill `tasks::manage_election_event_lockdown`).
/// - `voting_period_end` (election presentation): a scheduled
///   ALLOW_VOTING_PERIOD_END, for one election
///   (`tasks::manage_election_voting_period_end`) or for every election
///   without its own row (`tasks::manage_election_event_date`) (meta#15651).
///
/// Every other scheduled or lifecycle task (voting start, pause, stop and
/// close, init report, allow tally, test windows) writes only the election's
/// or the event's `status`, Keycloak or the scheduled event rows, none of
/// which a design digest covers (the dates a style carries are left out of
/// it). The test `scheduled_and_lifecycle_tasks_write_no_other_design_field`
/// fails when one starts writing another.
///
/// Nothing else is: the signing and ceremony policies, the electoral options
/// and the voter-facing design stay bound to the signed digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBaseline {
    pub enrollment: Option<Enrollment>,
    pub locked_down: Option<LockedDown>,
    /// One value for every election of the publication: a Post-scoped
    /// publication has one election.
    #[serde(default)]
    pub voting_period_end: Option<VotingPeriodEnd>,
}

const ENROLLMENT_VALUES: [Option<Enrollment>; 3] =
    [None, Some(Enrollment::ENABLED), Some(Enrollment::DISABLED)];
const LOCKED_DOWN_VALUES: [Option<LockedDown>; 3] = [
    None,
    Some(LockedDown::LOCKED_DOWN),
    Some(LockedDown::NOT_LOCKED_DOWN),
];
const VOTING_PERIOD_END_VALUES: [Option<VotingPeriodEnd>; 3] = [
    None,
    Some(VotingPeriodEnd::ALLOWED),
    Some(VotingPeriodEnd::DISALLOWED),
];

impl RuntimeBaseline {
    /// Every value the three fields can hold together.
    fn candidates() -> impl Iterator<Item = RuntimeBaseline> {
        ENROLLMENT_VALUES.into_iter().flat_map(|enrollment| {
            LOCKED_DOWN_VALUES.into_iter().flat_map(move |locked_down| {
                let enrollment = enrollment.clone();
                VOTING_PERIOD_END_VALUES
                    .into_iter()
                    .map(move |voting_period_end| RuntimeBaseline {
                        enrollment: enrollment.clone(),
                        locked_down: locked_down.clone(),
                        voting_period_end,
                    })
            })
        })
    }

    /// Whether `style` already holds these values (or has no presentation
    /// to hold them).
    fn holds(&self, style: &BallotStyle) -> bool {
        style
            .election_event_presentation
            .as_ref()
            .map_or(true, |presentation| {
                presentation.enrollment == self.enrollment
                    && presentation.locked_down == self.locked_down
            })
            && style
                .election_presentation
                .as_ref()
                .map_or(true, |presentation| {
                    presentation.voting_period_end == self.voting_period_end
                })
    }

    /// A copy of `style` with these values put in.
    fn restore(&self, style: &BallotStyle) -> BallotStyle {
        let mut style = style.clone();
        if let Some(presentation) = style.election_event_presentation.as_mut() {
            presentation.enrollment = self.enrollment.clone();
            presentation.locked_down = self.locked_down.clone();
        }
        if let Some(presentation) = style.election_presentation.as_mut() {
            presentation.voting_period_end = self.voting_period_end.clone();
        }
        style
    }
}

/// What [`DesignComparison::check`] found.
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

/// Compares published ballot styles with the approved designs, allowing
/// only for the documented runtime changes of [`RuntimeBaseline`].
///
/// The digests themselves (V1 or V2, as the manifest says) are computed as
/// always. When they differ from the approved ones, the signed values of the
/// three runtime fields are found on one style whose design the manifest
/// approved: of the values the fields can hold together, only the signed ones
/// make its digest the approved one, since the digest covers every field.
/// Then every style, with those values put back (the event has one
/// presentation; a Post publication has one election), must
/// be exactly its approved design, and the styles pass. Nothing else can be
/// made to match: a change to any other field, a ballot the manifest never
/// approved, or styles that would need different values remain mismatches,
/// reported with their digests as published. Only the comparison is changed:
/// what is published, and every gate that reads the event's presentation
/// (the lockdown among them), keep the event's actual values.
///
/// For a publication of `n` ballot styles it computes at most `2n + 27`
/// digests. It never holds the styles: it reads them once, and a second time
/// only when values have to be put back, keeping each one's id and digest.
///
/// An event-wide publication whose elections were signed with different
/// `voting_period_end` values is refused (safely): one value is probed for
/// all of them.
pub(crate) struct DesignComparison<'a, S, F> {
    pub source: S,
    /// The styles to compare, in publication order.
    pub ids: &'a [Uuid],
    pub approved: &'a [BallotDesign],
    pub digest_of: F,
}

/// The digest of each style read, in the order read, or the problem of the
/// first one that has none.
pub(crate) type StyleDigests = Result<Vec<(Uuid, DesignDigest)>, Problem>;

impl<S, F> DesignComparison<'_, S, F>
where
    S: StyleSource,
    F: Fn(&BallotStyle) -> Result<DesignDigest, Problem> + Sync,
{
    /// The digests of the styles as published. A style that can't be read is
    /// the error, whether or not one before it has no digest.
    pub async fn published(&self) -> anyhow::Result<StyleDigests> {
        self.digests(None).await
    }

    async fn digests(&self, baseline: Option<&RuntimeBaseline>) -> anyhow::Result<StyleDigests> {
        let mut digests: StyleDigests = Ok(Vec::with_capacity(self.ids.len()));
        let digest_of = &self.digest_of;
        self.source
            .read(self.ids, &mut |id, style| {
                if let Ok(known) = &mut digests {
                    let digest = match baseline {
                        Some(baseline) => digest_of(&baseline.restore(style)),
                        None => digest_of(style),
                    };
                    match digest {
                        Ok(digest) => known.push((id, digest)),
                        Err(problem) => digests = Err(problem),
                    }
                }
                Ok(())
            })
            .await?;
        Ok(digests)
    }

    /// The signed values of the runtime fields, when putting them in the
    /// style `probe` makes its digest `expected`.
    async fn signed_baseline(
        &self,
        probe: Uuid,
        expected: &str,
    ) -> anyhow::Result<Option<RuntimeBaseline>> {
        let mut signed = Ok(None);
        let digest_of = &self.digest_of;
        self.source
            .read(&[probe], &mut |_, style| {
                for baseline in RuntimeBaseline::candidates() {
                    if baseline.holds(style) {
                        continue;
                    }
                    match digest_of(&baseline.restore(style)) {
                        Ok(digest) if digest.sha256 == expected => {
                            signed = Ok(Some(baseline));
                            break;
                        }
                        Ok(_) => {}
                        Err(problem) => {
                            signed = Err(problem);
                            break;
                        }
                    }
                }
                Ok(())
            })
            .await?;
        signed.map_err(|problem| anyhow!(problem.message))
    }

    /// Checks the digests [`Self::published`] found.
    pub async fn check(&self, published: StyleDigests) -> anyhow::Result<ApprovedDesignCheck> {
        let (ids, digests) = sorted(published)?;
        let found = mismatches(self.approved, &digests);

        // One style the manifest approved that differs: only the signed values
        // of the runtime fields can make it its approved design.
        let probe = found.iter().find_map(|mismatch| {
            let expected = mismatch.expected.as_ref()?;
            let first = digests.iter().position(|digest| {
                digest.area == mismatch.area && digest.election == mismatch.election
            })?;
            Some((*ids.get(first)?, expected))
        });
        let signed = match probe {
            Some((probe, expected)) => self.signed_baseline(probe, expected).await?,
            None => None,
        };
        if let Some(baseline) = signed {
            // Every style, with those values, must be exactly its approved
            // design.
            let (_, restored) = sorted(self.digests(Some(&baseline)).await?)?;
            if mismatches(self.approved, &restored).is_empty() {
                return Ok(ApprovedDesignCheck {
                    digests: restored,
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
}

/// Digests ordered as
/// [`sequent_core::election_config::design::ballot_design_digests_with_algorithm`]
/// orders them, with the style of each: of two styles of one area and
/// election, the one read first stays first.
fn sorted(digests: StyleDigests) -> anyhow::Result<(Vec<Uuid>, Vec<DesignDigest>)> {
    let mut digests = digests.map_err(|problem| anyhow!(problem.message))?;
    digests.sort_by(|(_, left), (_, right)| {
        (&left.area, &left.election).cmp(&(&right.area, &right.election))
    });
    Ok(digests.into_iter().unzip())
}

#[cfg(test)]
#[path = "../../../tests/support/whole_design_check.rs"]
mod whole_design_check;

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::election_config::design::{
        ballot_design_digest_with_algorithm, ballot_design_digests_with_algorithm, versioned,
        DesignDigestAlgorithm, DesignKeys,
    };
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

    /// Styles in memory, each known by its place.
    struct Styles<'a>(&'a [BallotStyle]);

    impl StyleSource for Styles<'_> {
        async fn read(
            &self,
            ids: &[Uuid],
            visit: &mut (dyn FnMut(Uuid, &BallotStyle) -> anyhow::Result<()> + Send),
        ) -> anyhow::Result<()> {
            for id in ids {
                visit(*id, &self.0[usize::try_from(id.as_u128())?])?;
            }
            Ok(())
        }
    }

    fn check_with(
        styles: &[BallotStyle],
        approved: &[BallotDesign],
        digest_of: impl Fn(&BallotStyle) -> Result<DesignDigest, Problem> + Sync,
    ) -> anyhow::Result<ApprovedDesignCheck> {
        let ids: Vec<Uuid> = (0..styles.len())
            .map(|place| Uuid::from_u128(place as u128))
            .collect();
        let comparison = DesignComparison {
            source: Styles(styles),
            ids: &ids,
            approved,
            digest_of,
        };
        futures::executor::block_on(async { comparison.check(comparison.published().await?).await })
    }

    /// The check, which must find what the one holding every style found.
    fn check_approved_designs(
        styles: &[BallotStyle],
        keys: &DesignKeys,
        algorithm: DesignDigestAlgorithm,
        approved: &[BallotDesign],
    ) -> anyhow::Result<ApprovedDesignCheck> {
        let check = check_with(styles, approved, |style| {
            ballot_design_digest_with_algorithm(style, keys, algorithm)
        });
        let whole = whole_design_check::check_approved_designs(styles, keys, algorithm, approved);
        match (&check, &whole) {
            (Ok(check), Ok(whole)) => assert_eq!(check, whole),
            (Err(error), Err(problem)) => assert_eq!(error.to_string(), problem.message),
            _ => panic!("{check:?} is not {whole:?}"),
        }
        check
    }

    /// Two styles of one area: the first is the one probed for the signed
    /// values, whichever of the two differs.
    #[test]
    fn a_repeated_ballot_is_checked_as_when_every_style_was_held() {
        let keys = two_area_keys();
        let algorithm = DesignDigestAlgorithm::V2;
        let signed = [
            signed_style("s1", "a2", None),
            signed_style("s2", "a1", None),
        ];
        let approved = approved_of(&signed, &keys, algorithm);
        let enabled = with_enrollment(signed[1].clone(), Some(Enrollment::ENABLED));
        let mut edited = signed[1].clone();
        edited.election_event_annotations = Some(
            [("voter-facing-annotation".to_string(), "edited".to_string())]
                .into_iter()
                .collect(),
        );
        for (styles, restored) in [
            (
                vec![enabled.clone(), signed[0].clone(), enabled.clone()],
                true,
            ),
            (
                vec![signed[1].clone(), signed[0].clone(), enabled.clone()],
                false,
            ),
            (
                vec![enabled.clone(), signed[0].clone(), signed[1].clone()],
                true,
            ),
            (
                vec![edited.clone(), signed[0].clone(), enabled.clone()],
                false,
            ),
            (vec![enabled, signed[0].clone(), edited], false),
        ] {
            let check = check_approved_designs(&styles, &keys, algorithm, &approved).unwrap();
            assert_eq!(check.restored.is_some(), restored);
            assert_eq!(check.mismatches.is_empty(), restored);
        }
    }

    #[test]
    fn the_first_style_without_a_stable_key_is_the_error() {
        let keys = two_area_keys();
        let styles = [
            signed_style("s1", "a1", None),
            signed_style("s2", "unknown-area", None),
            signed_style("s3", "another-unknown-area", None),
        ];
        let error =
            check_approved_designs(&styles, &keys, DesignDigestAlgorithm::V2, &[]).unwrap_err();
        assert!(error.to_string().contains("unknown-area"), "{error}");
        assert!(!error.to_string().contains("another"), "{error}");
    }

    /// A style as the signed package built it: the event's presentation with the
    /// enrollment flag it was approved with.
    fn signed_style(id: &str, area: &str, enrollment: Option<Enrollment>) -> BallotStyle {
        let mut style = style(id, area, "e1");
        style.election_event_presentation = Some(sequent_core::ballot::ElectionEventPresentation {
            enrollment,
            ..Default::default()
        });
        // As an imported package's election presentation: present, with no
        // voting_period_end (the type's own default would say DISALLOWED).
        style.election_presentation = Some(sequent_core::ballot::ElectionPresentation {
            voting_period_end: None,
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
                        voting_period_end: None,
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
                    voting_period_end: None,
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
        // Refused against its approved design, reported as published (the
        // callers add the request for a new signed revision).
        let mismatch = &check.mismatches[0];
        assert_eq!(mismatch.expected.as_ref(), Some(&approved[0].sha256));
        assert_ne!(mismatch.actual, approved[0].sha256);
        assert!(
            mismatch.to_string().contains("not the approved design"),
            "{mismatch}"
        );
    }

    /// A Post's large publication: many areas, one election. The signed values
    /// are found on one style, and every style is hashed at most twice.
    #[test]
    fn a_large_post_publication_is_checked_in_two_passes() {
        const AREAS: usize = 60;
        let areas: Vec<sequent_core::types::hasura::core::Area> = (0..AREAS)
            .map(|index| {
                row(
                    &format!("a{index}"),
                    json!({"name": format!("Area {index}")}),
                )
            })
            .collect();
        let keys = DesignKeys::of_entities(
            &areas,
            &[row("e1", json!({"external_id": "officers"}))],
            &[],
            &[],
        )
        .unwrap();
        let signed: Vec<BallotStyle> = (0..AREAS)
            .map(|index| signed_style(&format!("s{index}"), &format!("a{index}"), None))
            .collect();
        for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
            let approved = approved_of(&signed, &keys, algorithm);
            let published: Vec<BallotStyle> = signed
                .iter()
                .cloned()
                .map(|style| {
                    with_lockdown(
                        with_enrollment(style, Some(Enrollment::ENABLED)),
                        Some(LockedDown::LOCKED_DOWN),
                    )
                })
                .collect();
            let calls = std::sync::atomic::AtomicUsize::new(0);
            let counted = |style: &BallotStyle| {
                calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                ballot_design_digest_with_algorithm(style, &keys, algorithm)
            };
            let check = check_with(&published, &approved, counted).unwrap();
            assert!(check.mismatches.is_empty(), "{algorithm:?}");
            assert_eq!(
                check.restored,
                Some(RuntimeBaseline {
                    enrollment: None,
                    locked_down: None,
                    voting_period_end: None,
                })
            );
            let calls = calls.into_inner();
            assert!(calls <= 2 * AREAS + 27, "{calls} digests");
            // The same result as the public check.
            assert_eq!(
                check,
                check_approved_designs(&published, &keys, algorithm, &approved).unwrap()
            );

            // One area's ballot also edited: the whole publication is refused,
            // reported as published.
            let mut edited = published.clone();
            edited[AREAS - 1].election_event_annotations = Some(
                [("voter-facing-annotation".to_string(), "edited".to_string())]
                    .into_iter()
                    .collect(),
            );
            let check = check_approved_designs(&edited, &keys, algorithm, &approved).unwrap();
            assert_eq!(check.restored, None);
            assert_eq!(check.mismatches.len(), AREAS, "{algorithm:?}");
        }
    }

    fn with_voting_period_end(
        mut style: BallotStyle,
        voting_period_end: Option<VotingPeriodEnd>,
    ) -> BallotStyle {
        style
            .election_presentation
            .as_mut()
            .expect("an election presentation")
            .voting_period_end = voting_period_end;
        style
    }

    /// One scheduled or lifecycle change that lands in the digest: what the
    /// task writes, and the value a package is signed with.
    type Change = fn(BallotStyle) -> BallotStyle;
    fn scheduled_changes() -> Vec<(&'static str, Change)> {
        let changes: [(&'static str, Change); 6] = [
            ("START_ENROLLMENT_PERIOD", |style| {
                with_enrollment(style, Some(Enrollment::ENABLED))
            }),
            ("END_ENROLLMENT_PERIOD", |style| {
                with_enrollment(style, Some(Enrollment::DISABLED))
            }),
            ("START_LOCKDOWN_PERIOD", |style| {
                with_lockdown(style, Some(LockedDown::LOCKED_DOWN))
            }),
            ("END_LOCKDOWN_PERIOD", |style| {
                with_lockdown(style, Some(LockedDown::NOT_LOCKED_DOWN))
            }),
            ("ALLOW_VOTING_PERIOD_END allowed", |style| {
                with_voting_period_end(style, Some(VotingPeriodEnd::ALLOWED))
            }),
            ("ALLOW_VOTING_PERIOD_END disallowed", |style| {
                with_voting_period_end(style, Some(VotingPeriodEnd::DISALLOWED))
            }),
        ];
        changes.to_vec()
    }

    fn all_scheduled_changes(style: BallotStyle) -> BallotStyle {
        // The last write of each field wins, as on the event.
        scheduled_changes()
            .into_iter()
            .fold(style, |style, (_, change)| change(style))
    }

    /// meta#15651: past-dated scheduled events ran at import, and
    /// ALLOW_VOTING_PERIOD_END set every election's `voting_period_end` from
    /// null to "allowed" after the package was signed.
    #[test]
    fn each_scheduled_change_and_all_together_still_match_the_approved_design() {
        let keys = two_area_keys();
        let signed = [
            signed_style("s1", "a1", None),
            signed_style("s2", "a2", None),
        ];
        let mut changes = scheduled_changes();
        changes.push(("all of them", all_scheduled_changes));
        for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
            let approved = approved_of(&signed, &keys, algorithm);
            for (name, change) in &changes {
                let published: Vec<BallotStyle> = signed.iter().cloned().map(change).collect();
                // The change lands in the digest.
                assert!(
                    !mismatches(
                        &approved,
                        &ballot_design_digests_with_algorithm(&published, &keys, algorithm)
                            .unwrap()
                    )
                    .is_empty(),
                    "{algorithm:?} {name}"
                );
                let check =
                    check_approved_designs(&published, &keys, algorithm, &approved).unwrap();
                assert!(
                    check.mismatches.is_empty(),
                    "{algorithm:?} {name}: {check:?}"
                );
                assert_eq!(
                    check.restored,
                    Some(RuntimeBaseline {
                        enrollment: None,
                        locked_down: None,
                        voting_period_end: None,
                    }),
                    "{algorithm:?} {name}"
                );
                assert_eq!(
                    check.digests.iter().map(|d| &d.sha256).collect::<Vec<_>>(),
                    approved.iter().map(|d| &d.sha256).collect::<Vec<_>>(),
                    "{algorithm:?} {name}"
                );
            }
        }
    }

    #[test]
    fn a_voting_period_end_signed_with_a_value_is_restored_to_it() {
        let keys = two_area_keys();
        for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
            for (signed_value, runtime) in [
                (
                    Some(VotingPeriodEnd::ALLOWED),
                    Some(VotingPeriodEnd::DISALLOWED),
                ),
                (
                    Some(VotingPeriodEnd::DISALLOWED),
                    Some(VotingPeriodEnd::ALLOWED),
                ),
            ] {
                let signed: Vec<BallotStyle> = [("s1", "a1"), ("s2", "a2")]
                    .into_iter()
                    .map(|(id, area)| {
                        with_voting_period_end(signed_style(id, area, None), signed_value.clone())
                    })
                    .collect();
                let approved = approved_of(&signed, &keys, algorithm);
                let published: Vec<BallotStyle> = signed
                    .iter()
                    .cloned()
                    .map(|style| with_voting_period_end(style, runtime.clone()))
                    .collect();
                let check =
                    check_approved_designs(&published, &keys, algorithm, &approved).unwrap();
                assert!(check.mismatches.is_empty(), "{algorithm:?} {check:?}");
                assert_eq!(
                    check
                        .restored
                        .and_then(|baseline| baseline.voting_period_end),
                    signed_value
                );
            }
        }
    }

    #[test]
    fn a_scheduled_change_does_not_cover_an_unsigned_edit() {
        let keys = two_area_keys();
        let signed = [signed_style("s1", "a1", None)];
        let mut changes = scheduled_changes();
        changes.push(("all of them", all_scheduled_changes));
        for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
            let approved = approved_of(&signed, &keys, algorithm);
            for (name, change) in &changes {
                let mut published = change(signed[0].clone());
                // Another election presentation field than voting_period_end.
                published
                    .election_presentation
                    .as_mut()
                    .unwrap()
                    .grace_period_secs = Some(600);
                let check = check_approved_designs(
                    std::slice::from_ref(&published),
                    &keys,
                    algorithm,
                    &approved,
                )
                .unwrap();
                assert_eq!(check.mismatches.len(), 1, "{algorithm:?} {name}");
                assert_eq!(check.restored, None, "{algorithm:?} {name}");
            }
        }
    }

    #[test]
    fn elections_signed_with_different_voting_period_ends_are_refused() {
        // One value is probed for the whole publication: an event-wide one
        // whose elections were signed differently fails, safely.
        let keys = DesignKeys::of_entities(
            &[row::<sequent_core::types::hasura::core::Area>(
                "a1",
                json!({"name": "North"}),
            )],
            &[
                row("e1", json!({"external_id": "officers"})),
                row("e2", json!({"external_id": "board"})),
            ],
            &[],
            &[],
        )
        .unwrap();
        let mut second = signed_style("s2", "a1", None);
        second.election_id = "e2".into();
        let signed = [
            with_voting_period_end(signed_style("s1", "a1", None), None),
            with_voting_period_end(second, Some(VotingPeriodEnd::DISALLOWED)),
        ];
        let approved = approved_of(&signed, &keys, DesignDigestAlgorithm::V2);
        let published: Vec<BallotStyle> = signed
            .iter()
            .cloned()
            .map(|style| with_voting_period_end(style, Some(VotingPeriodEnd::ALLOWED)))
            .collect();
        let check = check_approved_designs(&published, &keys, DesignDigestAlgorithm::V2, &approved)
            .unwrap();
        assert_eq!(check.restored, None);
        assert_eq!(check.mismatches.len(), 2);
    }

    /// The presentation fields the baseline puts back.
    const BASELINE_FIELDS: [&str; 3] = ["enrollment", "locked_down", "voting_period_end"];

    /// The files of the tasks the schedule runs, and of the voting lifecycle
    /// (start, pause, resume, stop, close).
    fn scheduled_and_lifecycle_sources() -> Vec<(String, String)> {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut paths: Vec<std::path::PathBuf> = std::fs::read_dir(src.join("tasks"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                let name = path.file_name().unwrap().to_string_lossy().to_string();
                name.starts_with("manage_election")
                    || name.starts_with("scheduled_events")
                    || name == "recompute_schedule_instants.rs"
            })
            .collect();
        for service in [
            "voting_status.rs",
            "election_event_status.rs",
            "election_dates.rs",
            "schedule_recompute.rs",
        ] {
            paths.push(src.join("services").join(service));
        }
        paths.sort();
        assert!(paths.len() >= 14, "{paths:?}");
        paths
            .into_iter()
            .map(|path| {
                let text = std::fs::read_to_string(&path).unwrap();
                (
                    path.file_name().unwrap().to_string_lossy().to_string(),
                    text,
                )
            })
            .collect()
    }

    /// Presentation fields `text` assigns: `presentation.field = …` and the
    /// fields of a `…Presentation { field: …, ..rest }` literal.
    fn presentation_fields_written(text: &str) -> Vec<String> {
        let assignment = regex::Regex::new(r"presentation\.([a-z_0-9]+)\s*=[^=]").unwrap();
        let mut fields: Vec<String> = assignment
            .captures_iter(text)
            .map(|captures| captures[1].to_string())
            .collect();
        let lines: Vec<&str> = text.lines().collect();
        let literal =
            regex::Regex::new(r"=\s*(ElectionEvent|Election)Presentation\s*\{\s*$").unwrap();
        let field = regex::Regex::new(r"^(\s*)([a-z_0-9]+)\s*:").unwrap();
        for (index, line) in lines.iter().enumerate() {
            if !literal.is_match(line) {
                continue;
            }
            let mut indent = None;
            for next in &lines[index + 1..] {
                let trimmed = next.trim_start();
                let depth = next.len() - trimmed.len();
                if trimmed.starts_with("..")
                    || (trimmed.starts_with('}') && indent.map_or(true, |i| depth < i))
                {
                    break;
                }
                if let Some(captures) = field.captures(next) {
                    let at = captures[1].len();
                    if indent.map_or(true, |i| i == at) {
                        indent = Some(at);
                        fields.push(captures[2].to_string());
                    }
                }
            }
        }
        fields
    }

    /// Guard for meta#15651: a scheduled or lifecycle task that starts writing
    /// another field a design digest covers would make every publication
    /// signed before it run publication-invalid. Add the field to
    /// [`RuntimeBaseline`] (or keep it out of the ballot style) and here.
    #[test]
    fn scheduled_and_lifecycle_tasks_write_no_other_design_field() {
        // Writers of what a ballot style embeds (the presentations,
        // annotations and descriptions of the event, elections, areas,
        // contests and candidates), and the files allowed to call them.
        let presentation_writers = [
            "update_election_event_presentation",
            "update_election_presentation",
        ];
        let allowed_presentation_writers = [
            "manage_election_event_enrollment.rs",
            "manage_election_event_lockdown.rs",
            "manage_election_voting_period_end.rs",
            "manage_election_event_date.rs",
        ];
        let other_writers = [
            "update_election_event_annotations",
            "update_area",
            "update_contest",
            "update_candidate",
        ];
        let digest_sql = regex::Regex::new(
            r"(?is)UPDATE\s+sequent_backend\.(election_event|election|area|contest|candidate)\b[^;]*?\bSET\b[^;]*?\b(presentation|annotations|description|name|alias|num_allowed_revotes|external_id)\s*=",
        )
        .unwrap();
        let sources = scheduled_and_lifecycle_sources();
        for (file, text) in &sources {
            for writer in other_writers {
                assert!(
                    !text.contains(&format!("{writer}(")),
                    "{file} calls {writer}: a design digest covers what it writes"
                );
            }
            for writer in presentation_writers {
                if text.contains(&format!("{writer}(")) {
                    assert!(
                        allowed_presentation_writers.contains(&file.as_str()),
                        "{file} calls {writer}: list what it writes in RuntimeBaseline"
                    );
                }
            }
            assert!(
                !digest_sql.is_match(text),
                "{file} updates a column a design digest covers"
            );
            for field in presentation_fields_written(text) {
                assert!(
                    BASELINE_FIELDS.contains(&field.as_str()),
                    "{file} writes presentation.{field}, which a design digest covers \
                     and RuntimeBaseline does not put back"
                );
            }
        }
        // The scan sees the writes it guards.
        let written: Vec<String> = sources
            .iter()
            .flat_map(|(_, text)| presentation_fields_written(text))
            .collect();
        for field in BASELINE_FIELDS {
            assert!(
                written.iter().any(|w| w == field),
                "{field} not found: {written:?}"
            );
        }
    }

    #[test]
    fn the_guard_scan_finds_assignments_and_literals() {
        let text = "let p = ElectionEventPresentation {\n    css: Some(x),\n    i18n: Some(Inner {\n        nested: 1,\n    }),\n    ..rest\n};\npresentation.custom_urls = None;\nif presentation.locked_down == None {}\n";
        assert_eq!(
            presentation_fields_written(text),
            vec![
                "custom_urls".to_string(),
                "css".to_string(),
                "i18n".to_string()
            ]
        );
    }
}
