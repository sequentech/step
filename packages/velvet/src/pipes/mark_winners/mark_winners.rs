// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use serde_json::Value;
use std::fs;
use std::path::PathBuf;

use sequent_core::ballot::Candidate;
use sequent_core::util::path::list_subfolders;
use serde::Serialize;
use tracing::{event, instrument, Level};

use crate::pipes::do_tally::{list_tally_sheet_subfolders, tie_break, OUTPUT_BREAKDOWNS_FOLDER};
use crate::pipes::error::{Error, Result};
use crate::pipes::{
    do_tally::{
        ContestResult, OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER,
        OUTPUT_CONTEST_RESULT_FILE,
    },
    pipe_inputs::PipeInputs,
    pipe_name::PipeNameOutputDir,
    Pipe,
};
use crate::utils::parse_file;

pub const OUTPUT_WINNERS: &str = "winners.json";

pub struct MarkWinners {
    pub pipe_inputs: PipeInputs,
}

impl MarkWinners {
    #[instrument(skip_all, name = "MarkWinners::new")]
    pub fn new(pipe_inputs: PipeInputs) -> Self {
        Self { pipe_inputs }
    }

    #[instrument(skip_all)]
    pub fn get_winners(contest_result: &ContestResult) -> Vec<WinnerResult> {
        if contest_result.contest.is_acclaimed() {
            // There are no vote totals to sort. Preserve the configured
            // candidate order so positions 1..N are deterministic and match
            // the ballot/results ordering rather than alphabetical tie logic.
            return contest_result
                .candidate_result
                .iter()
                .filter(|result| result.candidate.is_acclamation_eligible())
                .enumerate()
                .map(|(index, result)| WinnerResult {
                    candidate: result.candidate.clone(),
                    total_count: 0,
                    winning_position: index + 1,
                })
                .collect();
        }

        // Instant runoff: the winner is the one the rounds elected, a seat
        // the lot decided included; nobody while the tie waits for an
        // external procedure. The last round's counts do not decide it.
        if tie_break::has_runoff(contest_result) {
            return Self::runoff_winners(contest_result);
        }

        // Counts: the most votes win; a tie for the last seats is settled as
        // do-tally recorded it (`tie_break.rs`).
        tie_break::elected_by_count(contest_result)
            .iter()
            .filter_map(|id| {
                contest_result
                    .candidate_result
                    .iter()
                    .find(|result| result.candidate.id == *id)
            })
            .enumerate()
            .map(|(index, w)| WinnerResult {
                candidate: w.candidate.clone(),
                total_count: w.total_count,
                winning_position: index + 1,
            })
            .collect()
    }

    /// The winner of the last instant-runoff round of `contest_result`, if
    /// the rounds elected one.
    fn runoff_winners(contest_result: &ContestResult) -> Vec<WinnerResult> {
        let Some(process_results) = &contest_result.process_results else {
            return vec![];
        };
        if process_results
            .get("pending_tie_resolution")
            .is_some_and(|pending| !pending.is_null())
        {
            return vec![];
        }
        let Some(winner_id) = process_results
            .get("rounds")
            .and_then(Value::as_array)
            .and_then(|rounds| rounds.last())
            .and_then(|round| round.get("winner"))
            .and_then(|winner| winner.get("id"))
            .and_then(Value::as_str)
        else {
            return vec![];
        };
        let found = contest_result
            .candidate_result
            .iter()
            .find(|result| result.candidate.id == winner_id)
            .map(|result| (result.candidate.clone(), result.total_count))
            .or_else(|| {
                contest_result
                    .contest
                    .candidates
                    .iter()
                    .find(|candidate| candidate.id == winner_id)
                    .map(|candidate| (candidate.clone(), 0))
            });
        found
            .filter(|(candidate, _)| {
                !candidate.is_explicit_blank()
                    && !candidate.is_explicit_invalid()
                    && !candidate.is_disabled()
            })
            .map(|(candidate, total_count)| WinnerResult {
                candidate,
                total_count,
                winning_position: 1,
            })
            .into_iter()
            .collect()
    }

    #[instrument(err, skip_all)]
    pub fn create_breakdown_winners(
        base_input_path: &PathBuf,
        base_output_path: &PathBuf,
    ) -> Result<()> {
        let base_input_breakdown_path = base_input_path.join(OUTPUT_BREAKDOWNS_FOLDER);
        let base_output_breakdown_path = base_output_path.join(OUTPUT_BREAKDOWNS_FOLDER);
        let subfolders = list_subfolders(&base_input_breakdown_path);
        for subfolder in subfolders {
            let contest_results_file_path = subfolder.join(OUTPUT_CONTEST_RESULT_FILE);
            let contest_results_file = fs::File::open(&contest_results_file_path)
                .map_err(|e| Error::FileAccess(contest_results_file_path.clone(), e))?;
            let contest_result: ContestResult = parse_file(contest_results_file)?;

            let winners = MarkWinners::get_winners(&contest_result);

            let subfolder_name = subfolder.file_name().unwrap();
            let output_subfolder = base_output_breakdown_path.join(subfolder_name);
            fs::create_dir_all(&output_subfolder)?;
            let winners_file_path = output_subfolder.join(OUTPUT_WINNERS);
            let winners_file = fs::File::create(winners_file_path)?;
            serde_json::to_writer(winners_file, &winners)?;
        }
        Ok(())
    }
}

impl Pipe for MarkWinners {
    #[instrument(err, skip_all, name = "MarkWinners::new")]
    fn exec(&self) -> Result<()> {
        let input_dir = self
            .pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::DoTally.as_ref());
        let output_dir = self
            .pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::MarkWinners.as_ref());

        for election_input in &self.pipe_inputs.election_list {
            for contest_input in &election_input.contest_list {
                for area_input in &contest_input.area_list {
                    let base_input_path = PipeInputs::build_path(
                        &input_dir,
                        &contest_input.election_id,
                        Some(&contest_input.id),
                        Some(&area_input.id),
                    );

                    let base_output_path = PipeInputs::build_path(
                        &output_dir,
                        &contest_input.election_id,
                        Some(&contest_input.id),
                        Some(&area_input.id),
                    );
                    // do aggregate winners
                    let base_input_aggregate_path =
                        base_input_path.join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
                    if base_input_aggregate_path.exists() && base_input_aggregate_path.is_dir() {
                        let contest_result_file =
                            base_input_aggregate_path.join(OUTPUT_CONTEST_RESULT_FILE);

                        let contest_results_file = fs::File::open(&contest_result_file)
                            .map_err(|e| Error::FileAccess(contest_result_file.clone(), e))?;
                        let contest_result: ContestResult = parse_file(contest_results_file)?;

                        let winners = MarkWinners::get_winners(&contest_result);

                        let aggregate_output_path = base_output_path
                            .join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);

                        fs::create_dir_all(&aggregate_output_path)?;
                        let winners_file_path = aggregate_output_path.join(OUTPUT_WINNERS);
                        let winners_file = fs::File::create(winners_file_path)?;

                        serde_json::to_writer(winners_file, &winners)?;
                    }

                    // do tally sheet winners
                    let tally_sheet_folders = list_tally_sheet_subfolders(&base_input_path);
                    for tally_sheet_folder in tally_sheet_folders {
                        let contest_result_file =
                            tally_sheet_folder.join(OUTPUT_CONTEST_RESULT_FILE);

                        let contest_results_file = fs::File::open(&contest_result_file)
                            .map_err(|e| Error::FileAccess(contest_result_file.clone(), e))?;
                        let contest_result: ContestResult = parse_file(contest_results_file)?;

                        let winners = MarkWinners::get_winners(&contest_result);

                        let Some(tally_sheet_id) =
                            PipeInputs::get_tally_sheet_id_from_path(&tally_sheet_folder)
                        else {
                            return Err(Error::UnexpectedError(
                                "Can't read tally sheet id from path".into(),
                            ));
                        };
                        let tally_sheet_folder =
                            PipeInputs::build_tally_sheet_path(&base_output_path, &tally_sheet_id);
                        fs::create_dir_all(&tally_sheet_folder)?;

                        let winners_file_path = tally_sheet_folder.join(OUTPUT_WINNERS);
                        let winners_file = fs::File::create(winners_file_path)?;

                        serde_json::to_writer(winners_file, &winners)?;
                    }

                    // do area winners

                    let contest_result_file = base_input_path.join(OUTPUT_CONTEST_RESULT_FILE);

                    let contest_results_file = fs::File::open(&contest_result_file)
                        .map_err(|e| Error::FileAccess(contest_result_file.clone(), e))?;
                    let contest_result: ContestResult = parse_file(contest_results_file)?;

                    let winners = MarkWinners::get_winners(&contest_result);

                    fs::create_dir_all(&base_output_path)?;
                    let winners_file_path = base_output_path.join(OUTPUT_WINNERS);
                    let winners_file = fs::File::create(winners_file_path)?;

                    serde_json::to_writer(winners_file, &winners)?;
                }

                let contest_result_path = PipeInputs::build_path(
                    &input_dir,
                    &contest_input.election_id,
                    Some(&contest_input.id),
                    None,
                );
                let contest_result_file = contest_result_path.join(OUTPUT_CONTEST_RESULT_FILE);

                let f = fs::File::open(&contest_result_file)
                    .map_err(|e| Error::FileAccess(contest_result_file.clone(), e))?;
                let contest_result: ContestResult = parse_file(f)?;

                let winner = MarkWinners::get_winners(&contest_result);

                let winner_folder = PipeInputs::build_path(
                    &output_dir,
                    &contest_input.election_id,
                    Some(&contest_input.id),
                    None,
                );

                fs::create_dir_all(&winner_folder)?;
                let winner_file_path = winner_folder.join(OUTPUT_WINNERS);
                let winner_file = fs::File::create(winner_file_path)?;

                serde_json::to_writer(winner_file, &winner)?;

                // do breakdown winners
                MarkWinners::create_breakdown_winners(&contest_result_path, &winner_folder)?;
            }
        }

        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct WinnerResult {
    pub candidate: Candidate,
    pub total_count: u64,
    pub winning_position: usize,
}

#[cfg(test)]
mod tests {
    use sequent_core::ballot::{CandidatePresentation, Contest};

    use super::*;
    use crate::pipes::do_tally::CandidateResult;

    fn candidate_result(
        id: &str,
        name: &str,
        configure: impl FnOnce(&mut CandidatePresentation),
    ) -> CandidateResult {
        let mut presentation = CandidatePresentation::new();
        configure(&mut presentation);
        CandidateResult {
            candidate: Candidate {
                id: id.to_string(),
                name: Some(name.to_string()),
                presentation: Some(presentation),
                ..Candidate::default()
            },
            percentage_votes: 0.0,
            total_count: 0,
        }
    }

    #[test]
    fn acclaimed_winners_preserve_configuration_order_and_exclude_placeholders() {
        let contest_result = ContestResult {
            contest: Contest {
                is_acclaimed: Some(true),
                winning_candidates_num: 1,
                ..Contest::default()
            },
            candidate_result: vec![
                candidate_result("configured-first", "Zulu", |_| {}),
                candidate_result("blank", "Blank", |p| p.is_explicit_blank = Some(true)),
                candidate_result("disabled", "Disabled", |p| p.is_disabled = Some(true)),
                candidate_result("write-in", "Write in", |p| p.is_write_in = Some(true)),
                candidate_result("configured-second", "Alpha", |_| {}),
            ],
            ..ContestResult::default()
        };

        let winners = MarkWinners::get_winners(&contest_result);

        assert_eq!(
            winners
                .iter()
                .map(|winner| winner.candidate.id.as_str())
                .collect::<Vec<_>>(),
            vec!["configured-first", "configured-second"]
        );
        assert_eq!(
            winners
                .iter()
                .map(|winner| winner.winning_position)
                .collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert!(winners.iter().all(|winner| winner.total_count == 0));
    }

    fn with_votes(mut result: CandidateResult, total_count: u64) -> CandidateResult {
        result.total_count = total_count;
        result
    }

    #[test]
    fn winners_exclude_disabled_candidates() {
        let contest_result = ContestResult {
            contest: Contest {
                winning_candidates_num: 2,
                ..Contest::default()
            },
            candidate_result: vec![
                with_votes(
                    candidate_result("disabled", "Disabled", |p| p.is_disabled = Some(true)),
                    30,
                ),
                with_votes(candidate_result("first", "First", |_| {}), 20),
                with_votes(candidate_result("second", "Second", |_| {}), 10),
            ],
            ..ContestResult::default()
        };

        let winners = MarkWinners::get_winners(&contest_result);

        assert_eq!(
            winners
                .iter()
                .map(|winner| (winner.candidate.id.as_str(), winner.winning_position))
                .collect::<Vec<_>>(),
            vec![("first", 1), ("second", 2)]
        );
    }

    #[test]
    fn winners_leave_seat_empty_rather_than_fill_it_with_disabled_candidate() {
        let contest_result = ContestResult {
            contest: Contest {
                winning_candidates_num: 2,
                ..Contest::default()
            },
            candidate_result: vec![
                with_votes(candidate_result("enabled", "Enabled", |_| {}), 5),
                with_votes(
                    candidate_result("disabled", "Disabled", |p| p.is_disabled = Some(true)),
                    0,
                ),
            ],
            ..ContestResult::default()
        };

        let winners = MarkWinners::get_winners(&contest_result);

        assert_eq!(
            winners
                .iter()
                .map(|winner| (winner.candidate.id.as_str(), winner.winning_position))
                .collect::<Vec<_>>(),
            vec![("enabled", 1)]
        );
    }
}
