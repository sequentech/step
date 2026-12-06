// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Whether a ballot's ciphertexts are among a tally run's actual inputs,
//! decided from nothing but those ciphertexts and the inputs each of the
//! run's boards holds. It knows no voter, choice or other ballot data, and
//! depends on no other crate so that it is checked on its own.

/// Why inclusion cannot be said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnavailableReason {
    /// The Ballot ID names no single authentic signed receipt this tally
    /// counts for.
    Unresolved,
    /// The ballot was received but never cast.
    NotCast,
    /// The ballot box is sealed to the event's HSM key; its ciphertexts are
    /// not readable here.
    Sealed,
    /// The run kept no record of its actual inputs.
    NoEvidence,
    /// The run's record of its inputs is not complete, or it has not
    /// finished, so absence cannot be concluded.
    Incomplete,
    /// Only some of the ballot's ciphertexts are among the inputs.
    Partial,
}

impl UnavailableReason {
    pub fn as_str(self) -> &'static str {
        match self {
            UnavailableReason::Unresolved => "unresolved",
            UnavailableReason::NotCast => "not_cast",
            UnavailableReason::Sealed => "sealed",
            UnavailableReason::NoEvidence => "no_evidence",
            UnavailableReason::Incomplete => "incomplete",
            UnavailableReason::Partial => "partial",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inclusion {
    /// Every ciphertext of the ballot is an input of the run.
    Included,
    /// No ciphertext of the ballot is an input of the run, and every board's
    /// inputs were read.
    Absent,
    Unavailable(UnavailableReason),
}

/// One board of the run: the ciphertexts its stored, verified `Ballots`
/// message holds, or `None` when that message cannot be read.
pub type BoardInputs<T> = Option<Vec<T>>;

/// Decides from `ballot`, the ciphertexts the ballot gives the boards of a
/// finished run (one shared ciphertext under multiple-contest encryption,
/// one per counted contest under single-contest encryption), and `boards`,
/// every board of the run.
///
/// A ciphertext is randomized, so finding it among a board's inputs is
/// finding the ballot. A run without boards kept no evidence; an unreadable
/// board leaves absence unproven.
pub fn decide<T: PartialEq>(ballot: &[T], boards: &[BoardInputs<T>]) -> Inclusion {
    if ballot.is_empty() {
        return Inclusion::Unavailable(UnavailableReason::Unresolved);
    }
    if boards.is_empty() {
        return Inclusion::Unavailable(UnavailableReason::NoEvidence);
    }
    let found = ballot
        .iter()
        .filter(|ciphertext| {
            boards
                .iter()
                .flatten()
                .any(|inputs| inputs.contains(ciphertext))
        })
        .count();
    if found == ballot.len() {
        Inclusion::Included
    } else if found > 0 {
        Inclusion::Unavailable(UnavailableReason::Partial)
    } else if boards.iter().any(Option::is_none) {
        Inclusion::Unavailable(UnavailableReason::Incomplete)
    } else {
        Inclusion::Absent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABSENT: Inclusion = Inclusion::Absent;
    const INCLUDED: Inclusion = Inclusion::Included;

    fn unavailable(reason: UnavailableReason) -> Inclusion {
        Inclusion::Unavailable(reason)
    }

    #[test]
    fn a_shared_ciphertext_on_any_board_is_included() {
        // Multiple-contest encryption: one ciphertext for the whole ballot,
        // on the board its election and area share.
        let boards = vec![Some(vec![1, 2]), Some(vec![3, 7, 4])];
        assert_eq!(decide(&[7], &boards), INCLUDED);
    }

    #[test]
    fn every_per_contest_ciphertext_must_be_found() {
        // Single-contest encryption: a board per contest.
        let boards = vec![Some(vec![10, 11]), Some(vec![20, 21])];
        assert_eq!(decide(&[11, 20], &boards), INCLUDED);
        assert_eq!(decide(&[11, 29], &boards), unavailable(UnavailableReason::Partial));
    }

    #[test]
    fn weighted_and_delegated_repeats_still_count_once() {
        let boards = vec![Some(vec![5, 5, 5]), Some(vec![5])];
        assert_eq!(decide(&[5], &boards), INCLUDED);
    }

    #[test]
    fn absent_only_from_complete_evidence() {
        let complete = vec![Some(vec![1, 2]), Some(vec![])];
        assert_eq!(decide(&[9], &complete), ABSENT);

        let unreadable = vec![Some(vec![1, 2]), None];
        assert_eq!(decide(&[9], &unreadable), unavailable(UnavailableReason::Incomplete));
    }

    #[test]
    fn an_unreadable_board_does_not_hide_an_inclusion_found_elsewhere() {
        let boards = vec![None, Some(vec![9])];
        assert_eq!(decide(&[9], &boards), INCLUDED);
    }

    #[test]
    fn a_run_without_boards_has_no_evidence() {
        let none: Vec<BoardInputs<u8>> = vec![];
        assert_eq!(decide(&[1], &none), unavailable(UnavailableReason::NoEvidence));
    }

    #[test]
    fn a_ballot_with_nothing_this_run_counts_is_unresolved() {
        let boards = vec![Some(vec![1])];
        assert_eq!(decide::<u8>(&[], &boards), unavailable(UnavailableReason::Unresolved));
    }

    #[test]
    fn reasons_have_the_names_the_admin_portal_reads() {
        let names: Vec<_> = [
            UnavailableReason::Unresolved,
            UnavailableReason::NotCast,
            UnavailableReason::Sealed,
            UnavailableReason::NoEvidence,
            UnavailableReason::Incomplete,
            UnavailableReason::Partial,
        ]
        .into_iter()
        .map(UnavailableReason::as_str)
        .collect();
        assert_eq!(
            names,
            ["unresolved", "not_cast", "sealed", "no_evidence", "incomplete", "partial"]
        );
    }
}
