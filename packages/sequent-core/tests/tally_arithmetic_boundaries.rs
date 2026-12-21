// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A ballot count fits u64, but intermediate sums of marks or contest blanks
//! may not. Validate the mathematical totals without wrapping or rejecting a
//! legitimate multi-mark tally merely because its aggregate exceeds u64.

#![cfg(feature = "default_features")]

use sequent_core::services::tally_sheet_validation::{
    validate_area_contest_results, validate_ballot_box_blank_ballots,
};
use sequent_core::types::tally_sheets::{
    AreaContestResults, CandidateResults, InvalidVotes,
};
use std::collections::HashMap;

fn candidate_results(votes: &[u64]) -> HashMap<String, CandidateResults> {
    votes
        .iter()
        .enumerate()
        .map(|(index, &count)| {
            let id = format!("candidate-{index}");
            (
                id.clone(),
                CandidateResults {
                    candidate_id: id,
                    total_votes: Some(count),
                },
            )
        })
        .collect()
}

#[test]
fn invalid_vote_components_cannot_wrap_to_a_plausible_declared_total() {
    let sheet = AreaContestResults {
        total_votes: Some(0),
        total_valid_votes: Some(0),
        invalid_votes: Some(InvalidVotes {
            total_invalid: Some(0),
            implicit_invalid: Some(u64::MAX),
            explicit_invalid: Some(1),
        }),
        ..Default::default()
    };
    let errors = validate_area_contest_results(&sheet, None);
    assert_eq!(errors.len(), 1);
    // No declared total could match a sum beyond the counter range.
    assert_eq!(errors[0].code, "tally_count_out_of_range");
    assert_eq!(errors[0].field, "total_invalid");
    assert_eq!(errors[0].params["count"], "18446744073709551616");
}

#[test]
fn valid_and_invalid_ballots_cannot_wrap_to_a_zero_turnout() {
    let sheet = AreaContestResults {
        total_votes: Some(0),
        total_valid_votes: Some(u64::MAX),
        candidate_results: candidate_results(&[u64::MAX]),
        invalid_votes: Some(InvalidVotes {
            total_invalid: Some(1),
            implicit_invalid: Some(1),
            explicit_invalid: Some(0),
        }),
        ..Default::default()
    };
    let errors = validate_area_contest_results(&sheet, None);
    assert_eq!(errors.len(), 1);
    // No declared total could match a sum beyond the counter range.
    assert_eq!(errors[0].code, "tally_count_out_of_range");
    assert_eq!(errors[0].field, "total_votes");
    assert_eq!(errors[0].params["count"], "18446744073709551616");
}

#[test]
fn candidate_mark_sums_above_u64_are_rejected_whatever_the_mark_bound() {
    let sheet = AreaContestResults {
        total_votes: Some(u64::MAX),
        total_valid_votes: Some(u64::MAX),
        candidate_results: candidate_results(&[u64::MAX, 1]),
        ..Default::default()
    };
    // Tally processing cannot represent MAX + 1 marks, even when a two-mark
    // contest would otherwise allow them, so the sheet is refused up front:
    // as out of range when the voting rules allow the sum, and as a rules
    // violation when they do not.
    let errors = validate_area_contest_results(&sheet, Some(2));
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "tally_count_out_of_range");
    assert_eq!(errors[0].params["count"], "18446744073709551616");
    assert_eq!(errors[0].params["limit"], u64::MAX.to_string());

    let errors = validate_area_contest_results(&sheet, Some(1));
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "invalid_total_valid_votes");
    assert_eq!(
        errors[0].params["candidateVotesSum"],
        "18446744073709551616"
    );
}

#[test]
fn the_largest_representable_single_mark_tally_remains_valid() {
    let sheet = AreaContestResults {
        total_votes: Some(u64::MAX),
        total_valid_votes: Some(u64::MAX),
        census: Some(u64::MAX),
        candidate_results: candidate_results(&[u64::MAX]),
        ..Default::default()
    };
    assert!(validate_area_contest_results(&sheet, None).is_empty());
}

#[test]
fn unanimous_blank_contests_keep_the_exact_box_total_at_the_numeric_limit() {
    let sheets: Vec<_> = (0..3)
        .map(|_| AreaContestResults {
            total_votes: Some(u64::MAX),
            total_blank_votes: Some(u64::MAX),
            blank_ballots: Some(u64::MAX),
            ..Default::default()
        })
        .collect();
    let check =
        validate_ballot_box_blank_ballots(&sheets.iter().collect::<Vec<_>>());
    assert!(check.errors.is_empty());
    assert_eq!(check.pre_filled_value, Some(u64::MAX));
}

#[test]
fn large_blank_contest_intersections_keep_their_real_bounds() {
    // With three contests each having one non-blank ballot, at most three
    // distinct ballots are non-blank somewhere: the intersection is MAX-3..MAX-1.
    let mut sheets: Vec<_> = (0..3)
        .map(|_| AreaContestResults {
            total_votes: Some(u64::MAX),
            total_blank_votes: Some(u64::MAX - 1),
            blank_ballots: Some(u64::MAX - 2),
            ..Default::default()
        })
        .collect();
    let valid =
        validate_ballot_box_blank_ballots(&sheets.iter().collect::<Vec<_>>());
    assert!(valid.errors.is_empty());
    assert_eq!(valid.pre_filled_value, None);

    for sheet in &mut sheets {
        sheet.blank_ballots = Some(u64::MAX - 4);
    }
    let invalid =
        validate_ballot_box_blank_ballots(&sheets.iter().collect::<Vec<_>>());
    assert_eq!(invalid.errors.len(), 1);
    assert_eq!(invalid.errors[0].code, "blank_ballots_out_of_bounds");
    assert_eq!(
        invalid.errors[0].params["lowerBound"],
        "18446744073709551612"
    );
    assert_eq!(
        invalid.errors[0].params["upperBound"],
        "18446744073709551614"
    );
}

#[test]
fn blank_votes_cannot_exceed_the_valid_vote_bucket() {
    let mut sheet = AreaContestResults {
        total_votes: Some(3),
        total_valid_votes: Some(3),
        total_blank_votes: Some(3),
        ..Default::default()
    };
    assert!(validate_area_contest_results(&sheet, None).is_empty());
    // Change only the blank bucket: saturating subtraction must not turn
    // an impossible tally into an apparently valid zero candidate sum.
    sheet.total_blank_votes = Some(4);
    let errors = validate_area_contest_results(&sheet, None);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "invalid_total_blank_votes");
}

#[test]
fn box_local_blank_counts_cannot_borrow_another_contests_turnout() {
    let mut first = AreaContestResults {
        total_votes: Some(2),
        total_blank_votes: Some(2),
        ..Default::default()
    };
    let second = AreaContestResults {
        total_votes: Some(4),
        total_blank_votes: Some(4),
        ..Default::default()
    };
    let valid = validate_ballot_box_blank_ballots(&[&first, &second]);
    assert!(valid.errors.is_empty());
    assert_eq!(valid.pre_filled_value, Some(2));
    first.total_blank_votes = Some(3);
    let invalid = validate_ballot_box_blank_ballots(&[&first, &second]);
    assert_eq!(invalid.errors.len(), 1);
    assert_eq!(invalid.errors[0].code, "invalid_total_blank_votes");
    assert_eq!(invalid.pre_filled_value, None);
}

#[test]
fn box_blank_prefill_rejects_blanks_outside_the_valid_vote_bucket() {
    let mut sheet = AreaContestResults {
        total_votes: Some(10),
        total_valid_votes: Some(10),
        total_blank_votes: Some(10),
        ..Default::default()
    };
    let valid = validate_ballot_box_blank_ballots(&[&sheet]);
    assert!(valid.errors.is_empty());
    assert_eq!(valid.pre_filled_value, Some(10));
    sheet.total_valid_votes = Some(0);
    let invalid = validate_ballot_box_blank_ballots(&[&sheet]);
    assert_eq!(invalid.errors[0].code, "invalid_total_blank_votes");
    assert_eq!(invalid.pre_filled_value, None);
    assert_eq!(invalid.errors[0].params["limitField"], "total_valid_votes");
    assert_eq!(invalid.errors[0].params["upperBound"], "0");
}
