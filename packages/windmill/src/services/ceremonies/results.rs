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
use crate::services::ceremonies::result_documents::{
    start_result_documents, ElectionDocumentsPlan,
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
use std::time::{Duration, Instant};
use tempfile::{NamedTempFile, TempPath};
use tracing::info;
use tracing::{event, instrument, Level};
use uuid::Uuid;
use velvet::cli::state::State;
use velvet::pipes::do_tally::stored_count;
use velvet::pipes::generate_db::DATABASE_FILENAME;
use velvet::pipes::generate_reports::{
    ElectionReportDataComputed, ElectionResults, ReportDataComputed,
};
use velvet::pipes::pipe_name::PipeNameOutputDir;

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
    ) -> Result<()> {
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
                    counting_algorithm: current_contest
                        .counting_algorithm
                        .map(|val| val.to_string()),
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

    /// Inserts the rows, each table's in one call.
    async fn insert(
        self,
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        results_event_id: &str,
    ) -> Result<()> {
        if !self.contests.is_empty() {
            insert_results_contests(
                hasura_transaction,
                tenant_id.into(),
                election_event_id.into(),
                results_event_id.into(),
                self.contests,
            )
            .await?;
        }
        if !self.area_contests.is_empty() {
            insert_results_area_contests(
                hasura_transaction,
                tenant_id.into(),
                election_event_id.into(),
                results_event_id.into(),
                self.area_contests,
            )
            .await?;
        }
        if !self.contest_candidates.is_empty() {
            insert_results_contest_candidates(
                hasura_transaction,
                tenant_id,
                election_event_id,
                results_event_id,
                self.contest_candidates,
            )
            .await?;
        }
        if !self.area_contest_candidates.is_empty() {
            insert_results_area_contest_candidates(
                hasura_transaction,
                tenant_id,
                election_event_id,
                results_event_id,
                self.area_contest_candidates,
            )
            .await?;
        }
        Ok(())
    }
}

/// Inserts the results rows of the elections' reports, one chunk of reports
/// at a time, in the transaction. Returns what each election's result
/// documents are saved from, so the reports are read once.
#[instrument(skip_all)]
pub async fn save_results(
    hasura_transaction: &Transaction<'_>,
    elections: &[ElectionResults<'_>],
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<Vec<ElectionDocumentsPlan>> {
    let started = Instant::now();
    let mut read_time = Duration::ZERO;
    let mut reports_read = 0usize;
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
        .collect::<Result<Vec<ResultsElection>>>()?;
    insert_results_elections(
        hasura_transaction,
        tenant_id,
        election_event_id,
        results_event_id,
        results_elections,
    )
    .await?;

    let mut plans = Vec::with_capacity(elections.len());
    for election in elections {
        let election_id = election.election().id.to_string();
        let mut plan = ElectionDocumentsPlan::new(election.summary().blank_ballots);
        let mut chunks = election.chunks();
        loop {
            let read_started = Instant::now();
            let Some(chunk) = chunks.next() else {
                break;
            };
            let chunk = chunk?;
            read_time += read_started.elapsed();
            reports_read += chunk.len();
            plan.add_reports(&chunk)?;
            let mut rows = ResultsReportRows::default();
            rows.add_reports(
                &election_id,
                &chunk,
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
        plans.push(plan);
    }

    info!(
        "Results tables saved in {:?}: {reports_read} reports, read in {read_time:?}",
        started.elapsed()
    );
    Ok(plans)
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

    if let (Some(results_event_id), Some(state)) = (results_event_id_opt.clone(), state_opt) {
        // Results that can't be listed (the tally hasn't run every pipe) are
        // not saved. Reading one that is listed but missing fails the save.
        let reader = state.results_reader(false).ok();
        let elections = reader
            .as_ref()
            .and_then(|reader| reader.election_results().ok());
        if let Some(elections) = elections {
            // The archives only read the tally folder, so they are built
            // while the results tables are written.
            let documents = start_result_documents(
                hasura_transaction,
                &elections,
                tenant_id,
                election_event_id,
                &results_event_id,
                base_tally_path,
                areas,
                default_language,
                tally_type_enum.clone(),
                sqlite_transaction_opt,
            )
            .await?;
            let plans = save_results(
                hasura_transaction,
                &elections,
                tenant_id,
                election_event_id,
                &results_event_id,
            )
            .await?;
            documents
                .save(
                    hasura_transaction,
                    &plans,
                    tenant_id,
                    election_event_id,
                    &results_event_id,
                    base_tally_path,
                    tally_type_enum,
                    sqlite_transaction_opt,
                    tally_reports_policy,
                )
                .await?;
        }

        Ok(results_event_id_opt)
    } else {
        Ok(previous_execution.results_event_id)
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
                        tally_reports_policy,
                    )
                    .await
                })?;
                Ok(process_result)
            })?;
        results_event_id_opt
    };

    if let Some(ref results_event_id) = results_event_id_opt {
        let started = Instant::now();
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

        info!("Results database uploaded in {:?}", started.elapsed());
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
    use std::collections::HashMap;
    use velvet::pipes::do_tally::ContestResult;
    use velvet::pipes::generate_reports::{BasicArea, CandidateResultForReport};

    /// Contest and area-contest reports with results and candidates.
    fn reports(contests: usize, areas: usize) -> Vec<ReportDataComputed> {
        let mut reports = vec![];
        for contest_index in 0..contests {
            let contest = Contest {
                id: format!("contest-{contest_index}"),
                election_id: "election".to_string(),
                ..Default::default()
            };
            let candidate_result = (0..3)
                .map(|candidate_index| CandidateResultForReport {
                    candidate: Candidate {
                        id: format!("candidate-{contest_index}-{candidate_index}"),
                        ..Default::default()
                    },
                    total_count: (contest_index * 10 + candidate_index) as u64,
                    percentage_votes: candidate_index as f64,
                    winning_position: (candidate_index == 0).then_some(1),
                })
                .collect::<Vec<_>>();
            for area_index in std::iter::once(None).chain((0..areas).map(Some)) {
                reports.push(ReportDataComputed {
                    election_name: "Election".to_string(),
                    election_alias: String::new(),
                    election_id: "election".to_string(),
                    election_event_id: "event".to_string(),
                    tenant_id: "tenant".to_string(),
                    contest: Some(contest.clone()),
                    contest_result: Some(ContestResult {
                        contest: contest.clone(),
                        total_votes: (contest_index + area_index.unwrap_or(0)) as u64,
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
                    candidate_result: candidate_result.clone(),
                    channel_type: None,
                    election_results: None,
                    participation_by_channel: vec![],
                    show_candidate_results: false,
                });
            }
        }
        reports
    }

    /// The rows as JSON, without their random ids.
    fn without_ids<T: serde::Serialize>(rows: &[T]) -> Vec<serde_json::Value> {
        rows.iter()
            .map(|row| {
                let mut value = serde_json::to_value(row).unwrap();
                value.as_object_mut().unwrap().remove("id");
                value
            })
            .collect()
    }

    fn rows_in_chunks(reports: &[ReportDataComputed], chunk: usize) -> ResultsReportRows {
        let mut all = ResultsReportRows::default();
        for chunk in reports.chunks(chunk) {
            let mut rows = ResultsReportRows::default();
            rows.add_reports("election", chunk, "tenant", "event", "results-event")
                .unwrap();
            all.contests.extend(rows.contests);
            all.area_contests.extend(rows.area_contests);
            all.contest_candidates.extend(rows.contest_candidates);
            all.area_contest_candidates
                .extend(rows.area_contest_candidates);
        }
        all
    }

    /// Rows added a chunk of reports at a time, as save_results inserts
    /// them, are the rows of all the reports at once.
    #[test]
    fn rows_of_report_chunks_are_the_rows_of_all_reports() {
        let reports = reports(5, 7);
        let expected = rows_in_chunks(&reports, reports.len());
        assert_eq!(expected.contests.len(), 5);
        assert_eq!(expected.area_contests.len(), 35);
        assert_eq!(expected.contest_candidates.len(), 15);
        assert_eq!(expected.area_contest_candidates.len(), 105);
        for chunk in [1, 2, 3, 8, 13] {
            let rows = rows_in_chunks(&reports, chunk);
            assert_eq!(without_ids(&rows.contests), without_ids(&expected.contests));
            assert_eq!(
                without_ids(&rows.area_contests),
                without_ids(&expected.area_contests)
            );
            assert_eq!(
                without_ids(&rows.contest_candidates),
                without_ids(&expected.contest_candidates)
            );
            assert_eq!(
                without_ids(&rows.area_contest_candidates),
                without_ids(&expected.area_contest_candidates)
            );
        }
    }
}
