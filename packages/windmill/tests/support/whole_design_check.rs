// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The signed-design check as it was when it held every ballot style of the
//! publication at once: the reference the paged check is compared with. The
//! including module provides `ApprovedDesignCheck` and `RuntimeBaseline`.

use super::{ApprovedDesignCheck, RuntimeBaseline};
use sequent_core::ballot::{BallotStyle, Enrollment, LockedDown, VotingPeriodEnd};
use sequent_core::election_config::design::{
    ballot_design_digest_with_algorithm, mismatches, BallotDesign, DesignDigest,
    DesignDigestAlgorithm, DesignKeys,
};
use sequent_core::election_config::problem::Problem;

/// The values the three runtime fields can hold together, in the order they
/// are tried.
fn baselines() -> Vec<RuntimeBaseline> {
    let mut baselines = Vec::new();
    for enrollment in [None, Some(Enrollment::ENABLED), Some(Enrollment::DISABLED)] {
        for locked_down in [
            None,
            Some(LockedDown::LOCKED_DOWN),
            Some(LockedDown::NOT_LOCKED_DOWN),
        ] {
            for voting_period_end in [
                None,
                Some(VotingPeriodEnd::ALLOWED),
                Some(VotingPeriodEnd::DISALLOWED),
            ] {
                baselines.push(RuntimeBaseline {
                    enrollment: enrollment.clone(),
                    locked_down: locked_down.clone(),
                    voting_period_end,
                });
            }
        }
    }
    baselines
}

fn holds(baseline: &RuntimeBaseline, style: &BallotStyle) -> bool {
    style
        .election_event_presentation
        .as_ref()
        .map_or(true, |presentation| {
            presentation.enrollment == baseline.enrollment
                && presentation.locked_down == baseline.locked_down
        })
        && style
            .election_presentation
            .as_ref()
            .map_or(true, |presentation| {
                presentation.voting_period_end == baseline.voting_period_end
            })
}

fn restore(baseline: &RuntimeBaseline, style: &BallotStyle) -> BallotStyle {
    let mut style = style.clone();
    if let Some(presentation) = style.election_event_presentation.as_mut() {
        presentation.enrollment = baseline.enrollment.clone();
        presentation.locked_down = baseline.locked_down.clone();
    }
    if let Some(presentation) = style.election_presentation.as_mut() {
        presentation.voting_period_end = baseline.voting_period_end.clone();
    }
    style
}

fn sorted(mut digests: Vec<DesignDigest>) -> Vec<DesignDigest> {
    digests
        .sort_by(|left, right| (&left.area, &left.election).cmp(&(&right.area, &right.election)));
    digests
}

pub fn check_approved_designs(
    styles: &[BallotStyle],
    keys: &DesignKeys,
    algorithm: DesignDigestAlgorithm,
    approved: &[BallotDesign],
) -> Result<ApprovedDesignCheck, Problem> {
    let digest_of =
        |style: &BallotStyle| ballot_design_digest_with_algorithm(style, keys, algorithm);
    let digests = sorted(
        styles
            .iter()
            .map(digest_of)
            .collect::<Result<Vec<_>, _>>()?,
    );
    let found = mismatches(approved, &digests);
    let as_published = |found| ApprovedDesignCheck {
        digests: digests.clone(),
        mismatches: found,
        restored: None,
    };
    if found.is_empty() {
        return Ok(as_published(found));
    }
    let probe = found.iter().find_map(|mismatch| {
        let expected = mismatch.expected.as_ref()?;
        let style = styles.iter().find(|style| {
            keys.key(&style.area_id) == Some(mismatch.area.as_str())
                && keys.key(&style.election_id) == Some(mismatch.election.as_str())
        })?;
        Some((style, expected))
    });
    let Some((probe, expected)) = probe else {
        return Ok(as_published(found));
    };
    let mut signed = None;
    for baseline in baselines() {
        if holds(&baseline, probe) {
            continue;
        }
        if &digest_of(&restore(&baseline, probe))?.sha256 == expected {
            signed = Some(baseline);
            break;
        }
    }
    let Some(baseline) = signed else {
        return Ok(as_published(found));
    };
    let restored = sorted(
        styles
            .iter()
            .map(|style| digest_of(&restore(&baseline, style)))
            .collect::<Result<Vec<_>, _>>()?,
    );
    if mismatches(approved, &restored).is_empty() {
        return Ok(ApprovedDesignCheck {
            digests: restored,
            mismatches: Vec::new(),
            restored: Some(baseline),
        });
    }
    Ok(as_published(found))
}
