// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::area::{self, get_areas, get_areas_by_ids, get_event_areas};
use crate::postgres::area_contest::{export_area_contests, get_area_contests_by_area_contest_ids};
use crate::postgres::contest::{export_contests, get_contest_by_election_ids};
use crate::postgres::document;
use crate::postgres::election::{get_elections, get_elections_by_ids};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::results_area_contest::insert_results_area_contests;
use crate::postgres::results_area_contest_candidate::insert_results_area_contest_candidates;
use crate::postgres::results_contest::insert_results_contests;
use crate::postgres::results_contest_candidate::insert_results_contest_candidates;
use crate::postgres::results_election::insert_results_elections;
use crate::postgres::results_event::insert_results_event;
use crate::postgres::tally_provenance::{
    fallback_results_event, latest_session_results_event, record_results_documents_provenance,
    record_tally_document_provenance, record_tally_results_provenance, TallyDocumentProvenance,
    TallyFileKind,
};
use crate::services::ceremonies::result_documents::{
    start_result_documents, AreaBlankBallots, TallyResults,
};
use crate::services::documents::upload_and_return_document;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use rusqlite::Connection;
use rusqlite::Transaction as SqliteTransaction;
use sequent_core::ballot::TallyReportsPolicy;
use sequent_core::sqlite::results_event::find_results_event_sqlite;
use sequent_core::types::ceremonies::{TallySessionDocuments, TallyType};
use sequent_core::types::hasura::core::TallySessionExecution;
use sequent_core::types::hasura::core::{Area, TallySession};
use sequent_core::types::results::*;
use sequent_core::util::temp_path::get_file_size;
use serde_json::json;
use std::cmp;
use std::path::PathBuf;
use tempfile::{NamedTempFile, TempPath};
use tracing::info;
use tracing::{event, instrument, warn, Level};
use uuid::Uuid;
use velvet::cli::state::State;
use velvet::pipes::generate_db::DATABASE_FILENAME;
use velvet::pipes::generate_reports::{
    ElectionReportDataComputed, ElectionResults, ReportDataComputed,
};
use velvet::pipes::pipe_name::PipeNameOutputDir;

/// The results tables store counts as i64: a larger count fails the save
/// instead of being written as a negative number.
fn db_count(count: u64, field: &str) -> anyhow::Result<i64> {
    i64::try_from(count)
        .map_err(|_| anyhow::anyhow!("{field} ({count}) does not fit the results tables"))
}

/// The results_election row of an election.
fn results_election_row(
    election: &ElectionReportDataComputed,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<ResultsElection> {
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
        elegible_census: Some(db_count(election.census, "census")?),
        total_voters: Some(db_count(election.total_votes, "total_votes")?),
        created_at: None,
        last_updated_at: None,
        labels: None,
        annotations: None,
        total_voters_percent: Some(total_voters_percent.clamp(0.0, 1.0).try_into()?),
        documents: None,
        blank_ballots: election
            .blank_ballots
            .map(|n| db_count(n, "blank_ballots"))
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
    ) -> Result<()> {
        for contest in reports {
            let (Some(contest_result), Some(current_contest)) =
                (&contest.contest_result, &contest.contest)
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
                    election_id: election_id.into(),
                    contest_id: current_contest.id.clone(),
                    area_id: area.id.clone(),
                    results_event_id: results_event_id.into(),
                    elegible_census: Some(db_count(contest_result.census, "census")?),
                    total_votes: Some(db_count(contest_result.total_votes, "total_votes")?),
                    total_votes_percent: Some(total_votes_percent.clamp(0.0, 1.0).try_into()?),
                    total_auditable_votes: Some(db_count(
                        contest_result.auditable_votes,
                        "auditable_votes",
                    )?),
                    total_auditable_votes_percent: Some(
                        auditable_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_valid_votes: Some(db_count(
                        contest_result.total_valid_votes,
                        "total_valid_votes",
                    )?),
                    total_valid_votes_percent: Some(
                        total_valid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_invalid_votes: Some(db_count(
                        contest_result.total_invalid_votes,
                        "total_invalid_votes",
                    )?),
                    total_invalid_votes_percent: Some(
                        total_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    explicit_invalid_votes: Some(db_count(
                        contest_result.invalid_votes.explicit,
                        "invalid_votes_explicit",
                    )?),
                    explicit_invalid_votes_percent: Some(
                        explicit_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    implicit_invalid_votes: Some(db_count(
                        contest_result.invalid_votes.implicit,
                        "invalid_votes_implicit",
                    )?),
                    implicit_invalid_votes_percent: Some(
                        implicit_invalid_votes_percent.clamp(0.0, 1.0).try_into()?,
                    ),
                    total_blank_votes: Some(db_count(
                        contest_result.total_blank_votes,
                        "total_blank_votes",
                    )?),
                    explicit_blank_votes: Some(db_count(
                        contest_result.blank_votes.explicit,
                        "blank_votes_explicit",
                    )?),
                    implicit_blank_votes: Some(db_count(
                        contest_result.blank_votes.implicit,
                        "blank_votes_implicit",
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
                            election_id: election_id.into(),
                            contest_id: current_contest.id.clone(),
                            candidate_id: candidate.candidate.id.clone(),
                            results_event_id: results_event_id.into(),
                            area_id: area.id.clone(),
                            cast_votes: Some(db_count(candidate.total_count, "total_count")?),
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
                    election_id: election_id.into(),
                    contest_id: current_contest.id.clone(),
                    results_event_id: results_event_id.into(),
                    elegible_census: Some(db_count(contest_result.census, "census")?),
                    total_valid_votes: Some(db_count(
                        contest_result.total_valid_votes,
                        "total_valid_votes",
                    )?),
                    explicit_invalid_votes: Some(db_count(
                        contest_result.invalid_votes.explicit,
                        "invalid_votes_explicit",
                    )?),
                    implicit_invalid_votes: Some(db_count(
                        contest_result.invalid_votes.implicit,
                        "invalid_votes_implicit",
                    )?),
                    total_blank_votes: Some(db_count(
                        contest_result.total_blank_votes,
                        "total_blank_votes",
                    )?),
                    explicit_blank_votes: Some(db_count(
                        contest_result.blank_votes.explicit,
                        "blank_votes_explicit",
                    )?),
                    implicit_blank_votes: Some(db_count(
                        contest_result.blank_votes.implicit,
                        "blank_votes_implicit",
                    )?),
                    voting_type: current_contest.voting_type.clone(),
                    counting_algorithm: current_contest
                        .counting_algorithm
                        .map(|val| val.to_string()),
                    name: current_contest.name.clone(),
                    created_at: None,
                    last_updated_at: None,
                    labels: None,
                    annotations: Some(annotations),
                    total_invalid_votes: Some(db_count(
                        contest_result.total_invalid_votes,
                        "total_invalid_votes",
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
                    total_votes: Some(db_count(contest_result.total_votes, "total_votes")?),
                    total_votes_percent: Some(total_votes_percent.clamp(0.0, 1.0).try_into()?),
                    documents: None,
                    total_auditable_votes: Some(db_count(
                        contest_result.auditable_votes,
                        "auditable_votes",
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
                        election_id: election_id.into(),
                        contest_id: current_contest.id.clone(),
                        candidate_id: candidate.candidate.id.clone(),
                        results_event_id: results_event_id.into(),
                        cast_votes: Some(db_count(candidate.total_count, "total_count")?),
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

    async fn insert(
        self,
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        results_event_id: &str,
    ) -> Result<()> {
        insert_results_contests(
            hasura_transaction,
            tenant_id,
            election_event_id,
            results_event_id,
            self.contests,
        )
        .await?;
        insert_results_area_contests(
            hasura_transaction,
            tenant_id,
            election_event_id,
            results_event_id,
            self.area_contests,
        )
        .await?;
        insert_results_contest_candidates(
            hasura_transaction,
            tenant_id,
            election_event_id,
            results_event_id,
            self.contest_candidates,
        )
        .await?;
        insert_results_area_contest_candidates(
            hasura_transaction,
            tenant_id,
            election_event_id,
            results_event_id,
            self.area_contest_candidates,
        )
        .await?;
        Ok(())
    }
}

/// Inserts the results rows of the elections, reading their reports a chunk
/// at a time. Returns the blank ballots of the areas, which are stored with
/// the areas' documents.
#[instrument(err, skip_all)]
pub async fn save_results(
    hasura_transaction: &Transaction<'_>,
    elections: &[ElectionResults<'_>],
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<AreaBlankBallots> {
    let mut results_elections = Vec::with_capacity(elections.len());
    for election in elections {
        results_elections.push(results_election_row(
            &election.summary(),
            tenant_id,
            election_event_id,
            results_event_id,
        )?);
    }
    insert_results_elections(
        hasura_transaction,
        tenant_id,
        election_event_id,
        results_event_id,
        results_elections,
    )
    .await?;

    let mut area_blank_ballots = AreaBlankBallots::default();
    for election in elections {
        let election_id = election.election().id;
        // None when the policy is disabled (already resolved by velvet
        // against the tally session configuration): the areas of the
        // election have no count then either.
        let counts_blank_ballots = election.summary().blank_ballots.is_some();
        for reports in election.chunks() {
            let reports = reports?;
            if counts_blank_ballots {
                area_blank_ballots.add_reports(election_id, &reports)?;
            }
            let mut rows = ResultsReportRows::default();
            rows.add_reports(
                &election_id.to_string(),
                &reports,
                tenant_id,
                election_event_id,
                results_event_id,
            )?;
            rows.insert(
                hasura_transaction,
                tenant_id,
                election_event_id,
                results_event_id,
            )
            .await?;
        }
    }
    Ok(area_blank_ballots)
}

#[instrument(skip_all)]
pub async fn generate_results_id_if_necessary(
    hasura_transaction: &Transaction<'_>,
    sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    tenant_id: &str,
    election_event_id: &str,
    session_ids_opt: Option<Vec<i64>>,
    previous_execution: TallySessionExecution,
    state_opt: &Option<State>,
    force_new_id: bool,
) -> Result<Option<String>> {
    if state_opt.is_none() {
        return Ok(None);
    }
    let previous_session_ids = previous_execution.session_ids.unwrap_or(vec![]);
    let session_ids = session_ids_opt.unwrap_or(vec![]);

    if !force_new_id && !(session_ids.len() > previous_session_ids.len()) {
        return Ok(None);
    }

    if let Some(sqlite_transaction) = sqlite_transaction_opt {
        let results_event =
            find_results_event_sqlite(sqlite_transaction, tenant_id, election_event_id)
                .context("Failed to find results event table")?;

        insert_results_event(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            &results_event.id,
        )
        .await?;
        Ok(Some(results_event.id))
    } else {
        Ok(None)
    }
}

fn tallied_elections(elections: &[ElectionResults<'_>]) -> Vec<String> {
    elections
        .iter()
        .map(|election| election.election().id.to_string())
        .collect()
}

#[instrument(skip_all)]
pub async fn process_results_tables(
    hasura_transaction: &Transaction<'_>,
    base_tally_path: &PathBuf,
    state_opt: Option<State>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    session_ids: Option<Vec<i64>>,
    previous_execution: TallySessionExecution,
    areas: &Vec<Area>,
    default_language: &str,
    tally_type_enum: TallyType,
    sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    force_new_id: bool,
    execution_complete: bool,
    tally_reports_policy: TallyReportsPolicy,
) -> Result<Option<String>> {
    let results_event_id_opt = generate_results_id_if_necessary(
        hasura_transaction,
        sqlite_transaction_opt,
        tenant_id,
        election_event_id,
        session_ids,
        previous_execution.clone(),
        &state_opt,
        force_new_id,
    )
    .await?;

    if let (Some(results_event_id), Some(state)) = (results_event_id_opt.clone(), &state_opt) {
        // The results event was created by this run: without its results no
        // provenance is recorded and its SQLite would be left unrecorded, so
        // the tally fails and rolls back instead.
        let reading_results = || format!("Error reading the results of {results_event_id}");
        let reader = state.results_reader(false).with_context(reading_results)?;
        let elections = reader.election_results().with_context(reading_results)?;
        let documents = start_result_documents(
            TallyResults {
                hasura_transaction,
                sqlite_transaction: sqlite_transaction_opt,
                tenant_id,
                election_event_id,
                tally_session_id,
                results_event_id: &results_event_id,
                tally_type: tally_type_enum,
                reports_policy: tally_reports_policy,
                folder: base_tally_path,
                elections: &elections,
            },
            areas,
            default_language,
            execution_complete,
        )
        .await?;
        let area_blank_ballots = save_results(
            hasura_transaction,
            &elections,
            tenant_id,
            election_event_id,
            &results_event_id,
        )
        .await?;
        // The results event's tally session and Posts, from this task
        // and its results, in the transaction that inserted it: the
        // tally session and execution rows are editable by admin-user.
        // Recorded before the files, which are recorded as its own.
        let tallied = tallied_elections(&elections);
        let recorded = !tallied.is_empty();
        if recorded {
            record_tally_results_provenance(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &results_event_id,
                tally_session_id,
                &tallied,
            )
            .await?;
        } else {
            warn!("Results event {results_event_id} counts no Post: no provenance recorded");
        }
        documents.save(&area_blank_ballots).await?;
        // Every file the results rows of this results event now list (its
        // archives, and each Post's, country's and contest's reports) is
        // recorded as its file, with its Post, in this transaction.
        if recorded {
            record_results_documents_provenance(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &results_event_id,
                tally_session_id,
            )
            .await?;
        }

        Ok(results_event_id_opt)
    } else {
        // No results event was created: the run goes on with the newest one
        // the tally worker recorded for this session, never with the one the
        // last execution (editable by admin-user) names. Only a session with
        // no recorded results (a legacy one) goes on with the execution's.
        let recorded = latest_session_results_event(
            hasura_transaction,
            tenant_id,
            election_event_id,
            tally_session_id,
        )
        .await?;
        let tallied: Option<Vec<String>> = match (&recorded, &state_opt) {
            (Some(_), Some(state)) => {
                let reader = state
                    .results_reader(false)
                    .context("Error reading the tally's results")?;
                let elections = reader
                    .election_results()
                    .context("Error reading the tally's results")?;
                Some(tallied_elections(&elections))
            }
            _ => None,
        };
        fallback_results_event(
            recorded.as_ref(),
            previous_execution.results_event_id.as_deref(),
            tallied.as_deref(),
        )
    }
}

#[instrument(skip(hasura_transaction, state_opt, previous_execution, areas))]
pub async fn populate_results_tables(
    hasura_transaction: &Transaction<'_>,
    base_tally_path: &PathBuf,
    state_opt: Option<State>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    session_ids: Option<Vec<i64>>,
    previous_execution: TallySessionExecution,
    areas: &Vec<Area>,
    default_language: &str,
    tally_type_enum: TallyType,
    is_empty: bool,
    force_new_id: bool,
    execution_complete: bool,
    tally_reports_policy: TallyReportsPolicy,
) -> Result<(Option<String>, Option<TallySessionDocuments>)> {
    let velvet_output_dir = base_tally_path.join("output");
    let base_database_path = velvet_output_dir.join(PipeNameOutputDir::GenerateDatabase.as_ref());
    let database_path = base_database_path.join(DATABASE_FILENAME);
    let document_id = Uuid::new_v4().to_string();

    let results_event_id_opt = if !is_empty {
        let results_event_id_opt =
            tokio::task::block_in_place(|| -> anyhow::Result<Option<String>> {
                let mut sqlite_connection = Connection::open(&database_path)?;
                let sqlite_transaction = sqlite_connection.transaction()?;

                let process_result = tokio::runtime::Handle::current().block_on(async {
                    process_results_tables(
                        hasura_transaction,
                        base_tally_path,
                        state_opt,
                        tenant_id,
                        election_event_id,
                        tally_session_id,
                        session_ids,
                        previous_execution,
                        areas,
                        default_language,
                        tally_type_enum,
                        Some(&sqlite_transaction),
                        force_new_id,
                        execution_complete,
                        tally_reports_policy,
                    )
                    .await
                })?;
                sqlite_transaction.commit()?;
                Ok(process_result)
            })?;
        results_event_id_opt
    } else {
        let results_event_id_opt =
            tokio::task::block_in_place(|| -> anyhow::Result<Option<String>> {
                let process_result = tokio::runtime::Handle::current().block_on(async {
                    process_results_tables(
                        hasura_transaction,
                        base_tally_path,
                        state_opt,
                        tenant_id,
                        election_event_id,
                        tally_session_id,
                        session_ids,
                        previous_execution,
                        areas,
                        default_language,
                        tally_type_enum,
                        None,
                        force_new_id,
                        execution_complete,
                        tally_reports_policy,
                    )
                    .await
                })?;
                Ok(process_result)
            })?;
        results_event_id_opt
    };

    if let Some(ref results_event_id) = results_event_id_opt {
        let file_name = format!("results-{}.db", results_event_id);
        let file_path = database_path.to_str().ok_or(anyhow!("Empty upload path"))?;
        let file_size = get_file_size(file_path)?;

        let _document = upload_and_return_document(
            hasura_transaction,
            file_path,
            file_size,
            "application/vnd.sqlite3",
            tenant_id,
            Some(election_event_id.to_string()),
            &file_name,
            Some(document_id.to_string()),
            false,
        )
        .await?;

        // The SQLite holds every Post of its results event: it is recorded
        // as that results event's file, which must be of this tally session.
        // It is left unrecorded only in a session with no recorded results
        // (a legacy one); in any other session that fails the tally.
        let provenance = record_tally_document_provenance(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &document_id,
            results_event_id,
            tally_session_id,
            TallyFileKind::Sqlite,
        )
        .await?;
        if provenance == TallyDocumentProvenance::Legacy {
            warn!("Tally session {tally_session_id} has no provenance: its SQLite is not recorded");
        }

        let documents = TallySessionDocuments {
            sqlite: Some(document_id.to_string()),
            xlsx: None,
        };

        Ok((results_event_id_opt, Some(documents)))
    } else {
        Ok((results_event_id_opt, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::ballot::{Candidate, Contest};
    use serde_json::Value;
    use std::collections::HashMap;
    use velvet::pipes::do_tally::ContestResult;
    use velvet::pipes::generate_reports::{BasicArea, CandidateResultForReport};

    const CANDIDATES: usize = 3;

    fn report(contest_index: usize, area_index: Option<usize>) -> ReportDataComputed {
        let contest = Contest {
            id: format!("contest-{contest_index}"),
            name: Some(format!("Contest {contest_index}")),
            ..Default::default()
        };
        ReportDataComputed {
            election_name: "Election".to_string(),
            election_alias: String::new(),
            election_id: "election".to_string(),
            election_event_id: "event".to_string(),
            tenant_id: "tenant".to_string(),
            contest: Some(contest.clone()),
            contest_result: Some(ContestResult {
                contest,
                census: 200,
                total_votes: (100 * contest_index + area_index.unwrap_or(50)) as u64,
                percentage_total_votes: 25.0,
                process_results: area_index.map(|area_index| json!({"round": area_index})),
                ..Default::default()
            }),
            election_description: String::new(),
            election_dates: None,
            election_annotations: HashMap::new(),
            election_event_annotations: HashMap::new(),
            area: area_index.map(|area_index| BasicArea {
                id: format!("area-{area_index}"),
                name: format!("Area {area_index}"),
            }),
            area_annotations: HashMap::new(),
            is_aggregate: false,
            tally_sheet_id: None,
            candidate_result: (0..CANDIDATES)
                .map(|candidate_index| CandidateResultForReport {
                    candidate: Candidate {
                        id: format!("candidate-{contest_index}-{candidate_index}"),
                        ..Default::default()
                    },
                    total_count: (10 * contest_index + candidate_index) as u64,
                    percentage_votes: 50.0 * candidate_index as f64,
                    winning_position: (candidate_index == 2).then_some(1),
                })
                .collect(),
            channel_type: None,
            election_results: None,
            participation_by_channel: vec![],
            show_candidate_results: false,
        }
    }

    fn rows_of(reports: &[ReportDataComputed]) -> Result<ResultsReportRows> {
        let mut rows = ResultsReportRows::default();
        rows.add_reports("election", reports, "tenant", "event", "results-event")?;
        Ok(rows)
    }

    /// The rows of each table as JSON, without their random ids.
    fn without_ids(rows: &ResultsReportRows) -> [Vec<Value>; 4] {
        fn json<T: serde::Serialize>(rows: &[T]) -> Vec<Value> {
            rows.iter()
                .map(|row| {
                    let mut row = serde_json::to_value(row).unwrap();
                    row.as_object_mut().unwrap().remove("id").unwrap();
                    row
                })
                .collect()
        }
        [
            json(&rows.contests),
            json(&rows.area_contests),
            json(&rows.contest_candidates),
            json(&rows.area_contest_candidates),
        ]
    }

    #[test]
    fn a_contest_and_each_of_its_areas_have_a_row_with_its_candidates() {
        let (contests, areas) = (3, 5);
        let reports: Vec<ReportDataComputed> = (0..contests)
            .flat_map(|contest| {
                std::iter::once(report(contest, None))
                    .chain((0..areas).map(move |area| report(contest, Some(area))))
            })
            .collect();
        let rows = rows_of(&reports).unwrap();
        assert_eq!(rows.contests.len(), contests);
        assert_eq!(rows.area_contests.len(), contests * areas);
        assert_eq!(rows.contest_candidates.len(), contests * CANDIDATES);
        assert_eq!(
            rows.area_contest_candidates.len(),
            contests * areas * CANDIDATES
        );

        let contest = &rows.contests[2];
        assert_eq!(contest.contest_id, "contest-2");
        assert_eq!(contest.name.as_deref(), Some("Contest 2"));
        assert_eq!(contest.total_votes, Some(250));
        assert_eq!(
            contest.annotations.as_ref().unwrap()[PROCESS_RESULTS],
            Value::Null
        );
        let area_contest = &rows.area_contests[2 * areas + 4];
        assert_eq!(area_contest.contest_id, "contest-2");
        assert_eq!(area_contest.area_id, "area-4");
        assert_eq!(area_contest.results_event_id, "results-event");
        assert_eq!(area_contest.elegible_census, Some(200));
        assert_eq!(area_contest.total_votes, Some(204));
        assert_eq!(area_contest.total_votes_percent.unwrap().into_inner(), 0.25);
        assert_eq!(
            area_contest.annotations.as_ref().unwrap()[PROCESS_RESULTS],
            json!({"round": 4})
        );
        let candidate = rows.area_contest_candidates.last().unwrap();
        assert_eq!(candidate.candidate_id, "candidate-2-2");
        assert_eq!(candidate.area_id, "area-4");
        assert_eq!(candidate.cast_votes, Some(22));
        assert_eq!(candidate.cast_votes_percent.unwrap().into_inner(), 1.0);
        assert_eq!(candidate.winning_position, Some(1));

        // Reports added in chunks have the rows of all of them at once.
        for chunk in [1, 2, 7] {
            let mut chunked: [Vec<Value>; 4] = Default::default();
            for reports in reports.chunks(chunk) {
                for (all, rows) in chunked
                    .iter_mut()
                    .zip(without_ids(&rows_of(reports).unwrap()))
                {
                    all.extend(rows);
                }
            }
            assert_eq!(chunked, without_ids(&rows));
        }
    }

    #[test]
    fn a_report_without_a_contest_or_a_result_has_no_rows() {
        let mut without_contest = report(0, None);
        without_contest.contest = None;
        let mut without_result = report(0, Some(1));
        without_result.contest_result = None;
        let rows = rows_of(&[without_contest, without_result]).unwrap();
        assert_eq!(without_ids(&rows), <[Vec<Value>; 4]>::default());
    }

    #[test]
    fn a_count_that_does_not_fit_the_tables_is_an_error() {
        let mut report = report(0, Some(1));
        report.candidate_result[1].total_count = u64::MAX;
        let error = rows_of(&[report]).err().unwrap();
        assert_eq!(
            error.to_string(),
            "total_count (18446744073709551615) does not fit the results tables"
        );
    }

    #[test]
    fn an_elections_row_has_its_turnout_and_its_blank_ballots() {
        let row = |census, total_votes, blank_ballots| {
            let election = ElectionReportDataComputed {
                election_id: "election".to_string(),
                area: None,
                census,
                total_votes,
                blank_ballots,
                reports: vec![],
            };
            results_election_row(&election, "tenant", "event", "results-event")
        };
        let counted = row(400, 100, Some(25)).unwrap();
        assert_eq!(counted.election_id, "election");
        assert_eq!(counted.results_event_id, "results-event");
        assert_eq!(counted.elegible_census, Some(400));
        assert_eq!(counted.total_voters, Some(100));
        assert_eq!(counted.total_voters_percent.unwrap().into_inner(), 0.25);
        assert_eq!(counted.blank_ballots, Some(25));
        assert_eq!(counted.blank_ballots_percent.unwrap().into_inner(), 0.25);

        let uncounted = row(0, 0, None).unwrap();
        assert_eq!(uncounted.total_voters_percent.unwrap().into_inner(), 0.0);
        assert_eq!(uncounted.blank_ballots, None);
        assert_eq!(uncounted.blank_ballots_percent, None);

        assert!(row(u64::MAX, 0, None).is_err());
    }
}
