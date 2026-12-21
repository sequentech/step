// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Whether a ballot is among a tally run's actual inputs, decided from
//! nothing but what each contest area the ballot belongs to recorded about
//! it. It knows no voter, choice or other ballot data, and depends on no
//! other crate so that it is checked on its own.

/// Hex digits of a full ballot hash: the 256-bit hash a receipt signs.
pub const BALLOT_HASH_HEX_DIGITS: usize = 64;

/// What an officer typed, read strictly as one of the two references a
/// receipt carries. The two never overlap: a short Ballot ID has eight
/// characters, a ballot hash sixty-four hex digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BallotReference {
    /// The printed short Ballot ID (`FTBE-MHRX`), already normalized.
    ShortId(String),
    /// The full ballot hash the receipt signs, in lowercase hex.
    BallotHash(String),
}

/// The full ballot hash `typed` is, in lowercase hex: exactly sixty-four
/// hex digits once the surrounding whitespace is trimmed. No prefix, no
/// separator and no other length is a ballot hash.
pub fn full_ballot_hash(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.len() == BALLOT_HASH_HEX_DIGITS
        && typed.chars().all(|character| character.is_ascii_hexdigit())
    {
        Some(typed.to_ascii_lowercase())
    } else {
        None
    }
}

/// Reads `typed` as a full ballot hash or, failing that, as a short Ballot
/// ID through `normalize_short`.
pub fn parse_reference(
    typed: &str,
    normalize_short: impl Fn(&str) -> Option<String>,
) -> Option<BallotReference> {
    match full_ballot_hash(typed) {
        Some(hash) => Some(BallotReference::BallotHash(hash)),
        None => normalize_short(typed).map(BallotReference::ShortId),
    }
}

/// Why inclusion cannot be said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnavailableReason {
    /// The reference names no single authentic signed receipt this tally
    /// counts for.
    Unresolved,
    /// The ballot was received but never cast.
    NotCast,
    /// The tally is not an electoral results tally (an initialization
    /// report), so it counts no cast ballots.
    NotElectoral,
    /// The ballot's content is sealed to the event's HSM key and the run
    /// kept no sealed ballot box evidence for its contest area.
    Sealed,
    /// The run kept no record of the inputs of one of the ballot's contest
    /// areas complete enough to conclude absence.
    NoEvidence,
    /// The run's record of its inputs is not complete, or it has not
    /// finished, so absence cannot be concluded.
    Incomplete,
    /// Only some of the ballot's contest areas count it.
    Partial,
    /// The run's records disagree: its ballot box seal and its boards, or
    /// the seal it recorded and the stored one.
    Inconsistent,
}

impl UnavailableReason {
    pub fn as_str(self) -> &'static str {
        match self {
            UnavailableReason::Unresolved => "unresolved",
            UnavailableReason::NotCast => "not_cast",
            UnavailableReason::NotElectoral => "not_electoral",
            UnavailableReason::Sealed => "sealed",
            UnavailableReason::NoEvidence => "no_evidence",
            UnavailableReason::Incomplete => "incomplete",
            UnavailableReason::Partial => "partial",
            UnavailableReason::Inconsistent => "inconsistent",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inclusion {
    /// Every contest area of the ballot counted it.
    Included,
    /// No contest area of the ballot counted it, and every one's evidence
    /// was complete.
    Absent,
    Unavailable(UnavailableReason),
}

/// What one contest area (election, contest, area) of the ballot recorded
/// about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaEvidence {
    /// The area's inputs hold the ballot.
    Found,
    /// The area's inputs are complete and do not hold the ballot.
    NotFound,
    /// The run recorded too little about the area to conclude absence.
    NoEvidence,
    /// Some of the area's evidence could not be read.
    Incomplete,
    /// The ballot's content is sealed and the area has no seal evidence.
    Sealed,
    /// Two of the area's records disagree.
    Inconsistent,
}

/// The board evidence of one contest area. `ciphertext` is what the ballot
/// gives the area (`None` when it gives it nothing); `expected` the batches
/// the run recorded posting for it (`None` for a run that recorded none);
/// `boards` the boards of the area's batches, and no other's, each with the
/// ciphertexts its stored, verified `Ballots` message holds, or `None` when
/// that message cannot be read.
///
/// A ciphertext is randomized, so finding it among the area's inputs is
/// finding the ballot, but only on a batch the run recorded posting: the
/// expected batches are fixed before any board is searched. Without them
/// the boards prove nothing, and a match on a board of the area outside
/// them is a disagreement, never inclusion. Absence needs every expected
/// batch read.
pub fn board_evidence<T: PartialEq, B: AsRef<[T]>>(
    ciphertext: Option<&T>,
    expected: Option<&[i64]>,
    boards: &[(i64, Option<B>)],
) -> AreaEvidence {
    let Some(ciphertext) = ciphertext else {
        return AreaEvidence::Incomplete;
    };
    let expected = match expected {
        Some(expected) if !expected.is_empty() => expected,
        _ => return AreaEvidence::NoEvidence,
    };
    let mut found = false;
    for (batch, inputs) in boards {
        let Some(inputs) = inputs else {
            continue;
        };
        if inputs.as_ref().contains(ciphertext) {
            if !expected.contains(batch) {
                return AreaEvidence::Inconsistent;
            }
            found = true;
        }
    }
    if found {
        return AreaEvidence::Found;
    }
    let complete = expected.iter().all(|batch| {
        boards
            .iter()
            .any(|(board_batch, inputs)| board_batch == batch && inputs.is_some())
    });
    if complete {
        AreaEvidence::NotFound
    } else {
        AreaEvidence::Incomplete
    }
}

/// The evidence of a contest area counted from a sealed ballot box whose
/// ballots are readable too: the seal and the boards must agree.
pub fn combine(seal: AreaEvidence, boards: AreaEvidence) -> AreaEvidence {
    use AreaEvidence::*;
    match (seal, boards) {
        (Inconsistent, _) | (_, Inconsistent) => Inconsistent,
        (Found, NotFound) | (NotFound, Found) => Inconsistent,
        (NotFound, NotFound) => NotFound,
        (Found, _) | (_, Found) => Found,
        (NotFound, other) | (other, _) => other,
    }
}

/// Decides from the evidence of every contest area of the session the
/// ballot belongs to. None of them means the session counts nothing of it.
pub fn decide(areas: &[AreaEvidence]) -> Inclusion {
    use AreaEvidence::*;
    if areas.is_empty() {
        return Inclusion::Unavailable(UnavailableReason::Unresolved);
    }
    let has = |evidence: AreaEvidence| areas.contains(&evidence);
    if has(Inconsistent) {
        Inclusion::Unavailable(UnavailableReason::Inconsistent)
    } else if areas.iter().all(|area| *area == Found) {
        Inclusion::Included
    } else if has(Found) {
        Inclusion::Unavailable(UnavailableReason::Partial)
    } else if areas.iter().all(|area| *area == NotFound) {
        Inclusion::Absent
    } else if has(Sealed) {
        Inclusion::Unavailable(UnavailableReason::Sealed)
    } else if has(NoEvidence) {
        Inclusion::Unavailable(UnavailableReason::NoEvidence)
    } else {
        Inclusion::Unavailable(UnavailableReason::Incomplete)
    }
}

/// The batches a contest area posted: those `weight_bit_mask` names from
/// `base`, or the first alone when it names none.
pub fn posted_batches(base: i64, weight_bit_mask: Option<u32>) -> Vec<i64> {
    let mask = weight_bit_mask.unwrap_or(1);
    (0..u32::BITS)
        .filter(|bit| mask & (1u32 << bit) != 0)
        .map(|bit| base + i64::from(bit))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::AreaEvidence::*;
    use super::*;

    fn unavailable(reason: UnavailableReason) -> Inclusion {
        Inclusion::Unavailable(reason)
    }

    fn short(typed: &str) -> Option<String> {
        (typed.len() == 9).then(|| typed.to_string())
    }

    #[test]
    fn a_full_ballot_hash_is_read_strictly() {
        let hash = "Ab".repeat(32);
        assert_eq!(
            parse_reference(&format!(" {hash}\n"), short),
            Some(BallotReference::BallotHash("ab".repeat(32)))
        );
        for typed in [
            "ab".repeat(31),
            "ab".repeat(33),
            format!("{}zz", "ab".repeat(31)),
            format!("{} {}", "ab".repeat(16), "a".repeat(31)),
            format!("0x{}", "ab".repeat(31)),
        ] {
            assert_eq!(full_ballot_hash(&typed), None, "{typed}");
        }
    }

    #[test]
    fn the_short_ballot_id_is_a_separate_path() {
        assert_eq!(
            parse_reference("FTBE-MHRX", short),
            Some(BallotReference::ShortId("FTBE-MHRX".into()))
        );
        // A hash prefix is neither a hash nor a Ballot ID.
        assert_eq!(parse_reference("abcd1234", short), None);
    }

    #[test]
    fn a_ciphertext_on_one_of_the_areas_batches_is_found() {
        let boards = vec![(10, Some(vec![1, 2])), (11, Some(vec![7]))];
        assert_eq!(board_evidence(Some(&7), Some(&[10, 11]), &boards), Found);
    }

    #[test]
    fn absence_needs_every_posted_batch_read() {
        let complete = vec![(10, Some(vec![1])), (11, Some(vec![]))];
        assert_eq!(
            board_evidence(Some(&9), Some(&[10, 11]), &complete),
            NotFound
        );

        let unreadable = vec![(10, Some(vec![1])), (11, None)];
        assert_eq!(
            board_evidence(Some(&9), Some(&[10, 11]), &unreadable),
            Incomplete
        );

        let missing = vec![(10, Some(vec![1]))];
        assert_eq!(
            board_evidence(Some(&9), Some(&[10, 11]), &missing),
            Incomplete
        );
    }

    #[test]
    fn a_run_that_recorded_no_batches_proves_nothing_from_its_boards() {
        let boards = vec![(10, Some(vec![1]))];
        assert_eq!(board_evidence(Some(&1), None, &boards), NoEvidence);
        assert_eq!(board_evidence(Some(&1), Some(&[]), &boards), NoEvidence);
        assert_eq!(board_evidence(Some(&9), None, &boards), NoEvidence);
        assert_eq!(board_evidence(Some(&9), Some(&[]), &boards), NoEvidence);
    }

    #[test]
    fn a_match_outside_the_expected_batches_is_never_inclusion() {
        // Batch 11 is the area's but the run recorded posting only 10.
        let extra = vec![(10, Some(vec![1])), (11, Some(vec![7]))];
        assert_eq!(board_evidence(Some(&7), Some(&[10]), &extra), Inconsistent);
        // Not even beside a match on an expected batch.
        let both = vec![(10, Some(vec![7])), (11, Some(vec![7]))];
        assert_eq!(board_evidence(Some(&7), Some(&[10]), &both), Inconsistent);
        // Whatever order the boards are read in.
        let reversed = vec![(11, Some(vec![7])), (10, Some(vec![7]))];
        assert_eq!(
            board_evidence(Some(&7), Some(&[10]), &reversed),
            Inconsistent
        );
        // An extra board without the ballot changes nothing.
        let quiet = vec![(10, Some(vec![7])), (11, Some(vec![2])), (12, None)];
        assert_eq!(board_evidence(Some(&7), Some(&[10]), &quiet), Found);
        assert_eq!(board_evidence(Some(&9), Some(&[10]), &quiet), NotFound);
        // And reaches the answer as a disagreement.
        let evidence = board_evidence(Some(&7), Some(&[10]), &extra);
        assert_eq!(
            decide(&[evidence]),
            unavailable(UnavailableReason::Inconsistent)
        );
    }

    #[test]
    fn a_ballot_without_a_ciphertext_for_the_area_is_not_absent() {
        let boards = vec![(10, Some(vec![1]))];
        assert_eq!(
            board_evidence::<i32, _>(None, Some(&[10]), &boards),
            Incomplete
        );
    }

    #[test]
    fn delegated_repeats_still_count_once() {
        let boards = vec![(0, Some(vec![5, 5, 5]))];
        assert_eq!(board_evidence(Some(&5), Some(&[0]), &boards), Found);
    }

    #[test]
    fn the_posted_batches_follow_the_weight_mask() {
        assert_eq!(posted_batches(40, None), vec![40]);
        assert_eq!(posted_batches(40, Some(0b101)), vec![40, 42]);
        assert!(posted_batches(40, Some(0)).is_empty());
    }

    #[test]
    fn a_seal_and_boards_that_disagree_are_reported() {
        assert_eq!(combine(Found, NotFound), Inconsistent);
        assert_eq!(combine(NotFound, Found), Inconsistent);
        assert_eq!(combine(Found, Found), Found);
        assert_eq!(combine(NotFound, NotFound), NotFound);
        assert_eq!(combine(Found, Incomplete), Found);
        assert_eq!(combine(NotFound, Incomplete), Incomplete);
        assert_eq!(combine(Incomplete, NotFound), Incomplete);
        assert_eq!(combine(Inconsistent, Found), Inconsistent);
    }

    #[test]
    fn every_contest_area_must_count_the_ballot() {
        assert_eq!(decide(&[Found, Found]), Inclusion::Included);
        assert_eq!(
            decide(&[Found, NotFound]),
            unavailable(UnavailableReason::Partial)
        );
        assert_eq!(
            decide(&[Found, Incomplete]),
            unavailable(UnavailableReason::Partial)
        );
    }

    #[test]
    fn absent_only_when_every_contest_area_is_complete() {
        assert_eq!(decide(&[NotFound, NotFound]), Inclusion::Absent);
        assert_eq!(
            decide(&[NotFound, Incomplete]),
            unavailable(UnavailableReason::Incomplete)
        );
        assert_eq!(
            decide(&[NotFound, NoEvidence]),
            unavailable(UnavailableReason::NoEvidence)
        );
        assert_eq!(
            decide(&[NotFound, Sealed]),
            unavailable(UnavailableReason::Sealed)
        );
    }

    #[test]
    fn a_mismatch_is_never_filtered_away() {
        assert_eq!(
            decide(&[Found, Inconsistent]),
            unavailable(UnavailableReason::Inconsistent)
        );
        assert_eq!(
            decide(&[NotFound, Inconsistent]),
            unavailable(UnavailableReason::Inconsistent)
        );
    }

    #[test]
    fn a_ballot_with_no_contest_area_in_the_session_is_unresolved() {
        assert_eq!(decide(&[]), unavailable(UnavailableReason::Unresolved));
    }

    #[test]
    fn reasons_have_the_names_the_admin_portal_reads() {
        let names: Vec<_> = [
            UnavailableReason::Unresolved,
            UnavailableReason::NotCast,
            UnavailableReason::NotElectoral,
            UnavailableReason::Sealed,
            UnavailableReason::NoEvidence,
            UnavailableReason::Incomplete,
            UnavailableReason::Partial,
            UnavailableReason::Inconsistent,
        ]
        .into_iter()
        .map(UnavailableReason::as_str)
        .collect();
        assert_eq!(
            names,
            [
                "unresolved",
                "not_cast",
                "not_electoral",
                "sealed",
                "no_evidence",
                "incomplete",
                "partial",
                "inconsistent",
            ]
        );
    }
}
