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
use crate::postgres::results_event::{insert_results_event, set_results_event_lot};
use crate::postgres::tally_provenance::{
    fallback_results_event, latest_session_results_event, record_results_documents_provenance,
    record_tally_document_provenance, record_tally_results_provenance, TallyDocumentProvenance,
    TallyFileKind,
};
use crate::services::ceremonies::result_documents::save_result_documents;
use crate::services::ceremonies::velvet_tally::read_tally_lot;
use crate::services::documents::upload_and_return_document;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use rusqlite::Connection;
use rusqlite::Transaction as SqliteTransaction;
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
use velvet::pipes::do_tally::ContestResult;
use velvet::pipes::generate_db::DATABASE_FILENAME;
use velvet::pipes::generate_reports::ElectionReportDataComputed;
use velvet::pipes::pipe_name::PipeNameOutputDir;

/// The annotations stored with a contest result: its extended metrics, its
/// instant-runoff rounds (`process_results`) and how a tie for its last
/// seats was settled or that it waits (`tie_break`), which the tally reads
/// back to pause on a pending tie (`tally_resolution::pending_tie_of`).
pub fn contest_result_annotations(contest_result: &ContestResult) -> Result<serde_json::Value> {
    let mut annotations = json!({});
    annotations[EXTENDED_METRICS] =
        serde_json::to_value(contest_result.extended_metrics.clone().unwrap_or_default())?;
    if let Some(process_results) = contest_result.process_results.clone() {
        annotations[PROCESS_RESULTS] = process_results;
    }
    if let Some(tie_break) = &contest_result.tie_break {
        annotations[TIE_BREAK] = serde_json::to_value(tie_break)?;
    }
    Ok(annotations)
}

/// The results tables store counts as i64: a larger count fails the save
/// instead of being written as a negative number.
fn db_count(count: u64, field: &str) -> anyhow::Result<i64> {
    i64::try_from(count)
        .map_err(|_| anyhow::anyhow!("{field} ({count}) does not fit the results tables"))
}

#[instrument(skip_all)]
pub async fn save_results(
    hasura_transaction: &Transaction<'_>,
    results: Vec<ElectionReportDataComputed>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<()> {
    let mut results_contests: Vec<ResultsContest> = Vec::new();
    let mut results_area_contests: Vec<ResultsAreaContest> = Vec::new();
    let mut results_elections: Vec<ResultsElection> = Vec::new();
    let mut results_contest_candidates: Vec<ResultsContestCandidate> = Vec::new();
    let mut results_area_contest_candidates: Vec<ResultsAreaContestCandidate> = Vec::new();
    for election in &results {
        let total_voters_percent: f64 =
            (election.total_votes as f64) / (cmp::max(election.census, 1) as f64);
        // Percentage over total votes cast, not census: a blank ballot is a
        // valid cast ballot.
        let blank_ballots_percent: Option<f64> = election
            .blank_ballots
            .map(|n| (n as f64) / (cmp::max(election.total_votes, 1) as f64));
        results_elections.push(ResultsElection {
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
        });

        for contest in &election.reports {
            if contest.contest_result.is_none() || contest.contest.is_none() {
                continue;
            }
            let contest_result = contest.contest_result.clone().unwrap();
            let current_contest = contest.contest.clone().unwrap();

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

            let annotations = contest_result_annotations(&contest_result)?;

            if let Some(area) = &contest.area {
                results_area_contests.push(ResultsAreaContest {
                    id: Uuid::new_v4().into(),
                    tenant_id: tenant_id.into(),
                    election_event_id: election_event_id.into(),
                    election_id: election.election_id.clone(),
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
                    results_area_contest_candidates.push(ResultsAreaContestCandidate {
                        id: Uuid::new_v4().into(),
                        tenant_id: tenant_id.into(),
                        election_event_id: election_event_id.into(),
                        election_id: election.election_id.clone(),
                        contest_id: current_contest.id.clone(),
                        candidate_id: candidate.candidate.id.clone(),
                        results_event_id: results_event_id.into(),
                        area_id: area.id.clone(),
                        cast_votes: Some(db_count(candidate.total_count, "total_count")?),
                        cast_votes_percent: Some(cast_votes_percent.clamp(0.0, 1.0).try_into()?),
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
                results_contests.push(ResultsContest {
                    id: Uuid::new_v4().into(),
                    tenant_id: tenant_id.into(),
                    election_event_id: election_event_id.into(),
                    election_id: election.election_id.clone(),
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
                    results_contest_candidates.push(ResultsContestCandidate {
                        id: Uuid::new_v4().into(),
                        tenant_id: tenant_id.into(),
                        election_event_id: election_event_id.into(),
                        election_id: election.election_id.clone(),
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
    }
    insert_results_contests(
        hasura_transaction,
        tenant_id.into(),
        election_event_id.into(),
        results_event_id.into(),
        results_contests.clone(),
    )
    .await?;

    insert_results_area_contests(
        hasura_transaction,
        tenant_id.into(),
        election_event_id.into(),
        results_event_id.into(),
        results_area_contests.clone(),
    )
    .await?;

    insert_results_elections(
        hasura_transaction,
        tenant_id,
        election_event_id,
        results_event_id,
        results_elections.clone(),
    )
    .await?;

    insert_results_contest_candidates(
        hasura_transaction,
        tenant_id,
        election_event_id,
        results_event_id,
        results_contest_candidates.clone(),
    )
    .await?;

    insert_results_area_contest_candidates(
        hasura_transaction,
        tenant_id,
        election_event_id,
        results_event_id,
        results_area_contest_candidates.clone(),
    )
    .await?;

    Ok(())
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
        let results = state
            .get_results(false)
            .with_context(|| format!("Error reading the results of {results_event_id}"))?;
        save_results(
            hasura_transaction,
            results.clone(),
            tenant_id,
            election_event_id,
            &results_event_id,
        )
        .await?;
        // The run's lots (its seed, the ties it carried and those it
        // settled), which the session's next run carries.
        if let Some(lot) = read_tally_lot(base_tally_path)? {
            set_results_event_lot(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &results_event_id,
                &lot,
            )
            .await?;
        }
        // The results event's tally session and Posts, from this task
        // and its results, in the transaction that inserted it: the
        // tally session and execution rows are editable by admin-user.
        // Recorded before the files, which are recorded as its own.
        let tallied: Vec<String> = results
            .iter()
            .map(|result| result.election_id.clone())
            .collect();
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
        save_result_documents(
            hasura_transaction,
            results.clone(),
            tenant_id,
            election_event_id,
            tally_session_id,
            &results_event_id,
            base_tally_path,
            areas,
            default_language,
            tally_type_enum,
            sqlite_transaction_opt,
            execution_complete,
        )
        .await?;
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
                let results = state
                    .get_results(false)
                    .context("Error reading the tally's results")?;
                let posts = results.iter().map(|result| result.election_id.clone());
                Some(posts.collect())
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
