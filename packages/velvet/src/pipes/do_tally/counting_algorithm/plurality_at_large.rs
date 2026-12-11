// SPDX-FileCopyrightText: 2023 Kevin Nguyen <kevin@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::{CountingAlgorithm, Error};
use crate::pipes::do_tally::{
    tally::Tally, CandidateResult, ContestResult, ExtendedMetricsContest, InvalidVotes,
};
use sequent_core::ballot::Contest;
use sequent_core::plaintext::{DecodedVoteContest, InvalidPlaintextErrorType};
use std::cmp;
use std::collections::HashMap;
use tracing::{event, instrument, Level};

use super::Result;

pub struct PluralityAtLarge {
    pub tally: Tally,
}

impl PluralityAtLarge {
    #[instrument(skip_all)]
    pub fn new(tally: Tally) -> Self {
        Self { tally }
    }
}

fn calculate_undervotes(vote: &DecodedVoteContest, contest: &Contest) -> u64 {
    // Count actual votes (selected > -1)
    let actual_votes: u64 =
        vote.choices.iter().fold(
            0u64,
            |acc, choice| {
                if choice.selected > -1 {
                    acc + 1
                } else {
                    acc
                }
            },
        );

    // Calculate undervotes based on max_votes
    let max_votes = contest.max_votes as u64;
    if actual_votes < max_votes {
        max_votes - actual_votes
    } else {
        0
    }
}

fn calculate_valid_votes(vote: &DecodedVoteContest, contest: &Contest) -> u64 {
    // Count actual votes (selected > -1)
    let actual_votes: u64 =
        vote.choices.iter().fold(
            0u64,
            |acc, choice| {
                if choice.selected > -1 {
                    acc + 1
                } else {
                    acc
                }
            },
        );

    // Check if votes are within valid range
    if actual_votes >= (contest.min_votes as u64) && actual_votes <= (contest.max_votes as u64) {
        actual_votes
    } else {
        0
    }
}

fn calculate_overvotes(vote: &DecodedVoteContest, contest: &Contest) -> u64 {
    // Count actual votes (selected > -1)
    let actual_votes: u64 =
        vote.choices.iter().fold(
            0u64,
            |acc, choice| {
                if choice.selected > -1 {
                    acc + 1
                } else {
                    acc
                }
            },
        );

    // Calculate overvotes if actual votes exceed max_votes
    if actual_votes > (contest.max_votes as u64) {
        actual_votes - (contest.max_votes as u64)
    } else {
        0
    }
}

#[instrument(skip_all)]
pub fn update_extended_metrics(
    vote: &DecodedVoteContest,
    current_metrics: &ExtendedMetricsContest,
    contest: &Contest,
) -> ExtendedMetricsContest {
    let mut metrics = current_metrics.clone();

    // Calculate valid votes first
    let valid_votes = calculate_valid_votes(vote, contest);
    metrics.votes_actually += valid_votes;

    // Calculate undervotes
    let undervotes = calculate_undervotes(vote, contest);
    metrics.under_votes += undervotes;

    // Calculate overvotes
    let overvotes = calculate_overvotes(vote, contest);
    metrics.over_votes += overvotes;

    // Expected votes is always max_votes per ballot
    metrics.expected_votes += contest.max_votes as u64;

    metrics
}

impl CountingAlgorithm for PluralityAtLarge {
    #[instrument(err, skip_all)]
    fn tally(&self) -> Result<ContestResult> {
        let contest = &self.tally.contest;
        let votes = &self.tally.ballots;

        let mut vote_count: HashMap<String, u64> = HashMap::new();
        let mut count_invalid_votes = InvalidVotes {
            explicit: 0,
            implicit: 0,
        };
        let mut count_valid: u64 = 0;
        let mut count_invalid: u64 = 0;
        let mut count_blank: u64 = 0;

        let mut extended_metrics = ExtendedMetricsContest::default();

        for vote in votes {
            extended_metrics = update_extended_metrics(vote, &extended_metrics, &contest);
            if vote.is_invalid() {
                if vote.is_explicit_invalid {
                    count_invalid_votes.explicit += 1;
                } else {
                    count_invalid_votes.implicit += 1;
                }
                count_invalid += 1;
            } else {
                let mut is_blank = true;

                for choice in &vote.choices {
                    if choice.selected >= 0 {
                        *vote_count.entry(choice.id.clone()).or_insert(0) += 1;
                        if is_blank {
                            is_blank = false;
                        }
                    }
                }

                if is_blank {
                    count_blank += 1;
                }

                count_valid += 1;
            }
        }

        extended_metrics.total_ballots = votes.len() as u64;

        let candidate_results_map: HashMap<String, CandidateResult> = vote_count
            .into_iter()
            .map(|(id, total_count)| {
                let candidate = self
                    .tally
                    .contest
                    .candidates
                    .iter()
                    .find(|c| c.id == id)
                    .cloned()
                    .ok_or(Error::CandidateNotFound(id))?;

                let is_explicit_blank = candidate.is_explicit_blank();
                let is_explicit_invalid = candidate.is_explicit_invalid();

                if is_explicit_blank {
                    let percentage_votes = (count_blank as f64
                        / cmp::max(1, extended_metrics.total_ballots) as f64)
                        * 100.0;

                    Ok(CandidateResult {
                        candidate,
                        percentage_votes: percentage_votes.clamp(0.0, 100.0),
                        total_count: count_blank,
                    })
                } else if is_explicit_invalid {
                    let percentage_votes = (count_invalid_votes.explicit as f64
                        / cmp::max(1, extended_metrics.total_ballots) as f64)
                        * 100.0;

                    Ok(CandidateResult {
                        candidate,
                        percentage_votes: percentage_votes.clamp(0.0, 100.0),
                        total_count: count_invalid_votes.explicit,
                    })
                } else {
                    let percentage_votes = (total_count as f64
                        / cmp::max(1, count_valid - count_blank) as f64)
                        * 100.0;

                    Ok(CandidateResult {
                        candidate,
                        percentage_votes: percentage_votes.clamp(0.0, 100.0),
                        total_count,
                    })
                }
            })
            .collect::<Result<Vec<CandidateResult>>>()?
            .into_iter()
            .map(|cand| (cand.candidate.id.clone(), cand))
            .collect();

        let result: Vec<CandidateResult> = contest
            .candidates
            .iter()
            .map(|candidate| {
                let candidate_result = candidate_results_map.get(&candidate.id).cloned();

                if let Some(candidate_result) = candidate_result {
                    Ok(candidate_result)
                } else {
                    let is_explicit_blank = candidate.is_explicit_blank();
                    let is_explicit_invalid = candidate.is_explicit_invalid();

                    if is_explicit_blank {
                        let percentage_votes = (count_blank as f64
                            / cmp::max(1, extended_metrics.total_ballots) as f64)
                            * 100.0;

                        Ok(CandidateResult {
                            candidate: candidate.clone(),
                            percentage_votes: percentage_votes.clamp(0.0, 100.0),
                            total_count: count_blank,
                        })
                    } else if is_explicit_invalid {
                        let percentage_votes = (count_invalid_votes.explicit as f64
                            / cmp::max(1, extended_metrics.total_ballots) as f64)
                            * 100.0;

                        Ok(CandidateResult {
                            candidate: candidate.clone(),
                            percentage_votes: percentage_votes.clamp(0.0, 100.0),
                            total_count: count_invalid_votes.explicit,
                        })
                    } else {
                        Ok(CandidateResult {
                            candidate: candidate.clone(),
                            percentage_votes: 0.0,
                            total_count: 0,
                        })
                    }
                }
            })
            .collect::<Result<Vec<CandidateResult>>>()?;

        let total_votes = count_valid + count_invalid;
        let total_votes_base = cmp::max(1, total_votes) as f64;

        let census_base = cmp::max(1, self.tally.census) as f64;
        let percentage_auditable_votes = (self.tally.auditable_votes as f64) * 100.0 / census_base;
        let percentage_total_votes = (total_votes as f64) * 100.0 / census_base;
        let percentage_total_valid_votes = (count_valid as f64 * 100.0) / total_votes_base;
        let percentage_total_invalid_votes = (count_invalid as f64 * 100.0) / total_votes_base;
        let percentage_total_blank_votes = (count_blank as f64 * 100.0) / total_votes_base;
        let percentage_invalid_votes_explicit =
            (count_invalid_votes.explicit as f64 * 100.0) / total_votes_base;
        let percentage_invalid_votes_implicit =
            (count_invalid_votes.implicit as f64 * 100.0) / total_votes_base;

        let contest_result = ContestResult {
            contest: self.tally.contest.clone(),
            census: self.tally.census,
            percentage_census: 100.0,
            auditable_votes: self.tally.auditable_votes,
            percentage_auditable_votes: percentage_auditable_votes.clamp(0.0, 100.0),
            total_votes: total_votes,
            percentage_total_votes: percentage_total_votes.clamp(0.0, 100.0),
            total_valid_votes: count_valid,
            percentage_total_valid_votes: percentage_total_valid_votes.clamp(0.0, 100.0),
            total_invalid_votes: count_invalid,
            percentage_total_invalid_votes: percentage_total_invalid_votes.clamp(0.0, 100.0),
            total_blank_votes: count_blank,
            percentage_total_blank_votes: percentage_total_blank_votes.clamp(0.0, 100.0),
            percentage_invalid_votes_explicit: percentage_invalid_votes_explicit.clamp(0.0, 100.0),
            percentage_invalid_votes_implicit: percentage_invalid_votes_implicit.clamp(0.0, 100.0),
            invalid_votes: count_invalid_votes,
            candidate_result: result,
            extended_metrics: Some(extended_metrics),
        };

        self.tally
            .tally_sheet_results
            .iter()
            .try_fold(contest_result, |acc, x| acc.aggregate(x, false))
            .map_err(|error| Error::UnexpectedError(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipes::do_tally::tally::TallyType;
    use sequent_core::ballot::{Candidate, CandidatePresentation};
    use sequent_core::ballot_codec::BigUIntCodec;
    use sequent_core::plaintext::DecodedVoteChoice;

    fn candidate(id: &str, is_disabled: bool) -> Candidate {
        Candidate {
            id: id.to_string(),
            presentation: Some(CandidatePresentation {
                is_disabled: Some(is_disabled),
                ..CandidatePresentation::default()
            }),
            ..Candidate::default()
        }
    }

    #[test]
    fn decoded_selection_of_disabled_candidate_is_not_credited() {
        let contest = Contest {
            id: "contest".to_string(),
            max_votes: 1,
            min_votes: 0,
            counting_algorithm: Some("plurality-at-large".to_string()),
            candidates: vec![candidate("normal", false), candidate("disabled", true)],
            ..Contest::default()
        };
        // Encoded and decoded the way a modified client's ballot reaches the
        // tally: the encoder does not reject the disabled selection.
        let vote_for = |selected_id: &str| -> DecodedVoteContest {
            let plaintext = DecodedVoteContest {
                contest_id: contest.id.clone(),
                is_explicit_invalid: false,
                invalid_errors: vec![],
                invalid_alerts: vec![],
                choices: contest
                    .candidates
                    .iter()
                    .map(|candidate| DecodedVoteChoice {
                        id: candidate.id.clone(),
                        selected: if candidate.id == selected_id { 0 } else { -1 },
                        write_in_text: None,
                    })
                    .collect(),
            };
            let bigint = contest
                .encode_plaintext_contest_bigint(&plaintext)
                .expect("ballot should encode");
            contest
                .decode_plaintext_contest_bigint(&bigint)
                .expect("ballot should decode")
        };
        let tally = PluralityAtLarge::new(Tally {
            id: TallyType::PluralityAtLarge,
            contest: contest.clone(),
            ballots: vec![vote_for("disabled"), vote_for("normal")],
            census: 2,
            auditable_votes: 0,
            tally_sheet_results: vec![],
        });

        let result = tally.tally().expect("ballots should be counted");

        assert_eq!(result.total_valid_votes, 1);
        assert_eq!(result.invalid_votes.explicit, 0);
        assert_eq!(result.invalid_votes.implicit, 1);
        let count_of = |id: &str| {
            result
                .candidate_result
                .iter()
                .find(|candidate| candidate.candidate.id == id)
                .map(|candidate| candidate.total_count)
        };
        assert_eq!(count_of("normal"), Some(1));
        assert_eq!(count_of("disabled").unwrap_or(0), 0);
    }
}
