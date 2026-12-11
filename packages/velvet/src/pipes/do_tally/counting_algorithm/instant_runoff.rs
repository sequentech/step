// SPDX-FileCopyrightText: 2025 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::Result;
use super::{CountingAlgorithm, Error};
use crate::pipes::do_tally::{
    add_count, counting_algorithm::utils::*, tally::Tally, tally::TallyBallot, BlankVotes,
    CandidateResult, ContestResult, ExtendedMetricsContest, InvalidVotes,
};
use rand::prelude::IndexedRandom;
use rand::seq::SliceRandom;
use rand::thread_rng;
use rayon::vec;
use sequent_core::ballot::{Candidate, Contest, TieBreakingPolicy, Weight};
use sequent_core::plaintext::{DecodedVoteChoice, DecodedVoteContest};
use sequent_core::types::ceremonies::{
    ScopeOperation, TallyOperation, TallySessionResolutionData, TieBreakingMethod,
};
use serde::{Deserialize, Serialize};
use serde_json;
use std::cmp;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use tracing::{info, instrument};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CandidateReference {
    pub id: String,
    pub name: String,
}

#[derive(PartialEq, Debug, Copy, Clone, Deserialize, Serialize)]
pub enum ECandidateStatus {
    Active,
    Eliminated,
}

impl ECandidateStatus {
    fn is_active(&self) -> bool {
        self == &ECandidateStatus::Active
    }
}

#[derive(PartialEq, Debug, Copy, Clone)]
enum BallotStatus {
    Valid,
    Exhausted,
    Invalid,
    Blank,
}

#[derive(Debug)]
pub struct BallotsStatus<'a> {
    ballots: Vec<(BallotStatus, &'a DecodedVoteContest, Weight)>,
    count_valid: u64,
    count_invalid_votes: InvalidVotes,
    blank_votes: BlankVotes,
    extended_metrics: ExtendedMetricsContest,
}

impl BallotsStatus<'_> {
    /// Set initial statuses for all the ballots depending on if they are valid, invalid or blank.
    /// Set the metrics and counts.
    #[instrument(skip_all)]
    pub fn initialize_ballots_status<'a>(
        votes: &'a Vec<TallyBallot>,
        contest: &Contest,
    ) -> Result<BallotsStatus<'a>> {
        let explicit_blank_candidate_ids = get_explicit_blank_candidate_ids(contest);
        let mut count_invalid_votes = InvalidVotes::default();
        let mut blank_votes = BlankVotes::default();
        let mut extended_metrics = ExtendedMetricsContest::default();
        let mut ballots = Vec::with_capacity(votes.len());

        let mut count_declined_to_vote: u64 = 0;
        let mut count_blank_ballots: u64 = 0;
        // The weighted form of count_valid - count_blank, the candidate percentage base.
        let mut valid_weight: u64 = 0;

        for TallyBallot { vote, weight, .. } in votes {
            if vote.is_blank_ballot {
                count_blank_ballots = count_blank_ballots.saturating_add(1);
            }

            let status = match classify_ballot(vote, &explicit_blank_candidate_ids) {
                BallotClass::ExplicitInvalid => {
                    count_invalid_votes.explicit += 1;
                    BallotStatus::Invalid
                }
                BallotClass::ImplicitInvalid => {
                    count_invalid_votes.implicit += 1;
                    BallotStatus::Invalid
                }
                BallotClass::Declined => {
                    count_declined_to_vote = count_declined_to_vote.saturating_add(1);
                    BallotStatus::Invalid
                }
                BallotClass::ExplicitBlank => {
                    blank_votes.explicit += 1;
                    BallotStatus::Blank
                }
                BallotClass::ImplicitBlank => {
                    blank_votes.implicit += 1;
                    BallotStatus::Blank
                }
                BallotClass::Valid => {
                    valid_weight =
                        add_count(valid_weight, weight.unwrap_or_default(), "valid weight")?;
                    BallotStatus::Valid
                }
            };
            extended_metrics = update_extended_metrics(
                vote,
                &extended_metrics,
                contest,
                &explicit_blank_candidate_ids,
                1,
            )?;
            ballots.push((status, vote, weight.clone()));
        }
        let total_ballots = votes.len() as u64;
        extended_metrics.total_ballots = total_ballots;
        let count_blank = blank_votes.total();
        extended_metrics.total_declined_to_vote = count_declined_to_vote;
        extended_metrics.total_blank_ballots = count_blank_ballots;
        extended_metrics.total_weight = valid_weight;
        let count_valid = total_ballots
            - count_invalid_votes.explicit
            - count_invalid_votes.implicit
            - count_declined_to_vote;
        Ok(BallotsStatus {
            ballots,
            count_valid,
            count_invalid_votes,
            extended_metrics,
            blank_votes,
        })
    }
}

/// Outcome for each candidate in a round
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CandidateOutcome {
    pub name: String,
    pub wins: u64,
    pub transference: i64,
    pub percentage: f64,
}

type CandidatesOutcomes = HashMap<String, CandidateOutcome>;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct CandidatesStatus(pub HashMap<String, ECandidateStatus>);

impl Deref for CandidatesStatus {
    type Target = HashMap<String, ECandidateStatus>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for CandidatesStatus {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl CandidatesStatus {
    #[instrument(skip_all)]
    fn initialize_candidates_wins(&self) -> CandidatesOutcomes {
        let mut candidates_wins: CandidatesOutcomes = HashMap::new();
        for (candidate_id, status) in self.0.iter() {
            if status.is_active() {
                candidates_wins.insert(
                    candidate_id.clone(),
                    CandidateOutcome {
                        name: "".to_string(),
                        wins: 0,
                        transference: 0,
                        percentage: 0.0,
                    },
                );
            }
        }
        candidates_wins
    }

    #[instrument(skip_all)]
    fn get_active_candidate_ids(&self) -> Vec<String> {
        self.0
            .iter()
            .filter_map(|(candidate_id, status)| {
                if status.is_active() {
                    Some(candidate_id.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    #[instrument(skip_all)]
    fn set_candidate_to_eliminated(&mut self, candidate_id: &str) {
        self.insert(candidate_id.to_string(), ECandidateStatus::Eliminated);
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Round {
    pub winner: Option<CandidateReference>,
    pub candidates_wins: CandidatesOutcomes,
    pub eliminated_candidates: Option<Vec<CandidateReference>>,
    pub active_candidates_count: u64, // Number of active candidates when starting this round
    pub active_ballots_count: u64,    // Number of active ballots when starting this round
    pub exhausted_ballots_count: u64, // Number of exhausted ballots in this round
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct RunoffStatus {
    pub candidates_status: CandidatesStatus,
    pub name_references: Vec<CandidateReference>, // Maps candidate ID to name and serves as an ordered by results list in the end.
    pub round_count: u64,
    pub rounds: Vec<Round>,
    pub max_rounds: u64,
    pub tie_breaking_policy: TieBreakingPolicy,
    pub tie_resolutions: Vec<TallySessionResolutionData>,
    pub pending_tie_resolution: Option<TallySessionResolutionData>,
}

impl RunoffStatus {
    #[instrument(skip_all)]
    pub fn initialize_runoff(contest: &Contest) -> RunoffStatus {
        let max_rounds = contest.candidates.len() as u64 + 1; // At least 1 candidate is eliminated per round
        let mut candidates_status = CandidatesStatus(HashMap::new());
        let mut name_references = vec![];
        for candidate in &contest.candidates {
            candidates_status.insert(candidate.id.clone(), ECandidateStatus::Active);
            name_references.push(CandidateReference {
                id: candidate.id.clone(),
                name: candidate.name.clone().unwrap_or_default(),
            });
        }
        RunoffStatus {
            candidates_status,
            name_references,
            max_rounds,
            tie_breaking_policy: contest.get_tie_breaking_policy(),
            tie_resolutions: contest.get_tie_resolutions(),
            ..Default::default()
        }
    }

    #[instrument(skip_all)]
    pub fn get_candidate_name(&self, candidate_id: &str) -> Option<String> {
        self.name_references
            .iter()
            .find(|c| c.id == candidate_id)
            .map(|c| c.name.clone())
    }

    #[instrument(skip_all)]
    pub fn fill_candidate_wins_names(&self, round: &Round) -> Round {
        let candidates_wins = round
            .candidates_wins
            .iter()
            .map(|(candidate_id, outcome)| {
                (
                    candidate_id.clone(),
                    CandidateOutcome {
                        name: self.get_candidate_name(candidate_id).unwrap_or_default(),
                        ..outcome.clone()
                    },
                )
            })
            .collect();

        Round {
            candidates_wins,
            ..round.clone()
        }
    }

    #[instrument(skip_all)]
    pub fn get_last_round(&self) -> Option<Round> {
        self.rounds.last().cloned()
    }

    /// The candidate elected by the runoff, or `None` while a tie awaits
    /// its external resolution.
    #[instrument(skip_all)]
    pub fn get_winner(&self) -> Option<&CandidateReference> {
        if self.pending_tie_resolution.is_some() {
            return None;
        }
        self.rounds.last().and_then(|round| round.winner.as_ref())
    }

    #[instrument]
    pub fn filter_candidates_by_number_of_wins(
        &self,
        candidates_wins: &CandidatesOutcomes,
        n: u64,
    ) -> Vec<String> {
        candidates_wins
            .iter()
            .filter_map(|(candidate_id, outcome)| {
                if outcome.wins == n {
                    Some(candidate_id.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    /// Calculate vote transferences for each candidate by comparing with previous round
    #[instrument(skip_all)]
    pub fn calculate_transferences(&self, current_wins: &CandidatesOutcomes) -> CandidatesOutcomes {
        let previous_round = self.get_last_round();
        let mut new_current_wins = current_wins.clone();
        if let Some(prev_round) = previous_round {
            for (candidate_id, outcome) in new_current_wins.iter_mut() {
                let prev_wins = prev_round
                    .candidates_wins
                    .get(candidate_id)
                    .map(|o| o.wins)
                    .unwrap_or(0);
                outcome.transference = outcome.wins as i64 - prev_wins as i64;
            }
        }
        // If no previous round, transference stays at 0 (initial values)
        new_current_wins
    }

    /// Tries to reduce the candidates to eliminate by the look back rule.
    /// Returns a list of candidates to eliminate.
    /// When the list is reduced to 1 candidate, returns only that candidate, but if there is a tie, returns the latest reduced list.
    #[instrument]
    pub fn find_single_candidate_to_eliminate(
        &self,
        candidates_to_eliminate: &Vec<String>,
    ) -> Vec<String> {
        let mut round_possible_losers = candidates_to_eliminate.clone();
        for round in self.rounds.iter().rev() {
            // Get the relevant results
            let candidates_to_untie: CandidatesOutcomes = round
                .candidates_wins
                .iter()
                .filter(|(candidate_id, _)| round_possible_losers.contains(candidate_id))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let min_wins = candidates_to_untie
                .values()
                .map(|o| o.wins)
                .min()
                .unwrap_or(0);
            let losers = self.filter_candidates_by_number_of_wins(&candidates_to_untie, min_wins);
            if losers.len() == 1 {
                return losers;
            } else {
                // Continue the loop back until the tie is broken
                round_possible_losers = losers;
            }
        }
        round_possible_losers
    }

    pub fn determine_winner_by_lot(
        &mut self,
        candidates_to_eliminate: &Vec<String>,
        candidates_wins: &CandidatesOutcomes,
    ) -> Option<(CandidateReference, Vec<CandidateReference>)> {
        // FULL TIE: All active candidates have the same (lowest) number of votes
        // No meaningful elimination possible → winner decided by tiebreak policy
        let mut rng = thread_rng();
        let Some(winner_id) = candidates_to_eliminate.choose(&mut rng) else {
            return None;
        };
        let winner_name = self.get_candidate_name(winner_id).unwrap_or_default();
        info!(
            "IRV full tie detected among {} candidates. Selecting winner by lot: {} ({})",
            candidates_to_eliminate.len(),
            winner_name,
            winner_id
        );

        let winner = CandidateReference {
            id: winner_id.to_string(),
            name: winner_name.clone(),
        };
        // Mark all others as eliminated, keep only the random winner active
        let mut eliminated = Vec::new();
        for candidate_id in candidates_to_eliminate {
            if candidate_id == winner_id {
                continue;
            }
            self.candidates_status
                .set_candidate_to_eliminated(candidate_id);
            eliminated.push(CandidateReference {
                id: candidate_id.to_string(),
                name: self.get_candidate_name(candidate_id).unwrap_or_default(),
            });
        }

        // Fetch the single vote count
        let winner_votes = candidates_wins.get(winner_id).map_or(0, |o| o.wins);

        let resolution_data = TallySessionResolutionData {
            round_number: Some(self.round_count + 1),
            tied_candidate_ids: candidates_to_eliminate.clone(),
            vote_count: winner_votes,
            method_used: TieBreakingMethod::Random,
            resolved_by_candidate_id: Some(winner_id.clone()),
        };

        self.tie_resolutions.push(resolution_data);

        return Some((winner, eliminated));
    }

    pub fn determine_winner_by_external_procedure(
        &mut self,
        candidates_to_eliminate: &Vec<String>,
        candidates_wins: &CandidatesOutcomes,
    ) -> Option<(CandidateReference, Vec<CandidateReference>)> {
        let current_round = self.round_count + 1;

        // Check if there's a resolution that matches the tie.
        let existing_resolution = self.tie_resolutions.iter().find(|data| {
            data.round_number == Some(current_round)
                && data.tied_candidate_ids.len() == candidates_to_eliminate.len()
                && data
                    .tied_candidate_ids
                    .iter()
                    .all(|id| candidates_to_eliminate.contains(id))
                && data.resolved_by_candidate_id.is_some()
        });

        // If there is an existing resolution
        if let Some(data) = existing_resolution {
            if let Some(winner_id) = &data.resolved_by_candidate_id {
                let winner_name = self.get_candidate_name(winner_id).unwrap_or_default();

                let winner = CandidateReference {
                    id: winner_id.to_string(),
                    name: winner_name,
                };

                let mut eliminated = Vec::new();
                for candidate_id in candidates_to_eliminate {
                    if candidate_id == winner_id {
                        continue;
                    }
                    self.candidates_status
                        .set_candidate_to_eliminated(candidate_id);
                    eliminated.push(CandidateReference {
                        id: candidate_id.to_string(),
                        name: self.get_candidate_name(candidate_id).unwrap_or_default(),
                    });
                }

                // Return since the resolution matched the tie.
                return Some((winner, eliminated));
            }
        }

        // Since they are all tied, just grab the vote count of the first candidate in the tie.
        let tied_votes = candidates_to_eliminate
            .first()
            .and_then(|id| candidates_wins.get(id))
            .map_or(0, |o| o.wins);

        let pending_data = TallySessionResolutionData {
            round_number: Some(current_round),
            tied_candidate_ids: candidates_to_eliminate.clone(),
            vote_count: tied_votes,
            method_used: TieBreakingMethod::ExternalProcedure,
            resolved_by_candidate_id: None,
        };

        self.pending_tie_resolution = Some(pending_data);

        None
    }

    /// Returns which candidates were eliminated.
    /// Returns None if cannot do the eliminations because a tie was found.
    #[instrument]
    pub fn do_round_eliminations(
        &mut self,
        candidates_wins: &CandidatesOutcomes,
        candidates_to_eliminate: &Vec<String>,
    ) -> Option<Vec<CandidateReference>> {
        let active_count = candidates_wins.len();
        let reduced_list = match candidates_to_eliminate.len() {
            0 => return None,
            1 => candidates_to_eliminate.clone(),
            _ => self.find_single_candidate_to_eliminate(candidates_to_eliminate), // Loop back case
                                                                                   // If there s a tie (more than one have least_wins) try to find the looser by the loopback rule.
        };

        if active_count == reduced_list.len() {
            // if all active candidates have the same wins (all to be eliminated) then there is a winner tie, so end the election and the winner will be decided by tie breaking policy.
            return None;
        } else {
            // Simultaneous Elimination can create corner cases where a winner is decided unfairly.
            // So many electoral systems pick a random candidate from the reduced list instead.
            // Note: Some systems can do simultaneous elimination when it is mathematically safe,
            // this is if the distance to the next more voted candidate is big enough.
            let mut eliminated = vec![];
            for candidate_id in &reduced_list {
                self.candidates_status
                    .set_candidate_to_eliminated(candidate_id);
                eliminated.push(CandidateReference {
                    id: candidate_id.clone(),
                    name: self.get_candidate_name(candidate_id).unwrap_or_default(),
                });
            }
            return Some(eliminated);
        }
    }

    /// Returns None if the ballot is Exhausted.
    /// We take into account the redristribution of votes here...
    /// The first choice is the first not eliminated candidate_id in order of preference.
    /// This avoids having to modify the ballots list in memory.
    #[instrument(skip_all)]
    pub fn find_first_active_choice(
        &self,
        choices: &Vec<DecodedVoteChoice>,
        active_candidate_ids: &Vec<String>,
    ) -> Option<String> {
        let mut choices: Vec<DecodedVoteChoice> = choices
            .iter()
            .filter(|choice| choice.selected >= 0)
            .cloned()
            .collect();

        choices.sort_by(|a, b| a.selected.cmp(&b.selected));
        for choice in choices {
            if active_candidate_ids.contains(&choice.id) {
                return Some(choice.id.clone());
            }
        }
        None
    }

    /// Returns true if the process should continue for a next round.
    /// Returns false if there is a winner or a tie was concluded.
    #[instrument(skip_all)]
    pub fn run_next_round(&mut self, ballots_status: &mut BallotsStatus) -> Result<bool> {
        let mut round = Round::default();
        let mut candidates_wins = self.candidates_status.initialize_candidates_wins();
        let act_candidate_ids = self.candidates_status.get_active_candidate_ids();
        let act_candidates_count = act_candidate_ids.len() as u64;
        let mut act_ballots = 0;
        let mut act_weight: u64 = 0;
        let mut exhausted_ballots = self
            .get_last_round()
            .unwrap_or_default()
            .exhausted_ballots_count;

        for (ballot_st, ballot, weight) in ballots_status.ballots.iter_mut() {
            if *ballot_st != BallotStatus::Valid {
                continue;
            }
            let candidate_id = self.find_first_active_choice(&ballot.choices, &act_candidate_ids);
            let w = weight.unwrap_or_default();
            if let Some(candidate_id) = candidate_id {
                if let Some(outcome) = candidates_wins.get_mut(&candidate_id) {
                    outcome.wins = add_count(outcome.wins, w, "candidate votes")?;
                }
                act_ballots += 1;
                act_weight = add_count(act_weight, w, "active weight")?;
            } else {
                *ballot_st = BallotStatus::Exhausted;
                exhausted_ballots += 1;
            }
        }

        candidates_wins = self.calculate_transferences(&candidates_wins);

        // Calculate percentages using act_weight as denominator, as wins are weighted
        let act_weight_f64 = cmp::max(1, act_weight) as f64;
        for outcome in candidates_wins.values_mut() {
            outcome.percentage = ((outcome.wins as f64) / act_weight_f64).clamp(0.0, 1.0);
        }

        // Check if there is a winner
        let max_wins = candidates_wins.values().map(|o| o.wins).max().unwrap_or(0);
        // A majority, 2 * max_wins > act_weight, without the multiplication.
        if max_wins > act_weight / 2 {
            let winner_id = self
                .filter_candidates_by_number_of_wins(&candidates_wins, max_wins)
                .first()
                .cloned();
            round.winner = winner_id.and_then(|id| {
                Some(CandidateReference {
                    id: id.clone(),
                    name: self.get_candidate_name(&id).unwrap_or_default(),
                })
            });
        }

        // Eliminate candidates for the next round
        let continue_next_round = match round.winner.is_some() {
            true => false,
            false => {
                // Find the Active candidate(s) with the fewest votes
                let least_wins = candidates_wins.values().map(|o| o.wins).min().unwrap_or(0);
                let candidates_to_eliminate: Vec<String> =
                    self.filter_candidates_by_number_of_wins(&candidates_wins, least_wins);
                let eliminated_candidates =
                    self.do_round_eliminations(&candidates_wins, &candidates_to_eliminate);
                let continue_next_round = eliminated_candidates.is_some();
                if let Some(eliminated_candidates) = eliminated_candidates {
                    round.eliminated_candidates = Some(eliminated_candidates);
                } else {
                    let tie_resolution = match self.tie_breaking_policy {
                        TieBreakingPolicy::RANDOM => {
                            self.determine_winner_by_lot(&candidates_to_eliminate, &candidates_wins)
                        }
                        TieBreakingPolicy::EXTERNAL_PROCEDURE => self
                            .determine_winner_by_external_procedure(
                                &candidates_to_eliminate,
                                &candidates_wins,
                            ),
                    };

                    if let Some((winner, eliminated_candidates)) = tie_resolution {
                        round.winner = Some(winner);
                        round.eliminated_candidates = Some(eliminated_candidates);
                    };
                };
                continue_next_round
            }
        };
        round.active_ballots_count = act_ballots;
        round.active_candidates_count = act_candidates_count;
        round.exhausted_ballots_count = exhausted_ballots;
        round.candidates_wins = candidates_wins;
        round = self.fill_candidate_wins_names(&round);
        self.rounds.push(round);
        self.round_count += 1;

        Ok(continue_next_round)
    }

    /// Order name_references to have the best results at the beginning
    #[instrument(skip_all)]
    pub fn order_name_references_by_result(&self) -> Vec<CandidateReference> {
        let mut new_name_references: Vec<CandidateReference> = vec![];
        if let Some(winner) = self.get_last_round().and_then(|r| r.winner.clone()) {
            new_name_references.push(winner);
        }
        for round in self.rounds.iter().rev() {
            for (candidate_id, candidate_outcome) in &round.candidates_wins {
                if new_name_references
                    .iter()
                    .find(|c| &c.id == candidate_id)
                    .is_none()
                {
                    new_name_references.push(CandidateReference {
                        id: candidate_id.clone(),
                        name: candidate_outcome.name.clone(),
                    })
                }
            }
        }
        new_name_references
    }

    #[instrument(skip_all)]
    pub fn run(&mut self, ballots_status: &mut BallotsStatus) -> Result<()> {
        self.pending_tie_resolution = None;

        let mut iterations = 0;
        while self.run_next_round(ballots_status)? && iterations < self.max_rounds {
            iterations += 1;
        }
        self.name_references = self.order_name_references_by_result();
        Ok(())
    }
}

pub struct InstantRunoff {
    pub tally: Tally,
}

impl InstantRunoff {
    #[instrument(skip_all)]
    pub fn new(tally: Tally) -> Self {
        Self { tally }
    }

    #[instrument(err, skip_all)]
    pub fn process_ballots(&self, op: TallyOperation) -> Result<ContestResult> {
        let contest = &self.tally.contest;
        let votes: &Vec<TallyBallot> = &self.tally.ballots;
        // A ballot that stands for several only arises from voter-weighted
        // batches, which the tally session refuses for any algorithm but
        // plurality at large. Counting it once here would drop the rest.
        if let Some(ballot) = votes.iter().find(|ballot| ballot.multiplier != 1) {
            return Err(Error::UnexpectedError(format!(
                "Instant runoff cannot count a ballot that stands for {} ballots",
                ballot.multiplier
            )));
        }

        let mut ballots_status = BallotsStatus::initialize_ballots_status(votes, contest)?;
        let blank_votes = ballots_status.blank_votes;
        let count_blank = blank_votes.total();
        let count_valid = ballots_status.count_valid;
        let count_invalid_votes = ballots_status.count_invalid_votes;
        let count_invalid = count_invalid_votes.explicit + count_invalid_votes.implicit;
        let extended_metrics = ballots_status.extended_metrics.clone();
        debug_assert!(count_blank <= count_valid);
        // Weighted like the candidate wins; with every weight 1 it is count_valid - count_blank.
        let percentage_votes_denominator = extended_metrics.total_weight;

        let (candidate_result, process_results) = match op {
            TallyOperation::SkipCandidateResults => (vec![], None),
            _ => {
                let mut runoff = RunoffStatus::initialize_runoff(&contest);
                runoff.run(&mut ballots_status)?;

                let mut vote_count: HashMap<String, u64> = HashMap::new(); // vote_count has only the last round results or it could be left empty because the full results are in runoff_value
                if let Some(results) = runoff.get_last_round() {
                    vote_count = results
                        .candidates_wins
                        .into_iter()
                        .map(|(candidate_id, outcome)| (candidate_id, outcome.wins))
                        .collect();
                }

                // Create a json value from runoff object.
                let runoff_value = serde_json::to_value(runoff)
                    .map_err(|e| Error::UnexpectedError(e.to_string()))?;

                let candidate_result = self.tally.create_candidate_results(
                    vote_count,
                    blank_votes,
                    count_invalid_votes.clone(),
                    extended_metrics.clone(),
                    count_valid,
                    count_invalid,
                    percentage_votes_denominator,
                )?;
                (candidate_result, Some(runoff_value))
            }
        };

        self.tally.create_contest_result(
            process_results,
            candidate_result,
            blank_votes,
            count_invalid_votes,
            extended_metrics,
            count_valid,
            count_invalid,
            percentage_votes_denominator,
        )
    }
}

impl CountingAlgorithm for InstantRunoff {
    #[instrument(err, skip_all)]
    fn tally(&self) -> Result<ContestResult> {
        let contest_result = match self.tally.scope_operation {
            ScopeOperation::Contest(op) if op == TallyOperation::AggregateResults => {
                self.tally.aggregate_results()?
            }
            ScopeOperation::Contest(op) => self.process_ballots(op)?,
            ScopeOperation::Area(op) => {
                if op == TallyOperation::AggregateResults {
                    return Err(Error::InvalidTallyOperation(format!(
                        "TallyOperation {op} is not supported for InstantRunoff at Area level"
                    )));
                }
                self.process_ballots(op)?
            }
        };

        Ok(self
            .tally
            .tally_sheet_results
            .iter()
            .try_fold(contest_result, |result, tally_sheet_result| {
                result.aggregate_tally_sheet(tally_sheet_result)
            })?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipes::do_tally::{CountOverflow, MAX_COUNT};
    use crate::pipes::mark_winners::MarkWinners;
    use sequent_core::ballot::CandidatePresentation;
    use sequent_core::types::ceremonies::CountingAlgType;
    use sequent_core::types::{participation::VotesByChannel, tally_sheets::VotingChannel};

    fn candidate(id: &str, is_explicit_blank: bool) -> Candidate {
        Candidate {
            id: id.to_string(),
            presentation: Some(CandidatePresentation {
                is_explicit_blank: Some(is_explicit_blank),
                ..CandidatePresentation::default()
            }),
            ..Candidate::default()
        }
    }

    fn contest() -> Contest {
        Contest {
            id: "contest".to_string(),
            max_votes: 1,
            candidates: vec![candidate("normal", false), candidate("blank", true)],
            ..Contest::default()
        }
    }

    fn contest_with_regular_candidates_and_blank() -> Contest {
        Contest {
            id: "contest".to_string(),
            max_votes: 1,
            counting_algorithm: Some(
                sequent_core::types::ceremonies::CountingAlgType::InstantRunoff,
            ),
            candidates: vec![
                candidate("candidate_a", false),
                candidate("candidate_b", false),
                candidate("blank", true),
            ],
            ..Contest::default()
        }
    }

    fn vote_with_selected_ids(selected_ids: &[&str]) -> DecodedVoteContest {
        let selected = |candidate_id: &str| {
            if selected_ids.contains(&candidate_id) {
                0
            } else {
                -1
            }
        };

        DecodedVoteContest {
            contest_id: "contest".to_string(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: vec![
                DecodedVoteChoice {
                    id: "candidate_a".to_string(),
                    selected: selected("candidate_a"),
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "candidate_b".to_string(),
                    selected: selected("candidate_b"),
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "blank".to_string(),
                    selected: selected("blank"),
                    write_in_text: None,
                },
            ],
        }
    }

    fn instant_runoff(ballots: Vec<DecodedVoteContest>) -> InstantRunoff {
        let ballots = ballots
            .into_iter()
            .map(|ballot| TallyBallot::new(ballot, Weight::default()))
            .collect();

        InstantRunoff {
            tally: Tally {
                id: sequent_core::types::ceremonies::CountingAlgType::InstantRunoff,
                scope_operation: ScopeOperation::Contest(TallyOperation::ProcessBallotsAll),
                contest: contest_with_regular_candidates_and_blank(),
                ballots,
                census: 10,
                auditable_votes: 10,
                tally_sheet_results: vec![],
                tally_results: vec![],
            },
        }
    }

    fn mixed_explicit_blank_vote() -> DecodedVoteContest {
        DecodedVoteContest {
            contest_id: "contest".to_string(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: vec![
                DecodedVoteChoice {
                    id: "normal".to_string(),
                    selected: 0,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "blank".to_string(),
                    selected: 0,
                    write_in_text: None,
                },
            ],
        }
    }

    #[test]
    fn mixed_explicit_blank_vote_initializes_as_implicit_invalid() {
        let contest = contest();
        let votes = vec![TallyBallot::new(
            mixed_explicit_blank_vote(),
            Weight::default(),
        )];

        let status = BallotsStatus::initialize_ballots_status(&votes, &contest).unwrap();

        assert_eq!(status.count_valid, 0);
        assert_eq!(status.count_invalid_votes.explicit, 0);
        assert_eq!(status.count_invalid_votes.implicit, 1);
        assert_eq!(status.blank_votes.explicit, 0);
        assert_eq!(status.blank_votes.implicit, 0);
        assert_eq!(status.ballots[0].0, BallotStatus::Invalid);
    }

    fn blank_ballot_vote() -> DecodedVoteContest {
        DecodedVoteContest {
            contest_id: "contest".to_string(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: true,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: vec![
                DecodedVoteChoice {
                    id: "normal".to_string(),
                    selected: -1,
                    write_in_text: None,
                },
                DecodedVoteChoice {
                    id: "blank".to_string(),
                    selected: -1,
                    write_in_text: None,
                },
            ],
        }
    }

    #[test]
    fn blank_ballot_is_counted_without_changing_existing_blank_vote_figures() {
        let contest = contest();
        let votes = vec![TallyBallot::new(blank_ballot_vote(), Weight::default())];

        let status = BallotsStatus::initialize_ballots_status(&votes, &contest).unwrap();

        assert_eq!(status.extended_metrics.total_blank_ballots, 1);
        assert_eq!(status.extended_metrics.total_declined_to_vote, 0);
        // A blank ballot counts as a valid, implicitly blank ballot in this
        // contest, exactly like a regular blank vote would — the new
        // ballot-level counter is additive, not a replacement.
        assert_eq!(status.blank_votes.explicit, 0);
        assert_eq!(status.blank_votes.implicit, 1);
        assert_eq!(status.ballots[0].0, BallotStatus::Blank);
    }

    #[test]
    fn blank_heavy_contest_reports_blanks_as_valid_and_candidate_percentages_exclude_blanks() {
        let mut ballots = Vec::new();
        for _ in 0..3 {
            ballots.push(vote_with_selected_ids(&["blank"]));
            ballots.push(vote_with_selected_ids(&[]));
        }
        for _ in 0..4 {
            ballots.push(vote_with_selected_ids(&["candidate_a"]));
        }

        let result = instant_runoff(ballots)
            .process_ballots(TallyOperation::ProcessBallotsAll)
            .expect("blank-heavy contest should tally without underflow");

        assert_eq!(result.total_valid_votes, 10);
        assert_eq!(result.total_blank_votes, 6);
        assert_eq!(result.blank_votes.explicit, 3);
        assert_eq!(result.blank_votes.implicit, 3);
        assert_eq!(result.total_invalid_votes, 0);

        let candidate_a = result
            .candidate_result
            .iter()
            .find(|candidate| candidate.candidate.id == "candidate_a")
            .expect("candidate A result should exist");
        assert_eq!(candidate_a.total_count, 4);
        assert_eq!(candidate_a.percentage_votes, 100.0);

        let candidate_b = result
            .candidate_result
            .iter()
            .find(|candidate| candidate.candidate.id == "candidate_b")
            .expect("candidate B result should exist");
        assert_eq!(candidate_b.total_count, 0);
        assert_eq!(candidate_b.percentage_votes, 0.0);
    }

    #[test]
    fn irv_tally_sheet_adds_participation_but_not_candidate_counts() {
        let mut tally = instant_runoff(vec![vote_with_selected_ids(&["candidate_a"])]);
        tally.tally.auditable_votes = 0;
        let candidate_a = tally
            .tally
            .contest
            .candidates
            .iter()
            .find(|candidate| candidate.id == "candidate_a")
            .unwrap()
            .clone();
        tally.tally.tally_sheet_results = vec![ContestResult {
            contest: tally.tally.contest.clone(),
            total_votes: 2,
            total_valid_votes: 2,
            candidate_result: vec![CandidateResult {
                candidate: candidate_a,
                percentage_votes: 100.0,
                total_count: 2,
            }],
            extended_metrics: Some(ExtendedMetricsContest {
                votes_by_channel: VotesByChannel::from([(VotingChannel::PAPER.into(), 2)]),
                total_weight: 2,
                ..Default::default()
            }),
            ..Default::default()
        }];

        let result = tally
            .tally()
            .expect("IRV contest tally should include tally sheets");

        assert_eq!(result.total_votes, 3);
        assert_eq!(result.total_valid_votes, 3);
        assert_eq!(
            result
                .candidate_result
                .iter()
                .find(|candidate| candidate.candidate.id == "candidate_a")
                .map(|candidate| candidate.total_count),
            Some(1)
        );
        assert_eq!(
            result
                .extended_metrics
                .as_ref()
                .and_then(|metrics| { metrics.votes_by_channel.get(&VotingChannel::PAPER.into()) }),
            Some(&2)
        );
    }

    fn named_candidate(id: &str, name: &str) -> Candidate {
        Candidate {
            id: id.to_string(),
            name: Some(name.to_string()),
            ..Candidate::default()
        }
    }

    fn ranked_contest(
        candidates: Vec<Candidate>,
        tie_breaking_policy: TieBreakingPolicy,
    ) -> Contest {
        Contest {
            id: "contest".to_string(),
            max_votes: candidates.len() as i64,
            winning_candidates_num: 1,
            counting_algorithm: Some(CountingAlgType::InstantRunoff),
            tie_breaking_policy: Some(tie_breaking_policy),
            candidates,
            ..Contest::default()
        }
    }

    fn ranked_vote(contest: &Contest, preferences: &[&str]) -> DecodedVoteContest {
        DecodedVoteContest {
            contest_id: contest.id.clone(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: contest
                .candidates
                .iter()
                .map(|candidate| DecodedVoteChoice {
                    id: candidate.id.clone(),
                    selected: preferences
                        .iter()
                        .position(|id| *id == candidate.id)
                        .map_or(-1, |rank| rank as i64),
                    write_in_text: None,
                })
                .collect(),
        }
    }

    fn contest_tally(contest: Contest, ballots: Vec<DecodedVoteContest>) -> InstantRunoff {
        let census = ballots.len() as u64;
        InstantRunoff {
            tally: Tally {
                id: CountingAlgType::InstantRunoff,
                scope_operation: ScopeOperation::Contest(TallyOperation::ProcessBallotsAll),
                contest,
                ballots: ballots
                    .into_iter()
                    .map(|ballot| TallyBallot::new(ballot, Weight::default()))
                    .collect(),
                census,
                auditable_votes: 0,
                tally_sheet_results: vec![],
                tally_results: vec![],
            },
        }
    }

    /// Alice and Bob receive two first preferences each, so the first round
    /// ends in a tie that only the tie-breaking policy can decide.
    fn tied_alice_and_bob(tie_breaking_policy: TieBreakingPolicy) -> InstantRunoff {
        let contest = ranked_contest(
            vec![
                named_candidate("alice", "Alice"),
                named_candidate("bob", "Bob"),
            ],
            tie_breaking_policy,
        );
        let ballots = vec![
            ranked_vote(&contest, &["alice"]),
            ranked_vote(&contest, &["alice"]),
            ranked_vote(&contest, &["bob"]),
            ranked_vote(&contest, &["bob"]),
        ];
        contest_tally(contest, ballots)
    }

    fn runoff_winner_id(result: &ContestResult) -> Option<String> {
        let process_results = result.process_results.clone()?;
        let runoff: RunoffStatus =
            serde_json::from_value(process_results).expect("runoff process results");
        runoff
            .rounds
            .last()
            .and_then(|round| round.winner.as_ref())
            .map(|winner| winner.id.clone())
    }

    fn winner_ids(result: &ContestResult) -> Vec<String> {
        MarkWinners::get_winners(result)
            .expect("winners")
            .into_iter()
            .map(|winner| winner.candidate.id)
            .collect()
    }

    #[test]
    fn irv_winner_follows_external_tie_resolution() {
        let mut tally = tied_alice_and_bob(TieBreakingPolicy::EXTERNAL_PROCEDURE);
        Contest::insert_tie_resolutions(
            &mut tally.tally.contest,
            &vec![TallySessionResolutionData {
                round_number: Some(1),
                tied_candidate_ids: vec!["alice".to_string(), "bob".to_string()],
                vote_count: 2,
                method_used: TieBreakingMethod::ExternalProcedure,
                resolved_by_candidate_id: Some("bob".to_string()),
            }],
        )
        .expect("tie resolution annotation");

        let result = tally.tally().expect("IRV contest tally");

        assert_eq!(runoff_winner_id(&result).as_deref(), Some("bob"));
        assert_eq!(winner_ids(&result), vec!["bob"]);
    }

    #[test]
    fn irv_pending_tie_resolution_names_no_winner() {
        let result = tied_alice_and_bob(TieBreakingPolicy::EXTERNAL_PROCEDURE)
            .tally()
            .expect("IRV contest tally");

        assert_eq!(runoff_winner_id(&result), None);
        assert!(winner_ids(&result).is_empty());
    }

    #[test]
    fn irv_winner_follows_tie_drawn_by_lot() {
        for _ in 0..32 {
            let result = tied_alice_and_bob(TieBreakingPolicy::RANDOM)
                .tally()
                .expect("IRV contest tally");
            let drawn = runoff_winner_id(&result).expect("a winner drawn by lot");

            assert_eq!(winner_ids(&result), vec![drawn]);
        }
    }

    #[test]
    fn irv_winner_is_not_changed_by_tally_sheet_candidate_counts() {
        let contest = ranked_contest(
            vec![
                named_candidate("a", "A"),
                named_candidate("b", "B"),
                named_candidate("c", "C"),
            ],
            TieBreakingPolicy::RANDOM,
        );
        let mut ballots = vec![];
        ballots.extend((0..4).map(|_| ranked_vote(&contest, &["a"])));
        ballots.extend((0..3).map(|_| ranked_vote(&contest, &["b"])));
        ballots.extend((0..2).map(|_| ranked_vote(&contest, &["c", "b"])));
        let mut tally = contest_tally(contest.clone(), ballots);
        tally.tally.tally_sheet_results = vec![ContestResult {
            contest: contest.clone(),
            total_votes: 2,
            total_valid_votes: 2,
            candidate_result: vec![CandidateResult {
                candidate: named_candidate("a", "A"),
                percentage_votes: 100.0,
                total_count: 2,
            }],
            extended_metrics: Some(ExtendedMetricsContest {
                votes_by_channel: VotesByChannel::from([(VotingChannel::PAPER.into(), 2)]),
                ..Default::default()
            }),
            ..Default::default()
        }];

        let result = tally.tally().expect("IRV contest tally");

        assert_eq!(runoff_winner_id(&result).as_deref(), Some("b"));
        assert_eq!(winner_ids(&result), vec!["b"]);
        assert_eq!(result.total_votes, 11);
        assert_eq!(
            result
                .candidate_result
                .iter()
                .find(|candidate| candidate.candidate.id == "a")
                .map(|candidate| candidate.total_count),
            Some(4)
        );
    }

    fn weighted_ranked_contest() -> Contest {
        Contest {
            id: "contest".to_string(),
            max_votes: 3,
            candidates: vec![
                candidate("x", false),
                candidate("y", false),
                candidate("z", false),
            ],
            ..Contest::default()
        }
    }

    fn weighted_ranked_vote(ranking: &[&str]) -> DecodedVoteContest {
        let selected = |candidate_id: &str| {
            ranking
                .iter()
                .position(|id| *id == candidate_id)
                .map_or(-1, |position| position as i64)
        };

        DecodedVoteContest {
            contest_id: "contest".to_string(),
            is_explicit_invalid: false,
            is_decline_to_vote: false,
            is_blank_ballot: false,
            invalid_errors: vec![],
            invalid_alerts: vec![],
            choices: ["x", "y", "z"]
                .iter()
                .map(|id| DecodedVoteChoice {
                    id: id.to_string(),
                    selected: selected(id),
                    write_in_text: None,
                })
                .collect(),
        }
    }

    fn area_weight(weight: u64) -> Weight {
        serde_json::from_value(serde_json::json!(weight)).expect("weight parses")
    }

    fn run_ranked(votes: &Vec<TallyBallot>) -> RunoffStatus {
        let contest = weighted_ranked_contest();
        let mut ballots_status =
            BallotsStatus::initialize_ballots_status(votes, &contest).expect("ballots status");
        let mut runoff = RunoffStatus::initialize_runoff(&contest);
        runoff.run(&mut ballots_status).expect("runoff runs");
        runoff
    }

    fn ranked_votes(weight_of_x_ballot: Weight) -> Vec<TallyBallot> {
        let mut votes = vec![TallyBallot::new(
            weighted_ranked_vote(&["x"]),
            weight_of_x_ballot,
        )];
        for _ in 0..4 {
            votes.push(TallyBallot::new(
                weighted_ranked_vote(&["y", "z"]),
                Weight::default(),
            ));
        }
        for _ in 0..2 {
            votes.push(TallyBallot::new(
                weighted_ranked_vote(&["z", "y"]),
                Weight::default(),
            ));
        }
        votes
    }

    fn unweighted_votes(ranking: &[&str], count: usize) -> Vec<TallyBallot> {
        (0..count)
            .map(|_| TallyBallot::new(weighted_ranked_vote(ranking), Weight::default()))
            .collect()
    }

    fn percentage(round: &Round, candidate_id: &str) -> f64 {
        round
            .candidates_wins
            .get(candidate_id)
            .map(|outcome| outcome.percentage)
            .expect("candidate outcome should exist")
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn irv_majority_uses_weighted_total_with_area_weights() {
        let runoff = run_ranked(&ranked_votes(area_weight(5)));

        let first_round = runoff.rounds.first().expect("first round should exist");
        assert!(first_round.winner.is_none());
        assert_eq!(first_round.active_ballots_count, 7);
        assert_eq!(
            first_round
                .eliminated_candidates
                .as_ref()
                .map(|eliminated| eliminated.iter().map(|c| c.id.as_str()).collect::<Vec<_>>()),
            Some(vec!["z"])
        );
        assert_close(percentage(first_round, "x"), 5.0 / 11.0);
        assert_close(percentage(first_round, "y"), 4.0 / 11.0);
        assert_close(percentage(first_round, "z"), 2.0 / 11.0);

        let last_round = runoff.rounds.last().expect("last round should exist");
        assert_eq!(runoff.rounds.len(), 2);
        assert_eq!(
            last_round.winner.as_ref().map(|winner| winner.id.as_str()),
            Some("y")
        );
        assert_close(percentage(last_round, "x"), 5.0 / 11.0);
        assert_close(percentage(last_round, "y"), 6.0 / 11.0);
    }

    #[test]
    fn irv_unweighted_results_unchanged() {
        let runoff = run_ranked(&ranked_votes(Weight::default()));

        assert_eq!(runoff.rounds.len(), 1);
        let first_round = runoff.rounds.first().expect("first round should exist");
        assert_eq!(
            first_round.winner.as_ref().map(|winner| winner.id.as_str()),
            Some("y")
        );
        assert_eq!(first_round.active_ballots_count, 7);
        assert_close(percentage(first_round, "x"), 1.0 / 7.0);
        assert_close(percentage(first_round, "y"), 4.0 / 7.0);
        assert_close(percentage(first_round, "z"), 2.0 / 7.0);
    }

    #[test]
    fn irv_exhausted_weighted_ballot_leaves_the_active_weight() {
        let mut votes = vec![
            TallyBallot::new(weighted_ranked_vote(&["z"]), area_weight(4)),
            TallyBallot::new(weighted_ranked_vote(&["x"]), area_weight(5)),
        ];
        votes.extend(unweighted_votes(&["y"], 6));
        let runoff = run_ranked(&votes);

        let first_round = runoff.rounds.first().expect("first round should exist");
        assert!(first_round.winner.is_none());
        assert_close(percentage(first_round, "x"), 5.0 / 15.0);
        assert_close(percentage(first_round, "y"), 6.0 / 15.0);
        assert_close(percentage(first_round, "z"), 4.0 / 15.0);

        let last_round = runoff.rounds.last().expect("last round should exist");
        assert_eq!(runoff.rounds.len(), 2);
        assert_eq!(last_round.active_ballots_count, 7);
        assert_eq!(last_round.exhausted_ballots_count, 1);
        assert_eq!(
            last_round.winner.as_ref().map(|winner| winner.id.as_str()),
            Some("y")
        );
        assert_close(percentage(last_round, "x"), 5.0 / 11.0);
        assert_close(percentage(last_round, "y"), 6.0 / 11.0);
    }

    #[test]
    fn irv_transferred_ballot_keeps_its_area_weight() {
        let mut votes = vec![TallyBallot::new(
            weighted_ranked_vote(&["z", "x"]),
            area_weight(3),
        )];
        votes.extend(unweighted_votes(&["x"], 4));
        votes.extend(unweighted_votes(&["y"], 6));
        let runoff = run_ranked(&votes);

        let first_round = runoff.rounds.first().expect("first round should exist");
        assert!(first_round.winner.is_none());
        assert_close(percentage(first_round, "z"), 3.0 / 13.0);

        let last_round = runoff.rounds.last().expect("last round should exist");
        assert_eq!(runoff.rounds.len(), 2);
        let x = last_round
            .candidates_wins
            .get("x")
            .expect("candidate outcome should exist");
        assert_eq!(x.wins, 7);
        assert_eq!(x.transference, 3);
        assert_eq!(
            last_round.winner.as_ref().map(|winner| winner.id.as_str()),
            Some("x")
        );
        assert_close(percentage(last_round, "x"), 7.0 / 13.0);
        assert_close(percentage(last_round, "y"), 6.0 / 13.0);
    }

    /// Voter-weighted batches are refused for this algorithm when the tally
    /// session is created. If one reaches it anyway, counting each ballot
    /// once would silently drop the rest of its weight.
    #[test]
    fn a_ballot_standing_for_several_is_refused() {
        let mut tally = instant_runoff(vec![vote_with_selected_ids(&["candidate_a"])]);
        tally.tally.ballots[0].multiplier = 2;

        assert!(tally
            .process_ballots(TallyOperation::ProcessBallotsAll)
            .is_err());
    }

    /// Area weights scale each ballot's vote in the runoff rounds, so a
    /// candidate's round total is bounded like every other count instead of
    /// wrapping. The valid weight, which every round total is part of, is the
    /// first count to pass the bound.
    #[test]
    fn a_round_total_past_the_largest_exact_count_is_an_error() {
        let mut tally = instant_runoff(vec![
            vote_with_selected_ids(&["candidate_a"]),
            vote_with_selected_ids(&["candidate_a"]),
        ]);
        let weight: Weight = serde_json::from_value(serde_json::json!(MAX_COUNT)).unwrap();
        for ballot in &mut tally.tally.ballots {
            ballot.weight = weight.clone();
        }

        assert!(matches!(
            tally.process_ballots(TallyOperation::ProcessBallotsAll),
            Err(Error::CountOverflow(CountOverflow("valid weight")))
        ));
    }

    fn ranked_instant_runoff(votes: Vec<TallyBallot>) -> InstantRunoff {
        InstantRunoff {
            tally: Tally {
                id: sequent_core::types::ceremonies::CountingAlgType::InstantRunoff,
                scope_operation: ScopeOperation::Contest(TallyOperation::ProcessBallotsAll),
                contest: weighted_ranked_contest(),
                ballots: votes,
                census: 10,
                auditable_votes: 0,
                tally_sheet_results: vec![],
                tally_results: vec![],
            },
        }
    }

    fn candidate_percentage(result: &ContestResult, candidate_id: &str) -> f64 {
        result
            .candidate_result
            .iter()
            .find(|candidate| candidate.candidate.id == candidate_id)
            .map(|candidate| candidate.percentage_votes)
            .expect("candidate result should exist")
    }

    #[test]
    fn irv_contest_percentages_use_the_valid_weight() {
        let result = ranked_instant_runoff(ranked_votes(area_weight(5)))
            .process_ballots(TallyOperation::ProcessBallotsAll)
            .expect("weighted contest should tally");

        // The last round is y 6, x 5 out of a valid weight of 11.
        assert_eq!(
            result
                .extended_metrics
                .as_ref()
                .map(|metrics| metrics.total_weight),
            Some(11)
        );
        assert_close(candidate_percentage(&result, "y"), 600.0 / 11.0);
        assert_close(candidate_percentage(&result, "x"), 500.0 / 11.0);

        // Aggregation recomputes the percentages over total_weight.
        let recomputed = result.calculate_percentages();
        assert_close(candidate_percentage(&recomputed, "y"), 600.0 / 11.0);
        assert_close(candidate_percentage(&recomputed, "x"), 500.0 / 11.0);
    }

    #[test]
    fn irv_contest_percentages_unchanged_without_weights() {
        let result = ranked_instant_runoff(ranked_votes(Weight::default()))
            .process_ballots(TallyOperation::ProcessBallotsAll)
            .expect("unweighted contest should tally");

        assert_close(candidate_percentage(&result, "y"), 400.0 / 7.0);
        assert_close(candidate_percentage(&result, "x"), 100.0 / 7.0);
        assert_close(candidate_percentage(&result, "z"), 200.0 / 7.0);
    }
}
