// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::tally;
use crate::pipes::{
    decode_ballots::OUTPUT_DECODED_BALLOTS_FILE,
    do_tally::counting_algorithm::utils::{get_contest_tally_operation, AreaBallotStyles},
    error::{Error, Result},
    pipe_inputs::{write_json, InputAreaConfig, JsonLayout, PipeInputs, PREFIX_TALLY_SHEET},
    pipe_name::PipeNameOutputDir,
    Pipe,
};

use crate::utils::HasId;
use rayon::prelude::*;
use sequent_core::ballot::{Contest, Weight};
use sequent_core::{
    ballot::{BallotStyle, Candidate},
    ballot_style,
    services::area_tree::{AreaTreeIndex, TreeNodeArea},
    sqlite::election_event,
    types::ceremonies::{CountingAlgType, ScopeOperation, TallyOperation},
    types::hasura::core::TallySheet,
    types::participation::VotesByChannel,
    types::tally_sheets::VotingChannel,
    util::path::{get_folder_name, list_subfolders},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp;
use std::ops::{Deref, DerefMut};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use tracing::{debug, event, info, instrument, Level, Value as TracingValue};
use uuid::Uuid;

#[cfg(test)]
#[path = "../../../tests/support/participation_boundaries.rs"]
mod boundary_tests;

pub const OUTPUT_CONTEST_RESULT_FILE: &str = "contest_result.json";
pub const OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER: &str = "aggregate";
pub const INPUT_TALLY_SHEET_FILE: &str = "tally-sheet.json";
pub const OUTPUT_BREAKDOWNS_FOLDER: &str = "breakdowns";

pub struct DoTally {
    pub pipe_inputs: PipeInputs,
}

impl DoTally {
    #[instrument(skip_all, name = "DoTally::new")]
    pub fn new(pipe_inputs: PipeInputs) -> Self {
        Self { pipe_inputs }
    }
}

#[instrument]
pub fn list_tally_sheet_subfolders(path: &Path) -> Vec<PathBuf> {
    let subfolders = list_subfolders(&path);
    let tally_sheet_folders: Vec<PathBuf> = subfolders
        .into_iter()
        .filter(|path| {
            let Some(folder_name) = get_folder_name(path) else {
                return false;
            };
            folder_name.starts_with(PREFIX_TALLY_SHEET)
        })
        .collect();
    tally_sheet_folders
}

fn load_tally_sheet_results(
    tally_sheets_dir: &Path,
    contest: &Contest,
) -> Result<Vec<(ContestResult, TallySheet)>> {
    if !tally_sheets_dir.is_dir() {
        return Ok(vec![]);
    }

    let tally_sheet_folders = list_tally_sheet_subfolders(tally_sheets_dir);
    if contest.is_acclaimed() && !tally_sheet_folders.is_empty() {
        return Err(Error::UnexpectedError(format!(
            "Acclaimed contest {} cannot have tally sheets",
            contest.id
        )));
    }

    tally_sheet_folders
        .into_iter()
        .map(|tally_sheet_folder| {
            let tally_sheet_file_path = tally_sheet_folder.join(INPUT_TALLY_SHEET_FILE);
            let tally_sheet_str = fs::read_to_string(&tally_sheet_file_path)
                .map_err(|error| Error::FileAccess(tally_sheet_file_path, error))?;
            let tally_sheet: TallySheet = serde_json::from_str(&tally_sheet_str)?;
            let contest_result = tally::process_tally_sheet(&tally_sheet, contest)
                .map_err(|error| Error::UnexpectedError(error.to_string()))?;
            validate_votes_by_channel(&contest_result)?;
            Ok((contest_result, tally_sheet))
        })
        .collect()
}

impl DoTally {
    #[instrument(err, skip_all)]
    fn save_tally_sheets_breakdown(
        &self,
        tally_sheet_results: &Vec<(ContestResult, TallySheet)>,
        base_file_path: &PathBuf,
    ) -> Result<()> {
        let base_breakdown_path = base_file_path.join(OUTPUT_BREAKDOWNS_FOLDER);
        let mut breakdown_map: HashMap<VotingChannel, ContestResult> = HashMap::new();

        for (contest_result, tally_sheet) in tally_sheet_results {
            let channel: VotingChannel = tally_sheet.channel.clone().into();

            if let Some(current_result) = breakdown_map.get_mut(&channel) {
                *current_result = current_result
                    .aggregate_checked_channels(contest_result, true)
                    .map_err(|error| Error::UnexpectedError(error.to_string()))?;
            } else {
                breakdown_map.insert(channel, contest_result.clone());
            }
        }

        for (channel, contest_result) in breakdown_map {
            let breakdown_folder_path = base_breakdown_path.join(&channel.to_string());
            fs::create_dir_all(&breakdown_folder_path)?;
            let breakdown_file_path = breakdown_folder_path.join(OUTPUT_CONTEST_RESULT_FILE);
            debug!("breakdown_file_path: {}", breakdown_file_path.display());
            let contest_result_file = fs::File::create(&breakdown_file_path)?;
            write_json(contest_result_file, &contest_result, JsonLayout::Compact)?;
        }

        Ok(())
    }
}

fn participation_total(result: &ContestResult) -> Result<u64> {
    let declined = result
        .extended_metrics
        .as_ref()
        .map(|metrics| metrics.total_declined_to_vote)
        .unwrap_or_default();

    result
        .total_votes
        .checked_add(result.auditable_votes)
        .and_then(|total| total.checked_add(declined))
        .ok_or_else(|| Error::UnexpectedError("Participation total overflow".to_string()))
}

/// Adds ballot counts without wrapping; a total beyond u64 fails the tally.
pub(crate) fn checked_count_sum(
    counts: impl IntoIterator<Item = u64>,
    counter: &str,
) -> Result<u64> {
    counts
        .into_iter()
        .try_fold(0u64, u64::checked_add)
        .ok_or_else(|| Error::UnexpectedError(format!("Tally count overflow for {counter}")))
}

fn merge_votes_by_channel(aggregate: &mut VotesByChannel, counts: &VotesByChannel) -> Result<()> {
    for (channel, count) in counts {
        let current = aggregate.entry(channel.clone()).or_default();
        *current = current.checked_add(*count).ok_or_else(|| {
            Error::UnexpectedError(format!("Voting channel count overflow for {channel}"))
        })?;
    }
    Ok(())
}

fn merge_result_votes_by_channel(
    aggregate: &mut VotesByChannel,
    result: &ContestResult,
) -> Result<()> {
    if let Some(metrics) = &result.extended_metrics {
        merge_votes_by_channel(aggregate, &metrics.votes_by_channel)?;
    }
    Ok(())
}

fn aggregate_area_votes_by_channel<'a>(
    area_ids: impl IntoIterator<Item = &'a str>,
    votes_by_channel_map: &HashMap<String, Option<VotesByChannel>>,
) -> Result<(VotesByChannel, bool)> {
    let mut aggregate = VotesByChannel::new();
    let mut all_inputs_present = true;

    for area_id in area_ids {
        // The area tree contains every area in the election, including areas
        // whose ballot style does not contain this contest. Those areas are
        // not inputs for this aggregate and must not make it look incomplete.
        let Some(counts) = votes_by_channel_map.get(area_id) else {
            continue;
        };

        match counts {
            Some(counts) => merge_votes_by_channel(&mut aggregate, counts)?,
            None => all_inputs_present = false,
        }
    }

    Ok((aggregate, all_inputs_present))
}

fn set_votes_by_channel(result: &mut ContestResult, counts: VotesByChannel) {
    // Participation belongs to votes. An acclaimed result is canonical and
    // must not inherit the surrounding election's channel counts.
    if result.contest.is_acclaimed() {
        return;
    }
    result
        .extended_metrics
        .get_or_insert_with(ExtendedMetricsContest::default)
        .votes_by_channel = counts;
}

fn validate_votes_by_channel(result: &ContestResult) -> Result<()> {
    let has_counts = result
        .extended_metrics
        .as_ref()
        .is_some_and(|metrics| !metrics.votes_by_channel.is_empty());
    if !has_counts {
        return Ok(());
    }

    validate_complete_votes_by_channel(result)
}

fn validate_complete_votes_by_channel(result: &ContestResult) -> Result<()> {
    let channel_total = result
        .extended_metrics
        .as_ref()
        .map(|metrics| metrics.votes_by_channel.values())
        .into_iter()
        .flatten()
        .try_fold(0u64, |total, count| {
            total
                .checked_add(*count)
                .ok_or_else(|| Error::UnexpectedError("Voting channel total overflow".to_string()))
        })?;
    let participation_total = participation_total(result)?;

    if channel_total != participation_total {
        return Err(Error::UnexpectedError(format!(
            "Voting channel total {channel_total} does not match participation total {participation_total} for contest {}",
            result.contest.id
        )));
    }

    Ok(())
}

fn has_complete_votes_by_channel(result: &ContestResult) -> Result<bool> {
    validate_votes_by_channel(result)?;
    let has_counts = result
        .extended_metrics
        .as_ref()
        .is_some_and(|metrics| !metrics.votes_by_channel.is_empty());
    Ok(participation_total(result)? == 0 || has_counts)
}

impl Pipe for DoTally {
    #[instrument(err, skip_all, name = "DoTally::exec")]
    fn exec(&self) -> Result<()> {
        let input_dir_base = self
            .pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::DecodeBallots.as_ref());
        let output_dir_base = self
            .pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::DoTally.as_ref());
        let tally_sheets_dir_base = self.pipe_inputs.root_path_tally_sheets.clone();

        for election_input in &self.pipe_inputs.election_list {
            if election_input.contest_list.is_empty() {
                continue;
            }
            // Built once per election and shared by every contest: the area
            // tree and ballot style lookups run for each area-contest and
            // for each descendant of a parent area.
            let areas_tree =
                AreaTreeIndex::from_areas(election_input.areas.clone()).map_err(|err| {
                    Error::UnexpectedError(format!(
                        "Error building area tree for election {}: {:?}",
                        election_input.id, err
                    ))
                })?;
            let ballot_styles = AreaBallotStyles::new(&election_input.ballot_styles);
            let area_contests: usize = election_input
                .contest_list
                .iter()
                .map(|contest_input| contest_input.area_list.len())
                .sum();
            info!(
                "Tallying election {}: {} contests, {} area-contests, {} areas",
                election_input.id,
                election_input.contest_list.len(),
                area_contests,
                areas_tree.len()
            );

            // Parallelize the processing of each contest
            election_input
                .contest_list
                .par_iter()
                .map(|contest_input| {
                    let input_dir = input_dir_base.clone();
                    let output_dir = output_dir_base.clone();
                    let tally_sheets_dir = tally_sheets_dir_base.clone();

                    // These are specific to the contest and need to be cloned for use in area processing.
                    let election_id_for_contest = contest_input.election_id.clone();
                    let contest_id_for_contest = contest_input.id.clone();
                    let contest_object = contest_input.contest.clone();
                    let contest_op = get_contest_tally_operation(&contest_object);

                    // --- Start of logic for a single contest ---
                    debug!(
                        "contest {}: {} areas",
                        contest_id_for_contest,
                        contest_input.area_list.len()
                    );

                    let census_map: HashMap<String, u64> = contest_input
                        .area_list
                        .iter()
                        .map(|area_input| (area_input.area.id.to_string(), area_input.census))
                        .collect();
                    let auditable_votes_map: HashMap<String, u64> = contest_input
                        .area_list
                        .iter()
                        .map(|area_input| {
                            (area_input.area.id.to_string(), area_input.auditable_votes)
                        })
                        .collect();
                    let votes_by_channel_map: HashMap<String, Option<VotesByChannel>> =
                        contest_input
                            .area_list
                            .iter()
                            .map(|area_input| {
                                (
                                    area_input.area.id.to_string(),
                                    area_input.area.votes_by_channel.clone(),
                                )
                            })
                            .collect();

                    // Whether an area of this contest has areas below it, which
                    // its aggregate adds up.
                    let has_parent_areas = contest_input.area_list.iter().any(|area_input| {
                        areas_tree
                            .subtree(&area_input.id.to_string())
                            .is_some_and(|subtree| subtree.len() > 1)
                    });

                    // Processes one area of this contest.
                    let process_area = |area_input: &InputAreaConfig| {
                        // Clone data needed per area task.
                        let area_id = area_input.id.clone();
                        let election_id = election_id_for_contest.clone();
                        let contest_id = contest_id_for_contest.clone();

                        let base_input_path = PipeInputs::build_path(
                            &input_dir,
                            &election_id,
                            Some(&contest_id),
                            Some(&area_id),
                        );

                        let base_output_path = PipeInputs::build_path(
                            &output_dir,
                            &election_id,
                            Some(&contest_id),
                            Some(&area_id),
                        );

                        // A parent area's aggregate is written once every area
                        // of the contest has been tallied.
                        if areas_tree.subtree(&area_input.id.to_string()).is_none() {
                            return Err(Error::UnexpectedError(format!(
                                "Error finding area {} in areas tree for contest {}",
                                area_input.id, contest_id
                            )));
                        }

                        let area_op = ballot_styles.tally_operation(
                            contest_object.get_counting_algorithm(),
                            &area_input.id,
                        );

                        let area_weight = ballot_styles.weight(&area_input.id);
                        let area_file = (
                            base_input_path.join(OUTPUT_DECODED_BALLOTS_FILE),
                            area_weight,
                        );

                        // Create area tally
                        let counting_algorithm_area = tally::create_tally(
                            &contest_object,
                            ScopeOperation::Area(area_op),
                            vec![area_file.clone()],
                            area_input.census,
                            area_input.auditable_votes,
                            vec![],
                            vec![],
                        )
                        .map_err(|e| Error::UnexpectedError(e.to_string()))?;
                        let mut area_tally_results = counting_algorithm_area
                            .tally()
                            .map_err(|e| Error::UnexpectedError(e.to_string()))?;

                        let has_channel_input = area_input.area.votes_by_channel.is_some();
                        if !area_tally_results.contest.is_acclaimed() {
                            let extended_metrics = area_tally_results
                                .extended_metrics
                                .get_or_insert_with(ExtendedMetricsContest::default);
                            extended_metrics.weight = area_weight;
                        }
                        set_votes_by_channel(
                            &mut area_tally_results,
                            area_input.area.votes_by_channel.clone().unwrap_or_default(),
                        );
                        let has_complete_electronic_channels = if has_channel_input {
                            validate_complete_votes_by_channel(&area_tally_results)?;
                            true
                        } else {
                            participation_total(&area_tally_results)? == 0
                        };

                        // Tally sheets tally for this area
                        let input_tally_sheets_dir_path = PipeInputs::build_path(
                            &tally_sheets_dir,
                            &election_id,
                            Some(&contest_id),
                            Some(&area_id),
                        );
                        let area_specific_tally_sheet_results = load_tally_sheet_results(
                            &input_tally_sheets_dir_path,
                            &contest_object,
                        )?;
                        for (contest_result_sheet, tally_sheet) in
                            &area_specific_tally_sheet_results
                        {
                            let output_tally_sheets_folder_path =
                                PipeInputs::build_tally_sheet_path(
                                    &base_output_path,
                                    &tally_sheet.id,
                                );
                            fs::create_dir_all(&output_tally_sheets_folder_path)?;
                            let output_tally_sheets_file_path =
                                output_tally_sheets_folder_path.join(OUTPUT_CONTEST_RESULT_FILE);
                            let contest_result_file_sheet =
                                fs::File::create(&output_tally_sheets_file_path)?;
                            write_json(
                                contest_result_file_sheet,
                                contest_result_sheet,
                                JsonLayout::Pretty,
                            )?;
                        }

                        let mut area_result_with_tally_sheets = area_specific_tally_sheet_results
                            .iter()
                            .try_fold(
                                area_tally_results.clone(),
                                |result, (tally_sheet_result, _)| {
                                    result.aggregate_checked_channels(tally_sheet_result, false)
                                },
                            )
                            .map_err(|error| Error::UnexpectedError(error.to_string()))?;
                        if !has_complete_electronic_channels {
                            set_votes_by_channel(
                                &mut area_result_with_tally_sheets,
                                VotesByChannel::new(),
                            );
                        }
                        validate_votes_by_channel(&area_result_with_tally_sheets)?;

                        fs::create_dir_all(&base_output_path)?;
                        let file_path_area = base_output_path.join(OUTPUT_CONTEST_RESULT_FILE);
                        let file_area = fs::File::create(file_path_area)?;
                        write_json(
                            file_area,
                            &area_result_with_tally_sheets,
                            JsonLayout::Pretty,
                        )?;

                        let subtree_area = has_parent_areas.then(|| SubtreeArea {
                            counts: Some(AreaCounts::from_area_result(
                                &contest_object,
                                &area_tally_results,
                                area_op,
                            )),
                            tally_sheet_results: area_specific_tally_sheet_results.clone(),
                        });

                        // Return data needed for final aggregation for the contest
                        Ok::<_, Error>((
                            subtree_area,
                            area_file,
                            area_input.census,
                            area_input.auditable_votes,
                            area_specific_tally_sheet_results,
                            area_tally_results,
                        ))
                    };

                    // The areas are processed in parallel, a chunk at a time,
                    // and their results added up in area order as each chunk
                    // ends, so that a contest holds one chunk of area results
                    // rather than all of them.
                    let mut contest_areas = ContestAreaResults::new(&contest_object, contest_op);
                    let mut subtree_areas: HashMap<String, SubtreeArea> = HashMap::new();
                    for area_chunk in contest_input.area_list.chunks(DO_TALLY_AREA_CHUNK) {
                        let area_outputs = area_chunk
                            .par_iter()
                            .map(process_area)
                            .collect::<Result<Vec<_>, Error>>()?; // Propagate error if any area failed
                        for (
                            area_input,
                            (
                                subtree_area,
                                ballot_file,
                                census,
                                auditable_votes_val,
                                sheet_results,
                                area_tally_results,
                            ),
                        ) in area_chunk.iter().zip(area_outputs)
                        {
                            if let Some(subtree_area) = subtree_area {
                                subtree_areas.insert(area_input.id.to_string(), subtree_area);
                            }
                            contest_areas.add(
                                ballot_file,
                                census,
                                auditable_votes_val,
                                sheet_results,
                                area_tally_results,
                            );
                        }
                    }
                    let ContestAreaResults {
                        keeps_ballot_files: _,
                        contest_ballot_files,
                        totals,
                        tally_sheet_results: tally_sheet_results_for_contest,
                        channel_counts,
                        tally_results: area_tally_results_for_contest,
                    } = contest_areas;
                    let (sum_census, sum_auditable_votes) = totals?;

                    if has_parent_areas {
                        ParentAggregates {
                            contest: &contest_object,
                            election_id: &election_id_for_contest,
                            contest_id: &contest_id_for_contest,
                            areas_tree: &areas_tree,
                            ballot_styles: &ballot_styles,
                            input_dir: &input_dir_base,
                            tally_sheets_dir: &tally_sheets_dir_base,
                            census_map: &census_map,
                            auditable_votes_map: &auditable_votes_map,
                            votes_by_channel_map: &votes_by_channel_map,
                        }
                        .write(
                            &contest_input.area_list,
                            &output_dir_base,
                            &subtree_areas,
                        )?;
                    }
                    drop(subtree_areas);

                    // Create contest-level output path (directory for the contest)
                    let contest_output_dir_path = PipeInputs::build_path(
                        &output_dir, // This is the output_dir cloned for this contest task
                        &election_id_for_contest,
                        Some(&contest_id_for_contest),
                        None, // No area_id for contest-level summary
                    );
                    fs::create_dir_all(&contest_output_dir_path)?; // Ensure contest directory exists

                    self.save_tally_sheets_breakdown(
                        &tally_sheet_results_for_contest,
                        &contest_output_dir_path,
                    )?;

                    let final_only_sheet_results: Vec<ContestResult> =
                        tally_sheet_results_for_contest
                            .iter()
                            .map(|(res, _)| res.clone())
                            .collect();
                    let final_channel_counts = channel_counts.finish(&final_only_sheet_results)?;

                    // Create final contest tally
                    let final_counting_algorithm = tally::create_tally(
                        &contest_object,
                        ScopeOperation::Contest(contest_op),
                        contest_ballot_files,
                        sum_census,
                        sum_auditable_votes,
                        final_only_sheet_results,
                        area_tally_results_for_contest.into_tally_results(),
                    )
                    .map_err(|e| Error::UnexpectedError(e.to_string()))?;
                    let mut final_res = final_counting_algorithm
                        .tally()
                        .map_err(|e| Error::UnexpectedError(e.to_string()))?;
                    set_votes_by_channel(&mut final_res, final_channel_counts);
                    validate_votes_by_channel(&final_res)?;

                    let final_contest_result_file_path =
                        contest_output_dir_path.join(OUTPUT_CONTEST_RESULT_FILE);
                    let final_file = fs::File::create(final_contest_result_file_path)?;
                    write_json(final_file, &final_res, JsonLayout::Pretty)?;

                    Ok(()) // Result for this contest's processing
                })
                .collect::<Result<Vec<()>, Error>>()?; // Collect results from parallel contest processing
        }
        Ok(())
    }
}

/// How many areas of a contest DoTally processes at a time.
#[cfg(not(test))]
const DO_TALLY_AREA_CHUNK: usize = 1024;
/// Small in tests, so that every test contest spans several chunks.
#[cfg(test)]
const DO_TALLY_AREA_CHUNK: usize = 2;

/// What a contest's result takes from its areas' results, added up area by
/// area in area order. Errors are kept and returned where the contest's
/// result would have met them with every area's results at hand.
struct ContestAreaResults {
    keeps_ballot_files: bool,
    contest_ballot_files: Vec<(PathBuf, Weight)>,
    /// The census and auditable votes, or the first count to overflow.
    totals: Result<(u64, u64)>,
    tally_sheet_results: Vec<(ContestResult, TallySheet)>,
    channel_counts: AreaChannelCounts,
    tally_results: AreaTallyResults,
}

impl ContestAreaResults {
    fn new(contest: &Contest, contest_op: TallyOperation) -> Self {
        // An aggregate of the areas' results reads no ballots.
        let keeps_ballot_files = contest_op != TallyOperation::AggregateResults;
        // Only an aggregate of the areas' results reads them: an acclaimed
        // contest has a fixed result, and the other operations count the
        // contest's ballots.
        let tally_results =
            if contest_op == TallyOperation::AggregateResults && !contest.is_acclaimed() {
                AreaTallyResults::Sum(AreaResultsSum::new(contest))
            } else {
                AreaTallyResults::Unread
            };
        Self {
            keeps_ballot_files,
            contest_ballot_files: vec![],
            totals: Ok((0, 0)),
            tally_sheet_results: vec![],
            channel_counts: AreaChannelCounts::new(),
            tally_results,
        }
    }

    fn add(
        &mut self,
        ballot_file: (PathBuf, Weight),
        census: u64,
        auditable_votes: u64,
        tally_sheet_results: Vec<(ContestResult, TallySheet)>,
        tally_result: ContestResult,
    ) {
        if self.totals.is_err() {
            return;
        }
        if let Ok((sum_census, sum_auditable_votes)) = self.totals {
            self.totals =
                checked_count_sum([sum_census, census], "census").and_then(|sum_census| {
                    checked_count_sum([sum_auditable_votes, auditable_votes], "auditable votes")
                        .map(|sum_auditable_votes| (sum_census, sum_auditable_votes))
                });
        }
        if self.keeps_ballot_files {
            self.contest_ballot_files.push(ballot_file);
        }
        self.tally_sheet_results.extend(tally_sheet_results);
        self.channel_counts.add(&tally_result);
        self.tally_results.add(tally_result);
    }
}

/// What a parent area's aggregate takes from an area below it (or from
/// itself): the area's counts and its tally sheets.
struct SubtreeArea {
    /// `None` for an area outside the contest that holds ballots: a parent
    /// above it counts its subtree's ballots again, as it always did.
    counts: Option<AreaCounts>,
    tally_sheet_results: Vec<(ContestResult, TallySheet)>,
}

/// The counts of an area's tally that add up to its parents' tallies.
struct AreaCounts {
    /// The votes of each candidate, in contest order, when the area's tally
    /// produced candidate results.
    candidate_votes: Option<Vec<u64>>,
    total_valid_votes: u64,
    total_invalid_votes: u64,
    blank_votes: BlankVotes,
    invalid_votes: InvalidVotes,
    extended_metrics: ExtendedMetricsContest,
}

impl AreaCounts {
    /// The counts of an area's own tally, before its tally sheets are added:
    /// the weight and votes by channel set on the area's result are left
    /// out, as a tally of ballots alone has neither.
    fn from_area_result(
        contest: &Contest,
        result: &ContestResult,
        area_op: TallyOperation,
    ) -> Self {
        let has_candidate_votes =
            area_op != TallyOperation::SkipCandidateResults
                && result.candidate_result.len() == contest.candidates.len()
                && result.candidate_result.iter().zip(&contest.candidates).all(
                    |(candidate_result, candidate)| candidate_result.candidate.id == candidate.id,
                );
        let mut extended_metrics = result.extended_metrics.clone().unwrap_or_default();
        extended_metrics.weight = Weight::default();
        extended_metrics.votes_by_channel = VotesByChannel::new();
        Self {
            candidate_votes: has_candidate_votes.then(|| {
                result
                    .candidate_result
                    .iter()
                    .map(|candidate_result| candidate_result.total_count)
                    .collect()
            }),
            total_valid_votes: result.total_valid_votes,
            total_invalid_votes: result.total_invalid_votes,
            blank_votes: result.blank_votes,
            invalid_votes: result.invalid_votes,
            extended_metrics,
        }
    }

    /// The counts of an area without ballots.
    fn empty(contest: &Contest) -> Self {
        Self {
            candidate_votes: Some(vec![0; contest.candidates.len()]),
            total_valid_votes: 0,
            total_invalid_votes: 0,
            blank_votes: BlankVotes::default(),
            invalid_votes: InvalidVotes::default(),
            extended_metrics: ExtendedMetricsContest::default(),
        }
    }
}

/// The result of tallying the ballots of all the `areas` together with the
/// tally operation `area_op`, from the areas' counts instead of their ballots.
/// `None` when the counts cannot give it: an instant runoff that runs its
/// rounds, an area without candidate votes under a plurality that needs
/// them, or an operation or algorithm that tallies no area.
fn sum_area_counts(
    contest: &Contest,
    area_op: TallyOperation,
    census: u64,
    auditable_votes: u64,
    areas: &[&AreaCounts],
) -> Result<Option<ContestResult>> {
    let with_candidates = match (contest.counting_algorithm, area_op) {
        (Some(CountingAlgType::PluralityAtLarge), TallyOperation::ProcessBallotsAll) => true,
        (
            Some(CountingAlgType::PluralityAtLarge | CountingAlgType::InstantRunoff),
            TallyOperation::SkipCandidateResults,
        ) => false,
        _ => return Ok(None),
    };
    if with_candidates && areas.iter().any(|area| area.candidate_votes.is_none()) {
        return Ok(None);
    }

    let mut candidate_votes = vec![0u64; contest.candidates.len()];
    let mut count_valid: u64 = 0;
    let mut count_invalid: u64 = 0;
    let mut blank_votes = BlankVotes::default();
    let mut invalid_votes = InvalidVotes::default();
    let mut extended_metrics = ExtendedMetricsContest::default();
    for area in areas {
        count_valid = checked_count_sum([count_valid, area.total_valid_votes], "valid votes")?;
        count_invalid =
            checked_count_sum([count_invalid, area.total_invalid_votes], "invalid votes")?;
        blank_votes = blank_votes.aggregate(&area.blank_votes)?;
        invalid_votes = invalid_votes.aggregate(&area.invalid_votes)?;
        extended_metrics = extended_metrics.aggregate(&area.extended_metrics)?;
        if let (true, Some(votes)) = (with_candidates, &area.candidate_votes) {
            for (total, votes) in candidate_votes.iter_mut().zip(votes) {
                *total = checked_count_sum([*total, *votes], "candidate votes")?;
            }
        }
    }

    let tally = tally::Tally::new(
        contest,
        ScopeOperation::Area(area_op),
        vec![],
        census,
        auditable_votes,
        vec![],
        vec![],
    )
    .map_err(|error| Error::UnexpectedError(error.to_string()))?;
    let percentage_votes_denominator = extended_metrics.total_weight;
    let candidate_result = if with_candidates {
        let vote_count: HashMap<String, u64> = contest
            .candidates
            .iter()
            .map(|candidate| candidate.id.clone())
            .zip(candidate_votes)
            .collect();
        tally
            .create_candidate_results(
                vote_count,
                blank_votes,
                invalid_votes,
                extended_metrics.clone(),
                count_valid,
                count_invalid,
                percentage_votes_denominator,
            )
            .map_err(|error| Error::UnexpectedError(error.to_string()))?
    } else {
        vec![]
    };
    let result = tally
        .create_contest_result(
            None,
            candidate_result,
            blank_votes,
            invalid_votes,
            extended_metrics,
            count_valid,
            count_invalid,
            percentage_votes_denominator,
        )
        .map_err(|error| Error::UnexpectedError(error.to_string()))?;
    Ok(Some(result))
}

/// Writes the aggregate of each parent area of a contest, once every area of
/// the contest has been tallied: the sum of the counts of the areas below it
/// (itself included), with their tally sheets. Only when the counts cannot
/// give the result are the subtree's ballots counted again.
struct ParentAggregates<'a> {
    contest: &'a Contest,
    election_id: &'a Uuid,
    contest_id: &'a Uuid,
    areas_tree: &'a AreaTreeIndex,
    ballot_styles: &'a AreaBallotStyles<'a>,
    input_dir: &'a Path,
    tally_sheets_dir: &'a Path,
    census_map: &'a HashMap<String, u64>,
    auditable_votes_map: &'a HashMap<String, u64>,
    votes_by_channel_map: &'a HashMap<String, Option<VotesByChannel>>,
}

impl ParentAggregates<'_> {
    #[instrument(err, skip_all)]
    fn write(
        &self,
        area_list: &[InputAreaConfig],
        output_dir: &Path,
        subtree_areas: &HashMap<String, SubtreeArea>,
    ) -> Result<()> {
        let parents: Vec<(&InputAreaConfig, &[TreeNodeArea])> = area_list
            .iter()
            .filter_map(|area_input| {
                self.areas_tree
                    .subtree(&area_input.id.to_string())
                    .filter(|subtree| subtree.len() > 1)
                    .map(|subtree| (area_input, subtree))
            })
            .collect();
        // The areas below a parent that are not part of the contest, each
        // read once rather than once per parent above it.
        let outside_areas: HashSet<&str> = parents
            .iter()
            .flat_map(|(_, subtree)| subtree.iter())
            .map(|area| area.id.as_str())
            .filter(|area_id| !subtree_areas.contains_key(*area_id))
            .collect();
        let outside_areas: HashMap<&str, SubtreeArea> = outside_areas
            .into_par_iter()
            .map(|area_id| Ok((area_id, self.outside_area(area_id)?)))
            .collect::<Result<_>>()?;

        parents.par_iter().try_for_each(|(area_input, subtree)| {
            let areas = subtree
                .iter()
                .map(|area| {
                    subtree_areas
                        .get(&area.id)
                        .or_else(|| outside_areas.get(area.id.as_str()))
                        .ok_or_else(|| {
                            Error::UnexpectedError(format!("Area {} was not tallied", area.id))
                        })
                })
                .collect::<Result<Vec<&SubtreeArea>>>()?;
            self.write_parent(area_input, subtree, &areas, output_dir)
        })
    }

    /// An area below a parent that is not part of the contest: its tally
    /// sheets, and its counts if it holds no ballots.
    fn outside_area(&self, area_id: &str) -> Result<SubtreeArea> {
        let area_uuid = Uuid::parse_str(area_id)
            .map_err(|err| Error::UnexpectedError(format!("Uuid parse error: {err:?}")))?;
        let holds_ballots = self.area_ballots_path(&area_uuid).exists();
        let tally_sheet_results = load_tally_sheet_results(
            &PipeInputs::build_path(
                self.tally_sheets_dir,
                self.election_id,
                Some(self.contest_id),
                Some(&area_uuid),
            ),
            self.contest,
        )?;
        Ok(SubtreeArea {
            counts: (!holds_ballots).then(|| AreaCounts::empty(self.contest)),
            tally_sheet_results,
        })
    }

    /// The file with the decoded ballots of an area, written if it has any.
    fn area_ballots_path(&self, area_id: &Uuid) -> PathBuf {
        PipeInputs::build_path(
            self.input_dir,
            self.election_id,
            Some(self.contest_id),
            Some(area_id),
        )
        .join(OUTPUT_DECODED_BALLOTS_FILE)
    }

    /// The tally of every ballot of the subtree, counted again.
    fn count_subtree_ballots(
        &self,
        area_op: TallyOperation,
        subtree: &[TreeNodeArea],
        census: u64,
        auditable_votes: u64,
    ) -> Result<ContestResult> {
        let files = subtree
            .iter()
            .map(|area| {
                let area_uuid = Uuid::parse_str(&area.id)
                    .map_err(|err| Error::UnexpectedError(format!("Uuid parse error: {err:?}")))?;
                Ok((
                    self.area_ballots_path(&area_uuid),
                    self.ballot_styles.weight(&area_uuid),
                ))
            })
            .collect::<Result<Vec<(PathBuf, Weight)>>>()?;
        tally::create_tally(
            self.contest,
            // The operation of the parent area is used in the aggregate of
            // its children, so that each child has the same data available.
            ScopeOperation::Area(area_op),
            files,
            census,
            auditable_votes,
            vec![],
            vec![],
        )
        .map_err(|e| Error::UnexpectedError(e.to_string()))?
        .tally()
        .map_err(|e| Error::UnexpectedError(e.to_string()))
    }

    fn write_parent(
        &self,
        area_input: &InputAreaConfig,
        subtree: &[TreeNodeArea],
        areas: &[&SubtreeArea],
        output_dir: &Path,
    ) -> Result<()> {
        let base_aggregate_path = PipeInputs::build_path(
            output_dir,
            self.election_id,
            Some(self.contest_id),
            Some(&area_input.id),
        )
        .join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
        fs::create_dir_all(&base_aggregate_path)?;

        let area_op = self
            .ballot_styles
            .tally_operation(self.contest.get_counting_algorithm(), &area_input.id);
        let census_size = checked_count_sum(
            subtree
                .iter()
                .filter_map(|area| self.census_map.get(&area.id).copied()),
            "census",
        )?;
        let auditable_votes_size = checked_count_sum(
            subtree
                .iter()
                .filter_map(|area| self.auditable_votes_map.get(&area.id).copied()),
            "auditable votes",
        )?;

        let summed = if self.contest.is_acclaimed() {
            None
        } else {
            match areas
                .iter()
                .map(|area| area.counts.as_ref())
                .collect::<Option<Vec<&AreaCounts>>>()
            {
                Some(counts) => sum_area_counts(
                    self.contest,
                    area_op,
                    census_size,
                    auditable_votes_size,
                    &counts,
                )?,
                None => None,
            }
        };
        let mut aggregate_result = match summed {
            Some(result) => result,
            None => {
                self.count_subtree_ballots(area_op, subtree, census_size, auditable_votes_size)?
            }
        };

        let (electronic_channel_counts, all_channel_inputs_present) =
            aggregate_area_votes_by_channel(
                subtree.iter().map(|area| area.id.as_str()),
                self.votes_by_channel_map,
            )?;
        set_votes_by_channel(&mut aggregate_result, electronic_channel_counts);
        let has_complete_electronic_channels = if all_channel_inputs_present {
            validate_complete_votes_by_channel(&aggregate_result)?;
            true
        } else {
            participation_total(&aggregate_result)? == 0
        };

        aggregate_result = areas
            .iter()
            .flat_map(|area| area.tally_sheet_results.iter())
            .try_fold(aggregate_result, |result, (tally_sheet_result, _)| {
                result.aggregate_checked_channels(tally_sheet_result, false)
            })
            .map_err(|error| Error::UnexpectedError(error.to_string()))?;
        if !has_complete_electronic_channels {
            set_votes_by_channel(&mut aggregate_result, VotesByChannel::new());
        }
        validate_votes_by_channel(&aggregate_result)?;

        let file = fs::File::create(base_aggregate_path.join(OUTPUT_CONTEST_RESULT_FILE))?;
        write_json(file, &aggregate_result, JsonLayout::Pretty)
    }
}

/// The areas' votes by channel, added up while every area has them all.
struct AreaChannelCounts {
    counts: VotesByChannel,
    /// Whether every area so far has complete votes by channel, or the
    /// first error checking it.
    complete: Result<bool>,
    /// The first error adding up the counts.
    merge_error: Option<Error>,
}

impl AreaChannelCounts {
    fn new() -> Self {
        Self {
            counts: VotesByChannel::new(),
            complete: Ok(true),
            merge_error: None,
        }
    }

    fn add(&mut self, result: &ContestResult) {
        if !matches!(self.complete, Ok(true)) {
            return;
        }
        self.complete = has_complete_votes_by_channel(result);
        if matches!(self.complete, Ok(true)) && self.merge_error.is_none() {
            if let Err(error) = merge_result_votes_by_channel(&mut self.counts, result) {
                self.merge_error = Some(error);
            }
        }
    }

    /// The contest's votes by channel: the areas' and the tally sheets',
    /// when every area has complete votes by channel, or none.
    fn finish(self, tally_sheet_results: &[ContestResult]) -> Result<VotesByChannel> {
        if !self.complete? {
            return Ok(VotesByChannel::new());
        }
        if let Some(error) = self.merge_error {
            return Err(error);
        }
        let mut counts = self.counts;
        for result in tally_sheet_results {
            merge_result_votes_by_channel(&mut counts, result)?;
        }
        Ok(counts)
    }
}

/// The areas' results as the contest's tally reads them.
enum AreaTallyResults {
    /// Added up, for a contest whose result aggregates them.
    Sum(AreaResultsSum),
    /// Not kept: the contest's result does not read them.
    Unread,
}

impl AreaTallyResults {
    fn add(&mut self, result: ContestResult) {
        if let AreaTallyResults::Sum(sum) = self {
            sum.add(result);
        }
    }

    /// The results to give the contest's tally: aggregating them gives the
    /// result, or the error, aggregating every area's result gives.
    fn into_tally_results(self) -> Vec<ContestResult> {
        match self {
            AreaTallyResults::Sum(sum) => sum.into_tally_results(),
            AreaTallyResults::Unread => vec![],
        }
    }
}

/// The sum of the areas' results that Tally::aggregate_results adds up: from
/// an empty result of the contest, each area added in turn.
struct AreaResultsSum {
    sum: ContestResult,
    /// The area result that made a count overflow. Nothing is added after it.
    overflow: Option<ContestResult>,
    areas: usize,
}

impl AreaResultsSum {
    fn new(contest: &Contest) -> Self {
        Self {
            sum: ContestResult {
                contest: contest.clone(),
                ..ContestResult::default()
            },
            overflow: None,
            areas: 0,
        }
    }

    fn add(&mut self, result: ContestResult) {
        if self.overflow.is_some() {
            return;
        }
        self.areas += 1;
        match self.sum.aggregate_checked_channels(&result, true) {
            Ok(sum) => self.sum = sum,
            Err(_) => self.overflow = Some(result),
        }
    }

    /// Aggregating the sum from an empty result gives the sum again (its
    /// candidates in another order, which is not significant), and then
    /// adding the area that overflowed fails as it did here.
    fn into_tally_results(self) -> Vec<ContestResult> {
        if self.areas == 0 {
            return vec![];
        }
        std::iter::once(self.sum).chain(self.overflow).collect()
    }
}

/// A counter of ballots split by whether the voter expressed the condition
/// explicitly (e.g. by selecting a marker candidate) or implicitly.
///
/// Used for both blank and invalid vote counts; the serialized field names
/// are shared by both usages.
#[derive(Debug, Clone, Serialize, Deserialize, Default, Copy)]
pub struct ExplicitImplicitCount {
    pub explicit: u64,
    pub implicit: u64,
}

impl ExplicitImplicitCount {
    pub fn new(explicit: u64, implicit: u64) -> Self {
        ExplicitImplicitCount { explicit, implicit }
    }

    /// Adds `other` to these counts.
    ///
    /// # Errors
    /// Fails when the explicit or implicit sum does not fit in u64, or when
    /// both fit but their combined total, which [`Self::total`] adds up, does
    /// not.
    pub fn aggregate(&self, other: &ExplicitImplicitCount) -> Result<ExplicitImplicitCount> {
        let aggregate = ExplicitImplicitCount {
            explicit: checked_count_sum([self.explicit, other.explicit], "explicit")?,
            implicit: checked_count_sum([self.implicit, other.implicit], "implicit")?,
        };
        // `total()` adds the two fields: reject an aggregate it could not represent.
        checked_count_sum(
            [aggregate.explicit, aggregate.implicit],
            "explicit + implicit",
        )?;
        Ok(aggregate)
    }

    pub fn total(&self) -> u64 {
        self.explicit + self.implicit
    }
}

/// Invalid vote counts, kept as a type distinct from [`BlankVotes`].
#[derive(Debug, Clone, Serialize, Deserialize, Default, Copy)]
#[serde(transparent)]
pub struct InvalidVotes(pub ExplicitImplicitCount);

impl InvalidVotes {
    pub fn new(explicit: u64, implicit: u64) -> Self {
        InvalidVotes(ExplicitImplicitCount::new(explicit, implicit))
    }

    /// Adds `other` to these counts.
    ///
    /// # Errors
    /// Fails as [`ExplicitImplicitCount::aggregate`] does.
    #[instrument]
    pub fn aggregate(&self, other: &InvalidVotes) -> Result<InvalidVotes> {
        Ok(InvalidVotes(self.0.aggregate(&other.0)?))
    }
}

impl Deref for InvalidVotes {
    type Target = ExplicitImplicitCount;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for InvalidVotes {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// Blank vote counts, kept as a type distinct from [`InvalidVotes`].
#[derive(Debug, Clone, Serialize, Deserialize, Default, Copy)]
#[serde(transparent)]
pub struct BlankVotes(pub ExplicitImplicitCount);

impl BlankVotes {
    pub fn new(explicit: u64, implicit: u64) -> Self {
        BlankVotes(ExplicitImplicitCount::new(explicit, implicit))
    }

    /// Adds `other` to these counts.
    ///
    /// # Errors
    /// Fails as [`ExplicitImplicitCount::aggregate`] does.
    #[instrument]
    pub fn aggregate(&self, other: &BlankVotes) -> Result<BlankVotes> {
        Ok(BlankVotes(self.0.aggregate(&other.0)?))
    }
}

impl Deref for BlankVotes {
    type Target = ExplicitImplicitCount;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for BlankVotes {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ExtendedMetricsContest {
    // Voted more candidates than the allowed amount per contest
    pub over_votes: u64,
    // Voted less than the number of votes allowed for each contest.
    pub under_votes: u64,
    // Total actual marks count of candidates in the contest. Only counted UV and fully votes.
    pub votes_actually: u64,
    // Total expected marks for candidates if all votes were normal
    // (no under-votes, no over-votes) (valid-ballots X number of
    // votes possible in the contest)
    pub expected_votes: u64,
    //Total counted ballots
    pub total_ballots: u64,
    pub weight: Weight, // Used to store the actual weight used to tally an specific area.
    pub total_weight: u64, // Used to calculate the right percentage_votes in aggregate
    pub total_declined_to_vote: u64, // Total number of ballots that declined to vote
    // Total number of ballots left blank in every contest (a distinct,
    // valid electoral outcome from an ordinary blank vote in this contest).
    pub total_blank_ballots: u64,
    #[serde(default, skip_serializing_if = "VotesByChannel::is_empty")]
    pub votes_by_channel: VotesByChannel,
}

impl ExtendedMetricsContest {
    /// Adds `other` to these metrics.
    ///
    /// # Errors
    /// Fails when any summed metric, including the per-channel vote counts,
    /// does not fit in u64.
    #[instrument(skip_all)]
    pub fn aggregate(&self, other: &ExtendedMetricsContest) -> Result<ExtendedMetricsContest> {
        let mut result = self.clone();
        result.over_votes = checked_count_sum([result.over_votes, other.over_votes], "over_votes")?;
        result.under_votes =
            checked_count_sum([result.under_votes, other.under_votes], "under_votes")?;
        result.votes_actually = checked_count_sum(
            [result.votes_actually, other.votes_actually],
            "votes_actually",
        )?;
        result.expected_votes = checked_count_sum(
            [result.expected_votes, other.expected_votes],
            "expected_votes",
        )?;
        result.total_ballots =
            checked_count_sum([result.total_ballots, other.total_ballots], "total_ballots")?;
        result.total_weight =
            checked_count_sum([result.total_weight, other.total_weight], "total_weight")?;
        result.total_declined_to_vote = checked_count_sum(
            [result.total_declined_to_vote, other.total_declined_to_vote],
            "total_declined_to_vote",
        )?;
        result.total_blank_ballots = checked_count_sum(
            [result.total_blank_ballots, other.total_blank_ballots],
            "total_blank_ballots",
        )?;
        merge_votes_by_channel(&mut result.votes_by_channel, &other.votes_by_channel)?;
        Ok(result)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ContestResult {
    pub contest: Contest,
    pub census: u64,
    pub percentage_census: f64,
    pub auditable_votes: u64,
    pub percentage_auditable_votes: f64,
    pub total_votes: u64,
    pub percentage_total_votes: f64,
    /// Ballots that are not invalid and not declined. Explicit and implicit
    /// blank ballots are included; selecting explicit blank with a regular
    /// candidate is an implicit invalid ballot.
    pub total_valid_votes: u64,
    pub percentage_total_valid_votes: f64,
    pub total_invalid_votes: u64,
    pub percentage_total_invalid_votes: f64,
    pub total_blank_votes: u64,
    pub percentage_total_blank_votes: f64,
    pub blank_votes: BlankVotes,
    pub invalid_votes: InvalidVotes,
    pub percentage_blank_votes_explicit: f64,
    pub percentage_blank_votes_implicit: f64,
    pub percentage_invalid_votes_explicit: f64,
    pub percentage_invalid_votes_implicit: f64,
    pub candidate_result: Vec<CandidateResult>,
    pub extended_metrics: Option<ExtendedMetricsContest>,
    pub process_results: Option<Value>, // The results from the counting algorithm process
}

impl ContestResult {
    #[instrument(skip_all)]
    pub fn calculate_percentages(&self) -> ContestResult {
        let extended_metrics = self.extended_metrics.clone().unwrap_or_default();
        let total_weight = extended_metrics.total_weight;
        let candidate_votes_base = if total_weight > 0 {
            total_weight
        } else {
            self.total_valid_votes
                .saturating_sub(self.total_blank_votes)
        };
        let explicit_vote_base = if extended_metrics.total_ballots > 0 {
            extended_metrics.total_ballots
        } else {
            self.total_votes
        };
        let candidate_result: Vec<CandidateResult> = self
            .candidate_result
            .clone()
            .into_iter()
            .map(|candidate_result| {
                let percentage_votes = if candidate_result.candidate.is_explicit_blank() {
                    (self.blank_votes.explicit as f64 / cmp::max(1, explicit_vote_base) as f64)
                        * 100.0
                } else if candidate_result.candidate.is_explicit_invalid() {
                    (self.invalid_votes.explicit as f64 / cmp::max(1, explicit_vote_base) as f64)
                        * 100.0
                } else {
                    (candidate_result.total_count as f64 / cmp::max(1, candidate_votes_base) as f64)
                        * 100.0
                };
                let mut new_candidate_result = candidate_result.clone();
                new_candidate_result.percentage_votes = percentage_votes.clamp(0.0, 100.0);

                new_candidate_result
            })
            .collect();
        let total_votes = self.total_votes;
        let total_votes_base = cmp::max(1, total_votes) as f64;
        let count_valid = self.total_valid_votes;

        let census_base = cmp::max(1, self.census) as f64;

        // `percentage_auditable_votes` is calculated over `census_base`.
        // Otherwise we could end up with strange percentages. Imagine a test
        // election with 2 auditable votes and 1 valid vote. That's maybe 66%
        // auditable votes over the census, but 200% over total votes.
        let percentage_auditable_votes = (self.auditable_votes as f64) * 100.0 / census_base;
        let percentage_total_votes = (total_votes as f64) * 100.0 / census_base;
        let percentage_total_valid_votes = (count_valid as f64 * 100.0) / total_votes_base;
        let percentage_total_invalid_votes =
            (self.total_invalid_votes as f64 * 100.0) / total_votes_base;
        let percentage_total_blank_votes =
            (self.total_blank_votes as f64 * 100.0) / total_votes_base;
        let percentage_blank_votes_explicit =
            (self.blank_votes.explicit as f64 * 100.0) / total_votes_base;
        let percentage_blank_votes_implicit =
            (self.blank_votes.implicit as f64 * 100.0) / total_votes_base;
        let percentage_invalid_votes_explicit =
            (self.invalid_votes.explicit as f64 * 100.0) / total_votes_base;
        let percentage_invalid_votes_implicit =
            (self.invalid_votes.implicit as f64 * 100.0) / total_votes_base;

        let mut contest_result = self.clone();
        contest_result.percentage_census = 100.0;
        contest_result.percentage_auditable_votes = percentage_auditable_votes.clamp(0.0, 100.0);
        contest_result.percentage_total_votes = percentage_total_votes.clamp(0.0, 100.0);
        contest_result.percentage_total_valid_votes =
            percentage_total_valid_votes.clamp(0.0, 100.0);
        contest_result.percentage_total_invalid_votes =
            percentage_total_invalid_votes.clamp(0.0, 100.0);
        contest_result.percentage_total_blank_votes =
            percentage_total_blank_votes.clamp(0.0, 100.0);
        contest_result.percentage_blank_votes_explicit =
            percentage_blank_votes_explicit.clamp(0.0, 100.0);
        contest_result.percentage_blank_votes_implicit =
            percentage_blank_votes_implicit.clamp(0.0, 100.0);
        contest_result.percentage_invalid_votes_explicit =
            percentage_invalid_votes_explicit.clamp(0.0, 100.0);
        contest_result.percentage_invalid_votes_implicit =
            percentage_invalid_votes_implicit.clamp(0.0, 100.0);
        contest_result.candidate_result = candidate_result;
        contest_result
    }

    // Pipeline aggregation reports an overflowing channel count by its
    // channel before the other counters are added: `aggregate` merges the
    // channels too, but its census and metric sums can fail first under
    // another name. The channel-overflow tests in tests/results_boundaries.rs
    // rely on this message.
    pub(crate) fn aggregate_checked_channels(
        &self,
        other: &ContestResult,
        add_census: bool,
    ) -> super::counting_algorithm::Result<ContestResult> {
        let mut channels = VotesByChannel::new();
        for result in [self, other] {
            merge_result_votes_by_channel(&mut channels, result).map_err(|error| {
                super::counting_algorithm::Error::UnexpectedError(error.to_string())
            })?;
        }
        self.aggregate(other, add_census)
            .map_err(|error| super::counting_algorithm::Error::UnexpectedError(error.to_string()))
    }

    /// Adds `other` to this result. Fails when a total does not fit in u64.
    #[instrument(skip_all)]
    pub fn aggregate(&self, other: &ContestResult, add_census: bool) -> Result<ContestResult> {
        let mut aggregate = self.clone();
        if add_census {
            aggregate.census = checked_count_sum([aggregate.census, other.census], "census")?;
        }
        let aggregate_metrics = aggregate.extended_metrics.take().unwrap_or_default();
        aggregate.extended_metrics =
            Some(aggregate_metrics.aggregate(&other.extended_metrics.clone().unwrap_or_default())?);
        aggregate.auditable_votes = checked_count_sum(
            [aggregate.auditable_votes, other.auditable_votes],
            "auditable_votes",
        )?;
        aggregate.total_votes =
            checked_count_sum([aggregate.total_votes, other.total_votes], "total_votes")?;
        aggregate.total_valid_votes = checked_count_sum(
            [aggregate.total_valid_votes, other.total_valid_votes],
            "total_valid_votes",
        )?;
        aggregate.total_invalid_votes = checked_count_sum(
            [aggregate.total_invalid_votes, other.total_invalid_votes],
            "total_invalid_votes",
        )?;
        aggregate.total_blank_votes = checked_count_sum(
            [aggregate.total_blank_votes, other.total_blank_votes],
            "total_blank_votes",
        )?;
        aggregate.blank_votes = aggregate.blank_votes.aggregate(&other.blank_votes)?;
        aggregate.invalid_votes = aggregate.invalid_votes.aggregate(&other.invalid_votes)?;

        let mut candidate_map: HashMap<String, CandidateResult> = HashMap::new();

        for candidate_result in &self.candidate_result {
            candidate_map.insert(
                candidate_result.candidate.id.clone(),
                candidate_result.clone(),
            );
        }

        for candidate_result in &other.candidate_result {
            let candidate_id = &candidate_result.candidate.id;
            match candidate_map.get_mut(candidate_id) {
                Some(entry) => {
                    entry.total_count = checked_count_sum(
                        [entry.total_count, candidate_result.total_count],
                        candidate_id,
                    )?;
                }
                None => {
                    candidate_map.insert(candidate_id.clone(), candidate_result.clone());
                }
            }
        }

        // In the contest's candidate order, as an area's result, then any
        // candidate the contest doesn't list, by id.
        let mut candidate_result: Vec<CandidateResult> = aggregate
            .contest
            .candidates
            .iter()
            .filter_map(|candidate| candidate_map.remove(&candidate.id))
            .collect();
        let mut unlisted: Vec<CandidateResult> = candidate_map.into_values().collect();
        unlisted.sort_by(|a, b| a.candidate.id.cmp(&b.candidate.id));
        candidate_result.extend(unlisted);
        aggregate.candidate_result = candidate_result;

        Ok(aggregate.calculate_percentages())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateResult {
    pub candidate: Candidate,
    pub percentage_votes: f64,
    pub total_count: u64,
}

impl HasId for Contest {
    fn id(&self) -> &str {
        &self.id
    }
}

impl HasId for Candidate {
    fn id(&self) -> &str {
        &self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::{
        ballot::VotingStatusChannel, types::tally_sheets::VotingChannel as TallySheetVotingChannel,
    };
    use tempfile::tempdir;

    #[test]
    fn rejects_tally_sheet_artifacts_for_an_acclaimed_contest() {
        let tally_sheets_dir = tempdir().expect("temporary tally sheet directory");
        fs::create_dir(tally_sheets_dir.path().join("tally_sheet__unexpected"))
            .expect("tally sheet folder");
        let contest = Contest {
            id: "acclaimed".to_string(),
            is_acclaimed: Some(true),
            ..Contest::default()
        };

        let error = load_tally_sheet_results(tally_sheets_dir.path(), &contest)
            .expect_err("acclaimed tally sheets must be rejected");

        assert!(error.to_string().contains("cannot have tally sheets"));
    }

    #[test]
    fn acclaimed_result_cannot_inherit_election_channel_counts() {
        let mut result = ContestResult {
            contest: Contest {
                is_acclaimed: Some(true),
                ..Contest::default()
            },
            extended_metrics: Some(ExtendedMetricsContest::default()),
            ..ContestResult::default()
        };

        set_votes_by_channel(
            &mut result,
            VotesByChannel::from([(VotingStatusChannel::ONLINE.into(), 12)]),
        );

        assert!(result
            .extended_metrics
            .expect("extended metrics")
            .votes_by_channel
            .is_empty());
    }

    #[test]
    fn extended_metrics_aggregate_channel_counts() {
        let left = ExtendedMetricsContest {
            votes_by_channel: VotesByChannel::from([
                (VotingStatusChannel::ONLINE.into(), 3),
                (VotingStatusChannel::TELEPHONE.into(), 1),
            ]),
            ..Default::default()
        };
        let right = ExtendedMetricsContest {
            votes_by_channel: VotesByChannel::from([
                (VotingStatusChannel::ONLINE.into(), 2),
                (TallySheetVotingChannel::PAPER.into(), 4),
            ]),
            ..Default::default()
        };

        let aggregate = left.aggregate(&right).expect("counts fit");

        assert_eq!(
            aggregate
                .votes_by_channel
                .get(&VotingStatusChannel::ONLINE.into()),
            Some(&5)
        );
        assert_eq!(
            aggregate
                .votes_by_channel
                .get(&VotingStatusChannel::TELEPHONE.into()),
            Some(&1)
        );
        assert_eq!(
            aggregate
                .votes_by_channel
                .get(&TallySheetVotingChannel::PAPER.into()),
            Some(&4)
        );
    }

    #[test]
    fn extended_metrics_aggregate_sums_blank_ballots_across_areas() {
        let left = ExtendedMetricsContest {
            total_blank_ballots: 2,
            ..Default::default()
        };
        let right = ExtendedMetricsContest {
            total_blank_ballots: 3,
            ..Default::default()
        };

        let aggregate = left.aggregate(&right).expect("counts fit");

        assert_eq!(aggregate.total_blank_ballots, 5);
    }

    #[test]
    fn contest_result_aggregation_preserves_auditable_channel_participation() {
        let area_result = ContestResult {
            census: 1,
            total_votes: 1,
            auditable_votes: 1,
            extended_metrics: Some(ExtendedMetricsContest {
                votes_by_channel: VotesByChannel::from([(VotingStatusChannel::ONLINE.into(), 2)]),
                ..Default::default()
            }),
            ..Default::default()
        };

        let aggregate = ContestResult::default()
            .aggregate(&area_result, true)
            .expect("counts fit");

        assert_eq!(aggregate.auditable_votes, 1);
        assert!(validate_votes_by_channel(&aggregate).is_ok());
    }

    #[test]
    fn area_channel_aggregation_ignores_areas_outside_the_contest() {
        let area_ids = ["parent", "contest-child", "other-contest-child"];
        let votes_by_channel_map = HashMap::from([
            (
                "parent".to_string(),
                Some(VotesByChannel::from([(
                    VotingStatusChannel::ONLINE.into(),
                    2,
                )])),
            ),
            (
                "contest-child".to_string(),
                Some(VotesByChannel::from([(
                    VotingStatusChannel::TELEPHONE.into(),
                    1,
                )])),
            ),
        ]);

        let (aggregate, all_inputs_present) =
            aggregate_area_votes_by_channel(area_ids.iter().copied(), &votes_by_channel_map)
                .unwrap();

        assert!(all_inputs_present);
        assert_eq!(aggregate.get(&VotingStatusChannel::ONLINE.into()), Some(&2));
        assert_eq!(
            aggregate.get(&VotingStatusChannel::TELEPHONE.into()),
            Some(&1)
        );
    }

    #[test]
    fn area_channel_aggregation_detects_a_legacy_contest_area() {
        let votes_by_channel_map = HashMap::from([
            (
                "parent".to_string(),
                Some(VotesByChannel::from([(
                    VotingStatusChannel::ONLINE.into(),
                    2,
                )])),
            ),
            ("legacy-child".to_string(), None),
        ]);

        let (_, all_inputs_present) =
            aggregate_area_votes_by_channel(["parent", "legacy-child"], &votes_by_channel_map)
                .unwrap();

        assert!(!all_inputs_present);
    }

    #[test]
    fn channel_validation_includes_auditable_and_declined_ballots() {
        let result = ContestResult {
            total_votes: 4,
            auditable_votes: 1,
            extended_metrics: Some(ExtendedMetricsContest {
                total_declined_to_vote: 1,
                votes_by_channel: VotesByChannel::from([(VotingStatusChannel::ONLINE.into(), 6)]),
                ..Default::default()
            }),
            ..Default::default()
        };

        assert!(validate_votes_by_channel(&result).is_ok());
    }

    #[test]
    fn legacy_participation_without_channel_counts_is_incomplete_but_valid() {
        let result = ContestResult {
            total_votes: 2,
            extended_metrics: Some(ExtendedMetricsContest::default()),
            ..Default::default()
        };

        assert!(validate_votes_by_channel(&result).is_ok());
        assert!(!has_complete_votes_by_channel(&result).unwrap());
    }

    #[test]
    fn channel_validation_rejects_a_partial_non_empty_breakdown() {
        let result = ContestResult {
            total_votes: 2,
            extended_metrics: Some(ExtendedMetricsContest {
                votes_by_channel: VotesByChannel::from([(VotingStatusChannel::ONLINE.into(), 1)]),
                ..Default::default()
            }),
            ..Default::default()
        };

        assert!(validate_votes_by_channel(&result).is_err());
    }

    #[test]
    fn explicit_implicit_aggregate_rejects_a_total_beyond_the_counter_range() {
        let left = ExplicitImplicitCount::new(u64::MAX, 0);
        let right = ExplicitImplicitCount::new(0, 1);

        assert!(left.aggregate(&right).is_err());
        assert!(InvalidVotes(left).aggregate(&InvalidVotes(right)).is_err());
        assert!(BlankVotes(left).aggregate(&BlankVotes(right)).is_err());
        let sum = ExplicitImplicitCount::new(2, 3)
            .aggregate(&ExplicitImplicitCount::new(4, 5))
            .expect("a small aggregate fits");
        assert_eq!(sum.total(), 14);
    }

    /// What the contest's tally took from its areas' results before they
    /// were added up area by area: every area's results at once.
    fn reference_area_results(
        contest: &Contest,
        results: &[ContestResult],
        sheet_results: &[ContestResult],
    ) -> Result<(VotesByChannel, Result<ContestResult, String>)> {
        let has_complete_electronic_channels =
            results.iter().try_fold(true, |is_complete, area_result| {
                Ok::<bool, Error>(is_complete && has_complete_votes_by_channel(area_result)?)
            })?;
        let mut final_channel_counts = VotesByChannel::new();
        if has_complete_electronic_channels {
            for result in results.iter().chain(sheet_results.iter()) {
                merge_result_votes_by_channel(&mut final_channel_counts, result)?;
            }
        }
        Ok((final_channel_counts, aggregate_from_empty(contest, results)))
    }

    /// Tally::aggregate_results.
    fn aggregate_from_empty(
        contest: &Contest,
        results: &[ContestResult],
    ) -> Result<ContestResult, String> {
        results
            .iter()
            .try_fold(
                ContestResult {
                    contest: contest.clone(),
                    ..ContestResult::default()
                },
                |sum, result| sum.aggregate_checked_channels(result, true),
            )
            .map_err(|error| error.to_string())
    }

    fn ballots_file() -> (PathBuf, Weight) {
        (PathBuf::from("ballots.json"), Weight::default())
    }

    fn added_area_by_area(
        contest: &Contest,
        results: &[ContestResult],
        sheet_results: &[ContestResult],
    ) -> Result<(VotesByChannel, Result<ContestResult, String>)> {
        let mut areas = ContestAreaResults::new(contest, TallyOperation::AggregateResults);
        for result in results {
            areas.add(ballots_file(), 1, 0, vec![], result.clone());
        }
        let counts = areas.channel_counts.finish(sheet_results)?;
        Ok((
            counts,
            aggregate_from_empty(contest, &areas.tally_results.into_tally_results()),
        ))
    }

    /// The comparable form of a result: its candidates sorted by id, since
    /// aggregating lists them in hash map order.
    fn comparable(result: &ContestResult) -> serde_json::Value {
        let mut result = result.clone();
        result
            .candidate_result
            .sort_by(|left, right| left.candidate.id.cmp(&right.candidate.id));
        serde_json::to_value(result).unwrap()
    }

    fn area_result(index: u64, channels: Option<u64>) -> ContestResult {
        ContestResult {
            census: 10 + index,
            total_votes: 4 + index % 3,
            auditable_votes: index % 2,
            total_valid_votes: 3 + index % 3,
            total_blank_votes: 1,
            extended_metrics: Some(ExtendedMetricsContest {
                total_declined_to_vote: 1,
                total_blank_ballots: index,
                votes_by_channel: channels
                    .map(|online| {
                        VotesByChannel::from([
                            (VotingStatusChannel::ONLINE.into(), online),
                            (
                                VotingStatusChannel::KIOSK.into(),
                                4 + index % 3 + index % 2 + 1 - online,
                            ),
                        ])
                    })
                    .unwrap_or_default(),
                ..Default::default()
            }),
            candidate_result: (0..3)
                .filter(|candidate| (index + candidate) % 4 != 0)
                .map(|candidate| CandidateResult {
                    candidate: Candidate {
                        id: format!("candidate-{candidate}"),
                        ..Candidate::default()
                    },
                    percentage_votes: 0.0,
                    total_count: index + candidate,
                })
                .collect(),
            ..ContestResult::default()
        }
    }

    #[test]
    fn area_results_added_one_by_one_are_the_results_added_at_once() {
        let contest = Contest {
            id: "contest".to_string(),
            ..Contest::default()
        };
        let complete: Vec<ContestResult> =
            (0..7).map(|index| area_result(index, Some(2))).collect();
        let mut one_incomplete = complete.clone();
        one_incomplete[3] = area_result(3, None);
        let mut one_invalid = complete.clone();
        one_invalid[5]
            .extended_metrics
            .as_mut()
            .unwrap()
            .votes_by_channel = VotesByChannel::from([(VotingStatusChannel::ONLINE.into(), 1)]);
        let mut invalid_after_incomplete = one_invalid.clone();
        invalid_after_incomplete[2] = area_result(2, None);
        // Without votes by channel, so that the overflow is met adding up
        // the results rather than checking their channels.
        let mut overflowing: Vec<ContestResult> =
            (0..7).map(|index| area_result(index, None)).collect();
        overflowing[4].total_votes = u64::MAX;
        overflowing[4].auditable_votes = 0;
        overflowing[4]
            .extended_metrics
            .as_mut()
            .unwrap()
            .total_declined_to_vote = 0;
        let mut overflowing_channel = complete.clone();
        overflowing_channel[1]
            .extended_metrics
            .as_mut()
            .unwrap()
            .votes_by_channel =
            VotesByChannel::from([(VotingStatusChannel::ONLINE.into(), u64::MAX)]);
        overflowing_channel[1].total_votes = u64::MAX - 2;
        let sheets = vec![area_result(9, Some(1))];

        for (name, results) in [
            ("complete", complete),
            ("one incomplete", one_incomplete),
            ("one invalid", one_invalid),
            ("invalid after incomplete", invalid_after_incomplete),
            ("overflowing", overflowing),
            ("overflowing channel", overflowing_channel),
            ("none", vec![]),
        ] {
            let expected = reference_area_results(&contest, &results, &sheets);
            let actual = added_area_by_area(&contest, &results, &sheets);
            match (expected, actual) {
                (Ok((expected_counts, expected_sum)), Ok((counts, sum))) => {
                    assert_eq!(counts, expected_counts, "{name}");
                    match (expected_sum, sum) {
                        (Ok(expected_sum), Ok(sum)) if results.is_empty() => {
                            assert_eq!(comparable(&sum), comparable(&expected_sum), "{name}")
                        }
                        (Ok(expected_sum), Ok(sum)) => {
                            assert_ne!(expected_sum.total_votes, 0, "{name}");
                            assert_eq!(comparable(&sum), comparable(&expected_sum), "{name}")
                        }
                        (expected_sum, sum) => {
                            assert_eq!(sum.map(|_| ()), expected_sum.map(|_| ()), "{name}")
                        }
                    }
                }
                (expected, actual) => assert_eq!(
                    actual.map(|_| ()).map_err(|error| error.to_string()),
                    expected.map(|_| ()).map_err(|error| error.to_string()),
                    "{name}"
                ),
            }
        }
    }

    #[test]
    fn area_results_are_kept_only_for_an_aggregate_of_them() {
        let contest = Contest::default();
        let acclaimed = Contest {
            is_acclaimed: Some(true),
            ..Contest::default()
        };
        for (contest, operation, kept) in [
            (&contest, TallyOperation::AggregateResults, 1),
            (&contest, TallyOperation::ProcessBallotsAll, 0),
            (&acclaimed, TallyOperation::AggregateResults, 0),
        ] {
            let mut areas = ContestAreaResults::new(contest, operation);
            for index in 0..5 {
                areas.add(ballots_file(), 1, 0, vec![], area_result(index, None));
            }
            assert_eq!(areas.tally_results.into_tally_results().len(), kept);
        }
    }

    fn result_with_candidates(contest: &Contest, ids: &[&str]) -> ContestResult {
        ContestResult {
            contest: contest.clone(),
            candidate_result: ids
                .iter()
                .enumerate()
                .map(|(index, id)| CandidateResult {
                    candidate: Candidate {
                        id: id.to_string(),
                        name: Some("Same name".to_string()),
                        ..Candidate::default()
                    },
                    percentage_votes: 0.0,
                    total_count: index as u64 + 1,
                })
                .collect(),
            ..ContestResult::default()
        }
    }

    #[test]
    fn aggregate_lists_candidates_in_the_contest_order() {
        let configured = ["h", "c", "a", "g", "b", "f", "e", "d"];
        let contest = Contest {
            candidates: configured
                .iter()
                .map(|id| Candidate {
                    id: id.to_string(),
                    ..Candidate::default()
                })
                .collect(),
            ..Contest::default()
        };
        let left = result_with_candidates(&contest, &["a", "b", "c", "d", "y"]);
        let right = result_with_candidates(&contest, &["x", "e", "f", "g", "h", "a"]);

        for _ in 0..20 {
            let ids: Vec<String> = left
                .aggregate(&right, true)
                .expect("aggregate")
                .candidate_result
                .into_iter()
                .map(|result| result.candidate.id)
                .collect();
            assert_eq!(ids, ["h", "c", "a", "g", "b", "f", "e", "d", "x", "y"]);
        }
    }
}
