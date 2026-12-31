// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use rusqlite::Connection;
use sequent_core::types::hasura::core::{Area, TallySession};
use sequent_core::types::results::{
    ResultsAreaContest, ResultsAreaContestCandidate, ResultsContest, ResultsContestCandidate,
    ResultsElection, EXTENDED_METRICS, PROCESS_RESULTS,
};
use serde_json::json;
use tempfile::{NamedTempFile, TempPath};
use tracing::info;
use uuid::Uuid;
use walkdir::WalkDir;

use crate::cli::state::Stage;
use crate::pipes::decode_ballots::OUTPUT_DECODED_BALLOTS_FILE;
use crate::pipes::do_tally::stored_count;
use crate::pipes::generate_reports::{
    ElectionReportDataComputed, ElectionResults, GenerateReports, ReportDataComputed,
};
use crate::pipes::pipe_inputs::{self, ensure_unbatched, PipeInputs};
use crate::pipes::pipe_name::{PipeName, PipeNameOutputDir};
use crate::pipes::Pipe;
use core::cmp;
use sequent_core::sqlite::results_area_contest::create_results_area_contests_sqlite;
use sequent_core::sqlite::results_area_contest_candidate::create_results_area_contest_candidates_sqlite;
use sequent_core::sqlite::results_contest::create_results_contest_sqlite;
use sequent_core::sqlite::results_contest_candidate::create_results_contest_candidates_sqlite;
use sequent_core::sqlite::results_election::create_results_election_sqlite;
use sequent_core::sqlite::results_event::create_results_event_sqlite;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{instrument, warn};

use tokio::runtime::Runtime;

use crate::{
    pipes::error::{Error, Result},
    utils::parse_file,
};

use anyhow::anyhow;
use anyhow::Context;
use rusqlite::Transaction as SqliteTransaction;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct PipeConfigGenerateDatabase {
    pub include_decoded_ballots: bool,
    pub tenant_id: String,
    pub election_event_id: String,
    pub database_filename: String,
}

impl PipeConfigGenerateDatabase {
    #[instrument(skip_all, name = "PipeConfigGenerateDatabase::new")]
    pub fn new() -> Self {
        Self::default()
    }
}

pub const DATABASE_FILENAME: &str = "results.db";

#[derive(Debug)]
pub struct GenerateDatabase {
    /// Reads the reports this pipe stores. It holds the pipe inputs, read
    /// once: they used to be read a second time, configs of every area
    /// included, just to read the reports.
    pub reports: GenerateReports,
    /// This pipe's stage, which picks its own config.
    pub stage: Stage,
    pub input_dir: PathBuf,
    pub output_dir: PathBuf,
}

impl GenerateDatabase {
    #[instrument(skip_all, name = "GenerateDatabase::new")]
    pub fn new(mut pipe_inputs: PipeInputs) -> Self {
        let input_dir = pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::GenerateReports.as_ref());
        let output_dir = pipe_inputs
            .cli
            .output_dir
            .as_path()
            .join(PipeNameOutputDir::GenerateDatabase.as_ref());

        // The reports are read as the reports pipe reads them, with its config.
        let stage = pipe_inputs.stage.clone();
        pipe_inputs.stage.current_pipe = Some(PipeName::GenerateReports);

        Self {
            reports: GenerateReports::new(pipe_inputs),
            stage,
            input_dir,
            output_dir,
        }
    }

    #[instrument(skip_all)]
    pub fn get_config(&self) -> Result<PipeConfigGenerateDatabase> {
        let pipe_config: PipeConfigGenerateDatabase = self
            .stage
            .pipe_config(self.stage.current_pipe)
            .and_then(|pc| pc.config)
            .map(|value| serde_json::from_value(value))
            .transpose()?
            .unwrap_or_default();
        Ok(pipe_config)
    }
}

impl Pipe for GenerateDatabase {
    #[instrument(err, skip_all, name = "GenerateDatabase::exec")]
    fn exec(&self) -> crate::pipes::error::Result<()> {
        let elections = self.reports.election_results()?;

        let config = self.get_config()?;

        populate_results_tables(
            &self.reports.pipe_inputs.root_path_database,
            &self.output_dir,
            &elections,
            &config,
        )?;

        Ok(())
    }
}

#[instrument(skip(elections, config))]
pub fn populate_results_tables(
    input_database_path: &Path,
    output_database_path: &Path,
    elections: &[ElectionResults<'_>],
    config: &PipeConfigGenerateDatabase,
) -> Result<()> {
    let input_database_path = input_database_path.join(&config.database_filename);
    let database_path = output_database_path.join(&config.database_filename);

    let rt = Runtime::new()?;

    let _ = tokio::task::block_in_place(|| -> anyhow::Result<String> {
        let process_result = rt.block_on(async {
            // Make sure the directory exists
            fs::create_dir_all(&output_database_path)?;

            if fs::exists(&input_database_path)? {
                fs::copy(input_database_path, &database_path).map_err(|error| anyhow!("Could not copy file: {error}"))?;
            } else {
                warn!("No input database found. A new database will be created only with result tables.")
            }

            let mut sqlite_connection = Connection::open(&database_path)
                .map_err(|error| anyhow!("Error opening sqlite database: {error}"))?;
            let sqlite_transaction = sqlite_connection
                .transaction()
                .map_err(|error| anyhow!("Error starting sqlite database transaction: {error}"))?;

            if config.include_decoded_ballots {
                let parent_output_path = output_database_path.parent().ok_or(anyhow!("Invalid parent folder"))?;
                let decoded_ballots_path = parent_output_path.join(PipeNameOutputDir::DecodeBallots.as_ref());

                process_decoded_ballots(
                    &sqlite_transaction,
                    &decoded_ballots_path,
                ).await?;
            }

            let results_event_id = process_results_tables(
                elections,
                &config.tenant_id,
                &config.election_event_id,
                &sqlite_transaction,
            )
            .await?;

            sqlite_transaction
                .commit()
                .map_err(|error| anyhow!("Error commiting sqlite database transaction: {error}"))?;

            anyhow::Ok(results_event_id)
        })?;

        Ok(process_result)
    })?;

    Ok(())
}

/// Processes decoded ballot files found within the specified path.
///
/// This function recursively traverses the `decoded_ballots_path` to find all
/// `decoded_ballots.json` files. For each file found, it extracts the
/// `election_id`, `contest_id`, and `area_id` from the directory structure
/// (e.g., `election__<id>/contest__<id>/area__<id>/decoded_ballots.json`).
///
/// The content of each `decoded_ballots.json` file is then read and inserted
/// into the `ballot` table in the provided SQLite transaction.
///
/// The `ballot` table is created if it does not already exist with the schema:
/// `(election_id TEXT NOT NULL, contest_id TEXT NOT NULL, area_id TEXT NOT NULL, decoded_ballot_json BLOB, PRIMARY KEY (election_id, contest_id, area_id))`
///
/// If a row with the same `(election_id, contest_id, area_id)` already exists,
/// it will be replaced (`INSERT OR REPLACE`).
///
/// # Arguments
/// * `sqlite_transaction` - A mutable reference to an active `rusqlite::Transaction`.
/// * `decoded_ballots_path` - The root path from which to start searching for ballot files.
///
/// # Returns
/// `Result<()>` - Returns `Ok(())` on success, or an `anyhow::Error` if any operation fails.
#[instrument(skip(sqlite_transaction))]
pub async fn process_decoded_ballots(
    sqlite_transaction: &SqliteTransaction<'_>,
    decoded_ballots_path: &Path,
) -> anyhow::Result<()> {
    // 1. Create the 'ballot' table if it does not already exist.
    // The table stores election, contest, and area IDs as text, and the JSON content as a BLOB.
    // The primary key ensures uniqueness for each combination of election, contest, and area.
    sqlite_transaction
        .execute(
            "CREATE TABLE IF NOT EXISTS ballot (
            election_id TEXT NOT NULL,
            contest_id TEXT NOT NULL,
            area_id TEXT NOT NULL,
            decoded_ballot_json BLOB,
            PRIMARY KEY (election_id, contest_id, area_id)
        );",
            [], // No parameters for table creation
        )
        .context("Failed to create 'ballot' table")?;

    // 2. Iterate through the directory structure to find 'decoded_ballots.json' files.
    // WalkDir provides an iterator that recursively goes through directories.
    for entry in WalkDir::new(decoded_ballots_path)
        .into_iter()
        .filter_map(|e| e.ok())
    // Filter out any errors during directory traversal
    {
        let path = entry.path();

        if path.is_dir() {
            ensure_unbatched(path, OUTPUT_DECODED_BALLOTS_FILE, "Decoded ballots")?;
            continue;
        }

        // Check if the current entry is a file and its name is "decoded_ballots.json".
        if path.is_file()
            && path
                .file_name()
                .map_or(false, |name| name == OUTPUT_DECODED_BALLOTS_FILE)
        {
            // A 'decoded_ballots.json' file has been found.
            tracing::info!("Found decoded_ballots.json at: {:?}", path);

            // Extract the election, contest, and area IDs from the file's path.
            // This helper function parses the directory names to get the required IDs.
            let (election_id, contest_id, area_id) = extract_ids_from_path(path)
                .with_context(|| format!("Failed to extract IDs from path: {:?}", path))?;

            // Read the entire content of the decoded_ballots.json file asynchronously.
            // The content will be stored as a byte vector (Vec<u8>), suitable for BLOB.
            let decoded_ballot_json_content = fs::read(path)
                .with_context(|| format!("Failed to read file content: {:?}", path))?;

            // Insert or replace the data into the 'ballot' table.
            // `INSERT OR REPLACE` is used to handle cases where the same ballot might be
            // processed multiple times, ensuring the latest content is always stored.
            sqlite_transaction.execute(
                "INSERT OR REPLACE INTO ballot (election_id, contest_id, area_id, decoded_ballot_json) VALUES (?, ?, ?, ?)",
                rusqlite::params![
                    election_id,                  // Parameter for election_id
                    contest_id,                   // Parameter for contest_id
                    area_id,                      // Parameter for area_id
                    decoded_ballot_json_content   // Parameter for decoded_ballot_json BLOB
                ],
            ).with_context(|| format!(
                "Failed to insert/replace ballot data for election: {}, contest: {}, area: {}",
                election_id, contest_id, area_id
            ))?;

            tracing::info!(
                "Successfully processed ballot for election: {}, contest: {}, area: {}",
                election_id,
                contest_id,
                area_id
            );
        }
    }

    Ok(())
}

/// Helper function to extract election, contest, and area IDs from a file path.
///
/// This function iterates through the components of a given `Path` and looks for
/// segments that start with "election__", "contest__", or "area__". It then
/// extracts the UUID part following these prefixes.
///
/// # Arguments
/// * `path` - A reference to the `Path` from which to extract IDs.
///
/// # Returns
/// `Result<(String, String, String)>` - A tuple containing (election_id, contest_id, area_id)
///                                      as Strings on success, or an `anyhow::Error` if any
///                                      of the required IDs cannot be found.
#[instrument(skip_all)]
fn extract_ids_from_path(path: &Path) -> anyhow::Result<(String, String, String)> {
    let mut election_id: Option<String> = None;
    let mut contest_id: Option<String> = None;
    let mut area_id: Option<String> = None;

    // Iterate over the components of the path (e.g., "election__uuid", "contest__uuid", etc.)
    for component in path.iter().map(|c| c.to_string_lossy()) {
        if let Some(id) = component.strip_prefix("election__") {
            election_id = Some(id.to_string());
        } else if let Some(id) = component.strip_prefix("contest__") {
            contest_id = Some(id.to_string());
        } else if let Some(id) = component.strip_prefix("area__") {
            area_id = Some(id.to_string());
        }
    }

    // Check if all three IDs were successfully extracted.
    match (election_id, contest_id, area_id) {
        (Some(e), Some(c), Some(a)) => Ok((e, c, a)),
        _ => Err(anyhow::anyhow!(
            "Could not extract all required IDs (election, contest, area) from path: {:?}",
            path
        )),
    }
}

#[instrument(skip_all)]
pub async fn process_results_tables(
    elections: &[ElectionResults<'_>],
    tenant_id: &str,
    election_event_id: &str,
    sqlite_transaction: &SqliteTransaction<'_>,
) -> Result<String> {
    let results_event_id =
        generate_results_id_if_necessary(sqlite_transaction, tenant_id, election_event_id).await?;

    save_results_in_chunks(
        sqlite_transaction,
        elections,
        tenant_id,
        election_event_id,
        &results_event_id,
    )
    .await?;

    Ok(results_event_id)
}

#[instrument(skip_all)]
pub async fn generate_results_id_if_necessary(
    sqlite_transaction: &SqliteTransaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<String> {
    let results_event_id = Uuid::new_v4().to_string();

    let results_event_id = create_results_event_sqlite(
        sqlite_transaction,
        tenant_id,
        election_event_id,
        &results_event_id,
    )
    .await
    .context("Failed to create results event table")?;
    Ok(results_event_id)
}

/// The results_election row of an election.
fn results_election_row(
    election: &ElectionReportDataComputed,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> anyhow::Result<ResultsElection> {
    let total_voters_percent: f64 =
        (election.total_votes as f64) / (cmp::max(election.census, 1) as f64);
    // Percentage over total votes cast, not census: a blank ballot is a
    // valid cast ballot.
    let blank_ballots_percent: Option<f64> = election
        .blank_ballots
        .map(|n| (n as f64) / (cmp::max(election.total_votes, 1) as f64));
    Ok(ResultsElection {
        id: Uuid::new_v4().into(),
        tenant_id: tenant_id.into(),
        election_event_id: election_event_id.into(),
        election_id: election.election_id.clone(),
        results_event_id: results_event_id.into(),
        name: None,
        elegible_census: Some(stored_count(election.census, "census")?),
        total_voters: Some(stored_count(election.total_votes, "voters")?),
        created_at: None,
        last_updated_at: None,
        labels: None,
        annotations: None,
        total_voters_percent: Some(total_voters_percent.clamp(0.0, 1.0).try_into()?),
        documents: None,
        blank_ballots: election
            .blank_ballots
            .map(|n| stored_count(n, "blank ballots"))
            .transpose()?,
        blank_ballots_percent: blank_ballots_percent
            .map(|p| p.clamp(0.0, 1.0).try_into())
            .transpose()?,
    })
}

/// The results rows of some of an election's reports.
#[derive(Default)]
struct ResultsReportRows {
    contests: Vec<ResultsContest>,
    area_contests: Vec<ResultsAreaContest>,
    contest_candidates: Vec<ResultsContestCandidate>,
    area_contest_candidates: Vec<ResultsAreaContestCandidate>,
}

impl ResultsReportRows {
    /// Adds the rows of `reports`, reports of election `election_id`.
    fn add_reports(
        &mut self,
        election_id: &str,
        reports: &[ReportDataComputed],
        tenant_id: &str,
        election_event_id: &str,
        results_event_id: &str,
    ) -> anyhow::Result<()> {
        for contest in reports {
            let (Some(contest_result), Some(current_contest)) =
                (contest.contest_result.as_ref(), contest.contest.as_ref())
            else {
                continue;
            };

            let total_votes_percent: f64 = contest_result.percentage_total_votes / 100.0;
            let auditable_votes_percent: f64 = contest_result.percentage_auditable_votes / 100.0;
            let total_valid_votes_percent: f64 =
                contest_result.percentage_total_valid_votes / 100.0;
            let total_invalid_votes_percent: f64 =
                contest_result.percentage_total_invalid_votes / 100.0;
            let explicit_invalid_votes_percent: f64 =
                contest_result.percentage_invalid_votes_explicit / 100.0;
            let implicit_invalid_votes_percent: f64 =
                contest_result.percentage_invalid_votes_implicit / 100.0;
            let total_blank_votes_percent: f64 =
                contest_result.percentage_total_blank_votes / 100.0;
            let explicit_blank_votes_percent: f64 =
                contest_result.percentage_blank_votes_explicit / 100.0;
            let implicit_blank_votes_percent: f64 =
                contest_result.percentage_blank_votes_implicit / 100.0;

            let contest_result_ext_metrics =
                contest_result.extended_metrics.clone().unwrap_or_default();
            let extended_metrics_value = serde_json::to_value(contest_result_ext_metrics.clone())
                .expect("Failed to convert to JSON");
            let mut annotations = json!({});
            annotations[EXTENDED_METRICS] = extended_metrics_value;
            if let Some(process_results) = contest_result.process_results.clone() {
                annotations[PROCESS_RESULTS] = process_results;
            }

            if let Some(area) = &contest.area {
                self.area_contests.push(ResultsAreaContest {
                    id: Uuid::new_v4().into(),
                    tenant_id: tenant_id.into(),
                    election_event_id: election_event_id.into(),
                    election_id: election_id.to_string(),
                    contest_id: current_contest.id.clone(),
                    area_id: area.id.clone(),
                    results_event_id: results_event_id.into(),
                    elegible_census: Some(stored_count(contest_result.census, "census")?),
                    total_votes: Some(stored_count(contest_result.total_votes, "votes")?),
                    total_votes_percent: Some(total_votes_percent.clamp(0.0, 1.0).try_into()?),
                    total_auditable_votes: Some(stored_count(
                        contest_result.auditable_votes,
                        "auditable votes",
                    )?),
                    total_auditable_votes_percent: Some(
                        auditable_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_valid_votes: Some(stored_count(
                        contest_result.total_valid_votes,
                        "valid votes",
                    )?),
                    total_valid_votes_percent: Some(
                        total_valid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_invalid_votes: Some(stored_count(
                        contest_result.total_invalid_votes,
                        "invalid votes",
                    )?),
                    total_invalid_votes_percent: Some(
                        total_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    explicit_invalid_votes: Some(stored_count(
                        contest_result.invalid_votes.explicit,
                        "explicit invalid votes",
                    )?),
                    explicit_invalid_votes_percent: Some(
                        explicit_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    implicit_invalid_votes: Some(stored_count(
                        contest_result.invalid_votes.implicit,
                        "implicit invalid votes",
                    )?),
                    implicit_invalid_votes_percent: Some(
                        implicit_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_blank_votes: Some(stored_count(
                        contest_result.total_blank_votes,
                        "blank votes",
                    )?),
                    explicit_blank_votes: Some(stored_count(
                        contest_result.blank_votes.explicit,
                        "explicit blank votes",
                    )?),
                    implicit_blank_votes: Some(stored_count(
                        contest_result.blank_votes.implicit,
                        "implicit blank votes",
                    )?),
                    total_blank_votes_percent: Some(
                        total_blank_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    explicit_blank_votes_percent: Some(
                        explicit_blank_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    implicit_blank_votes_percent: Some(
                        implicit_blank_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    created_at: None,
                    last_updated_at: None,
                    labels: None,
                    annotations: Some(annotations),
                    documents: None,
                });

                for candidate in &contest.candidate_result {
                    let cast_votes_percent: f64 = candidate.percentage_votes / 100.0;
                    self.area_contest_candidates
                        .push(ResultsAreaContestCandidate {
                            id: Uuid::new_v4().into(),
                            tenant_id: tenant_id.into(),
                            election_event_id: election_event_id.into(),
                            election_id: election_id.to_string(),
                            contest_id: current_contest.id.clone(),
                            candidate_id: candidate.candidate.id.clone(),
                            results_event_id: results_event_id.into(),
                            area_id: area.id.clone(),
                            cast_votes: Some(stored_count(
                                candidate.total_count,
                                "candidate votes",
                            )?),
                            cast_votes_percent: Some(
                                cast_votes_percent.clamp(0.0, 1.0).try_into()?,
                            ),
                            winning_position: candidate.winning_position.map(|val| val as i64),
                            points: None,
                            created_at: None,
                            last_updated_at: None,
                            labels: None,
                            annotations: None,
                            documents: None,
                        });
                }
            } else {
                self.contests.push(ResultsContest {
                    id: Uuid::new_v4().into(),
                    tenant_id: tenant_id.into(),
                    election_event_id: election_event_id.into(),
                    election_id: election_id.to_string(),
                    contest_id: current_contest.id.clone(),
                    results_event_id: results_event_id.into(),
                    elegible_census: Some(stored_count(contest_result.census, "census")?),
                    total_valid_votes: Some(stored_count(
                        contest_result.total_valid_votes,
                        "valid votes",
                    )?),
                    explicit_invalid_votes: Some(stored_count(
                        contest_result.invalid_votes.explicit,
                        "explicit invalid votes",
                    )?),
                    implicit_invalid_votes: Some(stored_count(
                        contest_result.invalid_votes.implicit,
                        "implicit invalid votes",
                    )?),
                    total_blank_votes: Some(stored_count(
                        contest_result.total_blank_votes,
                        "blank votes",
                    )?),
                    explicit_blank_votes: Some(stored_count(
                        contest_result.blank_votes.explicit,
                        "explicit blank votes",
                    )?),
                    implicit_blank_votes: Some(stored_count(
                        contest_result.blank_votes.implicit,
                        "implicit blank votes",
                    )?),
                    voting_type: current_contest.voting_type.clone(),
                    counting_algorithm: Some(
                        current_contest
                            .counting_algorithm
                            .unwrap_or_default()
                            .to_string(),
                    ),
                    name: current_contest.name.clone(),
                    created_at: None,
                    last_updated_at: None,
                    labels: None,
                    annotations: Some(annotations),
                    total_invalid_votes: Some(stored_count(
                        contest_result.total_invalid_votes,
                        "invalid votes",
                    )?),
                    total_invalid_votes_percent: Some(
                        total_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_valid_votes_percent: Some(
                        total_valid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    explicit_invalid_votes_percent: Some(
                        explicit_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    implicit_invalid_votes_percent: Some(
                        implicit_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_blank_votes_percent: Some(
                        total_blank_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    explicit_blank_votes_percent: Some(
                        explicit_blank_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    implicit_blank_votes_percent: Some(
                        implicit_blank_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_votes: Some(stored_count(contest_result.total_votes, "votes")?),
                    total_votes_percent: Some(total_votes_percent.clamp(0.0, 1.0).try_into()?),
                    documents: None,
                    total_auditable_votes: Some(stored_count(
                        contest_result.auditable_votes,
                        "auditable votes",
                    )?),
                    total_auditable_votes_percent: Some(
                        auditable_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                });

                for candidate in &contest.candidate_result {
                    let cast_votes_percent: f64 = candidate.percentage_votes / 100.0;
                    self.contest_candidates.push(ResultsContestCandidate {
                        id: Uuid::new_v4().into(),
                        tenant_id: tenant_id.into(),
                        election_event_id: election_event_id.into(),
                        election_id: election_id.to_string(),
                        contest_id: current_contest.id.clone(),
                        candidate_id: candidate.candidate.id.clone(),
                        results_event_id: results_event_id.into(),
                        cast_votes: Some(stored_count(candidate.total_count, "candidate votes")?),
                        winning_position: candidate.winning_position.map(|val| val as i64),
                        points: None,
                        created_at: None,
                        last_updated_at: None,
                        labels: None,
                        annotations: None,
                        cast_votes_percent: Some(cast_votes_percent.clamp(0.0, 1.0).try_into()?),
                        documents: None,
                    });
                }
            }
        }
        Ok(())
    }
}

#[instrument(skip_all)]
pub async fn save_results(
    sqlite_transaction: &SqliteTransaction<'_>,
    results: &[ElectionReportDataComputed],
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> anyhow::Result<()> {
    let mut rows = ResultsReportRows::default();
    let mut results_elections: Vec<ResultsElection> = Vec::new();
    for election in results {
        results_elections.push(results_election_row(
            election,
            tenant_id,
            election_event_id,
            results_event_id,
        )?);
        rows.add_reports(
            &election.election_id,
            &election.reports,
            tenant_id,
            election_event_id,
            results_event_id,
        )?;
    }

    create_results_contest_sqlite(sqlite_transaction, rows.contests).await?;

    create_results_area_contests_sqlite(sqlite_transaction, rows.area_contests).await?;

    create_results_election_sqlite(sqlite_transaction, results_elections).await?;

    create_results_contest_candidates_sqlite(sqlite_transaction, rows.contest_candidates).await?;

    create_results_area_contest_candidates_sqlite(sqlite_transaction, rows.area_contest_candidates)
        .await?;

    Ok(())
}

/// Writes the rows [`save_results`] writes for the elections' reports, in
/// the same tables and order, holding one chunk of reports at a time. Needs a
/// multi-thread runtime.
#[instrument(skip_all)]
pub async fn save_results_in_chunks(
    sqlite_transaction: &SqliteTransaction<'_>,
    elections: &[ElectionResults<'_>],
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> anyhow::Result<()> {
    let results_elections = elections
        .iter()
        .map(|election| {
            results_election_row(
                &election.summary(),
                tenant_id,
                election_event_id,
                results_event_id,
            )
        })
        .collect::<anyhow::Result<Vec<ResultsElection>>>()?;

    // The tables are created in the order save_results creates them.
    create_results_contest_sqlite(sqlite_transaction, vec![]).await?;
    create_results_area_contests_sqlite(sqlite_transaction, vec![]).await?;
    create_results_election_sqlite(sqlite_transaction, results_elections).await?;
    create_results_contest_candidates_sqlite(sqlite_transaction, vec![]).await?;
    create_results_area_contest_candidates_sqlite(sqlite_transaction, vec![]).await?;

    for election in elections {
        let election_id = election.election().id.to_string();
        let mut chunks = election.chunks();
        // A thread of the pipes' pool that waits for a chunk takes other jobs
        // of the pool, even another tally's pipe, with a runtime of its own.
        // That job can't run inside this runtime, so the read steps out of it.
        while let Some(chunk) = tokio::task::block_in_place(|| chunks.next()) {
            let mut rows = ResultsReportRows::default();
            rows.add_reports(
                &election_id,
                &chunk?,
                tenant_id,
                election_event_id,
                results_event_id,
            )?;
            create_results_contest_sqlite(sqlite_transaction, rows.contests).await?;
            create_results_area_contests_sqlite(sqlite_transaction, rows.area_contests).await?;
            create_results_contest_candidates_sqlite(sqlite_transaction, rows.contest_candidates)
                .await?;
            create_results_area_contest_candidates_sqlite(
                sqlite_transaction,
                rows.area_contest_candidates,
            )
            .await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn area_dir(root: &Path) -> PathBuf {
        root.join(format!("election__{}", Uuid::new_v4()))
            .join(format!("contest__{}", Uuid::new_v4()))
            .join(format!("area__{}", Uuid::new_v4()))
    }

    async fn import(root: &Path) -> anyhow::Result<i64> {
        let mut connection = Connection::open_in_memory()?;
        let transaction = connection.transaction()?;
        process_decoded_ballots(&transaction, root).await?;
        Ok(transaction.query_row("SELECT COUNT(*) FROM ballot", [], |row| row.get(0))?)
    }

    #[tokio::test]
    async fn decoded_ballots_counted_once_are_imported() {
        let root = tempfile::tempdir().unwrap();
        let area = area_dir(root.path());
        fs::create_dir_all(&area).unwrap();
        fs::write(area.join("decoded_ballots.json"), "[]").unwrap();

        assert_eq!(import(root.path()).await.unwrap(), 1);
    }

    /// A ballot in a weight batch stands for several, so importing the
    /// decoded ballots counted once, or none at all, would misstate them.
    #[tokio::test]
    async fn decoded_ballots_split_into_weight_batches_are_refused() {
        for files in [
            vec!["decoded_ballots__x2.json"],
            vec!["decoded_ballots.json", "decoded_ballots__x4.json"],
        ] {
            let root = tempfile::tempdir().unwrap();
            let area = area_dir(root.path());
            fs::create_dir_all(&area).unwrap();
            for file in &files {
                fs::write(area.join(file), "[]").unwrap();
            }

            assert!(import(root.path()).await.is_err(), "{files:?}");
        }
    }
}
