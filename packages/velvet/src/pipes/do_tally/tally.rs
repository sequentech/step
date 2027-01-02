// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::counting_algorithm::Error as CntAlgError;
use super::counting_algorithm::{
    acclaimed::Acclaimed, instant_runoff::InstantRunoff, plurality_at_large::PluralityAtLarge,
    CountingAlgorithm,
};
use super::do_tally::checked_count_sum;
use super::error::{Error, Result};
use super::{BlankVotes, CandidateResult, ContestResult, ExtendedMetricsContest, InvalidVotes};
use crate::pipes::error::Error as PipesError;
use crate::pipes::pipe_name::PipeName;
use crate::utils::parse_file;
use sequent_core::ballot::{Contest, ContestPresentation, Weight};
use sequent_core::plaintext::DecodedVoteContest;
use sequent_core::types::{
    ceremonies::{CountingAlgType, ScopeOperation, TallyOperation},
    hasura::core::TallySheet,
    participation::{ParticipationChannel, VotesByChannel},
    tally_sheets::{TallySheetStatus, VotingChannel},
};
use serde_json::Value;
use std::cmp;
use std::collections::HashMap;
use std::{fs, path::PathBuf};
use strum_macros::{Display, EnumString};
use tracing::instrument;

pub struct Tally {
    pub id: CountingAlgType,
    pub scope_operation: ScopeOperation,
    pub contest: Contest,
    pub ballots: Vec<(DecodedVoteContest, Weight)>,
    pub census: u64,
    pub auditable_votes: u64,
    pub tally_sheet_results: Vec<ContestResult>,
    pub tally_results: Vec<ContestResult>,
}

impl Tally {
    #[instrument(err, skip(contest, tally_results), name = "Tally::new")]
    pub fn new(
        contest: &Contest,
        scope_operation: ScopeOperation,
        ballots_files: Vec<(PathBuf, Weight)>,
        census: u64,
        auditable_votes: u64,
        tally_sheet_results: Vec<ContestResult>,
        tally_results: Vec<ContestResult>,
    ) -> Result<Self> {
        let contest = contest.clone();
        let ballots_with_weights: Vec<(DecodedVoteContest, Weight)> =
            Self::get_ballots(ballots_files)?;
        let id = Self::get_tally_type(&contest)?;

        Ok(Self {
            id,
            scope_operation,
            contest,
            ballots: ballots_with_weights,
            census,
            auditable_votes,
            tally_sheet_results,
            tally_results,
        })
    }

    #[instrument(err, skip_all)]
    fn get_tally_type(contest: &Contest) -> Result<CountingAlgType> {
        contest
            .counting_algorithm
            .ok_or_else(|| Box::new(Error::TallyTypeNotFound) as Box<dyn std::error::Error>)
    }

    #[instrument(err, skip_all)]
    fn get_ballots(files: Vec<(PathBuf, Weight)>) -> Result<Vec<(DecodedVoteContest, Weight)>> {
        let mut res = vec![];

        for (f, weight) in files {
            let f = fs::File::open(&f).map_err(|e| PipesError::FileAccess(f, e))?;
            let votes: Vec<DecodedVoteContest> = parse_file(f)?;
            let votes_with_weight: Vec<(DecodedVoteContest, Weight)> =
                votes.into_iter().map(|v| (v, weight)).collect();
            res.push(votes_with_weight);
        }

        Ok(res
            .into_iter()
            .flatten()
            .collect::<Vec<(DecodedVoteContest, Weight)>>())
    }

    #[instrument(skip_all)]
    pub fn aggregate_results(&self) -> Result<ContestResult, CntAlgError> {
        if self.tally_results.is_empty() {
            return Err(CntAlgError::EmptyTallyResults);
        }
        let mut contest_result = ContestResult::default();
        contest_result.contest = self.contest.clone();
        self.tally_results
            .iter()
            .try_fold(contest_result, |acc, x| acc.aggregate(x, true))
            .map_err(|error| CntAlgError::UnexpectedError(error.to_string()))
    }

    #[instrument(err, skip_all)]
    pub fn create_candidate_results(
        &self,
        vote_count: HashMap<String, u64>,
        blank_votes: BlankVotes,
        count_invalid_votes: InvalidVotes,
        extended_metrics: ExtendedMetricsContest,
        count_valid: u64,
        count_invalid: u64,
        percentage_votes_denominator: u64,
    ) -> Result<Vec<CandidateResult>, CntAlgError> {
        let contest = &self.contest;

        // Create candidate results map from vote_count
        let candidate_results_map: HashMap<String, CandidateResult> = vote_count
            .into_iter()
            .map(|(id, total_count)| {
                let candidate = self
                    .contest
                    .candidates
                    .iter()
                    .find(|c| c.id == id)
                    .cloned()
                    .ok_or(CntAlgError::CandidateNotFound(id))?;

                let is_explicit_blank = candidate.is_explicit_blank();
                let is_explicit_invalid = candidate.is_explicit_invalid();

                if is_explicit_blank {
                    let percentage_votes = (blank_votes.explicit as f64
                        / cmp::max(1, extended_metrics.total_ballots) as f64)
                        * 100.0;

                    Ok(CandidateResult {
                        candidate,
                        percentage_votes: percentage_votes.clamp(0.0, 100.0),
                        total_count: blank_votes.explicit,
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
                        / cmp::max(1, percentage_votes_denominator) as f64)
                        * 100.0;

                    Ok(CandidateResult {
                        candidate,
                        percentage_votes: percentage_votes.clamp(0.0, 100.0),
                        total_count,
                    })
                }
            })
            .collect::<Result<Vec<CandidateResult>, CntAlgError>>()?
            .into_iter()
            .map(|cand| (cand.candidate.id.clone(), cand))
            .collect();

        // Create result vector from all candidates in contest
        let candidate_result: Vec<CandidateResult> = contest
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
                        let percentage_votes = (blank_votes.explicit as f64
                            / cmp::max(1, extended_metrics.total_ballots) as f64)
                            * 100.0;

                        Ok(CandidateResult {
                            candidate: candidate.clone(),
                            percentage_votes: percentage_votes.clamp(0.0, 100.0),
                            total_count: blank_votes.explicit,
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
            .collect::<Result<Vec<CandidateResult>, CntAlgError>>()?;
        Ok(candidate_result)
    }

    #[instrument(err, skip_all)]
    pub fn create_contest_result(
        &self,
        process_results: Option<Value>,
        candidate_result: Vec<CandidateResult>,
        blank_votes: BlankVotes,
        count_invalid_votes: InvalidVotes,
        extended_metrics: ExtendedMetricsContest,
        count_valid: u64,
        count_invalid: u64,
        percentage_votes_denominator: u64,
    ) -> Result<ContestResult, CntAlgError> {
        let contest = &self.contest;
        let count_blank = blank_votes.total();

        // Calculate percentages
        let total_votes = count_valid + count_invalid;
        let total_votes_base = cmp::max(1, total_votes) as f64;

        let census_base = cmp::max(1, self.census) as f64;
        let percentage_auditable_votes = (self.auditable_votes as f64) * 100.0 / census_base;
        let percentage_total_votes = (total_votes as f64) * 100.0 / census_base;
        let percentage_total_valid_votes = (count_valid as f64 * 100.0) / total_votes_base;
        let percentage_total_invalid_votes = (count_invalid as f64 * 100.0) / total_votes_base;
        let percentage_total_blank_votes = (count_blank as f64 * 100.0) / total_votes_base;
        let percentage_blank_votes_explicit =
            (blank_votes.explicit as f64 * 100.0) / total_votes_base;
        let percentage_blank_votes_implicit =
            (blank_votes.implicit as f64 * 100.0) / total_votes_base;
        let percentage_invalid_votes_explicit =
            (count_invalid_votes.explicit as f64 * 100.0) / total_votes_base;
        let percentage_invalid_votes_implicit =
            (count_invalid_votes.implicit as f64 * 100.0) / total_votes_base;

        // Create ContestResult
        let contest_result = ContestResult {
            contest: self.contest.clone(),
            census: self.census,
            percentage_census: 100.0,
            auditable_votes: self.auditable_votes,
            percentage_auditable_votes: percentage_auditable_votes.clamp(0.0, 100.0),
            total_votes: total_votes,
            percentage_total_votes: percentage_total_votes.clamp(0.0, 100.0),
            total_valid_votes: count_valid,
            percentage_total_valid_votes: percentage_total_valid_votes.clamp(0.0, 100.0),
            total_invalid_votes: count_invalid,
            percentage_total_invalid_votes: percentage_total_invalid_votes.clamp(0.0, 100.0),
            total_blank_votes: count_blank,
            percentage_total_blank_votes: percentage_total_blank_votes.clamp(0.0, 100.0),
            blank_votes,
            percentage_blank_votes_explicit: percentage_blank_votes_explicit.clamp(0.0, 100.0),
            percentage_blank_votes_implicit: percentage_blank_votes_implicit.clamp(0.0, 100.0),
            percentage_invalid_votes_explicit: percentage_invalid_votes_explicit.clamp(0.0, 100.0),
            percentage_invalid_votes_implicit: percentage_invalid_votes_implicit.clamp(0.0, 100.0),
            invalid_votes: count_invalid_votes,
            candidate_result,
            extended_metrics: Some(extended_metrics),
            process_results,
        };
        Ok(contest_result)
    }
}

#[instrument(err, skip_all)]
pub fn process_tally_sheet(tally_sheet: &TallySheet, contest: &Contest) -> Result<ContestResult> {
    let Some(content) = tally_sheet.content.clone() else {
        return Err("missing tally sheet content".into());
    };
    let invalid_votes = content.invalid_votes.unwrap_or(Default::default());

    let count_invalid_votes = InvalidVotes::new(
        invalid_votes.explicit_invalid.unwrap_or(0),
        invalid_votes.implicit_invalid.unwrap_or(0),
    );
    let count_invalid = checked_count_sum(
        [count_invalid_votes.explicit, count_invalid_votes.implicit],
        "total_invalid",
    )?;
    let blank_votes = BlankVotes::new(0, content.total_blank_votes.unwrap_or(0));
    let count_blank = blank_votes.total();

    let candidate_results = content
        .candidate_results
        .values()
        .map(|candidate| -> Result<CandidateResult> {
            let Some(found_candidate) = contest
                .candidates
                .iter()
                .find(|c| candidate.candidate_id == c.id)
            else {
                return Err("can't find Candidate".into());
            };

            Ok(CandidateResult {
                candidate: found_candidate.clone(),
                percentage_votes: 0.0,
                total_count: candidate.total_votes.unwrap_or(0),
            })
        })
        .collect::<Result<Vec<CandidateResult>>>()?;

    // Every candidate count is added up again when the results aggregate.
    checked_count_sum(
        candidate_results
            .iter()
            .map(|candidate_result| candidate_result.total_count),
        "candidate votes",
    )?;
    // Explicit blank and invalid candidates are left out: their votes are
    // already in the blank and invalid counts.
    let candidate_marks = checked_count_sum(
        candidate_results
            .iter()
            .filter(|candidate_result| {
                !candidate_result.candidate.is_explicit_blank()
                    && !candidate_result.candidate.is_explicit_invalid()
            })
            .map(|candidate_result| candidate_result.total_count),
        "candidate marks",
    )?;
    // Without the sheet's valid-ballot total, take its ballot total minus the
    // invalid ballots. Marks count ballots only when a ballot holds one mark.
    let count_valid: u64 = match (content.total_valid_votes, content.total_votes) {
        (Some(total_valid_votes), _) => total_valid_votes,
        (None, Some(total_votes)) => {
            let valid_votes = total_votes.checked_sub(count_invalid).ok_or_else(|| {
                format!(
                    "tally sheet total_votes ({total_votes}) is smaller than its invalid votes ({count_invalid})"
                )
            })?;
            // Blank ballots are valid ballots.
            if valid_votes < count_blank {
                return Err(format!(
                    "tally sheet valid votes ({valid_votes}, total_votes minus invalid votes) are fewer than its blank votes ({count_blank})"
                )
                .into());
            }
            valid_votes
        }
        (None, None) if contest.max_marks_per_ballot() <= 1 => checked_count_sum([candidate_marks, count_blank], "total_valid_votes")?,
        // No marks and no blank votes: no valid ballots, whatever the mark limit.
        (None, None) if candidate_marks == 0 && count_blank == 0 => 0,
        (None, None) => {
            return Err(
                "tally sheet has no total_valid_votes or total_votes, and a ballot may mark several candidates in this contest"
                    .into(),
            )
        }
    };
    // The candidate percentage base, in the unit the electronic tally sums into total_weight:
    // marks for plurality, one per non-blank ballot for instant runoff.
    let total_weight: u64 = match contest.get_counting_algorithm() {
        CountingAlgType::PluralityAtLarge => candidate_marks,
        CountingAlgType::InstantRunoff => count_valid.saturating_sub(count_blank),
        _ => 0,
    };

    let total_votes = checked_count_sum([count_valid, count_invalid], "total_votes")?;
    let channel: VotingChannel = tally_sheet.channel.clone().into();
    let votes_by_channel =
        VotesByChannel::from([(ParticipationChannel::from(channel), total_votes)]);

    let contest_result = ContestResult {
        contest: contest.clone(),
        census: content.census.unwrap_or(0),
        percentage_census: 100.0,
        auditable_votes: 0,
        percentage_auditable_votes: 0.0,
        total_votes: total_votes,
        percentage_total_votes: 0.0,
        total_valid_votes: count_valid,
        percentage_total_valid_votes: 0.0,
        total_invalid_votes: count_invalid,
        percentage_total_invalid_votes: 0.0,
        total_blank_votes: count_blank,
        percentage_total_blank_votes: 0.0,
        blank_votes,
        percentage_blank_votes_explicit: 0.0,
        percentage_blank_votes_implicit: 0.0,
        percentage_invalid_votes_explicit: 0.0,
        percentage_invalid_votes_implicit: 0.0,
        invalid_votes: count_invalid_votes,
        candidate_result: candidate_results,
        extended_metrics: Some(ExtendedMetricsContest {
            votes_by_channel,
            total_blank_ballots: content.blank_ballots.unwrap_or(0),
            total_weight,
            ..Default::default()
        }),
        process_results: None,
    };
    Ok(contest_result.calculate_percentages())
}

#[instrument(err, skip_all)]
pub fn create_tally(
    contest: &Contest,
    scope_operation: ScopeOperation,
    ballots_files: Vec<(PathBuf, Weight)>, // (path, weight)
    census: u64,
    auditable_votes: u64,
    tally_sheet_results: Vec<ContestResult>,
    tally_results: Vec<ContestResult>,
) -> Result<Box<dyn CountingAlgorithm>> {
    // Acclamation is an outcome, not a counting algorithm. Select its
    // synthetic result before checking or opening any ballot path, and ignore
    // scope/aggregate inputs that cannot apply to a contest with no vote.
    if contest.is_acclaimed() {
        return Ok(Box::new(Acclaimed::new(contest)));
    }

    let ballots_files: Vec<(PathBuf, Weight)> = ballots_files
        .iter()
        .filter(|(f, _weight)| {
            let exist = f.exists();
            if !exist {
                println!(
                    "[{}] File not found: {} -- Not processed",
                    PipeName::DoTally.as_ref(),
                    f.display()
                )
            }
            exist
        })
        .map(|(p, weight)| (PathBuf::from(p.as_path()), weight.clone()))
        .collect();

    let tally = Tally::new(
        contest,
        scope_operation,
        ballots_files,
        census,
        auditable_votes,
        tally_sheet_results,
        tally_results,
    )?;

    tally
        .id
        .validate_tally_operation(&tally.scope_operation)
        .map_err(|err| {
            CntAlgError::InvalidTallyOperation(format!("Contest {}: {err}", contest.id))
        })?;

    match tally.id {
        CountingAlgType::PluralityAtLarge => Ok(Box::new(PluralityAtLarge::new(tally))),
        CountingAlgType::InstantRunoff => Ok(Box::new(InstantRunoff::new(tally))),
        _ => Err(Box::new(Error::TallyTypeNotImplemented(
            tally.id.to_string(),
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::ballot::Candidate;
    use sequent_core::types::tally_sheets::{
        AreaContestResults, CandidateResults, InvalidVotes as TallySheetInvalidVotes,
    };
    use std::collections::HashMap;
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn tally_sheet(candidate_votes: u64, blank_votes: u64) -> TallySheet {
        let mut candidate_results = HashMap::new();
        candidate_results.insert(
            "candidate".to_string(),
            CandidateResults {
                candidate_id: "candidate".to_string(),
                total_votes: Some(candidate_votes),
            },
        );

        TallySheet {
            id: "tally-sheet".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: "election".to_string(),
            contest_id: "contest".to_string(),
            area_id: "area".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            reviewed_at: None,
            reviewed_by_user_id: None,
            content: Some(AreaContestResults {
                area_id: "area".to_string(),
                contest_id: "contest".to_string(),
                total_votes: Some(candidate_votes + blank_votes + 1),
                total_valid_votes: Some(candidate_votes + blank_votes),
                invalid_votes: Some(TallySheetInvalidVotes {
                    total_invalid: Some(1),
                    implicit_invalid: Some(1),
                    explicit_invalid: Some(0),
                }),
                total_blank_votes: Some(blank_votes),
                blank_ballots: None,
                census: Some(candidate_votes + blank_votes + 1),
                candidate_results,
                annotations: None,
            }),
            channel: None,
            deleted_at: None,
            created_by_user_id: "user".to_string(),
            status: TallySheetStatus::APPROVED,
            version: 1,
            import_id: None,
        }
    }

    fn contest() -> Contest {
        Contest {
            id: "contest".to_string(),
            candidates: vec![Candidate {
                id: "candidate".to_string(),
                ..Candidate::default()
            }],
            ..Contest::default()
        }
    }

    fn multi_selection_contest() -> Contest {
        Contest {
            id: "contest".to_string(),
            max_votes: 2,
            counting_algorithm: Some(CountingAlgType::PluralityAtLarge),
            candidates: ["candidate-a", "candidate-b"]
                .into_iter()
                .map(|id| Candidate {
                    id: id.to_string(),
                    ..Candidate::default()
                })
                .collect(),
            ..Contest::default()
        }
    }

    fn acclaimed_contest() -> Contest {
        Contest {
            id: "acclaimed".to_string(),
            is_acclaimed: Some(true),
            counting_algorithm: Some(CountingAlgType::InstantRunoff),
            candidates: vec![Candidate {
                id: "candidate".to_string(),
                ..Candidate::default()
            }],
            ..Contest::default()
        }
    }

    fn multi_selection_tally_sheet() -> TallySheet {
        let candidate_results = HashMap::from([
            (
                "candidate-a".to_string(),
                CandidateResults {
                    candidate_id: "candidate-a".to_string(),
                    total_votes: Some(2),
                },
            ),
            (
                "candidate-b".to_string(),
                CandidateResults {
                    candidate_id: "candidate-b".to_string(),
                    total_votes: Some(1),
                },
            ),
        ]);

        let mut sheet = tally_sheet(0, 0);
        sheet.content = Some(AreaContestResults {
            area_id: "area".to_string(),
            contest_id: "contest".to_string(),
            total_votes: Some(2),
            total_valid_votes: Some(2),
            invalid_votes: Some(TallySheetInvalidVotes {
                total_invalid: Some(0),
                implicit_invalid: Some(0),
                explicit_invalid: Some(0),
            }),
            total_blank_votes: Some(0),
            blank_ballots: None,
            census: Some(2),
            candidate_results,
            annotations: None,
        });
        sheet
    }

    fn candidate_percentage(result: &ContestResult, candidate_id: &str) -> f64 {
        result
            .candidate_result
            .iter()
            .find(|candidate| candidate.candidate.id == candidate_id)
            .expect("candidate result should exist")
            .percentage_votes
    }

    fn assert_percentage(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-10,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn acclaimed_factory_does_not_read_or_aggregate_any_tally_input() {
        let mut invalid_ballots = NamedTempFile::new().expect("temporary ballot file");
        writeln!(invalid_ballots, "not valid json").expect("write invalid ballots");
        let input_result = ContestResult {
            census: 50,
            total_votes: 40,
            candidate_result: vec![CandidateResult {
                candidate: Candidate {
                    id: "candidate".to_string(),
                    ..Candidate::default()
                },
                percentage_votes: 100.0,
                total_count: 40,
            }],
            ..ContestResult::default()
        };

        for scope_operation in [
            ScopeOperation::Area(TallyOperation::SkipCandidateResults),
            ScopeOperation::Contest(TallyOperation::AggregateResults),
        ] {
            let result = create_tally(
                &acclaimed_contest(),
                scope_operation,
                vec![(invalid_ballots.path().to_path_buf(), Weight::default())],
                500,
                100,
                vec![input_result.clone()],
                vec![input_result.clone()],
            )
            .expect("acclaimed tally factory")
            .tally()
            .expect("synthetic result");

            assert_eq!(result.census, 0);
            assert_eq!(result.auditable_votes, 0);
            assert_eq!(result.total_votes, 0);
            assert_eq!(result.candidate_result.len(), 1);
            assert_eq!(result.candidate_result[0].total_count, 0);
            assert_eq!(result.process_results, None);
        }
    }

    fn instant_runoff_contest() -> Contest {
        Contest {
            counting_algorithm: Some(CountingAlgType::InstantRunoff),
            ..contest()
        }
    }

    fn create_contest_tally(
        contest: &Contest,
        operation: TallyOperation,
    ) -> Result<Box<dyn CountingAlgorithm>> {
        let area_result = ContestResult {
            contest: contest.clone(),
            ..ContestResult::default()
        };
        create_tally(
            contest,
            ScopeOperation::Contest(operation),
            vec![],
            0,
            0,
            vec![],
            vec![area_result],
        )
    }

    #[test]
    fn instant_runoff_rejects_aggregated_contest_results() {
        assert!(
            create_contest_tally(&instant_runoff_contest(), TallyOperation::AggregateResults)
                .is_err()
        );
    }

    #[test]
    fn contest_tally_rejects_skipping_candidate_results() {
        for contest in [instant_runoff_contest(), multi_selection_contest()] {
            assert!(
                create_contest_tally(&contest, TallyOperation::SkipCandidateResults).is_err(),
                "{:?} accepted skip-candidate-results at contest level",
                contest.counting_algorithm
            );
        }
    }

    #[test]
    fn contest_tally_accepts_supported_operations() {
        for (contest, operation) in [
            (instant_runoff_contest(), TallyOperation::ProcessBallotsAll),
            (multi_selection_contest(), TallyOperation::ProcessBallotsAll),
            (multi_selection_contest(), TallyOperation::AggregateResults),
        ] {
            let result = create_contest_tally(&contest, operation)
                .expect("supported contest operation")
                .tally();
            assert!(
                result.is_ok(),
                "{:?} rejected {operation} at contest level",
                contest.counting_algorithm
            );
        }
    }

    #[test]
    fn process_tally_sheet_without_valid_votes_counts_explicit_blank_votes_once() {
        let mut contest = multi_selection_contest();
        contest.max_votes = 1;
        contest.candidates[1].presentation = Some(sequent_core::ballot::CandidatePresentation {
            is_explicit_blank: Some(true),
            ..Default::default()
        });
        // 2 marks for candidate-a and 1 explicit blank vote, also counted as blank.
        let mut sheet = multi_selection_tally_sheet();
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = None;
            content.total_votes = None;
            content.total_blank_votes = Some(1);
        }

        let result = process_tally_sheet(&sheet, &contest).expect("the sheet should be processed");

        assert_eq!(result.total_valid_votes, 3);
    }

    #[test]
    fn process_tally_sheet_counts_blank_votes_as_valid() {
        let result = process_tally_sheet(&tally_sheet(4, 2), &contest())
            .expect("tally sheet should process");

        assert_eq!(result.total_valid_votes, 6);
        assert_eq!(result.total_blank_votes, 2);
        assert_eq!(result.total_invalid_votes, 1);
        assert_eq!(result.candidate_result[0].total_count, 4);
        assert_eq!(result.candidate_result[0].percentage_votes, 100.0);
        assert_eq!(
            result.extended_metrics.as_ref().and_then(|metrics| {
                metrics
                    .votes_by_channel
                    .get(&ParticipationChannel::from(VotingChannel::PAPER))
            }),
            Some(&7)
        );
    }

    #[test]
    fn process_tally_sheet_reads_blank_ballots_into_extended_metrics() {
        let mut sheet = tally_sheet(4, 2);
        sheet.content.as_mut().unwrap().blank_ballots = Some(3);

        let result = process_tally_sheet(&sheet, &contest()).expect("tally sheet should process");

        assert_eq!(
            result
                .extended_metrics
                .as_ref()
                .map(|metrics| metrics.total_blank_ballots),
            Some(3)
        );
    }

    #[test]
    fn process_tally_sheet_uses_total_marks_for_multi_selection_percentages() {
        let result =
            process_tally_sheet(&multi_selection_tally_sheet(), &multi_selection_contest())
                .expect("tally sheet should process");

        assert_percentage(candidate_percentage(&result, "candidate-a"), 200.0 / 3.0);
        assert_percentage(candidate_percentage(&result, "candidate-b"), 100.0 / 3.0);
        assert_eq!(
            result
                .extended_metrics
                .expect("extended metrics should exist")
                .total_weight,
            3
        );
    }

    #[test]
    fn process_tally_sheet_defaults_blank_ballots_to_zero_when_unavailable() {
        // blank_ballots: None means "unavailable", not "zero" -- but a
        // single sheet's contribution to the aggregate must still be a
        // plain count, matching every other ExtendedMetricsContest field.
        let result = process_tally_sheet(&tally_sheet(4, 2), &contest())
            .expect("tally sheet should process");

        assert_eq!(
            result
                .extended_metrics
                .as_ref()
                .map(|metrics| metrics.total_blank_ballots),
            Some(0)
        );
    }

    #[test]
    fn process_tally_sheet_weighs_instant_runoff_by_non_blank_ballots() {
        let mut contest = contest();
        contest.counting_algorithm = Some(CountingAlgType::InstantRunoff);

        let result =
            process_tally_sheet(&tally_sheet(4, 2), &contest).expect("tally sheet should process");

        // 6 valid ballots, 2 of them blank, so the same base as electronic ballots at weight 1.
        assert_eq!(
            result
                .extended_metrics
                .expect("extended metrics should exist")
                .total_weight,
            4
        );
    }

    #[test]
    fn aggregate_includes_tally_sheet_marks_in_multi_selection_percentages() {
        let contest = multi_selection_contest();
        let tally_sheet_result = process_tally_sheet(&multi_selection_tally_sheet(), &contest)
            .expect("tally sheet should process");
        let electronic_result = ContestResult {
            contest: contest.clone(),
            total_votes: 1,
            total_valid_votes: 1,
            candidate_result: contest
                .candidates
                .iter()
                .map(|candidate| CandidateResult {
                    candidate: candidate.clone(),
                    percentage_votes: 50.0,
                    total_count: 1,
                })
                .collect(),
            extended_metrics: Some(ExtendedMetricsContest {
                total_ballots: 1,
                total_weight: 2,
                ..ExtendedMetricsContest::default()
            }),
            ..ContestResult::default()
        };

        let result = electronic_result
            .aggregate(&tally_sheet_result, false)
            .expect("counts fit");

        assert_percentage(candidate_percentage(&result, "candidate-a"), 60.0);
        assert_percentage(candidate_percentage(&result, "candidate-b"), 40.0);
    }

    fn candidate_count_result(contest: &Contest, total_count: u64) -> ContestResult {
        ContestResult {
            contest: contest.clone(),
            candidate_result: contest
                .candidates
                .iter()
                .map(|candidate| CandidateResult {
                    candidate: candidate.clone(),
                    percentage_votes: 0.0,
                    total_count,
                })
                .collect(),
            ..ContestResult::default()
        }
    }

    #[test]
    fn aggregate_rejects_candidate_counts_beyond_the_counter_range() {
        let contest = contest();
        let electronic_result = candidate_count_result(&contest, 500);
        let tally_sheet_result = candidate_count_result(&contest, u64::MAX - 99);

        assert!(electronic_result
            .aggregate(&tally_sheet_result, false)
            .is_err());
    }

    #[test]
    fn process_tally_sheet_without_any_total_counts_one_mark_per_ballot() {
        let mut sheet = tally_sheet(4, 2);
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = None;
            content.total_votes = None;
        }

        let result =
            process_tally_sheet(&sheet, &contest()).expect("the sheet should be processed");

        assert_eq!(result.total_valid_votes, 6);
    }

    #[test]
    fn process_tally_sheet_without_valid_votes_takes_the_ballot_total_minus_invalid_votes() {
        // Two ballots and three marks: one ballot marked both candidates.
        let mut sheet = multi_selection_tally_sheet();
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = None;
        }

        let result = process_tally_sheet(&sheet, &multi_selection_contest())
            .expect("the sheet should be processed");

        assert_eq!(result.total_valid_votes, 2);
        assert_eq!(result.total_votes, 2);
    }

    #[test]
    fn process_tally_sheet_without_any_total_rejects_a_multi_selection_sheet() {
        // Marks do not count ballots when a ballot may hold several.
        let mut sheet = multi_selection_tally_sheet();
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = None;
            content.total_votes = None;
        }

        assert!(process_tally_sheet(&sheet, &multi_selection_contest()).is_err());
    }

    #[test]
    fn process_tally_sheet_without_any_total_counts_an_empty_multi_selection_sheet() {
        // No marks and no blank votes mean no valid ballots, even when a
        // ballot may hold several marks.
        let mut sheet = multi_selection_tally_sheet();
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = None;
            content.total_votes = None;
            for candidate_result in content.candidate_results.values_mut() {
                candidate_result.total_votes = Some(0);
            }
        }

        let result = process_tally_sheet(&sheet, &multi_selection_contest())
            .expect("the sheet should be processed");

        assert_eq!(result.total_valid_votes, 0);
        assert_eq!(result.total_votes, 0);
    }

    #[test]
    fn process_tally_sheet_rejects_fewer_valid_than_blank_votes() {
        // 2 ballots, 1 invalid: the one valid ballot cannot hold 2 blank votes.
        let mut sheet = tally_sheet(4, 2);
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = None;
            content.total_votes = Some(2);
        }

        assert!(process_tally_sheet(&sheet, &contest()).is_err());
    }

    #[test]
    fn process_tally_sheet_rejects_fewer_votes_than_invalid_votes() {
        let mut sheet = tally_sheet(4, 2);
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = None;
            content.total_votes = Some(0);
        }

        assert!(process_tally_sheet(&sheet, &contest()).is_err());
    }

    #[test]
    fn process_tally_sheet_rejects_derived_valid_votes_beyond_the_counter_range() {
        // Without either total, candidate + blank votes would saturate.
        // No invalid votes, so the later total-votes sum could not catch it.
        let mut sheet = tally_sheet(4, 1);
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = None;
            content.total_votes = None;
            content.invalid_votes = None;
            for candidate in content.candidate_results.values_mut() {
                candidate.total_votes = Some(u64::MAX);
            }
        }

        assert!(process_tally_sheet(&sheet, &contest()).is_err());
    }

    #[test]
    fn process_tally_sheet_rejects_vote_totals_beyond_the_counter_range() {
        let mut sheet = tally_sheet(4, 2);
        if let Some(content) = sheet.content.as_mut() {
            content.total_valid_votes = Some(u64::MAX);
        }

        assert!(process_tally_sheet(&sheet, &contest()).is_err());
    }
}
