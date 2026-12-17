// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::lot::{Lot, LotBook, LotSeed, LotSeedRecord, LotTie, LOT_ALGORITHM, OUTPUT_LOT_FILE};
use super::tally::{self, BallotsFile};
use super::tie_break::{self, TieBreak};
use crate::pipes::{
    decode_ballots::OUTPUT_DECODED_BALLOTS_FILE,
    do_tally::counting_algorithm::utils::{
        get_area_tally_operation, get_area_weight, get_contest_tally_operation,
    },
    error::{Error, Result},
    pipe_inputs::{
        list_batch_files, PipeInputs, PREFIX_CONTEST, PREFIX_ELECTION, PREFIX_TALLY_SHEET,
    },
    pipe_name::PipeName,
    pipe_name::PipeNameOutputDir,
    Pipe,
};

use crate::utils::HasId;
use rayon::prelude::*;
use sequent_core::{
    ballot::{BallotStyle, Candidate},
    ballot_style,
    services::area_tree::TreeNodeArea,
    sqlite::election_event,
    types::ceremonies::{ScopeOperation, TallyOperation},
    types::hasura::core::TallySheet,
    types::participation::VotesByChannel,
    types::tally_sheets::VotingChannel,
    util::path::{get_folder_name, list_subfolders},
};
use sequent_core::{
    ballot::{Contest, Weight},
    services::area_tree::TreeNode,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use tracing::{debug, event, info, instrument, Level, Value as TracingValue};
use uuid::Uuid;

pub const OUTPUT_CONTEST_RESULT_FILE: &str = "contest_result.json";
pub const OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER: &str = "aggregate";
pub const INPUT_TALLY_SHEET_FILE: &str = "tally-sheet.json";
pub const OUTPUT_BREAKDOWNS_FOLDER: &str = "breakdowns";

pub struct DoTally {
    pub pipe_inputs: PipeInputs,
}

/// The do-tally pipe's configuration.
#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct PipeConfigDoTally {
    /// The seed every lot of the tally is drawn from, 64 hexadecimal digits
    /// (`lot.rs`). Give the seed a tally recorded (`velvet-do-tally/lot.json`)
    /// to redo its draws. Without it velvet takes a seed from the operating
    /// system's CSPRNG when the tally runs.
    #[serde(default)]
    pub lot_seed: Option<LotSeed>,
    /// Ties earlier tallies of the election settled by lot (the `ties` of
    /// their `lot.json`, `lot.rs`): the same tie keeps the candidates drawn
    /// then, and every other tie is drawn from this tally's seed. Give a
    /// tally's recorded `carried_ties` with its seed to replay it.
    #[serde(default)]
    pub carried_ties: Vec<LotTie>,
}

impl DoTally {
    #[instrument(skip_all, name = "DoTally::new")]
    pub fn new(pipe_inputs: PipeInputs) -> Self {
        Self { pipe_inputs }
    }

    /// The pipe's configuration; none (or null) is the default.
    pub fn get_config(&self) -> Result<PipeConfigDoTally> {
        let value = self
            .pipe_inputs
            .stage
            .pipe_config(Some(PipeName::DoTally))
            .and_then(|pipe_config| pipe_config.config)
            .filter(|value| !value.is_null());
        Ok(value
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default())
    }

    /// The tally's lots: its seed and where it came from (the configuration,
    /// or else the operating system now) and the ties it carries, checked.
    pub fn lot_book(&self) -> Result<(LotSeedRecord, Arc<LotBook>)> {
        let config = self.get_config()?;
        let (seed, source) = match config.lot_seed {
            Some(seed) => (seed, "config"),
            None => (LotSeed::from_os().map_err(Error::UnexpectedError)?, "os"),
        };
        let book = LotBook::new(seed, config.carried_ties).map_err(Error::UnexpectedError)?;
        let record = LotSeedRecord {
            algorithm: LOT_ALGORITHM.to_string(),
            seed,
            source: source.to_string(),
            carried_ties: book.carried().to_vec(),
            ties: Vec::new(),
        };
        Ok((record, Arc::new(book)))
    }
}

/// The lot scope of a contest's results: the path of the contest's folder
/// under the do-tally output, from the election on.
fn lot_scope(election_id: &Uuid, contest_id: &Uuid) -> String {
    format!("{PREFIX_ELECTION}{election_id}/{PREFIX_CONTEST}{contest_id}")
}

/// The result the folder `folder` of the do-tally output `output_dir` holds,
/// as lots record it (`LotRecord::result`): the folder's path in the output.
fn result_name(output_dir: &Path, folder: &Path) -> String {
    folder
        .strip_prefix(output_dir)
        .unwrap_or(folder)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The lots of the result in `folder` of the do-tally output `output_dir`,
/// in the contest's `scope`.
fn result_lot(book: &Arc<LotBook>, scope: &str, output_dir: &Path, folder: &Path) -> Lot {
    book.stream(scope, result_name(output_dir, folder))
}

/// Settles a tie for the last seats of `result`, written to `folder` of the
/// do-tally output `output_dir`, by the contest's policy, drawing any lot
/// from `book` (`tie_break::decide`).
fn decide_seats(
    result: &mut ContestResult,
    book: &Arc<LotBook>,
    scope: &str,
    output_dir: &Path,
    folder: &Path,
) {
    tie_break::decide(result, &mut result_lot(book, scope, output_dir, folder));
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

/// The decoded ballots files of one area, each with the weight and multiplier
/// its ballots count with. An area whose ballots were split into weight batches
/// has one file per batch; any other has the one file it always had, which
/// `create_tally` reports and skips if it was never written.
fn area_ballots_files(area_dir: &Path, weight: Weight) -> Result<Vec<BallotsFile>> {
    let mut files = list_batch_files(area_dir, OUTPUT_DECODED_BALLOTS_FILE)?;
    if !files.iter().any(|(_, multiplier)| *multiplier == 1) {
        files.insert(0, (area_dir.join(OUTPUT_DECODED_BALLOTS_FILE), 1));
    }
    Ok(files
        .into_iter()
        .map(|(path, multiplier)| BallotsFile {
            path,
            weight,
            multiplier,
        })
        .collect())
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
        book: &Arc<LotBook>,
        scope: &str,
        output_dir: &Path,
    ) -> Result<()> {
        let base_breakdown_path = base_file_path.join(OUTPUT_BREAKDOWNS_FOLDER);
        let mut breakdown_map: HashMap<VotingChannel, ContestResult> = HashMap::new();

        for (contest_result, tally_sheet) in tally_sheet_results {
            let channel: VotingChannel = tally_sheet.channel.clone().into();

            let aggregate = match breakdown_map.get(&channel) {
                Some(current_result) => current_result.aggregate(contest_result, true)?,
                None => contest_result.clone(),
            };
            breakdown_map.insert(channel, aggregate);
        }

        for (channel, mut contest_result) in breakdown_map {
            let breakdown_folder_path = base_breakdown_path.join(&channel.to_string());
            decide_seats(
                &mut contest_result,
                book,
                scope,
                output_dir,
                &breakdown_folder_path,
            );
            fs::create_dir_all(&breakdown_folder_path)?;
            let breakdown_file_path = breakdown_folder_path.join(OUTPUT_CONTEST_RESULT_FILE);
            debug!("breakdown_file_path: {}", breakdown_file_path.display());
            let contest_result_file = fs::File::create(&breakdown_file_path)?;
            serde_json::to_writer(contest_result_file, &contest_result)?;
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

    let total = add_count(result.total_votes, result.auditable_votes, "participation")?;
    Ok(add_count(total, declined, "participation")?)
}

fn merge_votes_by_channel(aggregate: &mut VotesByChannel, counts: &VotesByChannel) -> Result<()> {
    for (channel, count) in counts {
        let current = aggregate.entry(channel.clone()).or_default();
        *current = add_count(*current, *count, "votes by channel").map_err(|error| {
            Error::UnexpectedError(format!(
                "Voting channel count overflow for {channel}: {error}"
            ))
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
            add_count(total, *count, "votes over all channels")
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

        // Every lot of the tally is drawn from this seed, recorded before
        // anything is counted.
        let (mut lot_record, book) = self.lot_book()?;
        fs::create_dir_all(&output_dir_base)?;
        let lot_file = fs::File::create(output_dir_base.join(OUTPUT_LOT_FILE))?;
        serde_json::to_writer_pretty(lot_file, &lot_record)?;

        for election_input in &self.pipe_inputs.election_list {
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
                    // Every lot of the contest's results is drawn in its scope.
                    let contest_scope =
                        lot_scope(&election_id_for_contest, &contest_id_for_contest);

                    // --- Start of logic for a single contest ---
                    let _areas_info: Vec<TreeNodeArea> = contest_input // Renamed, original `areas` was unused after info
                        .area_list
                        .iter()
                        .map(|area| (&area.area).into())
                        .collect();
                    info!(
                        "areas for contest {}: {:?}",
                        contest_id_for_contest, _areas_info
                    );

                    let areas_tree = Arc::new(
                        TreeNode::<()>::from_areas(election_input.areas.clone()).map_err(
                            |err| {
                                Error::UnexpectedError(format!(
                                    "Error building area tree for contest {}: {:?}",
                                    contest_id_for_contest, err
                                ))
                            },
                        )?,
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

                    // Parallelize processing for each area within this contest
                    let area_processing_results: Result<Vec<_>, Error> = contest_input
                        .area_list
                        .par_iter()
                        .map(|area_input| {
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

                            // Create aggregate tally from children areas
                            let Some(area_tree_node) =
                                areas_tree.as_ref().find_area(&area_input.id.to_string())
                            else {
                                return Err(Error::UnexpectedError(format!(
                                    "Error finding area {} in areas tree for contest {}",
                                    area_input.id, contest_id
                                )));
                            };
                            let children_areas = area_tree_node.get_all_children();
                            let num_children_areas = children_areas
                                .iter()
                                .filter(|child| child.id != area_input.id.to_string())
                                .count();

                            let area_op = get_area_tally_operation(
                                &election_input.ballot_styles,
                                contest_object.get_counting_algorithm(),
                                &area_input.id,
                            );

                            if num_children_areas > 0usize {
                                let base_aggregate_path = base_output_path
                                    .join(OUTPUT_CONTEST_RESULT_AREA_CHILDREN_AGGREGATE_FOLDER);
                                fs::create_dir_all(&base_aggregate_path)?;

                                let census_size: u64 = children_areas
                                    .iter()
                                    .filter_map(|child_area| {
                                        census_map.get(&child_area.id).copied()
                                    })
                                    .try_fold(0u64, |total, census| {
                                        add_count(total, census, "census")
                                    })?;
                                let auditable_votes_size: u64 = children_areas
                                    .iter()
                                    .filter_map(|child_area| {
                                        auditable_votes_map.get(&child_area.id).copied()
                                    })
                                    .try_fold(0u64, |total, auditable_votes| {
                                        add_count(total, auditable_votes, "auditable votes")
                                    })?;

                                let mut children_area_files: Vec<BallotsFile> = vec![];
                                for child_area in &children_areas {
                                    let child_area_id =
                                        Uuid::parse_str(&child_area.id).map_err(|err| {
                                            Error::UnexpectedError(format!(
                                                "Uuid parse error: {err:?}"
                                            ))
                                        })?;

                                    let child_area_weight = get_area_weight(
                                        &election_input.ballot_styles,
                                        &child_area_id,
                                    );

                                    children_area_files.extend(area_ballots_files(
                                        &PipeInputs::build_path(
                                            &input_dir,
                                            &election_id,
                                            Some(&contest_id),
                                            Some(&child_area_id),
                                        ),
                                        child_area_weight,
                                    )?);
                                }

                                let counting_algorithm = tally::create_tally(
                                    &contest_object,
                                    ScopeOperation::Area(area_op), // The operation of the parent area is used in the aggregate of its children, this makes sense so that each child has the same data available
                                    children_area_files,
                                    census_size,
                                    auditable_votes_size,
                                    vec![],
                                    vec![],
                                    Some(result_lot(
                                        &book,
                                        &contest_scope,
                                        &output_dir,
                                        &base_aggregate_path,
                                    )),
                                )
                                .map_err(|e| Error::UnexpectedError(e.to_string()))?;
                                let mut aggregate_result: ContestResult = counting_algorithm
                                    .tally()
                                    .map_err(|e| Error::UnexpectedError(e.to_string()))?;

                                let (electronic_channel_counts, all_channel_inputs_present) =
                                    aggregate_area_votes_by_channel(
                                        children_areas.iter().map(|area| area.id.as_str()),
                                        &votes_by_channel_map,
                                    )?;
                                set_votes_by_channel(
                                    &mut aggregate_result,
                                    electronic_channel_counts,
                                );
                                let has_complete_electronic_channels = if all_channel_inputs_present
                                {
                                    validate_complete_votes_by_channel(&aggregate_result)?;
                                    true
                                } else {
                                    participation_total(&aggregate_result)? == 0
                                };

                                let mut aggregate_tally_sheet_results = vec![];
                                for child_area in &children_areas {
                                    let child_area_id =
                                        Uuid::parse_str(&child_area.id).map_err(|error| {
                                            Error::UnexpectedError(format!(
                                                "Uuid parse error: {error:?}"
                                            ))
                                        })?;
                                    let child_tally_sheets_dir = PipeInputs::build_path(
                                        &tally_sheets_dir,
                                        &election_id,
                                        Some(&contest_id),
                                        Some(&child_area_id),
                                    );
                                    aggregate_tally_sheet_results.extend(load_tally_sheet_results(
                                        &child_tally_sheets_dir,
                                        &contest_object,
                                    )?);
                                }

                                aggregate_result = aggregate_tally_sheet_results.iter().try_fold(
                                    aggregate_result,
                                    |result, (tally_sheet_result, _)| {
                                        result.aggregate(tally_sheet_result, false)
                                    },
                                )?;
                                if !has_complete_electronic_channels {
                                    set_votes_by_channel(
                                        &mut aggregate_result,
                                        VotesByChannel::new(),
                                    );
                                }
                                validate_votes_by_channel(&aggregate_result)?;
                                decide_seats(
                                    &mut aggregate_result,
                                    &book,
                                    &contest_scope,
                                    &output_dir,
                                    &base_aggregate_path,
                                );

                                let file_path =
                                    base_aggregate_path.join(OUTPUT_CONTEST_RESULT_FILE);
                                let file = fs::File::create(file_path)?;
                                serde_json::to_writer_pretty(file, &aggregate_result)?;
                                // Using pretty for readability
                            }

                            let area_weight =
                                get_area_weight(&election_input.ballot_styles, &area_input.id);
                            let area_files = area_ballots_files(&base_input_path, area_weight)?;

                            // Create area tally
                            let counting_algorithm_area = tally::create_tally(
                                &contest_object,
                                ScopeOperation::Area(area_op),
                                area_files.clone(),
                                area_input.census,
                                area_input.auditable_votes,
                                vec![],
                                vec![],
                                Some(result_lot(
                                    &book,
                                    &contest_scope,
                                    &output_dir,
                                    &base_output_path,
                                )),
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
                                let output_tally_sheets_file_path = output_tally_sheets_folder_path
                                    .join(OUTPUT_CONTEST_RESULT_FILE);
                                let contest_result_file_sheet =
                                    fs::File::create(&output_tally_sheets_file_path)?;
                                let mut contest_result_sheet = contest_result_sheet.clone();
                                decide_seats(
                                    &mut contest_result_sheet,
                                    &book,
                                    &contest_scope,
                                    &output_dir,
                                    &output_tally_sheets_folder_path,
                                );
                                serde_json::to_writer_pretty(
                                    contest_result_file_sheet,
                                    &contest_result_sheet,
                                )?;
                            }

                            let mut area_result_with_tally_sheets =
                                area_specific_tally_sheet_results.iter().try_fold(
                                    area_tally_results.clone(),
                                    |result, (tally_sheet_result, _)| {
                                        result.aggregate(tally_sheet_result, false)
                                    },
                                )?;
                            if !has_complete_electronic_channels {
                                set_votes_by_channel(
                                    &mut area_result_with_tally_sheets,
                                    VotesByChannel::new(),
                                );
                            }
                            validate_votes_by_channel(&area_result_with_tally_sheets)?;
                            decide_seats(
                                &mut area_result_with_tally_sheets,
                                &book,
                                &contest_scope,
                                &output_dir,
                                &base_output_path,
                            );

                            fs::create_dir_all(&base_output_path)?;
                            let file_path_area = base_output_path.join(OUTPUT_CONTEST_RESULT_FILE);
                            let file_area = fs::File::create(file_path_area)?;
                            serde_json::to_writer_pretty(
                                file_area,
                                &area_result_with_tally_sheets,
                            )?;

                            // Return data needed for final aggregation for the contest
                            Ok((
                                area_files,
                                area_input.census,
                                area_input.auditable_votes,
                                area_specific_tally_sheet_results,
                                area_tally_results,
                            ))
                        })
                        .collect(); // Collects Result<Vec<(PathBuf, u64, u64, Vec<_>)>, Error>

                    let collected_area_outputs = area_processing_results?; // Propagate error if any area failed

                    // Aggregate results from parallel area processing
                    let mut contest_ballot_files: Vec<BallotsFile> = vec![];
                    let mut sum_census: u64 = 0;
                    let mut sum_auditable_votes: u64 = 0;
                    let mut tally_sheet_results_for_contest: Vec<(ContestResult, TallySheet)> =
                        vec![];
                    let mut area_tally_results_for_contest: Vec<ContestResult> = vec![];

                    for (
                        ballot_files,
                        census,
                        auditable_votes_val,
                        sheet_results,
                        area_tally_results,
                    ) in collected_area_outputs
                    {
                        contest_ballot_files.extend(ballot_files);
                        sum_census = add_count(sum_census, census, "census")?;
                        sum_auditable_votes =
                            add_count(sum_auditable_votes, auditable_votes_val, "auditable votes")?;
                        tally_sheet_results_for_contest.extend(sheet_results);
                        area_tally_results_for_contest.push(area_tally_results);
                    }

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
                        &book,
                        &contest_scope,
                        &output_dir,
                    )?;

                    let final_only_sheet_results: Vec<ContestResult> =
                        tally_sheet_results_for_contest
                            .iter()
                            .map(|(res, _)| res.clone())
                            .collect();
                    let has_complete_electronic_channels = area_tally_results_for_contest
                        .iter()
                        .try_fold(true, |is_complete, area_result| {
                            Ok::<bool, Error>(
                                is_complete && has_complete_votes_by_channel(area_result)?,
                            )
                        })?;
                    let mut final_channel_counts = VotesByChannel::new();
                    if has_complete_electronic_channels {
                        for result in area_tally_results_for_contest
                            .iter()
                            .chain(final_only_sheet_results.iter())
                        {
                            merge_result_votes_by_channel(&mut final_channel_counts, result)?;
                        }
                    }

                    // Create final contest tally
                    let final_counting_algorithm = tally::create_tally(
                        &contest_object,
                        ScopeOperation::Contest(contest_op),
                        contest_ballot_files,
                        sum_census,
                        sum_auditable_votes,
                        final_only_sheet_results,
                        area_tally_results_for_contest,
                        Some(result_lot(
                            &book,
                            &contest_scope,
                            &output_dir,
                            &contest_output_dir_path,
                        )),
                    )
                    .map_err(|e| Error::UnexpectedError(e.to_string()))?;
                    let mut final_res = final_counting_algorithm
                        .tally()
                        .map_err(|e| Error::UnexpectedError(e.to_string()))?;
                    set_votes_by_channel(&mut final_res, final_channel_counts);
                    validate_votes_by_channel(&final_res)?;
                    decide_seats(
                        &mut final_res,
                        &book,
                        &contest_scope,
                        &output_dir,
                        &contest_output_dir_path,
                    );

                    let final_contest_result_file_path =
                        contest_output_dir_path.join(OUTPUT_CONTEST_RESULT_FILE);
                    let final_file = fs::File::create(final_contest_result_file_path)?;
                    serde_json::to_writer_pretty(final_file, &final_res)?; // Using pretty

                    Ok(()) // Result for this contest's processing
                })
                .collect::<Result<Vec<()>, Error>>()?; // Collect results from parallel contest processing
        }
        // Every tie settled by lot, for a later tally to carry.
        lot_record.ties = book.settled();
        let lot_file = fs::File::create(output_dir_base.join(OUTPUT_LOT_FILE))?;
        serde_json::to_writer_pretty(lot_file, &lot_record)?;
        Ok(())
    }
}

/// The largest count a tally produces: 2^53 - 1, the largest integer a JSON
/// number holds exactly. The portals read results as JSON numbers (from
/// Hasura) or JavaScript numbers (from SQLite), so a larger count would be
/// shown rounded. Reaching it takes over two million voters at the maximum
/// vote weight.
pub const MAX_COUNT: u64 = sequent_core::services::tally_sheet_validation::MAX_TALLY_COUNT;

/// A count above [`MAX_COUNT`]. Returned instead of wrapping or rounding,
/// which would publish a wrong count as if it were right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CountOverflow(pub &'static str);

impl std::fmt::Display for CountOverflow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Counting {} went past {MAX_COUNT}, the largest count published exactly",
            self.0
        )
    }
}

impl std::error::Error for CountOverflow {}

impl From<CountOverflow> for Error {
    fn from(error: CountOverflow) -> Self {
        Error::UnexpectedError(error.to_string())
    }
}

fn bounded(count: Option<u64>, what: &'static str) -> Result<u64, CountOverflow> {
    count
        .filter(|count| *count <= MAX_COUNT)
        .ok_or(CountOverflow(what))
}

/// `left + right`, failing past [`MAX_COUNT`]. `what` names the count.
pub fn add_count(left: u64, right: u64, what: &'static str) -> Result<u64, CountOverflow> {
    bounded(left.checked_add(right), what)
}

/// `left * right`, failing past [`MAX_COUNT`]. `what` names the count.
pub fn multiply_count(left: u64, right: u64, what: &'static str) -> Result<u64, CountOverflow> {
    bounded(left.checked_mul(right), what)
}

/// `count` itself, failing past [`MAX_COUNT`]. `what` names the count.
pub fn exact_count(count: u64, what: &'static str) -> Result<u64, CountOverflow> {
    bounded(Some(count), what)
}

/// `count` as stored in a signed 64-bit column, failing past [`MAX_COUNT`]
/// instead of storing a negative or rounded figure. `what` names the count.
pub fn stored_count(count: u64, what: &'static str) -> Result<i64, CountOverflow> {
    i64::try_from(exact_count(count, what)?).map_err(|_| CountOverflow(what))
}

/// `total + count * multiplier`, failing past [`MAX_COUNT`]: adds `count` for
/// each of `multiplier` identical ballots. `what` names the count.
pub fn add_multiplied(
    total: u64,
    count: u64,
    multiplier: u64,
    what: &'static str,
) -> Result<u64, CountOverflow> {
    add_count(total, multiply_count(count, multiplier, what)?, what)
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

    pub fn aggregate(
        &self,
        other: &ExplicitImplicitCount,
    ) -> Result<ExplicitImplicitCount, CountOverflow> {
        let aggregate = ExplicitImplicitCount {
            explicit: add_count(self.explicit, other.explicit, "explicit count")?,
            implicit: add_count(self.implicit, other.implicit, "implicit count")?,
        };
        // `total()` adds the two fields: keep that sum a count published exactly too.
        add_count(
            aggregate.explicit,
            aggregate.implicit,
            "explicit and implicit count",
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

    #[instrument]
    pub fn aggregate(&self, other: &InvalidVotes) -> Result<InvalidVotes, CountOverflow> {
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

    #[instrument]
    pub fn aggregate(&self, other: &BlankVotes) -> Result<BlankVotes, CountOverflow> {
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
    #[instrument(skip_all)]
    pub fn aggregate(
        &self,
        other: &ExtendedMetricsContest,
    ) -> Result<ExtendedMetricsContest, CountOverflow> {
        let mut result = self.clone();
        for count in result.votes_by_channel.values() {
            exact_count(*count, "votes by channel")?;
        }
        result.over_votes = add_count(result.over_votes, other.over_votes, "over votes")?;
        result.under_votes = add_count(result.under_votes, other.under_votes, "under votes")?;
        result.votes_actually =
            add_count(result.votes_actually, other.votes_actually, "actual votes")?;
        result.expected_votes = add_count(
            result.expected_votes,
            other.expected_votes,
            "expected votes",
        )?;
        result.total_ballots = add_count(result.total_ballots, other.total_ballots, "ballots")?;
        result.total_weight = add_count(result.total_weight, other.total_weight, "total weight")?;
        result.total_declined_to_vote = add_count(
            result.total_declined_to_vote,
            other.total_declined_to_vote,
            "declined ballots",
        )?;
        result.total_blank_ballots = add_count(
            result.total_blank_ballots,
            other.total_blank_ballots,
            "blank ballots",
        )?;
        for (channel, count) in &other.votes_by_channel {
            let current = result.votes_by_channel.entry(channel.clone()).or_default();
            *current = add_count(*current, *count, "votes by channel")?;
        }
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
    /// How a tie for the last seats of a count was settled, or that it
    /// waits for an external procedure (`tie_break.rs`). None without such a
    /// tie, and for results with instant-runoff rounds, whose
    /// `process_results` record their own ties.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tie_break: Option<TieBreak>,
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

    /// Adds `other` to this result. Fails rather than wrapping or rounding if
    /// any count, candidate total or the weight they are a percentage of
    /// passes [`MAX_COUNT`], including a candidate only one side has.
    #[instrument(skip_all)]
    pub fn aggregate(
        &self,
        other: &ContestResult,
        add_census: bool,
    ) -> Result<ContestResult, CountOverflow> {
        let mut aggregate = self.clone();
        // A tie break settles the counts it was decided on, not their sum.
        aggregate.tie_break = None;
        if add_census {
            aggregate.census = add_count(aggregate.census, other.census, "census")?;
        }
        let aggregate_metrics = aggregate.extended_metrics.take().unwrap_or_default();
        aggregate.extended_metrics =
            Some(aggregate_metrics.aggregate(&other.extended_metrics.clone().unwrap_or_default())?);
        aggregate.auditable_votes = add_count(
            aggregate.auditable_votes,
            other.auditable_votes,
            "auditable votes",
        )?;
        aggregate.total_votes = add_count(aggregate.total_votes, other.total_votes, "votes")?;
        aggregate.total_valid_votes = add_count(
            aggregate.total_valid_votes,
            other.total_valid_votes,
            "valid votes",
        )?;
        aggregate.total_invalid_votes = add_count(
            aggregate.total_invalid_votes,
            other.total_invalid_votes,
            "invalid votes",
        )?;
        aggregate.total_blank_votes = add_count(
            aggregate.total_blank_votes,
            other.total_blank_votes,
            "blank votes",
        )?;
        aggregate.blank_votes = aggregate.blank_votes.aggregate(&other.blank_votes)?;
        aggregate.invalid_votes = aggregate.invalid_votes.aggregate(&other.invalid_votes)?;

        let mut candidate_map: HashMap<String, CandidateResult> = HashMap::new();

        for candidate_result in &self.candidate_result {
            exact_count(candidate_result.total_count, "candidate votes")?;
            candidate_map.insert(
                candidate_result.candidate.id.clone(),
                candidate_result.clone(),
            );
        }

        for candidate_result in &other.candidate_result {
            match candidate_map.get_mut(&candidate_result.candidate.id) {
                Some(entry) => {
                    entry.total_count = add_count(
                        entry.total_count,
                        candidate_result.total_count,
                        "candidate votes",
                    )?;
                }
                None => {
                    exact_count(candidate_result.total_count, "candidate votes")?;
                    candidate_map.insert(
                        candidate_result.candidate.id.clone(),
                        candidate_result.clone(),
                    );
                }
            }
        }

        aggregate.candidate_result = candidate_map.into_values().collect();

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
        ballot::VotingStatusChannel, types::participation::ParticipationChannel,
        types::tally_sheets::VotingChannel as TallySheetVotingChannel,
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

        let aggregate = left.aggregate(&right).unwrap();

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

        let aggregate = left.aggregate(&right).unwrap();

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
            .unwrap();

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
    fn counts_stop_at_the_largest_integer_a_json_number_holds_exactly() {
        assert_eq!(MAX_COUNT, 9_007_199_254_740_991);
        assert_eq!(add_count(MAX_COUNT - 1, 1, "votes"), Ok(MAX_COUNT));
        assert_eq!(
            add_count(MAX_COUNT, 1, "votes"),
            Err(CountOverflow("votes"))
        );
        assert_eq!(multiply_count(1 << 31, 1 << 21, "votes"), Ok(1 << 52));
        assert_eq!(
            multiply_count(1 << 31, 1 << 22, "votes"),
            Err(CountOverflow("votes"))
        );
    }

    #[test]
    fn a_stored_count_is_exact_or_an_error() {
        assert_eq!(stored_count(0, "votes"), Ok(0));
        assert_eq!(stored_count(MAX_COUNT, "votes"), Ok(9_007_199_254_740_991));
        assert_eq!(
            stored_count(MAX_COUNT + 1, "votes"),
            Err(CountOverflow("votes"))
        );
        assert_eq!(stored_count(u64::MAX, "votes"), Err(CountOverflow("votes")));
    }

    #[test]
    fn merging_a_channel_count_past_the_largest_exact_count_is_an_error() {
        let counts = VotesByChannel::from([(
            ParticipationChannel::CastVote(VotingStatusChannel::ONLINE),
            MAX_COUNT,
        )]);
        let mut aggregate = counts.clone();

        assert!(merge_votes_by_channel(&mut aggregate, &counts).is_err());
    }

    #[test]
    fn aggregating_a_candidate_seen_once_past_the_largest_exact_count_is_an_error() {
        let past_the_bound = ContestResult {
            candidate_result: vec![CandidateResult {
                candidate: Candidate {
                    id: "candidate".to_string(),
                    ..Candidate::default()
                },
                percentage_votes: 100.0,
                total_count: MAX_COUNT + 1,
            }],
            ..ContestResult::default()
        };
        let empty = ContestResult::default();

        assert_eq!(
            empty.aggregate(&past_the_bound, false).err(),
            Some(CountOverflow("candidate votes"))
        );
        assert_eq!(
            past_the_bound.aggregate(&empty, false).err(),
            Some(CountOverflow("candidate votes"))
        );
    }

    #[test]
    fn a_channel_count_past_the_largest_exact_count_names_its_channel() {
        let channel = ParticipationChannel::from(TallySheetVotingChannel::PAPER);
        let mut aggregate = VotesByChannel::from([(channel.clone(), MAX_COUNT)]);

        let error = merge_votes_by_channel(
            &mut aggregate,
            &VotesByChannel::from([(channel.clone(), 1)]),
        )
        .expect_err("a channel count past the bound must be rejected");

        let message = error.to_string();
        assert!(
            message.contains("Voting channel count overflow for PAPER"),
            "{message}"
        );
        assert!(message.contains(&MAX_COUNT.to_string()), "{message}");
        assert_eq!(aggregate[&channel], MAX_COUNT);
    }

    #[test]
    fn aggregating_a_channel_seen_once_past_the_largest_exact_count_is_an_error() {
        let past_the_bound = ExtendedMetricsContest {
            votes_by_channel: VotesByChannel::from([(
                ParticipationChannel::CastVote(VotingStatusChannel::ONLINE),
                MAX_COUNT + 1,
            )]),
            ..Default::default()
        };

        assert_eq!(
            past_the_bound
                .aggregate(&ExtendedMetricsContest::default())
                .err(),
            Some(CountOverflow("votes by channel"))
        );
    }

    #[test]
    fn aggregating_a_candidate_total_that_would_wrap_is_an_error() {
        let candidate = Candidate {
            id: "candidate".to_string(),
            ..Candidate::default()
        };
        let result = ContestResult {
            candidate_result: vec![CandidateResult {
                candidate,
                percentage_votes: 100.0,
                total_count: u64::MAX,
            }],
            ..ContestResult::default()
        };

        assert_eq!(
            result.aggregate(&result, false).err(),
            Some(CountOverflow("candidate votes"))
        );
    }

    #[test]
    fn aggregating_a_total_weight_that_would_wrap_is_an_error() {
        let result = ContestResult {
            extended_metrics: Some(ExtendedMetricsContest {
                total_weight: u64::MAX,
                ..Default::default()
            }),
            ..ContestResult::default()
        };

        assert_eq!(
            result.aggregate(&result, false).err(),
            Some(CountOverflow("total weight"))
        );
    }

    #[test]
    fn an_area_reads_one_ballots_file_per_weight_batch() {
        let dir = tempdir().expect("temporary area directory");
        for name in [
            OUTPUT_DECODED_BALLOTS_FILE,
            "decoded_ballots__x2.json",
            "decoded_ballots__x65536.json",
        ] {
            fs::write(dir.path().join(name), "[]").expect("decoded ballots file");
        }
        let weight = Weight::default();

        assert_eq!(
            area_ballots_files(dir.path(), weight).unwrap(),
            vec![
                BallotsFile {
                    path: dir.path().join(OUTPUT_DECODED_BALLOTS_FILE),
                    weight,
                    multiplier: 1,
                },
                BallotsFile {
                    path: dir.path().join("decoded_ballots__x2.json"),
                    weight,
                    multiplier: 2,
                },
                BallotsFile {
                    path: dir.path().join("decoded_ballots__x65536.json"),
                    weight,
                    multiplier: 65_536,
                },
            ]
        );
    }

    #[test]
    fn an_unweighted_area_still_reads_its_one_file() {
        // Also when it was never written: `create_tally` reports and skips a
        // missing file, exactly as before weight batches existed.
        let dir = tempdir().expect("temporary area directory");
        let weight = Weight::default();
        assert_eq!(
            area_ballots_files(dir.path(), weight).unwrap(),
            vec![BallotsFile::new(
                dir.path().join(OUTPUT_DECODED_BALLOTS_FILE),
                weight
            )]
        );
    }

    #[test]
    fn explicit_implicit_aggregate_rejects_a_total_beyond_the_counter_range() {
        let left = ExplicitImplicitCount::new(MAX_COUNT, 0);
        let right = ExplicitImplicitCount::new(0, 1);

        assert!(left.aggregate(&right).is_err());
        assert!(InvalidVotes(left).aggregate(&InvalidVotes(right)).is_err());
        assert!(BlankVotes(left).aggregate(&BlankVotes(right)).is_err());
        let sum = ExplicitImplicitCount::new(2, 3)
            .aggregate(&ExplicitImplicitCount::new(4, 5))
            .expect("a small aggregate fits");
        assert_eq!(sum.total(), 14);
    }
}
