// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Publication of an event imported from a signed configuration package:
//! each ballot style about to be published must be the design the package's
//! manifest approved. The digest is the one the Election Architect computed
//! before signing, by the same function, so an event edited after import is
//! refused here rather than published.

use anyhow::{anyhow, Result};
use deadpool_postgres::Transaction;
use electoral_log::messages::newtypes::{ConfigurationDesignDigest, PublishedConfiguration};
use sequent_core::ballot::BallotStyle;
use sequent_core::election_config::design::{
    ballot_design_digest_with_algorithm, BallotDesign, DesignDigest, DesignKeys, DesignMismatch,
};
use std::collections::BTreeSet;

use super::runtime_baseline::{DesignComparison, RuntimeBaseline};
use super::style_reader::{StyleReader, StyleSource};
use serde::Serialize;
use tracing::instrument;
use uuid::Uuid;

use crate::postgres::area::get_event_areas;
use crate::postgres::ballot_publication::get_ballot_publication_by_id;
use crate::postgres::ballot_style::get_publication_style_index;
use crate::postgres::candidate::export_candidates;
use crate::postgres::configuration_packages::manifest_of_event;
use crate::postgres::contest::export_contests;
use crate::postgres::document::get_event_or_tenant_document_names;
use crate::postgres::election::get_elections;

/// What the check found for a publication of a signed configuration.
#[derive(Debug, Clone)]
pub struct DesignCheck {
    pub external_id: String,
    pub revision: u64,
    pub manifest_sha256: String,
    pub digests: Vec<DesignDigest>,
    pub mismatches: Vec<DesignMismatch>,
    /// The scheduled enrollment, lockdown and voting-period-end values the
    /// designs were signed with, when changes since then had to be put back to match them.
    pub restored: Option<RuntimeBaseline>,
    /// The approved designs this publication must hold exactly: those of its
    /// Posts (all of them for an event-wide publication).
    pub expected: Vec<BallotDesign>,
    /// Ballot style rows of the publication with no EML, which can't be
    /// compared with anything.
    pub unreadable_styles: usize,
    /// Posts of a Post publication the signed configuration approves no
    /// ballot for (or that aren't in the configuration at all).
    pub posts_without_design: Vec<String>,
}

/// What keeps a publication from being exactly its Posts' approved designs,
/// beyond a design that differs ([`DesignCheck::mismatches`]): no approved
/// design for its Posts or for one of them, two approved designs for one
/// ballot, no ballots, two ballots for one area and Post, a style without
/// EML, an approved ballot it lacks, or a ballot of another Post. Empty when
/// it covers exactly them, once each.
pub fn coverage_problems(
    expected: &[BallotDesign],
    published: &[DesignDigest],
    unreadable_styles: usize,
    posts_without_design: &[String],
) -> Vec<String> {
    let mut problems = Vec::new();
    for post in posts_without_design {
        problems.push(format!(
            "the signed configuration approves no ballot for the Post {post}; \
             have it approved and signed in a new configuration revision"
        ));
    }
    if unreadable_styles > 0 {
        problems.push(format!(
            "{unreadable_styles} ballot style(s) of the publication have no EML to compare; \
             generate the publication again"
        ));
    }
    if expected.is_empty() {
        problems.push(
            "the signed configuration approves no ballot for this publication's Posts; \
             have them approved and signed in a new configuration revision"
                .to_string(),
        );
    }
    if published.is_empty() {
        problems.push("the publication has no ballots".to_string());
    }
    // Each ballot once: which of two designs or styles for the same area and
    // Post would be the one is not for this check to choose.
    let approved = once_each(
        expected
            .iter()
            .map(|design| (design.area.as_str(), design.election.as_str())),
        "the signed configuration approves more than one design for",
        &mut problems,
    );
    let present = once_each(
        published
            .iter()
            .map(|digest| (digest.area.as_str(), digest.election.as_str())),
        "the publication has more than one ballot for",
        &mut problems,
    );
    for (area, election) in approved.difference(&present) {
        problems.push(format!(
            "the approved ballot of {area} in {election} is not in this publication"
        ));
    }
    for (area, election) in present.difference(&approved) {
        problems.push(format!(
            "the ballot of {area} in {election} is not an approved ballot of this publication's Posts"
        ));
    }
    problems
}

/// The distinct (area, Post) pairs, with a problem for each one repeated.
fn once_each<'a>(
    pairs: impl Iterator<Item = (&'a str, &'a str)>,
    repeated: &str,
    problems: &mut Vec<String>,
) -> BTreeSet<(&'a str, &'a str)> {
    let mut seen = BTreeSet::new();
    let mut reported = BTreeSet::new();
    for pair in pairs {
        if !seen.insert(pair) && reported.insert(pair) {
            problems.push(format!("{repeated} {} in {}", pair.0, pair.1));
        }
    }
    seen
}

impl DesignCheck {
    /// [`coverage_problems`] of this check.
    pub fn coverage_problems(&self) -> Vec<String> {
        coverage_problems(
            &self.expected,
            &self.digests,
            self.unreadable_styles,
            &self.posts_without_design,
        )
    }

    /// What the publication's electoral log entry says of the configuration:
    /// its revision, the manifest SHA-256 and the digest of each design
    /// published.
    ///
    /// `design_digests` are the manifest's **approved** design digests, which
    /// a verifier compares with the package; they are not the raw digests of
    /// the live ballot styles. When scheduled events changed the enrollment
    /// or lockdown flags since signing, the digests recorded are those with
    /// the two flags back at their signed values ([`DesignComparison`]),
    /// which are exactly the approved ones. The protected-action publication
    /// digest over the actual data is separate and unchanged.
    pub fn published(self) -> PublishedConfiguration {
        PublishedConfiguration {
            external_id: self.external_id,
            revision: self.revision,
            manifest_sha256: self.manifest_sha256,
            design_digests: self
                .digests
                .into_iter()
                .map(|digest| ConfigurationDesignDigest {
                    area: digest.area,
                    election: digest.election,
                    sha256: digest.sha256,
                })
                .collect(),
        }
    }
}

/// `None` for an event that was not imported from a signed package.
#[instrument(skip(hasura_transaction), err)]
pub async fn check_publication_designs(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> Result<Option<DesignCheck>> {
    check_designs(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
        DesignScope::All,
    )
    .await
}

/// Readiness compares the union of designs still available for voting. An
/// earlier event-wide publication can retain tombstoned styles after one
/// election is republished separately.
pub async fn check_active_publication_designs(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> Result<Option<DesignCheck>> {
    check_designs(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
        DesignScope::Active,
    )
    .await
}

#[derive(Clone, Copy)]
enum DesignScope {
    All,
    Active,
}

async fn check_designs(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    scope: DesignScope,
) -> Result<Option<DesignCheck>> {
    let Some((manifest, manifest_sha256)) =
        manifest_of_event(hasura_transaction, tenant_id, election_event_id).await?
    else {
        return Ok(None);
    };

    let areas = get_event_areas(hasura_transaction, tenant_id, election_event_id).await?;
    let elections = get_elections(hasura_transaction, tenant_id, election_event_id).await?;
    let contests = export_contests(hasura_transaction, tenant_id, election_event_id).await?;
    let candidates = export_candidates(hasura_transaction, tenant_id, election_event_id).await?;
    let mut keys = DesignKeys::of_entities(&areas, &elections, &contests, &candidates)
        .map_err(|problem| anyhow!(problem.message))?;
    let image_ids: Vec<String> = candidates
        .iter()
        .filter_map(|candidate| candidate.image_document_id.clone())
        .collect();
    let image_names = get_event_or_tenant_document_names(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &image_ids,
    )
    .await?;
    for (document_id, name) in &image_names {
        keys = keys.with_document(document_id, name);
    }

    // The styles are read a page at a time and only their digests kept, so a
    // publication with many areas is never held in memory at once.
    let rows: Vec<_> = get_publication_style_index(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
        None,
    )
    .await?
    .into_iter()
    .filter(|row| matches!(scope, DesignScope::All) || !row.deleted)
    .collect();
    // Counted, not skipped silently: the review and Design Publish refuse a
    // publication with a style they can't compare.
    let unreadable_styles = rows.iter().filter(|row| !row.has_eml).count();
    let ids: Vec<Uuid> = rows
        .iter()
        .filter(|row| row.has_eml)
        .map(|row| row.id)
        .collect();
    let algorithm = manifest.content.ballot_design_digest_algorithm;
    let comparison = DesignComparison {
        source: StyleReader {
            transaction: hasura_transaction,
            tenant_id,
            election_event_id,
        },
        ids: &ids,
        approved: &manifest.content.ballot_designs,
        digest_of: |style: &BallotStyle| {
            ballot_design_digest_with_algorithm(style, &keys, algorithm)
        },
    };
    let published = comparison.published().await?;

    // The approved designs of the publication's Posts.
    let publication = get_ballot_publication_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
    )
    .await?
    .ok_or_else(|| anyhow!("Can't find ballot publication {ballot_publication_id}"))?;
    let mut posts_without_design = Vec::new();
    let expected: Vec<BallotDesign> = match &publication.election_ids {
        Some(election_ids) => {
            let mut posts: Vec<&str> = Vec::new();
            for id in election_ids {
                match keys.key(id) {
                    Some(post)
                        if manifest
                            .content
                            .ballot_designs
                            .iter()
                            .any(|design| design.election == post) =>
                    {
                        posts.push(post)
                    }
                    // Not silently left out: a Post of the publication with
                    // nothing approved (or no key) is a coverage problem.
                    Some(post) => posts_without_design.push(post.to_string()),
                    None => posts_without_design.push(id.clone()),
                }
            }
            manifest
                .content
                .ballot_designs
                .iter()
                .filter(|design| posts.contains(&design.election.as_str()))
                .cloned()
                .collect()
        }
        None => manifest.content.ballot_designs.clone(),
    };
    // Only the event's enrollment and lockdown flags and the election's
    // voting_period_end, which scheduled events set after signing, may differ
    // from the signed designs.
    let check = comparison.check(published).await?;

    Ok(Some(DesignCheck {
        mismatches: check.mismatches,
        external_id: manifest.configuration.external_id.clone(),
        revision: manifest.configuration.revision,
        manifest_sha256,
        digests: check.digests,
        restored: check.restored,
        expected,
        unreadable_styles,
        posts_without_design,
    }))
}

/// What Review shows of a generated publication before it is published:
/// whether its ballots are the signed designs, and whether it could be used
/// for voting yet. Reading it changes nothing: the publication stays an
/// unpublished draft, which voters never receive and which nothing casts,
/// opens or tallies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesignReview {
    pub ballot_publication_id: String,
    pub published: bool,
    /// `None` for an event that was not imported from a signed package.
    pub signed: Option<SignedDesignReview>,
    /// Whether every ballot style carries an election key that is not the
    /// demo stand-in. Only Publish verifies it against its key ceremony; a
    /// draft without official keys is for design review only.
    pub official_keys: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SignedDesignReview {
    pub external_id: String,
    pub revision: u64,
    pub manifest_sha256: String,
    /// Every ballot is an approved design.
    pub approved: bool,
    pub mismatches: Vec<String>,
    pub restored: Option<RuntimeBaseline>,
}

/// Whether a style has a key that is not the demo stand-in that a style gets
/// before its election's key ceremony.
fn has_official_key(style: &BallotStyle) -> bool {
    style.public_key.as_ref().is_some_and(|key| !key.is_demo)
}

/// Reviews a publication's designs against the event's signed configuration.
/// Read only: the caller rolls its transaction back.
#[instrument(skip(hasura_transaction), err)]
pub async fn review_publication_designs(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> Result<DesignReview> {
    let publication = get_ballot_publication_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
    )
    .await?
    .ok_or_else(|| anyhow!("Can't find ballot publication {ballot_publication_id}"))?;
    let ids: Vec<Uuid> = get_publication_style_index(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
        None,
    )
    .await?
    .into_iter()
    .filter(|row| !row.deleted && row.has_eml)
    .map(|row| row.id)
    .collect();
    let mut official_keys = !ids.is_empty();
    StyleReader {
        transaction: hasura_transaction,
        tenant_id,
        election_event_id,
    }
    .read(&ids, &mut |_, style| {
        official_keys &= has_official_key(style);
        Ok(())
    })
    .await?;
    let signed = check_publication_designs(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
    )
    .await?
    .map(|check| SignedDesignReview {
        approved: check.mismatches.is_empty() && check.coverage_problems().is_empty(),
        mismatches: check
            .mismatches
            .iter()
            .map(ToString::to_string)
            .chain(check.coverage_problems())
            .collect(),
        external_id: check.external_id,
        revision: check.revision,
        manifest_sha256: check.manifest_sha256,
        restored: check.restored,
    });
    Ok(DesignReview {
        ballot_publication_id: ballot_publication_id.to_string(),
        published: publication.published_at.is_some(),
        signed,
        official_keys,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style_with_key(key: Option<(&str, bool)>) -> BallotStyle {
        let mut style: BallotStyle = serde_json::from_value(serde_json::json!({
            "id": "s",
            "tenant_id": "t",
            "election_event_id": "ev",
            "election_id": "e",
            "area_id": "a",
            "contests": []
        }))
        .unwrap();
        style.public_key = key.map(|(public_key, is_demo)| {
            serde_json::from_value(serde_json::json!({
                "public_key": public_key,
                "is_demo": is_demo
            }))
            .unwrap()
        });
        style
    }

    #[test]
    fn the_demo_key_is_never_an_official_one() {
        let official = style_with_key(Some(("ceremony-key", false)));
        let demo = style_with_key(Some(("demo-key", true)));
        let none = style_with_key(None);
        assert!(has_official_key(&official));
        assert!(!has_official_key(&demo));
        assert!(!has_official_key(&none));
    }

    fn approved(area: &str) -> BallotDesign {
        BallotDesign {
            area: area.to_string(),
            election: "post".to_string(),
            version: 1,
            sha256: "ab".repeat(32),
        }
    }

    fn digest_of(area: &str) -> DesignDigest {
        DesignDigest {
            area: area.to_string(),
            election: "post".to_string(),
            sha256: "ab".repeat(32),
        }
    }

    #[test]
    fn a_publication_covering_exactly_its_posts_approved_ballots_has_no_problem() {
        assert!(coverage_problems(
            &[approved("North"), approved("South")],
            &[digest_of("South"), digest_of("North")],
            0,
            &[]
        )
        .is_empty());
    }

    #[test]
    fn coverage_fails_closed() {
        let only = |problems: Vec<String>, needle: &str| {
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].contains(needle), "{problems:?}");
        };
        // An approved ballot of the Post it lacks.
        only(
            coverage_problems(
                &[approved("North"), approved("South")],
                &[digest_of("North")],
                0,
                &[],
            ),
            "South in post is not in this publication",
        );
        // A ballot outside its Posts' approved ones.
        only(
            coverage_problems(
                &[approved("North")],
                &[digest_of("North"), digest_of("East")],
                0,
                &[],
            ),
            "East in post is not an approved ballot",
        );
        // A style with no EML, even when the rest is exact.
        only(
            coverage_problems(&[approved("North")], &[digest_of("North")], 1, &[]),
            "no EML",
        );
        // Nothing approved for its Posts, and nothing published.
        let problems = coverage_problems(&[], &[], 0, &[]);
        assert!(
            problems.iter().any(|p| p.contains("approves no ballot")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains("has no ballots")),
            "{problems:?}"
        );
    }

    #[test]
    fn coverage_fails_closed_on_missing_and_duplicate_post_designs() {
        let only = |problems: Vec<String>, needle: &str| {
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].contains(needle), "{problems:?}");
        };
        // One Post of the publication has no approved design, even though
        // the other Post's ballots are exact.
        only(
            coverage_problems(
                &[approved("North")],
                &[digest_of("North")],
                0,
                &["senate".to_string()],
            ),
            "approves no ballot for the Post senate",
        );
        // Two approved designs for one ballot: neither is chosen.
        let mut other = approved("North");
        other.sha256 = "cd".repeat(32);
        only(
            coverage_problems(
                &[approved("North"), other.clone(), other],
                &[digest_of("North")],
                0,
                &[],
            ),
            "more than one design for North in post",
        );
        // Two ballots for one area and Post, both the approved digest.
        only(
            coverage_problems(
                &[approved("North")],
                &[digest_of("North"), digest_of("North")],
                0,
                &[],
            ),
            "more than one ballot for North in post",
        );
    }

    #[test]
    fn a_publication_logs_the_manifest_and_every_design_it_published() {
        let design = |area: &str, byte: &str| DesignDigest {
            area: area.to_string(),
            election: "national".to_string(),
            sha256: byte.repeat(32),
        };
        let published = DesignCheck {
            external_id: "ov-2028".to_string(),
            revision: 8,
            manifest_sha256: "ab".repeat(32),
            digests: vec![design("Post 1", "cd"), design("Post 2", "ef")],
            mismatches: Vec::new(),
            restored: None,
            expected: Vec::new(),
            unreadable_styles: 0,
            posts_without_design: Vec::new(),
        }
        .published();

        assert_eq!(published.external_id, "ov-2028");
        assert_eq!(published.revision, 8);
        assert_eq!(published.manifest_sha256, "ab".repeat(32));
        let designs: Vec<_> = published
            .design_digests
            .iter()
            .map(|design| {
                (
                    design.area.as_str(),
                    design.election.as_str(),
                    design.sha256.clone(),
                )
            })
            .collect();
        assert_eq!(
            designs,
            vec![
                ("Post 1", "national", "cd".repeat(32)),
                ("Post 2", "national", "ef".repeat(32)),
            ]
        );
    }
}
