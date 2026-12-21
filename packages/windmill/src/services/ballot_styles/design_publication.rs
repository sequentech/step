// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Design Publish: the signers approve a generated publication's ballots as
//! the event's signed design, before the keys ceremony, without making them
//! usable for voting. What they sign is [`design_publication_subject`]: the
//! design-publication purpose, the publication and its Post, the signed
//! configuration revision and the exact approved design digests. A live
//! Publish signs another subject (`configuration_subject`, over the actual
//! publication data), so a design publication's signatures never authorize
//! one.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use super::design_check::DesignCheck;

/// The purpose a design publication's signatures are bound to.
pub const DESIGN_PUBLICATION_PURPOSE: &str = "design-publication-not-for-voting";

/// What the signers of a Design Publish approve. Refused unless every ballot
/// is an approved design of the event's signed configuration: an event with
/// no signed configuration, or a ballot that differs, needs a newly signed
/// revision, not a design publication.
pub fn design_publication_subject(
    check: Option<&DesignCheck>,
    ballot_publication_id: &str,
    election_id: Option<&str>,
) -> Result<Value> {
    let check = check.ok_or_else(|| {
        anyhow!(
            "Design Publish needs an event imported from a signed configuration; import a signed \
             revision first"
        )
    })?;
    if !check.mismatches.is_empty() {
        return Err(anyhow!(
            "Design Publish needs every ballot to be an approved design; have the changes approved \
             and signed in a new configuration revision: {}",
            check
                .mismatches
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    // Exactly the approved ballots of the publication's Posts: nonempty, none
    // missing, none of another Post, no style without EML.
    let coverage = check.coverage_problems();
    if !coverage.is_empty() {
        return Err(anyhow!(
            "Design Publish needs the publication to be exactly its Posts' approved ballots: {}",
            coverage.join("; ")
        ));
    }
    let mut digests: Vec<Value> = check
        .digests
        .iter()
        .map(|digest| {
            json!({
                "area": digest.area,
                "election": digest.election,
                "sha256": digest.sha256,
            })
        })
        .collect();
    digests.sort_by_key(|digest| {
        (
            digest["area"].as_str().unwrap_or_default().to_string(),
            digest["election"].as_str().unwrap_or_default().to_string(),
        )
    });
    Ok(json!({
        "purpose": DESIGN_PUBLICATION_PURPOSE,
        "for_voting": false,
        "ballot_publication_id": ballot_publication_id,
        "election_id": election_id,
        "configuration": {
            "external_id": check.external_id,
            "revision": check.revision,
            "manifest_sha256": check.manifest_sha256,
        },
        "design_digests": digests,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::signing::actions::configuration::canonical_text;
    use sequent_core::election_config::design::{BallotDesign, DesignDigest, DesignMismatch};

    fn digest(area: &str, sha256: &str) -> DesignDigest {
        DesignDigest {
            area: area.to_string(),
            election: "officers".to_string(),
            sha256: sha256.repeat(32),
        }
    }

    /// A check that found exactly the approved designs of `digests`.
    fn check(digests: Vec<DesignDigest>) -> DesignCheck {
        let expected = digests
            .iter()
            .map(|digest| BallotDesign {
                area: digest.area.clone(),
                election: digest.election.clone(),
                version: 1,
                sha256: digest.sha256.clone(),
            })
            .collect();
        DesignCheck {
            external_id: "ov-2028".to_string(),
            revision: 3,
            manifest_sha256: "ab".repeat(32),
            digests,
            mismatches: Vec::new(),
            restored: None,
            expected,
            unreadable_styles: 0,
            posts_without_design: Vec::new(),
        }
    }

    #[test]
    fn a_publication_that_is_not_exactly_its_posts_approved_ballots_is_refused() {
        // A style without EML.
        let mut unreadable = check(vec![digest("North", "ef")]);
        unreadable.unreadable_styles = 1;
        // An approved ballot of the Post missing.
        let mut missing = check(vec![digest("North", "ef")]);
        missing.digests.clear();
        // A ballot of another Post.
        let mut other = check(vec![digest("North", "ef")]);
        other.expected.clear();
        // A Post of the publication with no approved design.
        let mut unapproved_post = check(vec![digest("North", "ef")]);
        unapproved_post.posts_without_design = vec!["senate".to_string()];
        // Two ballots for one area and Post.
        let mut duplicated = check(vec![digest("North", "ef")]);
        duplicated.digests.push(digest("North", "ef"));
        // Two approved designs for one ballot.
        let mut twice_approved = check(vec![digest("North", "ef")]);
        let again = twice_approved.expected[0].clone();
        twice_approved.expected.push(again);
        for incomplete in [
            unreadable,
            missing,
            other,
            unapproved_post,
            duplicated,
            twice_approved,
        ] {
            let error = design_publication_subject(Some(&incomplete), "publication", Some("post"))
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("exactly its Posts' approved ballots"),
                "{error}"
            );
        }
    }

    #[test]
    fn signers_approve_the_exact_designs_for_their_purpose_only() {
        let approved = check(vec![digest("South", "cd"), digest("North", "ef")]);
        let subject =
            design_publication_subject(Some(&approved), "publication", Some("post")).unwrap();
        assert_eq!(subject["purpose"], DESIGN_PUBLICATION_PURPOSE);
        assert_eq!(subject["for_voting"], false);
        assert_eq!(subject["ballot_publication_id"], "publication");
        assert_eq!(subject["election_id"], "post");
        assert_eq!(subject["configuration"]["revision"], 3);
        assert_eq!(subject["configuration"]["manifest_sha256"], "ab".repeat(32));
        // In a fixed order, whatever order the check found them in.
        assert_eq!(subject["design_digests"][0]["area"], "North");
        assert_eq!(subject["design_digests"][1]["sha256"], "cd".repeat(32));
    }

    #[test]
    fn any_other_design_publication_or_post_is_another_subject() {
        let signed = canonical_text(
            &design_publication_subject(
                Some(&check(vec![digest("North", "ef")])),
                "publication",
                Some("post"),
            )
            .unwrap(),
        );
        for other in [
            design_publication_subject(
                Some(&check(vec![digest("North", "e0")])),
                "publication",
                Some("post"),
            ),
            design_publication_subject(
                Some(&check(vec![digest("North", "ef")])),
                "another",
                Some("post"),
            ),
            design_publication_subject(
                Some(&check(vec![digest("North", "ef")])),
                "publication",
                None,
            ),
        ] {
            assert_ne!(canonical_text(&other.unwrap()), signed);
        }
    }

    #[test]
    fn without_a_signed_configuration_there_is_nothing_to_design_publish() {
        let error = design_publication_subject(None, "publication", None).unwrap_err();
        assert!(error.to_string().contains("signed revision"), "{error}");
    }

    #[test]
    fn a_design_that_differs_needs_a_new_signed_revision() {
        let mut differs = check(vec![digest("North", "ef")]);
        differs.mismatches.push(DesignMismatch {
            area: "North".to_string(),
            election: "officers".to_string(),
            expected: Some("ef".repeat(32)),
            actual: "00".repeat(32),
        });
        let error = design_publication_subject(Some(&differs), "publication", None).unwrap_err();
        assert!(
            error.to_string().contains("new configuration revision"),
            "{error}"
        );
    }
}
