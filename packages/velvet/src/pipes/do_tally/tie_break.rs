// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Seats decided by counts, and the ties for the last of them.
//!
//! A result without instant-runoff rounds (any plurality result, an
//! instant-runoff area or tally sheet counted without rounds) elects the
//! candidates with the most votes; the explicit blank and explicit invalid
//! options and disabled candidates never win. When candidates tie for the last seats, more of them
//! than there are seats left, the contest's tie-breaking policy decides, as it
//! does for a full instant-runoff tie:
//! - `random`: a lot ([`super::lot`]) draws one tied candidate per seat left,
//!   one draw after the other among those not yet drawn;
//! - `external-procedure`: a resolution the administrator recorded for the
//!   same tied candidates (the contest's `tie_resolutions`, round none) fills a
//!   seat; without one the seats stay empty and the tie is pending.
//!
//! do-tally decides once, when it writes the result, and records the decision
//! in [`ContestResult::tie_break`]; mark-winners only reads it.

use super::lot::{Lot, LotRecord};
use super::{CandidateResult, ContestResult};
use sequent_core::ballot::TieBreakingPolicy;
use sequent_core::types::ceremonies::{TallySessionResolutionData, TieBreakingMethod};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// How a tie for the last seats of a result was settled, or that it waits.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TieBreak {
    #[serde(default)]
    pub tie_breaking_policy: TieBreakingPolicy,
    /// How many seats the tied candidates share.
    #[serde(default)]
    pub seats: u64,
    /// The votes each tied candidate has.
    #[serde(default)]
    pub vote_count: u64,
    /// The tied candidates, sorted by id.
    #[serde(default)]
    pub tied_candidate_ids: Vec<String>,
    /// The tied candidates who got a seat, in the order they got it.
    #[serde(default)]
    pub elected_candidate_ids: Vec<String>,
    /// One per seat filled: by lot (`Random`) or by the external procedure.
    #[serde(default)]
    pub tie_resolutions: Vec<TallySessionResolutionData>,
    /// The tie left for the external procedure: the seats are empty until
    /// the administrator resolves it.
    #[serde(default)]
    pub pending_tie_resolution: Option<TallySessionResolutionData>,
    /// The draws, with the seed and stream to redo them.
    #[serde(default)]
    pub lot: Option<LotRecord>,
}

/// Where the seats of a result fall by votes alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeatCut {
    /// Candidates elected by their votes, ids in winning order.
    pub elected: Vec<String>,
    /// Candidates tied for the remaining seats, more than there are seats;
    /// ids sorted. Empty without such a tie.
    pub tied: Vec<String>,
    /// Seats the tied candidates share.
    pub seats: usize,
    /// The tied candidates' votes.
    pub vote_count: u64,
}

fn candidate_name(result: &CandidateResult) -> &str {
    result.candidate.name.as_deref().unwrap_or_default()
}

/// The order of elected candidates: more votes first, then by name, then by
/// id. Among candidates who are all elected this only orders the winning
/// positions; it never decides who is elected.
pub fn winning_order(a: &CandidateResult, b: &CandidateResult) -> Ordering {
    b.total_count
        .cmp(&a.total_count)
        .then_with(|| candidate_name(a).cmp(candidate_name(b)))
        .then_with(|| a.candidate.id.cmp(&b.candidate.id))
}

/// The candidates of `result` who can win: every one but the explicit blank
/// and explicit invalid options and the disabled candidates.
pub fn eligible(result: &ContestResult) -> Vec<&CandidateResult> {
    result
        .candidate_result
        .iter()
        .filter(|c| {
            !c.candidate.is_explicit_blank()
                && !c.candidate.is_explicit_invalid()
                && !c.candidate.is_disabled()
        })
        .collect()
}

/// Where the contest's seats fall by votes in `result`.
pub fn seat_cut(result: &ContestResult) -> SeatCut {
    let seats = usize::try_from(result.contest.winning_candidates_num.max(0)).unwrap_or(0);
    let mut ranked = eligible(result);
    ranked.sort_by(|a, b| winning_order(a, b));
    if seats == 0 || ranked.is_empty() {
        return SeatCut::default();
    }
    if ranked.len() <= seats || ranked[seats].total_count < ranked[seats - 1].total_count {
        return SeatCut {
            elected: ranked
                .iter()
                .take(seats)
                .map(|c| c.candidate.id.clone())
                .collect(),
            ..SeatCut::default()
        };
    }
    let vote_count = ranked[seats - 1].total_count;
    let elected: Vec<String> = ranked
        .iter()
        .filter(|c| c.total_count > vote_count)
        .map(|c| c.candidate.id.clone())
        .collect();
    let mut tied: Vec<String> = ranked
        .iter()
        .filter(|c| c.total_count == vote_count)
        .map(|c| c.candidate.id.clone())
        .collect();
    tied.sort();
    SeatCut {
        seats: seats - elected.len(),
        elected,
        tied,
        vote_count,
    }
}

fn same_candidates(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|id| b.contains(id)) && b.iter().all(|id| a.contains(id))
}

/// Gives `chosen`, one of the tied candidates `remaining`, the next seat of
/// `tie_break`, settled by `method`.
fn elect(
    tie_break: &mut TieBreak,
    remaining: &mut Vec<String>,
    chosen: String,
    method: TieBreakingMethod,
) {
    tie_break.tie_resolutions.push(TallySessionResolutionData {
        round_number: None,
        tied_candidate_ids: remaining.clone(),
        vote_count: tie_break.vote_count,
        method_used: method,
        resolved_by_candidate_id: Some(chosen.clone()),
    });
    remaining.retain(|id| *id != chosen);
    tie_break.elected_candidate_ids.push(chosen);
}

/// Settles a tie for the last seats of `result` by the contest's policy and
/// records how in `result.tie_break`. A result with instant-runoff rounds, an
/// acclaimed result and a result without such a tie are left as they are.
pub fn decide(result: &mut ContestResult, lot: &mut Lot) {
    result.tie_break = None;
    if result.contest.is_acclaimed() || has_runoff(result) {
        return;
    }
    let cut = seat_cut(result);
    if cut.tied.is_empty() {
        return;
    }
    let contest_id = result.contest.id.clone();
    let policy = result.contest.get_tie_breaking_policy();
    let resolutions = result.contest.get_tie_resolutions();
    let mut tie_break = TieBreak {
        tie_breaking_policy: policy.clone(),
        seats: cut.seats as u64,
        vote_count: cut.vote_count,
        tied_candidate_ids: cut.tied.clone(),
        ..TieBreak::default()
    };
    let mut remaining = cut.tied.clone();
    match policy {
        // One draw per seat, or the draws of the same tie an earlier tally
        // made (`lot.rs`).
        TieBreakingPolicy::RANDOM => {
            let drawn = lot.settle(
                &contest_id,
                None,
                cut.vote_count,
                cut.seats as u64,
                &cut.tied,
            );
            for chosen in drawn {
                elect(
                    &mut tie_break,
                    &mut remaining,
                    chosen,
                    TieBreakingMethod::Random,
                );
            }
            tie_break.lot = Some(lot.record());
        }
        TieBreakingPolicy::EXTERNAL_PROCEDURE => {
            for _ in 0..cut.seats {
                let left = remaining.clone();
                let resolved = resolutions
                    .iter()
                    .find(|data| {
                        data.round_number.is_none()
                            && same_candidates(&data.tied_candidate_ids, &left)
                            && data
                                .resolved_by_candidate_id
                                .as_ref()
                                .is_some_and(|id| left.contains(id))
                    })
                    .and_then(|data| data.resolved_by_candidate_id.clone());
                let Some(chosen) = resolved else {
                    tie_break.pending_tie_resolution = Some(TallySessionResolutionData {
                        round_number: None,
                        tied_candidate_ids: left,
                        vote_count: cut.vote_count,
                        method_used: TieBreakingMethod::ExternalProcedure,
                        resolved_by_candidate_id: None,
                    });
                    break;
                };
                elect(
                    &mut tie_break,
                    &mut remaining,
                    chosen,
                    TieBreakingMethod::ExternalProcedure,
                );
            }
        }
    }
    result.tie_break = Some(tie_break);
}

/// Whether `result` holds instant-runoff rounds, whose winner is the round's
/// and not the count's.
pub fn has_runoff(result: &ContestResult) -> bool {
    result
        .process_results
        .as_ref()
        .and_then(|value| value.get("rounds"))
        .is_some_and(|rounds| rounds.is_array())
}

/// The ids `result` elects by votes and by its recorded tie break, in winning
/// order. A tie with no recorded decision for a seat leaves the seat empty.
pub fn elected_by_count(result: &ContestResult) -> Vec<String> {
    let cut = seat_cut(result);
    let mut elected = cut.elected.clone();
    if !cut.tied.is_empty() {
        if let Some(tie_break) = &result.tie_break {
            elected.extend(
                tie_break
                    .elected_candidate_ids
                    .iter()
                    .filter(|id| cut.tied.contains(id))
                    .take(cut.seats)
                    .cloned(),
            );
        }
    }
    let mut ranked: Vec<&CandidateResult> = eligible(result)
        .into_iter()
        .filter(|c| elected.contains(&c.candidate.id))
        .collect();
    ranked.sort_by(|a, b| winning_order(a, b));
    let mut ids: Vec<String> = ranked.iter().map(|c| c.candidate.id.clone()).collect();
    ids.dedup();
    ids
}

#[cfg(test)]
mod tests {
    use super::super::lot::LotSeed;
    use super::*;
    use sequent_core::ballot::{Candidate, CandidatePresentation, Contest};

    fn result(seats: i64, counts: &[(&str, u64)], policy: TieBreakingPolicy) -> ContestResult {
        ContestResult {
            contest: Contest {
                id: "contest".to_string(),
                winning_candidates_num: seats,
                tie_breaking_policy: Some(policy),
                ..Contest::default()
            },
            candidate_result: counts
                .iter()
                .map(|(id, count)| CandidateResult {
                    candidate: Candidate {
                        id: id.to_string(),
                        name: Some(id.to_uppercase()),
                        presentation: Some(CandidatePresentation {
                            is_explicit_blank: Some(*id == "blank"),
                            is_disabled: Some(*id == "disabled"),
                            ..CandidatePresentation::default()
                        }),
                        ..Candidate::default()
                    },
                    percentage_votes: 0.0,
                    total_count: *count,
                })
                .collect(),
            ..ContestResult::default()
        }
    }

    fn seed(byte: u8) -> LotSeed {
        LotSeed::from_hex(&format!("{byte:02x}").repeat(32)).unwrap()
    }

    #[test]
    fn no_tie_at_the_cut_elects_by_votes() {
        // B and C tie, but both are elected: no lot is drawn.
        let mut r = result(
            3,
            &[("a", 5), ("c", 3), ("b", 3), ("d", 1)],
            TieBreakingPolicy::RANDOM,
        );
        assert_eq!(seat_cut(&r).tied, Vec::<String>::new());
        decide(&mut r, &mut seed(1).stream("s"));
        assert!(r.tie_break.is_none());
        assert_eq!(elected_by_count(&r), vec!["a", "b", "c"]);
    }

    #[test]
    fn the_blank_option_never_wins_even_with_the_most_votes() {
        let r = result(
            1,
            &[("blank", 9), ("a", 2), ("b", 1)],
            TieBreakingPolicy::RANDOM,
        );
        assert_eq!(elected_by_count(&r), vec!["a"]);
    }

    #[test]
    fn a_disabled_candidate_neither_wins_nor_takes_part_in_a_tie() {
        // Tied with the disabled candidate alone, `b` needs no lot.
        let mut r = result(
            2,
            &[("a", 5), ("disabled", 3), ("b", 3)],
            TieBreakingPolicy::RANDOM,
        );
        decide(&mut r, &mut seed(1).stream("s"));
        assert!(r.tie_break.is_none());
        assert_eq!(elected_by_count(&r), vec!["a", "b"]);

        // In a tie of enabled candidates no lot can draw it.
        for byte in 0..16u8 {
            let mut r = result(
                1,
                &[("a", 0), ("b", 0), ("disabled", 0)],
                TieBreakingPolicy::RANDOM,
            );
            decide(&mut r, &mut seed(byte).stream("s"));
            assert_eq!(r.tie_break.unwrap().tied_candidate_ids, vec!["a", "b"]);
        }
    }

    #[test]
    fn a_tie_for_the_last_seat_is_drawn_by_lot_over_several_seeds() {
        let mut chosen = std::collections::BTreeSet::new();
        for byte in 0..16u8 {
            let mut r = result(
                2,
                &[("a", 5), ("d", 3), ("b", 3), ("c", 3)],
                TieBreakingPolicy::RANDOM,
            );
            let mut lot = seed(byte).stream("scope");
            decide(&mut r, &mut lot);
            let tie_break = r.tie_break.clone().expect("a tie break");
            assert_eq!(tie_break.tied_candidate_ids, vec!["b", "c", "d"]);
            assert_eq!(tie_break.seats, 1);
            assert_eq!(tie_break.elected_candidate_ids.len(), 1);
            let drawn = tie_break.elected_candidate_ids[0].clone();
            let record = tie_break.lot.expect("the lot is recorded");
            assert_eq!(record.seed, seed(byte).to_hex());
            assert_eq!(record.draws.len(), 1);
            assert_eq!(record.draws[0].chosen_candidate_id, drawn);
            assert_eq!(record.draws[0].tied_candidate_ids, vec!["b", "c", "d"]);
            assert!(super::super::lot::replays(&record).unwrap());
            assert_eq!(elected_by_count(&r), vec!["a".to_string(), drawn.clone()]);
            chosen.insert(drawn);
        }
        // Not always the first id or name: the lot decides.
        assert_eq!(chosen.len(), 3, "{chosen:?}");
    }

    #[test]
    fn two_seats_in_one_tie_take_two_draws() {
        let mut r = result(
            3,
            &[("a", 5), ("b", 2), ("c", 2), ("d", 2)],
            TieBreakingPolicy::RANDOM,
        );
        let mut lot = seed(7).stream("scope");
        decide(&mut r, &mut lot);
        let tie_break = r.tie_break.clone().unwrap();
        assert_eq!(tie_break.seats, 2);
        assert_eq!(tie_break.elected_candidate_ids.len(), 2);
        let draws = &tie_break.lot.unwrap().draws;
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[1].draw_index, 1);
        assert!(!draws[1]
            .tied_candidate_ids
            .contains(&draws[0].chosen_candidate_id));
        assert_eq!(elected_by_count(&r).len(), 3);
    }

    #[test]
    fn an_external_tie_without_a_resolution_leaves_the_seat_empty() {
        let mut r = result(
            2,
            &[("a", 5), ("b", 3), ("c", 3)],
            TieBreakingPolicy::EXTERNAL_PROCEDURE,
        );
        decide(&mut r, &mut seed(1).stream("s"));
        let tie_break = r.tie_break.clone().unwrap();
        let pending = tie_break.pending_tie_resolution.expect("pending");
        assert_eq!(pending.tied_candidate_ids, vec!["b", "c"]);
        assert_eq!(pending.round_number, None);
        assert_eq!(pending.vote_count, 3);
        assert!(tie_break.lot.is_none());
        assert_eq!(elected_by_count(&r), vec!["a"]);
    }

    #[test]
    fn an_external_resolution_for_the_tied_candidates_fills_the_seat() {
        let mut r = result(
            2,
            &[("a", 5), ("b", 3), ("c", 3)],
            TieBreakingPolicy::EXTERNAL_PROCEDURE,
        );
        let resolution = TallySessionResolutionData {
            round_number: None,
            tied_candidate_ids: vec!["c".to_string(), "b".to_string()],
            vote_count: 3,
            method_used: TieBreakingMethod::ExternalProcedure,
            resolved_by_candidate_id: Some("c".to_string()),
        };
        r.contest.annotations = Some(
            [(
                "tie_resolutions".to_string(),
                serde_json::to_string(&vec![resolution]).unwrap(),
            )]
            .into_iter()
            .collect(),
        );
        decide(&mut r, &mut seed(1).stream("s"));
        let tie_break = r.tie_break.clone().unwrap();
        assert!(tie_break.pending_tie_resolution.is_none());
        assert_eq!(elected_by_count(&r), vec!["a", "c"]);
    }

    #[test]
    fn a_result_without_a_recorded_decision_leaves_the_tied_seat_empty() {
        let r = result(1, &[("a", 3), ("b", 3)], TieBreakingPolicy::RANDOM);
        assert!(elected_by_count(&r).is_empty());
    }
}
