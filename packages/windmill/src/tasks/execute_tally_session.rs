// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::area::get_event_areas;
use crate::postgres::cast_vote::count_unresolved_cast_votes_by_area;
use crate::postgres::election::set_election_initialization_report_generated;
use crate::postgres::election_event::{get_election_event_by_id, update_election_event_status};
use crate::postgres::keys_ceremony::{get_keys_ceremonies, get_keys_ceremony_by_id};
use crate::postgres::reports::get_template_alias_for_report;
use crate::postgres::reports::ReportType;
use crate::postgres::results_event::insert_results_event;
use crate::postgres::tally_session::get_tally_session_by_id;
use crate::postgres::tally_session::{
    update_tally_session_annotation, update_tally_session_status,
};
use crate::postgres::tally_session_contest::update_tally_session_contests_annotations;
use crate::postgres::tally_session_execution::insert_tally_session_execution;
use crate::postgres::tally_session_resolution::get_resolution_by_tally_session;
use crate::postgres::tally_sheet::get_approved_tally_sheets_by_event;
use crate::postgres::template::get_template_by_alias;
use crate::services::cast_votes::{count_cast_votes_election, ElectionCastVotes};
use crate::services::celery_app::get_celery_app;
use crate::services::ceremonies::auditable_ballots::export_auditable_ballots;
use crate::services::ceremonies::election_electorates::{
    counted_before, record_election_electorates, recorded_election_areas,
    recorded_election_electorates, records_electorates, ElectionElectorates,
};
use crate::services::ceremonies::insert_ballots::{
    get_elections_end_dates, insert_ballots_messages,
};
use crate::services::ceremonies::keys_ceremony::get_keys_ceremony_board;
use crate::services::ceremonies::result_readiness::{
    expected_area_contests, lock_active_tally, record_result_origins, uses_readiness_policy,
};
use crate::services::ceremonies::results::populate_results_tables;
use crate::services::ceremonies::serialize_logs::{
    append_tally_finished, append_tally_updated, print_messages, update_tally_board_logs,
};
use crate::services::ceremonies::tally_ballot_styles::{
    load_ballot_style_rows_without_eml, load_tally_ballot_styles, TallyBallotStyle,
};
use crate::services::ceremonies::tally_ceremony::find_last_tally_session_execution_and_all_related_data;
use crate::services::ceremonies::tally_ceremony::{
    get_tally_ceremony_status, set_tally_session_completed,
};
use crate::services::ceremonies::tally_progress::generate_tally_progress;
use crate::services::ceremonies::tally_resolution::{
    build_tie_resolutions_map, handle_pending_irv_resolutions,
};
use crate::services::ceremonies::tally_session_error::handle_tally_session_error;
use crate::services::ceremonies::velvet_tally::run_velvet_tally;
use crate::services::ceremonies::velvet_tally::AreaContestDataType;
use crate::services::cpu_bound::{
    board_verification_pool, run_in_place_cpu_bound, spawn_cpu_bound,
};
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::election::get_election_event_elections;
use crate::services::election_event_board::get_election_event_board;
use crate::services::election_event_status::get_election_event_status;
use crate::services::electoral_log::ElectoralLog;
use crate::services::pg_lock::{
    run_while_held, LeaseKeeper, LeaseOutcome, PgLock, DEFAULT_LEASE_SECONDS,
};
use crate::services::protocol_manager;
use crate::services::reports::electoral_results::ElectoralResults;
use crate::services::reports::initialization::InitializationTemplate;
use crate::services::reports::template_renderer::{
    ReportOriginatedFrom, ReportOrigins, TemplateRenderer,
};
use crate::services::reports::utils::get_public_asset_template;
use crate::services::tally_sheets::validation::validate_tally_sheet;
use crate::services::tasks_semaphore::acquire_semaphore;
use crate::services::temp_path::{
    PUBLIC_ASSETS_ELECTORAL_RESULTS_TEMPLATE_SYSTEM, PUBLIC_ASSETS_INITIALIZATION_TEMPLATE_SYSTEM,
};
use crate::services::users::list_users;
use crate::services::users::ListUsersFilter;
use crate::services::weight_batches::{
    collect_plaintext_batches, contest_weight_batches, plaintexts_by_batch, session_weight_batches,
    PlaintextBatch, PlaintextsByBatch,
};
use crate::types::error::{Error, Result};
use anyhow::{anyhow, Context, Result as AnyhowResult};
use b3::messages::artifact::Configuration;
use b3::messages::{message::Message, statement::StatementType};
use celery::prelude::TaskError;
use chrono::{DateTime, Duration, Utc};
use deadpool_postgres::Client as DbClient;
use deadpool_postgres::Transaction;
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use sequent_core::ballot::Contest;
use sequent_core::ballot::ContestEncryptionPolicy;
use sequent_core::ballot::TallyPartialResultsPolicy;
use sequent_core::ballot::Weight;
use sequent_core::ballot::WeightedVotingPolicy;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::serialization::deserialize_with_path::*;
use sequent_core::services::area_tree::TreeNode;
use sequent_core::services::area_tree::TreeNodeArea;
use sequent_core::services::date::ISO8601;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::ceremonies::CountingAlgType;
use sequent_core::types::ceremonies::TallyExecutionStatus;
use sequent_core::types::ceremonies::TallyRunReason;
use sequent_core::types::ceremonies::TallyTrusteeStatus;
use sequent_core::types::ceremonies::TallyType;
use sequent_core::types::ceremonies::{CeremoniesPolicy, TallyCeremonyStatus};
use sequent_core::types::ceremonies::{
    TallySessionResolution, TallySessionResolutionData, TallySessionResolutionStatus,
    TallySessionResolutionType, TieBreakingMethod,
};
use sequent_core::types::hasura::core::Area;
use sequent_core::types::hasura::core::BallotStyle as BallotStyleHasura;
use sequent_core::types::hasura::core::ElectionEvent;
use sequent_core::types::hasura::core::KeysCeremony;
use sequent_core::types::hasura::core::TallySession;
use sequent_core::types::hasura::core::TallySessionContest;
use sequent_core::types::hasura::core::TallySessionContestAnnotations;
use sequent_core::types::hasura::core::TallySessionExecution;
use sequent_core::types::hasura::core::TallySheet;
use sequent_core::types::templates::PrintToPdfOptionsLocal;
use sequent_core::types::templates::ReportExtraConfig;
use sequent_core::types::templates::SendTemplateBody;
use serde_json;
use std::collections::HashMap;
use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Instant;
use strand::backend::ristretto::RistrettoCtx;
use tempfile::tempdir;
use tracing::{event, info, instrument, warn, Level};
use uuid::Uuid;

fn generate_acclaimed_area_contests(
    ballot_styles: &[Arc<TallyBallotStyle>],
    areas_map: &HashMap<&str, Arc<Area>>,
) -> Vec<AreaContestDataType> {
    let mut found = HashSet::new();
    let mut result = Vec::new();

    for ballot_style in ballot_styles {
        let Some(area) = areas_map.get(ballot_style.area_id.as_str()) else {
            event!(Level::WARN, "Area not found {}", ballot_style.area_id);
            continue;
        };
        for contest in ballot_style
            .contests
            .iter()
            .filter(|contest| contest.is_acclaimed())
        {
            if !found.insert((ballot_style.area_id.as_str(), contest.id.as_str())) {
                continue;
            }
            result.push(AreaContestDataType {
                plaintext_batches: Vec::new(),
                contest: Arc::clone(contest),
                ballot_style: Arc::clone(ballot_style),
                eligible_voters: 0,
                area: Arc::clone(area),
                auditable_votes: 0,
                votes_by_channel: None,
            });
        }
    }

    result
}

/// Each area, shared by all of its area-contests. The last area with a given
/// id wins, as it did when this was a map of clones.
fn shared_areas_by_id(areas: &[Area]) -> HashMap<&str, Arc<Area>> {
    areas
        .iter()
        .map(|area| (area.id.as_str(), Arc::new(area.clone())))
        .collect()
}

/// The positions of the ballot styles of each (area id, election id), in
/// list order, so that a lookup finds the same style the linear search over
/// the whole list found first.
fn ballot_styles_by_area_election(
    ballot_styles: &[Arc<TallyBallotStyle>],
) -> HashMap<(&str, &str), Vec<usize>> {
    let mut map: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (index, ballot_style) in ballot_styles.iter().enumerate() {
        map.entry((ballot_style.area_id.as_str(), ballot_style.election_id()))
            .or_default()
            .push(index);
    }
    map
}

#[instrument(skip_all, err)]
fn generate_area_contests_mc(
    relevant_plaintexts: &PlaintextsByBatch<'_>,
    ballot_styles: &[Arc<TallyBallotStyle>],
    tally_session_contest: &[TallySessionContest],
    areas_map: &HashMap<&str, Arc<Area>>,
    weight_batches: u32,
) -> AnyhowResult<Vec<AreaContestDataType>> {
    let styles_index = ballot_styles_by_area_election(ballot_styles);
    let mut almost_vec: Vec<AreaContestDataType> = vec![];
    for session_election in tally_session_contest {
        // the first style of this area and election
        let Some(ballot_style) = styles_index
            .get(&(
                session_election.area_id.as_str(),
                session_election.election_id.as_str(),
            ))
            .and_then(|indexes| indexes.first())
            .map(|index| &ballot_styles[*index])
        else {
            event!(
                Level::WARN,
                "IGNORING: no ballot style for tally session contest {} (area {}, election {})",
                session_election.id,
                session_election.area_id,
                session_election.election_id
            );
            continue;
        };
        let Some(area) = areas_map.get(session_election.area_id.as_str()) else {
            event!(Level::INFO, "Area not found {}", session_election.area_id);
            continue;
        };
        let contests = ballot_style.votable_contests().collect::<Vec<_>>();
        if contests.is_empty() {
            event!(
                Level::WARN,
                "IGNORING: tally session contest {} has no encrypted contests",
                session_election.id
            );
            continue;
        };

        // Extract plaintexts once per session, across every batch the area
        // owns. Without weighting that is the single batch it always was.
        // We wrap this in an Option. We will 'take' it for the first valid contest we find.
        let mut pending_plaintexts: Option<Vec<PlaintextBatch>> =
            collect_plaintext_batches(session_election, relevant_plaintexts, weight_batches)?;

        if pending_plaintexts.is_none() {
            // Skips the whole batch if there are no plaintexts.
            continue;
        }

        let (eligible_voters, auditable_votes, votes_by_channel) =
            if let Some(annotations) = session_election.annotations.clone() {
                let annotations: TallySessionContestAnnotations = deserialize_value(annotations)?;

                (
                    annotations.elegible_voters,
                    annotations.ballots_without_voter,
                    annotations.votes_by_channel,
                )
            } else {
                (0u64, 0u64, Default::default())
            };

        for contest in contests {
            let area_id = &session_election.area_id;
            let election_id = &session_election.election_id;

            // Assign plaintexts to the first VALID contest
            // .take() returns the value inside the Option and replaces it with None.
            // This ensures plaintexts are added exactly once, to the first contest that survives the checks above.
            let plaintext_batches = if let Some(plaintext_batches) = pending_plaintexts.take() {
                info!(
                    "Multi Contests: Adding {} plaintexts in {} batches for area {} and election {}",
                    plaintext_batches
                        .iter()
                        .map(|batch| batch.plaintexts.len())
                        .sum::<usize>(),
                    plaintext_batches.len(),
                    area_id,
                    election_id
                );
                plaintext_batches
            } else {
                vec![]
            };

            almost_vec.push(AreaContestDataType {
                plaintext_batches,
                contest: Arc::clone(contest),
                ballot_style: Arc::clone(ballot_style),
                eligible_voters,
                auditable_votes,
                votes_by_channel: votes_by_channel.clone(),
                area: Arc::clone(area),
            })
        }
    }

    Ok(almost_vec)
}

#[instrument(skip_all, err)]
fn generate_area_contests(
    relevant_plaintexts: &PlaintextsByBatch<'_>,
    ballot_styles: &[Arc<TallyBallotStyle>],
    tally_session_contest: &[TallySessionContest],
    areas_map: &HashMap<&str, Arc<Area>>,
    weight_batches: u32,
) -> AnyhowResult<Vec<AreaContestDataType>> {
    event!(
        Level::WARN,
        "Num sequent_backend_tally_session_contest = {}",
        &tally_session_contest.len()
    );
    let styles_index = ballot_styles_by_area_election(ballot_styles);

    // A loop rather than `filter_map`, because gathering the plaintexts can
    // fail and a closure has nowhere to report it. Hoisting that call above the
    // guards instead would make a row they deliberately skip -- no ballot
    // style, no contest, no area -- able to abort every election in the
    // session.
    let mut almost_vec: Vec<AreaContestDataType> = vec![];
    for session_contest in tally_session_contest.iter() {
        let session_contest_id = session_contest.contest_id.clone().unwrap_or_default();
        // the first style of this area and election that has the contest
        let Some(ballot_style) = styles_index
            .get(&(
                session_contest.area_id.as_str(),
                session_contest.election_id.as_str(),
            ))
            .into_iter()
            .flatten()
            .map(|index| &ballot_styles[*index])
            .find(|ballot_style| {
                ballot_style
                    .contests
                    .iter()
                    .any(|contest| contest.id == session_contest_id)
            })
        else {
            event!(Level::WARN, "IGNORING: Ballot Style not found for area id = {}, election id = {}, contest id = {}", session_contest.area_id, session_contest.election_id, session_contest_id);
            continue;
        };

        let Some(contest) = ballot_style.contests.iter().find(|contest| {
            contest.election_id == session_contest.election_id && contest.id == session_contest_id
        }) else {
            event!(
                Level::WARN,
                "IGNORING: Contest not found for contest id = {}",
                session_contest_id
            );
            continue;
        };

        let Some(area) = areas_map.get(ballot_style.area_id.as_str()) else {
            event!(Level::INFO, "Area not found {}", ballot_style.area_id);
            continue;
        };
        // Below every guard, not just most of them: this call can fail, and a
        // row the guards above deliberately skip must not be able to abort
        // every election in the session.
        let Some(plaintext_batches) =
            collect_plaintext_batches(session_contest, relevant_plaintexts, weight_batches)?
        else {
            continue;
        };

        let (eligible_voters, auditable_votes, votes_by_channel) = if let Some(annotations) =
            session_contest.annotations.clone()
        {
            let Ok(annotations) = deserialize_value::<TallySessionContestAnnotations>(annotations)
            else {
                continue;
            };

            (
                annotations.elegible_voters,
                annotations.ballots_without_voter,
                annotations.votes_by_channel,
            )
        } else {
            (0u64, 0u64, Default::default())
        };

        almost_vec.push(AreaContestDataType {
            plaintext_batches,
            contest: Arc::clone(contest),
            ballot_style: Arc::clone(ballot_style),
            eligible_voters,
            auditable_votes,
            votes_by_channel,
            area: Arc::clone(area),
        });
    }

    Ok(almost_vec)
}

/// Fails, naming the first such area, when an area-contest's area is not in
/// the area tree. Building the tree already refuses areas outside it (a
/// missing parent or a cycle), so this checks set membership instead of
/// searching the tree from its root once per area-contest.
fn ensure_areas_in_tree(
    area_contests: &[AreaContestDataType],
    areas_tree: &TreeNode<()>,
) -> Result<()> {
    let tree_area_ids: HashSet<&str> = areas_tree
        .iter()
        .filter_map(|node| node.area.as_ref())
        .map(|area| area.id.as_str())
        .collect();
    if let Some(area_contest) = area_contests
        .iter()
        .find(|area_contest| !tree_area_ids.contains(area_contest.area.id.as_str()))
    {
        return Err(anyhow!("Area {} not found in the area tree", area_contest.area.id).into());
    }
    Ok(())
}

#[instrument(skip_all, err)]
async fn process_plaintexts(
    relevant_plaintexts: Vec<&Message>,
    ballot_styles: &[Arc<TallyBallotStyle>],
    tally_session_contest: &[TallySessionContest],
    areas: &Vec<Area>,
    contest_encryption_policy: ContestEncryptionPolicy,
    weight_batches: u32,
) -> Result<Vec<AreaContestDataType>> {
    event!(
        Level::WARN,
        "Num sequent_backend_tally_session_contest = {}",
        &tally_session_contest.len()
    );
    // Matching every area contest to its ballot style and plaintexts, and
    // locating every area in the tree, grows with the size of the election.
    let almost_vec = run_in_place_cpu_bound(|| -> Result<Vec<AreaContestDataType>> {
        let relevant_plaintexts = plaintexts_by_batch(&relevant_plaintexts);
        let areas_map = shared_areas_by_id(areas);
        let mut almost_vec = match contest_encryption_policy {
            ContestEncryptionPolicy::MULTIPLE_CONTESTS => generate_area_contests_mc(
                &relevant_plaintexts,
                ballot_styles,
                tally_session_contest,
                &areas_map,
                weight_batches,
            )?,
            ContestEncryptionPolicy::SINGLE_CONTEST => generate_area_contests(
                &relevant_plaintexts,
                ballot_styles,
                tally_session_contest,
                &areas_map,
                weight_batches,
            )?,
        };
        almost_vec.extend(generate_acclaimed_area_contests(ballot_styles, &areas_map));
        event!(Level::WARN, "Num almost_vec = {}", almost_vec.len());
        let treenode_areas: Vec<TreeNodeArea> = areas.iter().map(|area| area.into()).collect();

        let areas_tree = TreeNode::<()>::from_areas(treenode_areas)?;

        // set<area_id, contest_id>
        let found_area_contests: HashSet<(&str, &str)> = almost_vec
            .iter()
            .map(|val| (val.area.id.as_str(), val.contest.id.as_str()))
            .collect();
        event!(
            Level::WARN,
            "Num found_area_contests = {}",
            found_area_contests.len()
        );

        ensure_areas_in_tree(&almost_vec, &areas_tree)?;
        Ok(almost_vec)
    })?;

    Ok(almost_vec)
}

#[instrument(skip_all)]
fn get_execution_status(
    execution_status: Option<String>,
    completed: bool,
) -> Option<TallyExecutionStatus> {
    // Duplicate/recount nudges arriving during PDF finalization must not append
    // an error execution and displace the completed SQLite snapshot.
    if completed {
        return None;
    }
    let Some(execution_status_str) = execution_status.clone() else {
        event!(Level::INFO, "Missing execution status");

        return None;
    };
    let Some(execution_status) = TallyExecutionStatus::from_str(&execution_status_str).ok() else {
        event!(
            Level::INFO,
            "Tally session can't continue the tally with unexpected execution status {}",
            execution_status_str
        );

        return None;
    };
    let valid_status: Vec<TallyExecutionStatus> = vec![
        TallyExecutionStatus::CONNECTED,
        TallyExecutionStatus::IN_PROGRESS,
    ];
    if !valid_status.contains(&execution_status) {
        event!(
            Level::INFO,
            "Tally session can't continue the tally with unexpected execution status {}",
            execution_status_str
        );

        return None;
    };
    Some(execution_status)
}

/// Each election's census and cast votes. The census is the electorate the
/// session recorded, or, for a session that recorded none, the sum of its
/// contest areas' censuses.
#[instrument(skip_all, err)]
pub async fn count_cast_votes_election_with_census(
    tally_session_area_contest: &[TallySessionContest],
    electorates: Option<&ElectionElectorates>,
) -> Result<Vec<ElectionCastVotes>> {
    let mut cast_votes_map: HashMap<String, ElectionCastVotes> = HashMap::new();

    // (election_id, (area_ids))
    let mut election_areas_map: HashMap<String, HashSet<String>> = HashMap::new();
    for area_contest in tally_session_area_contest {
        let annotations: serde_json::Value = area_contest
            .annotations
            .clone()
            .ok_or(anyhow!("Missing annotations in tally session contest."))?;

        let annotations: TallySessionContestAnnotations = deserialize_value(annotations)?;

        let entry = cast_votes_map
            .entry(area_contest.election_id.clone())
            .or_insert_with(|| ElectionCastVotes {
                election_id: area_contest.election_id.clone(),
                census: 0,
                cast_votes: 0,
            });

        let areas_set = election_areas_map
            .entry(area_contest.election_id.clone())
            .or_insert_with(|| HashSet::new());

        if areas_set.contains(&area_contest.area_id) {
            continue;
        }

        entry.census += annotations.elegible_voters as i64;
        entry.cast_votes += annotations.casted_ballots as i64;

        areas_set.insert(area_contest.area_id.clone());
    }

    for (election_id, electorate) in electorates.into_iter().flatten() {
        cast_votes_map
            .entry(election_id.clone())
            .or_insert_with(|| ElectionCastVotes {
                election_id: election_id.clone(),
                census: 0,
                cast_votes: 0,
            })
            .census = i64::try_from(*electorate)?;
    }

    Ok(cast_votes_map.into_values().collect())
}

#[instrument(skip_all, err)]
pub async fn upsert_ballots_messages(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    board_name: &str,
    trustee_names: Vec<String>,
    messages: &Arc<Vec<Message>>,
    trusted_config: &Configuration<RistrettoCtx>,
    tally_session_contests: &Vec<TallySessionContest>,
    tally_session_hasura: &TallySession,
) -> Result<Vec<TallySessionContest>> {
    let contest_encryption_policy = tally_session_hasura
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();
    let delegated_voting_policy = tally_session_hasura
        .configuration
        .clone()
        .unwrap_or_default()
        .get_delegated_voting_policy();
    let weighted_voting_policy = tally_session_hasura
        .configuration
        .clone()
        .unwrap_or_default()
        .get_weighted_voting_policy();
    let weight_batches = session_weight_batches(
        &tally_session_hasura
            .configuration
            .clone()
            .unwrap_or_default(),
    )?;
    // Every Ballots batch on the board. Deliberately not narrowed to the
    // batches this session expects: a contest area's batches are identified by
    // its recorded mask, and rows allocated before this layout existed sit one
    // apart, so any range built around `session_id` would read a neighbouring
    // area's batch as this area's.
    let existing_ballots_batches: HashSet<i64> = messages
        .iter()
        .filter(|message| StatementType::Ballots == message.statement.get_kind())
        .map(|message| message.statement.get_batch_number() as i64)
        .collect();
    event!(
        Level::INFO,
        "existing_ballots_batches: '{:?}'",
        existing_ballots_batches
    );

    // A contest area is done when its annotations say which batches it posted
    // and every one of them is on the board. Anything else is dumped again,
    // including the case where the board write succeeded but the Hasura
    // transaction was rolled back: `add_ballots_to_board` skips a batch that
    // already exists, so re-dumping completes a partially posted area instead
    // of duplicating it.
    //
    // Asking whether *any* batch of the area is present would be wrong in both
    // directions. The dump is one board write per weight batch the area owns,
    // on a connection no transaction rolls back, so a failure part way
    // through leaves an area that has some batches and needs the rest; and a
    // row from before this layout has neighbours one number away, whose posted
    // batches are not evidence about this row at all.
    let mut missing_ballots_batches: Vec<TallySessionContest> = vec![];
    for tally_session_contest in tally_session_contests.iter() {
        let is_dumped = tally_session_contest.annotations.is_some()
            && contest_weight_batches(tally_session_contest, weight_batches)?
                .into_iter()
                .all(|(batch, _)| existing_ballots_batches.contains(&batch));
        if !is_dumped {
            missing_ballots_batches.push(tally_session_contest.clone());
        }
    }

    event!(
        Level::INFO,
        "missing_ballots_batches num: {}",
        missing_ballots_batches.len()
    );

    if missing_ballots_batches.is_empty() {
        return Ok(vec![]);
    }

    Ok(insert_ballots_messages(
        hasura_transaction,
        keycloak_transaction,
        tenant_id,
        election_event_id,
        board_name,
        trustee_names,
        Arc::clone(messages),
        trusted_config,
        missing_ballots_batches,
        contest_encryption_policy,
        delegated_voting_policy,
        weighted_voting_policy,
        weight_batches,
    )
    .await?)
}

fn get_tally_session_created_at_timestamp_secs(tally_session: &TallySession) -> Result<i64> {
    let Some(created_at) = &tally_session.created_at.clone() else {
        return Err(Error::String(format!(
            "Missing created_at for tally_session"
        )));
    };
    Ok(created_at.timestamp())
}

#[instrument(skip_all, err)]
pub fn clean_tally_sheets(
    tally_sheet_rows: &Vec<TallySheet>,
    ballot_styles: &[Arc<TallyBallotStyle>],
) -> Result<Vec<TallySheet>> {
    let contests_map: HashMap<&str, &Contest> = ballot_styles
        .iter()
        .flat_map(|ballot_style| ballot_style.contests.iter())
        .map(|contest| (contest.id.as_str(), &**contest))
        .collect();
    tally_sheet_rows
        .iter()
        .map(|tally_sheet| -> Result<TallySheet> {
            let Some(content) = tally_sheet.content.clone() else {
                return Err(
                    anyhow!("Invalid tally sheet {:?}, content missing", tally_sheet).into(),
                );
            };

            if tally_sheet.area_id != content.area_id {
                return Err(
                    anyhow!("Invalid tally sheet {:?}, area not consistent", tally_sheet).into(),
                );
            }
            if tally_sheet.contest_id != content.contest_id {
                return Err(anyhow!(
                    "Invalid tally sheet {:?}, contest not consistent",
                    tally_sheet
                )
                .into());
            }
            let Some(contest) = contests_map.get(tally_sheet.contest_id.as_str()) else {
                return Err(
                    anyhow!("Invalid tally sheet {:?}, can't find contest", tally_sheet).into(),
                );
            };
            validate_tally_sheet(tally_sheet, &contest)?;

            Ok(tally_sheet.clone())
        })
        .collect::<Result<Vec<TallySheet>>>()
}

/// The position of the first board message newer than `last_message_id`.
fn first_message_after(board_message_ids: &[i64], last_message_id: i64) -> Option<usize> {
    board_message_ids
        .iter()
        .position(|id| *id > last_message_id)
}

/// The ballot style rows `record_election_electorates` reads, without their
/// `ballot_eml`, which it does not read. It reads them only for a session
/// that did not record its election areas, so for any other no rows are read.
async fn electorate_ballot_style_rows(
    hasura_transaction: &Transaction<'_>,
    tally_session: &TallySession,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: &Vec<String>,
) -> Result<Vec<BallotStyleHasura>> {
    if recorded_election_areas(tally_session)?.is_some() {
        return Ok(Vec::new());
    }
    load_ballot_style_rows_without_eml(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_ids,
    )
    .await
}

#[instrument(skip_all, err)]
async fn map_plaintext_data(
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    ceremony_status: TallyCeremonyStatus,
    keys_ceremony: &KeysCeremony,
    tally_session: TallySession,
    tally_session_execution: TallySessionExecution,
    tally_session_contest: Vec<TallySessionContest>,
    election_ids: Vec<String>,
    force_recount: bool,
    explicit_rerun: bool,
) -> Result<
    Option<(
        Vec<AreaContestDataType>,
        i64,
        bool,
        TallyCeremonyStatus,
        Option<Vec<i64>>,
        Vec<ElectionCastVotes>,
        Vec<TallySheet>,
        ElectionEvent,
        TallySession,
        Option<Vec<Arc<TallyBallotStyle>>>,
        Vec<Area>,
        bool,
    )>,
> {
    let Some(execution_status) = get_execution_status(
        tally_session.execution_status.clone(),
        tally_session.is_execution_completed,
    ) else {
        event!(
            Level::INFO,
            "Election Event {} Tally execution status not found",
            election_event_id.clone()
        );
        return Ok(None);
    };

    // fetch election_event
    let Ok(election_event) =
        get_election_event_by_id(hasura_transaction, &tenant_id, &election_event_id).await
    else {
        event!(
            Level::INFO,
            "Election Event not found {}",
            election_event_id.clone()
        );

        return Ok(None);
    };

    // get name of bulletin board
    let (bulletin_board, _) = get_keys_ceremony_board(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        keys_ceremony,
    )
    .await?;

    // let tally_session = &tally_session_data.sequent_backend_tally_session[0];
    let tally_session_created_at_timestamp_secs =
        get_tally_session_created_at_timestamp_secs(&tally_session)? as u64;

    let keys_ceremonies = get_keys_ceremonies(hasura_transaction, &tenant_id, &election_event_id)
        .await
        .with_context(|| "error listing existing keys ceremonies")?;

    if keys_ceremonies.is_empty() {
        event!(
            Level::INFO,
            "Election Event {} has no keys ceremony",
            election_event_id.clone()
        );
        return Ok(None);
    }

    let keys_ceremony_policy = keys_ceremony.policy();

    let threshold = keys_ceremonies[0].threshold as usize;
    let mut available_trustees: Vec<String> = match keys_ceremony_policy {
        CeremoniesPolicy::MANUAL_CEREMONIES => ceremony_status
            .trustees
            .into_iter()
            .filter(|trustee| TallyTrusteeStatus::KEY_RESTORED == trustee.status)
            .map(|trustee| trustee.name.clone())
            .collect(),
        CeremoniesPolicy::AUTOMATED_CEREMONIES => ceremony_status
            .trustees
            .into_iter()
            .map(|trustee| trustee.name.clone())
            .collect(),
    };

    let mut rng = StdRng::from_os_rng();
    available_trustees.shuffle(&mut rng);

    let trustee_names: Vec<String> = available_trustees.into_iter().take(threshold).collect();

    if trustee_names.len() < threshold {
        event!(
            Level::INFO,
            "Election Event {} has {} connected trustees but threshold is {}",
            election_event_id.clone(),
            trustee_names.len(),
            threshold
        );
        return Ok(None);
    }
    event!(
        Level::INFO,
        "Election Event {}. Selected trustees {:#?}",
        election_event_id.clone(),
        trustee_names
    );

    if execution_status != TallyExecutionStatus::IN_PROGRESS {
        event!(
            Level::INFO,
            "Skipping tally session {} for event {} as execution status '{}' is not '{}'",
            tally_session.id,
            tally_session.election_event_id,
            execution_status.to_string(),
            TallyExecutionStatus::IN_PROGRESS.to_string()
        );
        return Ok(None);
    }

    // Refuse to tally while a contest area has a vote whose Datafix outcome is
    // unresolved. Those votes are not countable, so proceeding would silently
    // under-count the area.
    let tenant_uuid = parse_uuid_v4(&tenant_id).with_context(|| "Error parsing tenant_id")?;
    let election_event_uuid =
        parse_uuid_v4(&election_event_id).with_context(|| "Error parsing election_event_id")?;
    let unresolved_by_area =
        count_unresolved_cast_votes_by_area(hasura_transaction, &tenant_uuid, &election_event_uuid)
            .await?;
    if let Some((contest, unresolved_count)) =
        first_unresolved_contest_area(&tally_session_contest, &unresolved_by_area)?
    {
        return Err(anyhow!(
            "Refusing to tally election {} area {} for event {election_event_id}: \
             {unresolved_count} cast vote(s) have an unresolved Datafix outcome",
            contest.election_id,
            contest.area_id,
        )
        .into());
    }

    let last_message_id: i64 = tally_session_execution.current_message_id as i64;

    // Determine whether this is a tie-break re-run by checking if any resolved
    // resolutions exist for this session.
    let (tie_break_rerun, resolved_resolution_ids) = {
        let all_resolutions = get_resolution_by_tally_session(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            &tally_session_id,
        )
        .await
        .unwrap_or_default();
        let is_rerun = !build_tie_resolutions_map(&all_resolutions).is_empty();
        let ids = all_resolutions
            .iter()
            .filter(|r| r.status == TallySessionResolutionStatus::Resolved)
            .map(|r| r.id.clone())
            .collect::<Vec<_>>();
        (is_rerun, ids)
    };

    // The reason recorded on the execution row is authoritative; the celery
    // argument only reflects what the enqueuing process knew. That message can
    // be lost without the recount ever running -- expired while no worker was
    // consuming, or dropped because a concurrent process_board run held the
    // lock and this task returned early -- and the reason would go with it.
    // Reading it from the row instead means whichever task next wins the lock
    // carries the recount out, so a lost message costs a delay rather than the
    // recount itself. The argument is still honoured so that a message queued
    // by an older producer keeps working.
    let force_recount =
        force_recount || tally_session_execution.run_reason() == TallyRunReason::RECOUNT;

    let recorded_electorates = recorded_election_electorates(&tally_session)?;
    let was_counted = counted_before(&tally_session_execution);

    let board_client = protocol_manager::get_b3_pgsql_client().await?;
    let newest_board_message_id = board_client.get_max_message_id(&bulletin_board).await?;
    let decision = board_read_decision(
        last_message_id,
        newest_board_message_id,
        tie_break_rerun || force_recount,
        tally_session_contest
            .iter()
            .any(|contest| contest.annotations.is_none())
            || records_electorates(
                recorded_electorates.is_some(),
                &tally_session_contest,
                false,
                was_counted,
            ),
    );
    if decision == BoardReadDecision::NothingNew {
        event!(
            Level::INFO,
            "No board messages after {last_message_id} — skipping without reading the board"
        );
        return Ok(None);
    }

    let manager =
        protocol_manager::get_protocol_manager::<strand::backend::ristretto::RistrettoCtx>(
            hasura_transaction,
            &tenant_id,
            Some(&election_event_id),
            &bulletin_board,
        )
        .await?;
    let manager_pk = strand::signature::StrandSignaturePk::from_sk(&manager.signing_key)?;
    // Every row is verified, a page at a time on blocking threads while the
    // next page is read. Only the messages whose content is read below are
    // kept whole; of the rest, only their ids and summaries, which is what the
    // logs and the progress read.
    let (board_message_ids, board) = protocol_manager::read_verified_board(
        &protocol_manager::DatabaseBoardPages {
            client: &board_client,
            board_name: &bulletin_board,
        },
        manager_pk,
        protocol_manager::tally_keeps_message,
        b3::client::pgsql::MESSAGES_PAGE_SIZE,
        board_verification_pool()?,
    )
    .await?;
    event!(
        Level::INFO,
        "Num board_messages {}",
        board_message_ids.len()
    );
    let b3::messages::trusted_board::ReadBoard {
        configuration: trusted_config,
        summaries: board_summaries,
        retained: messages,
    } = board;
    print_messages(&board_summaries, &bulletin_board)?;
    // Shared with the ballot dump below, which used to read and verify the
    // whole board a second time.
    let messages = Arc::new(messages);

    // `create_tally_ceremony` refuses this combination when a session is
    // created, but a recount re-executes an existing session without going
    // through it, and ballots can be republished between creation and
    // execution. Velvet applies an area weight unconditionally, so without this
    // every ballot in a weighted area would be counted area_weight times on top
    // of its per-voter weight.
    //
    // This runs before the ballots are dumped, because posting the batches is
    // what makes each voter's weight public, and the board write is on
    // its own connection that a rolled back transaction would not undo.
    // The published ballot styles are read only once a run needs them, and
    // at most once.
    let mut loaded_ballot_styles: Option<Vec<Arc<TallyBallotStyle>>> = None;
    if tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_weighted_voting_policy()
        == WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING
    {
        // Read here rather than higher up so that a session not using this
        // policy does not pay for it on every board poll.
        let published_ballot_styles = load_tally_ballot_styles(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            &election_ids,
        )
        .await?;
        let weighted: Vec<String> = published_ballot_styles
            .iter()
            .filter(|ballot_style| {
                ballot_style
                    .area_annotations
                    .as_ref()
                    .map(|annotations| annotations.get_weight())
                    .is_some_and(|weight| weight != Weight::default())
            })
            .map(|ballot_style| ballot_style.area_id.clone())
            .collect();
        if !weighted.is_empty() {
            return Err(anyhow!(
                "Refusing to tally: voter-weighted voting is enabled while these \
                 areas still carry their own weight in the published ballots, \
                 which would multiply the two: {}. This has to be corrected \
                 before the ballots are published: set the weighted voting \
                 policy back to areas-weighted voting, which makes the weight \
                 editable again, clear it on these areas, set the policy to \
                 voters-weighted voting and publish. Once voting has begun the \
                 ballots cannot be republished, so at this point there is no \
                 remedy left",
                weighted.join(", ")
            )
            .into());
        }

        // A tally sheet can be approved after the session was created, so this
        // is re-checked here rather than only at creation. Its votes carry no
        // weight and would be added to the weighted totals at one each, which
        // decides contests rather than merely under-counting them.
        // Scoped to this session's elections, like the two refusals above it.
        // An approved sheet belonging to a different election in the same event
        // says nothing about this tally, and refusing on it would name a remedy
        // -- withdraw the sheet -- that destroys that other election's paper
        // count.
        let session_election_ids: Vec<String> =
            tally_session.election_ids.clone().unwrap_or_default();
        let approved_tally_sheets: Vec<_> =
            get_approved_tally_sheets_by_event(hasura_transaction, &tenant_id, &election_event_id)
                .await?
                .into_iter()
                // An empty list needs no fallback: a session that names no
                // elections has no contest rows, so there is no tally for a
                // sheet to be counted into.
                .filter(|sheet| session_election_ids.contains(&sheet.election_id))
                .collect();
        if !approved_tally_sheets.is_empty() {
            return Err(Error::String(format!(
                "Approved tally sheets cannot be counted when voter-weighted \
                 voting is enabled: a tally sheet reports a ballot count with no \
                 weight, so its votes would be added to the weighted totals at a \
                 weight of one each. {} approved tally sheet(s) exist for this \
                 election event",
                approved_tally_sheets.len()
            )));
        }

        // Same reasoning as the area weight: the counting algorithm is read
        // from the published ballot styles at tally time, so a contest switched
        // to another algorithm and republished after the session was created
        // would otherwise reach the tally with weight-expanded ballots.
        let mut unsupported: Vec<String> = Vec::new();
        for contest in published_ballot_styles
            .iter()
            .flat_map(|ballot_style| ballot_style.votable_contests())
        {
            if contest.get_counting_algorithm() != CountingAlgType::PluralityAtLarge
                && !unsupported.contains(&contest.id)
            {
                unsupported.push(contest.id.clone());
            }
        }
        if !unsupported.is_empty() {
            return Err(anyhow!(
                "Refusing to tally: voter-weighted voting only supports the \
                 plurality-at-large counting algorithm, and these contests in \
                 the published ballots use another one: {}",
                unsupported.join(", ")
            )
            .into());
        }
        loaded_ballot_styles = Some(published_ballot_styles);
    }

    let new_ballots_messages = upsert_ballots_messages(
        hasura_transaction,
        keycloak_transaction,
        &tenant_id,
        &election_event_id,
        &bulletin_board,
        trustee_names,
        &messages,
        &trusted_config,
        &tally_session_contest,
        &tally_session,
    )
    .await?;

    if !new_ballots_messages.is_empty() {
        update_tally_session_contests_annotations(hasura_transaction, &new_ballots_messages)
            .await?;
        if records_electorates(
            recorded_electorates.is_some(),
            &tally_session_contest,
            true,
            was_counted,
        ) {
            record_election_electorates(
                hasura_transaction,
                keycloak_transaction,
                &tally_session,
                &electorate_ballot_style_rows(
                    hasura_transaction,
                    &tally_session,
                    &tenant_id,
                    &election_event_id,
                    &election_ids,
                )
                .await?,
                &tally_session_contest,
            )
            .await?;
        }

        event!(
            Level::INFO,
            "Ballots messages inserted: {} skipping iteration",
            new_ballots_messages.len()
        );
        return Ok(None);
    }

    let electorates = if records_electorates(
        recorded_electorates.is_some(),
        &tally_session_contest,
        false,
        was_counted,
    ) {
        Some(
            record_election_electorates(
                hasura_transaction,
                keycloak_transaction,
                &tally_session,
                &electorate_ballot_style_rows(
                    hasura_transaction,
                    &tally_session,
                    &tenant_id,
                    &election_event_id,
                    &election_ids,
                )
                .await?,
                &tally_session_contest,
            )
            .await?,
        )
    } else {
        recorded_electorates
    };

    let newest_message_id = board_message_ids.last().copied().unwrap_or(-1);

    // Recounts and tie-break re-runs replay the last processed message; normally
    // we require a new (unprocessed) message to proceed.
    let board_message_to_process = match first_message_after(&board_message_ids, last_message_id) {
        Some(index) => index,
        None if tie_break_rerun || force_recount => {
            event!(Level::INFO, "Replaying last board message for tally re-run");
            board_message_ids.len().checked_sub(1).ok_or_else(|| {
                anyhow::anyhow!("No board messages found for tally re-run (tie-break or recount)")
            })?
        }
        None => {
            event!(Level::INFO, "No new board messages — skipping");
            return Ok(None);
        }
    };

    // The summary at the row's position is that row's.
    let mut next_timestamp = board_summaries
        .get(board_message_to_process)
        .map(|summary| summary.timestamp)
        .ok_or_else(|| anyhow!("Board message {board_message_to_process} has no summary"))?;
    next_timestamp = std::cmp::max(tally_session_created_at_timestamp_secs, next_timestamp);

    // get the batch ids that are linked to this tally session. Under weighting
    // an area contributes one batch per weight bit its voters use, which its
    // annotations record; every other policy contributes the single batch it
    // always did.
    // Deduplicated, because completion is decided by comparing this length
    // against the number of distinct Plaintexts messages found. Two rows can
    // name the same batch when their runs overlap, which rows allocated one
    // apart before this layout existed can do, and a repeated batch would then
    // make the target unreachable.
    let weight_batches =
        session_weight_batches(&tally_session.configuration.clone().unwrap_or_default())?;
    let batch_ids = tally_session_contest
        .iter()
        .map(|tsc| contest_weight_batches(tsc, weight_batches))
        .collect::<AnyhowResult<Vec<_>>>()?
        .into_iter()
        .flatten()
        .map(|(batch, _)| batch)
        .collect::<HashSet<i64>>();

    event!(Level::INFO, "Num batch_ids {}", batch_ids.len());

    let mut new_status = get_tally_ceremony_status(tally_session_execution.status.clone())?;

    // Each step of this section walks the whole board.
    let (agreed_plaintexts, new_tally_progress, new_logs) =
        run_in_place_cpu_bound(|| -> AnyhowResult<_> {
            let agreed_plaintexts =
                b3::messages::trusted_board::agreed_plaintexts(&messages, &trusted_config);

            // find if there are new plaintexs (= with equal/higher timestamp) that have the batch ids we need
            let has_next_plaintext = agreed_plaintexts.iter().any(|message| {
                message.statement.get_timestamp() >= next_timestamp
                    && batch_ids.contains(&(message.statement.get_batch_number() as i64))
            });

            if !has_next_plaintext {
                event!(Level::INFO, "Board has no new relevant plaintexs");
            }

            let new_tally_progress = generate_tally_progress(
                &tally_session,
                &tally_session_contest,
                &board_summaries,
                &agreed_plaintexts,
            )?;
            let new_logs = update_tally_board_logs(
                &new_status.logs,
                &board_summaries,
                tally_session_created_at_timestamp_secs,
                next_timestamp,
                &batch_ids,
            )?;
            Ok((agreed_plaintexts, new_tally_progress, new_logs))
        })?;

    new_status.elections_status = new_tally_progress;
    new_status.logs = new_logs;

    if tie_break_rerun {
        let board_name = get_election_event_board(election_event.bulletin_board_reference.clone())
            .with_context(|| "missing bulletin board")?;
        let electoral_log = ElectoralLog::new(
            hasura_transaction,
            &tenant_id,
            Some(&election_event_id),
            board_name.as_str(),
        )
        .await?;
        electoral_log
            .post_tally_resumed_with_resolution(
                election_event_id.clone(),
                tally_session.election_ids.clone(),
                resolved_resolution_ids,
            )
            .await
            .with_context(|| "error posting tally resumed to electoral log")?;
    }

    // find all plaintexs (even with lower ids/timestamps) for this tally session/batch ids
    let relevant_plaintexts: Vec<&Message> = run_in_place_cpu_bound(|| {
        agreed_plaintexts
            .iter()
            .copied()
            .filter(|message| batch_ids.contains(&(message.statement.get_batch_number() as i64)))
            .collect()
    });
    event!(
        Level::INFO,
        "Num relevant_plaintexts {}",
        relevant_plaintexts.len()
    );
    let session_ids: Vec<i64> = relevant_plaintexts
        .iter()
        .map(|message| message.statement.get_batch_number() as i64)
        .collect();

    // we have all plaintexts
    let is_execution_completed = relevant_plaintexts.len() == batch_ids.len();

    let compute_results = should_compute_results(
        &tally_session
            .configuration
            .clone()
            .unwrap_or_default()
            .get_tally_partial_results_policy(),
        is_execution_completed,
        explicit_rerun,
    );
    let inputs = run_inputs(
        compute_results,
        uses_readiness_policy(tally_session.annotations.as_ref()),
    );

    // get ballot styles, from where we'll get the Contest(s)
    // Shared by every area-contest of the style rather than copied into each.
    let ballot_styles: Option<Vec<Arc<TallyBallotStyle>>> = match loaded_ballot_styles {
        Some(ballot_styles) => Some(ballot_styles),
        None if inputs.ballot_styles => Some(
            load_tally_ballot_styles(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                &election_ids,
            )
            .await?,
        ),
        None => None,
    };
    if let Some(ballot_styles) = &ballot_styles {
        event!(Level::INFO, "Num ballot_styles {}", ballot_styles.len());
    }

    if !inputs.tally {
        event!(
            Level::INFO,
            "Results are deferred: not building the tally inputs in this run"
        );
        return Ok(Some((
            Vec::new(),
            newest_message_id,
            is_execution_completed,
            new_status,
            Some(session_ids),
            Vec::new(),
            Vec::new(),
            election_event,
            tally_session,
            ballot_styles,
            Vec::new(),
            compute_results,
        )));
    }
    let ballot_styles_ref: &[Arc<TallyBallotStyle>] = ballot_styles
        .as_deref()
        .ok_or_else(|| anyhow!("The ballot styles were not read for the tally"))?;

    let areas = get_event_areas(hasura_transaction, &tenant_id, &election_event_id).await?;

    let tally_sheet_rows =
        get_approved_tally_sheets_by_event(hasura_transaction, &tenant_id, &election_event_id)
            .await?;

    let contest_encryption_policy = tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();
    let plaintexts_data: Vec<AreaContestDataType> = process_plaintexts(
        relevant_plaintexts,
        ballot_styles_ref,
        &tally_session_contest,
        &areas,
        contest_encryption_policy,
        weight_batches,
    )
    .await?;
    event!(Level::INFO, "Num plaintexts_data {}", plaintexts_data.len());
    let tally_sheets = clean_tally_sheets(&tally_sheet_rows, ballot_styles_ref)?;

    let cast_votes_count =
        count_cast_votes_election_with_census(&tally_session_contest, electorates.as_ref()).await?;
    Ok(Some((
        plaintexts_data,
        newest_message_id,
        is_execution_completed,
        new_status,
        Some(session_ids),
        cast_votes_count,
        tally_sheets,
        election_event,
        tally_session,
        ballot_styles,
        areas,
        compute_results,
    )))
}

async fn build_reports_template_data(
    tally_type_enum: TallyType,
    tenant_id: String,
    election_event_id: String,
    election_id: &str,
    hasura_transaction: &Transaction<'_>,
) -> Result<(Option<String>, String, Option<PrintToPdfOptionsLocal>)> {
    let (report_content_template, pdf_options): (Option<String>, Option<PrintToPdfOptionsLocal>) =
        match tally_type_enum {
            TallyType::INITIALIZATION_REPORT => {
                let renderer = InitializationTemplate::new(ReportOrigins {
                    tenant_id: tenant_id.clone(),
                    election_event_id: election_event_id.clone(),
                    election_id: Some(election_id.to_string()),
                    template_alias: None,
                    voter_id: None,
                    report_origin: ReportOriginatedFrom::ExportFunction,
                    executer_username: None, //TODO: fix?
                    tally_session_id: None,
                });
                let template_data_opt: Option<SendTemplateBody> = renderer
                    .get_custom_user_template_data(hasura_transaction)
                    .await
                    .map_err(|e| {
                        anyhow!("Error getting initialization report custom user template: {e:?}")
                    })?;

                match template_data_opt {
                    Some(template) => (template.document, template.pdf_options),
                    None => {
                        let default_doc: String = renderer.get_default_user_template()
                        .await
                        .map_err(|err| {
                            anyhow!("Error getting initialization report default user template: {err:?}")
                        })?;

                        let pdf_options: Option<PrintToPdfOptionsLocal> =
                            if let Ok(default_extra_config) =
                                renderer.get_default_extra_config().await
                            {
                                Some(default_extra_config.pdf_options)
                            } else {
                                None
                            };
                        (Some(default_doc), pdf_options)
                    }
                }
            }
            _ => {
                let renderer = ElectoralResults::new(ReportOrigins {
                    tenant_id: tenant_id.clone(),
                    election_event_id: election_event_id.clone(),
                    election_id: None,
                    template_alias: None,
                    voter_id: None,
                    report_origin: ReportOriginatedFrom::ExportFunction,
                    executer_username: None, //TODO: fix?
                    tally_session_id: None,
                });
                let template_data_opt: Option<SendTemplateBody> = renderer
                    .get_custom_user_template_data(hasura_transaction)
                    .await
                    .map_err(|e| {
                        anyhow!("Error getting electoral results  custom user template: {e:?}")
                    })?;

                match template_data_opt {
                    Some(template) => (template.document, template.pdf_options),
                    None => {
                        let default_doc: String = renderer.get_default_user_template()
                    .await
                    .map_err(|err| {
                        anyhow!("Error getting electoral results  default user template: {err:?}")
                    })?;
                        let pdf_options: Option<PrintToPdfOptionsLocal> =
                            if let Ok(default_extra_config) =
                                renderer.get_default_extra_config().await
                            {
                                Some(default_extra_config.pdf_options)
                            } else {
                                None
                            };
                        (Some(default_doc), pdf_options)
                    }
                }
            }
        };

    let report_system_template = match tally_type_enum {
        TallyType::INITIALIZATION_REPORT => {
            get_public_asset_template(PUBLIC_ASSETS_INITIALIZATION_TEMPLATE_SYSTEM).await?
        }
        _ => get_public_asset_template(PUBLIC_ASSETS_ELECTORAL_RESULTS_TEMPLATE_SYSTEM).await?,
    };
    Ok((report_content_template, report_system_template, pdf_options))
}

/// Whether a dispatch has to read the bulletin board.
#[derive(Debug, PartialEq, Eq)]
enum BoardReadDecision {
    Read,
    /// Nothing was posted since the last processed message and nothing else
    /// is pending, so reading the board would end in the same skip.
    NothingNew,
}

/// Decides, before the board is downloaded and verified, whether this run can
/// make progress. A run only goes past the board read when some message is
/// newer than the last processed one, unless it replays the last message (a
/// recount or a tie-break re-run) or still has bookkeeping to do before it
/// looks for new messages (ballots to post, electorates to record). An empty
/// board is read, so that the missing configuration is reported as before.
fn board_read_decision(
    last_processed_message_id: i64,
    newest_board_message_id: Option<i64>,
    replay_requested: bool,
    bookkeeping_pending: bool,
) -> BoardReadDecision {
    if replay_requested || bookkeeping_pending {
        return BoardReadDecision::Read;
    }
    match newest_board_message_id {
        Some(newest) if newest <= last_processed_message_id => BoardReadDecision::NothingNew,
        _ => BoardReadDecision::Read,
    }
}

/// What a run reads and builds after the board, besides progress and logs.
#[derive(Debug, PartialEq, Eq)]
struct RunInputs {
    /// The area-contests, the areas, the tally sheets and the cast votes
    /// counts: everything the velvet tally reads.
    tally: bool,
    /// The published ballot styles.
    ballot_styles: bool,
}

/// A run whose results are deferred builds no tally inputs: the velvet
/// tally does not run, and the completing run builds them from the whole
/// board. It still reads the ballot styles when the readiness policy needs
/// them to know which area-contests to expect.
fn run_inputs(compute_results: bool, uses_readiness: bool) -> RunInputs {
    RunInputs {
        tally: compute_results,
        ballot_styles: compute_results || uses_readiness,
    }
}

fn should_force_initial_results(
    is_execution_completed: bool,
    previous_results_event_id: Option<&str>,
) -> bool {
    is_execution_completed && previous_results_event_id.is_none()
}

/// Whether this run computes results: the velvet tally, the results tables
/// and the result documents. Progress, logs and the execution row are
/// written on every run regardless.
///
/// `explicit_rerun` is a recount, a tie-break re-run or a forced new results
/// id: those replace existing results on request, so they always compute.
fn should_compute_results(
    policy: &TallyPartialResultsPolicy,
    is_execution_completed: bool,
    explicit_rerun: bool,
) -> bool {
    match policy {
        TallyPartialResultsPolicy::EACH_RUN => true,
        TallyPartialResultsPolicy::WHEN_COMPLETE => is_execution_completed || explicit_rerun,
    }
}

#[instrument(err, skip(hasura_transaction, keycloak_transaction))]
pub async fn execute_tally_session_wrapped(
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    hasura_transaction: &Transaction<'_>,
    keycloak_transaction: &Transaction<'_>,
    tally_type: Option<String>,
    election_ids: Option<Vec<String>>,
    force_new_results_id: bool,
) -> Result<()> {
    let Some((tally_session_execution, tally_session, tally_session_contests)) =
        find_last_tally_session_execution_and_all_related_data(
            hasura_transaction,
            tenant_id.clone(),
            election_event_id.clone(),
            tally_session_id.clone(),
        )
        .await?
    else {
        event!(Level::INFO, "Can't find last execution status, skipping");
        return Ok(());
    };

    // Late nudges must stop before fallible key/template reads can append an
    // error execution that displaces the completed numeric snapshot.
    if get_execution_status(
        tally_session.execution_status.clone(),
        tally_session.is_execution_completed,
    )
    .is_none()
    {
        return Ok(());
    }

    let keys_ceremony = get_keys_ceremony_by_id(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session.keys_ceremony_id,
    )
    .await?;

    let tally_type_enum = tally_type
        .map(|val: String| TallyType::try_from(val.as_str()).unwrap_or_default())
        .unwrap_or_default();

    let election_ids_default = election_ids.clone().unwrap_or_default();
    let election_id = election_ids_default.get(0).map_or("", |v| v.as_str());

    // Check the report type and create renderer according the report type
    let (report_content_template, report_system_template, pdf_options) =
        build_reports_template_data(
            tally_type_enum.clone(),
            tenant_id.clone(),
            election_event_id.clone(),
            election_id,
            hasura_transaction,
        )
        .await?;

    let status = get_tally_ceremony_status(tally_session_execution.status.clone())?;

    // Fetch resolved tie-break resolutions to pass into the velvet tally and
    // to determine has_resolved_tie_break for populate_results_tables.
    let tie_resolutions: HashMap<String, Vec<TallySessionResolutionData>> = {
        let all_resolutions = get_resolution_by_tally_session(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            &tally_session_id,
        )
        .await
        .unwrap_or_default();
        build_tie_resolutions_map(&all_resolutions)
    };
    let has_resolved_tie_break = !tie_resolutions.is_empty();

    // Same reasoning as the replay decision: a recount must produce a fresh
    // results event even when the celery argument that requested it was
    // lost, so the reason on the execution row counts too.
    let explicit_rerun = force_new_results_id
        || has_resolved_tie_break
        || tally_session_execution.run_reason() == TallyRunReason::RECOUNT;

    // map plaintexts to contests
    let plaintexts_data_opt = map_plaintext_data(
        hasura_transaction,
        keycloak_transaction,
        tenant_id.clone(),
        election_event_id.clone(),
        tally_session_id.clone(),
        status,
        &keys_ceremony,
        tally_session.clone(),
        tally_session_execution.clone(),
        tally_session_contests.clone(),
        election_ids.clone().unwrap_or(vec![]),
        force_new_results_id,
        explicit_rerun,
    )
    .await?;

    let Some((
        plaintexts_data,
        newest_message_id,
        is_execution_completed,
        mut new_status,
        session_ids,
        cast_votes_count,
        tally_sheets,
        election_event,
        tally_session,
        ballot_styles,
        areas,
        compute_results,
    )) = plaintexts_data_opt
    else {
        event!(Level::INFO, "map_plaintext_data is None, skipping");
        return Ok(());
    };

    event!(Level::INFO, "Num plaintexts_data {}", plaintexts_data.len());

    if !compute_results {
        event!(
            Level::INFO,
            "Deferring results until every batch is decrypted ({} batches so far)",
            session_ids
                .as_ref()
                .map(|ids| ids.len())
                .unwrap_or_default()
        );
    }

    // base temp folder
    let base_tempdir = Arc::new(tempdir()?);
    if compute_results {
        export_auditable_ballots(
            hasura_transaction,
            base_tempdir.path(),
            &tally_session_contests,
        )
        .await?;
    }

    let status = if compute_results && !plaintexts_data.is_empty() {
        match run_velvet_tally(
            &base_tempdir,
            &plaintexts_data,
            &cast_votes_count,
            &tally_sheets,
            report_content_template,
            report_system_template,
            pdf_options,
            &areas,
            hasura_transaction,
            &election_event,
            &tally_session,
            tally_type_enum.clone(),
            tie_resolutions,
        )
        .await
        {
            Ok(state) => Some(state),
            Err(err) => {
                // Propagate error - ties are no longer errors, they're detected via metadata
                return Err(err.into());
            }
        }
    } else {
        None
    };

    let default_language = election_event.get_default_language();

    // Without results to compute the session keeps the ones it had, exactly as
    // a run without new decrypted ballots does. The completing run then has
    // more session ids than this one, so it gets a new results event.
    let step_started = Instant::now();
    let (results_event_id, tally_session_execution_documents) = if !compute_results {
        (tally_session_execution.results_event_id.clone(), None)
    } else {
        populate_results_tables(
            hasura_transaction,
            &base_tempdir.path().to_path_buf(),
            status,
            &tenant_id,
            &election_event_id,
            &tally_session_id,
            session_ids.clone(),
            tally_session_execution.clone(),
            &areas,
            &default_language,
            tally_type_enum.clone(),
            plaintexts_data.is_empty(),
            explicit_rerun
                || should_force_initial_results(
                    is_execution_completed,
                    tally_session_execution.results_event_id.as_deref(),
                ),
            tally_session
                .configuration
                .as_ref()
                .map(|configuration| configuration.get_tally_reports_policy())
                .unwrap_or_default(),
        )
        .await?
    };
    info!("Results saved in {:?}", step_started.elapsed());
    // The tally folder isn't read from here on, and removing its files takes
    // a while on large tallies.
    tokio::task::spawn_blocking(move || drop(base_tempdir));

    let expected = if uses_readiness_policy(tally_session.annotations.as_ref()) {
        let ballot_styles = ballot_styles
            .as_deref()
            .ok_or_else(|| anyhow!("The ballot styles were not read for the readiness policy"))?;
        let expected =
            expected_area_contests(&tally_session, &tally_session_contests, ballot_styles)?;
        lock_active_tally(hasura_transaction, &tally_session).await?;
        expected
    } else {
        Vec::new()
    };

    // Check if results contain pending IRV tie-break resolutions.
    // On a re-run after partial resolution the new results_event_id ensures
    // handle_pending_irv_resolutions only returns ties from the freshly-computed
    // results, so old annotations are not accidentally re-processed.
    if let Some(ref results_event_id_str) = results_event_id {
        let step_started = Instant::now();
        let pending_resolution_ids = handle_pending_irv_resolutions(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            results_event_id_str,
            &tally_session_id,
            election_event.bulletin_board_reference.clone(),
            tally_session.election_ids.clone(),
        )
        .await?;
        info!(
            "Pending tie-break resolutions checked in {:?}",
            step_started.elapsed()
        );

        if !pending_resolution_ids.is_empty() {
            // Insert execution record so frontend can load partial results
            let session_ids_i32: Option<Vec<i32>> = session_ids
                .clone()
                .map(|values| values.into_iter().map(|int| int as i32).collect());
            new_status.logs =
                append_tally_updated(&new_status.logs, &election_ids.clone().unwrap_or_default());
            let saved_execution = insert_tally_session_execution(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                newest_message_id as i32,
                &tally_session_id,
                Some(new_status),
                results_event_id,
                session_ids_i32,
                tally_session_execution_documents,
                // The run happened; the next execution is a normal one again,
                // which is what consumes any RECOUNT reason.
                TallyRunReason::NORMAL,
            )
            .await?;

            if uses_readiness_policy(tally_session.annotations.as_ref()) {
                record_result_origins(
                    hasura_transaction,
                    &saved_execution,
                    &tally_session.election_ids.clone().unwrap_or_default(),
                    &expected,
                    false,
                )
                .await?;
            }

            // Update status to AWAITING_INPUT
            update_tally_session_status(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                &tally_session_id,
                TallyExecutionStatus::AWAITING_INPUT,
                false,
            )
            .await?;

            return Ok(());
        }
    }

    // map_plaintext_data also calls this but at this point the credentials
    // could be expired

    let session_ids_i32: Option<Vec<i32>> = session_ids
        .clone()
        .map(|values| values.clone().into_iter().map(|int| int as i32).collect());

    new_status.logs = if is_execution_completed {
        append_tally_finished(&new_status.logs, &election_ids.clone().unwrap_or(vec![]))
    } else {
        append_tally_updated(&new_status.logs, &election_ids.clone().unwrap_or(vec![]))
    };

    // insert tally_session_execution
    let step_started = Instant::now();
    let saved_execution = insert_tally_session_execution(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        newest_message_id as i32,
        &tally_session_id,
        Some(new_status),
        results_event_id,
        session_ids_i32,
        tally_session_execution_documents,
        TallyRunReason::NORMAL,
    )
    .await?;
    info!("Tally execution saved in {:?}", step_started.elapsed());

    if uses_readiness_policy(tally_session.annotations.as_ref()) {
        let step_started = Instant::now();
        record_result_origins(
            hasura_transaction,
            &saved_execution,
            &tally_session.election_ids.clone().unwrap_or_default(),
            &expected,
            is_execution_completed,
        )
        .await?;
        info!("Result origins recorded in {:?}", step_started.elapsed());
    }

    if is_execution_completed {
        let step_started = Instant::now();
        // update tally session to flag it as completed
        set_tally_session_completed(
            hasura_transaction,
            tenant_id.clone(),
            election_event_id.clone(),
            tally_session_id.clone(),
            saved_execution.results_event_id.is_some(),
        )
        .await?;
        // get the election event
        let election_event =
            get_election_event_by_id(hasura_transaction, &tenant_id, &election_event_id).await?;
        let current_status = get_election_event_status(election_event.status)
            .ok_or(anyhow!("Empty election status"))?;
        let new_event_status = current_status.clone();
        let new_status_js = serde_json::to_value(new_event_status)?;
        update_election_event_status(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            new_status_js,
        )
        .await?;
        if tally_type_enum == TallyType::INITIALIZATION_REPORT {
            for election_id in election_ids_default {
                set_election_initialization_report_generated(
                    hasura_transaction,
                    &tenant_id,
                    &election_event_id,
                    &election_id,
                    &true,
                )
                .await?;
            }
        }
        info!("Tally session completed in {:?}", step_started.elapsed());
    }

    Ok(())
}

/// Runs the tally in one transaction, and logs its error in the session if it
/// fails. It writes only while it holds `lock`: once another run took the
/// session over, this one commits nothing and logs no error there.
#[instrument(err, skip(lock))]
pub async fn transactions_wrapper(
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    tally_type: Option<String>,
    election_ids: Option<Vec<String>>,
    force_new_results_id: bool,
    lock: PgLock,
) -> Result<()> {
    let mut keycloak_db_client: DbClient = get_keycloak_pool()
        .await
        .get()
        .await
        .with_context(|| "Error acquiring keycloak connection pool")?;
    let keycloak_transaction = keycloak_db_client
        .transaction()
        .await
        .with_context(|| "Error acquiring keycloak transaction")?;
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .with_context(|| "Error acquiring hasura connection pool")?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .with_context(|| "Error acquiring hasura transaction")?;

    let res = execute_tally_session_wrapped(
        tenant_id.clone(),
        election_event_id.clone(),
        tally_session_id.clone(),
        &hasura_transaction,
        &keycloak_transaction,
        tally_type.clone(),
        election_ids.clone(),
        force_new_results_id,
    )
    .await;

    match res {
        Ok(res) => {
            lock.ensure_held(&hasura_transaction).await?;
            let commit_started = Instant::now();
            hasura_transaction
                .commit()
                .await
                .with_context(|| "error comitting transaction")?;
            info!(
                "Tally transaction committed in {:?}",
                commit_started.elapsed()
            );
            Ok(res)
        }
        Err(err) => {
            tracing::error!("Error in transactions_wrapper: {:?}", err);
            let hasura_rollback = hasura_transaction.rollback().await;
            let keycloak_rollback = keycloak_transaction.rollback().await;
            handle_tally_session_error(
                &err.to_string(),
                &tenant_id,
                &election_event_id,
                &tally_session_id,
                &lock,
            )
            .await?;
            hasura_rollback?;
            keycloak_rollback?;
            Err(err)
        }
    }
}

// DEPLOY NOTE: `force_new_results_id` is a required positional argument, so
// any `execute_tally_session` payload already queued in RabbitMQ (produced by
// an older windmill version, e.g. during a rolling deploy) will fail to
// deserialize once this version's consumer picks it up. Drain the
// `execute_tally_session` queue (or ensure no in-flight tasks reference the
// old signature) before/while rolling out this change, rather than relying
// on a mixed-version deploy.
#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(time_limit = 1200000, max_retries = 0, expires = 15)]
pub async fn execute_tally_session(
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    tally_type: Option<String>,
    election_ids: Option<Vec<String>>,
    force_new_results_id: bool,
) -> Result<()> {
    let _permit = acquire_semaphore().await?;
    let Ok(lock) = PgLock::acquire(
        format!(
            "execute_tally_session-{}-{}-{}",
            tenant_id, election_event_id, tally_session_id
        ),
        Uuid::new_v4().to_string(),
        ISO8601::now() + Duration::seconds(120),
    )
    .await
    else {
        info!(
            "Skipping: tally in progress for event {} and session id {}",
            election_event_id, tally_session_id
        );
        return Ok(());
    };
    // Renewals run on the lease keeper's own runtime, so CPU-bound tally work
    // on the worker runtime can't let the lock expire under a running tally.
    // If the lock is lost anyway the task is aborted rather than racing the
    // run that took it over.
    let keeper = LeaseKeeper::start(&lock, DEFAULT_LEASE_SECONDS);
    let current_task = tokio::spawn(transactions_wrapper(
        tenant_id.clone(),
        election_event_id.clone(),
        tally_session_id.clone(),
        tally_type.clone(),
        election_ids.clone(),
        force_new_results_id,
        lock.clone(),
    ));
    let outcome = run_while_held(current_task, keeper.lost()).await;
    drop(keeper);
    lock.release().await?;

    match outcome {
        Ok(LeaseOutcome::Finished(result)) => result,
        Ok(LeaseOutcome::Lost) => Err(Error::String(format!(
            "Stopped tally for event {election_event_id} and session id {tally_session_id}: \
             its lock was lost"
        ))),
        Err(err) => Err(Error::String(format!("Error executing loop: {:?}", err))),
    }
}

/// The first of `contests`, in order, whose (election, area) has unresolved
/// votes in `unresolved_by_area`, as counted by
/// [`count_unresolved_cast_votes_by_area`], with their number.
fn first_unresolved_contest_area<'a>(
    contests: &'a [TallySessionContest],
    unresolved_by_area: &HashMap<(Uuid, Uuid), i64>,
) -> AnyhowResult<Option<(&'a TallySessionContest, i64)>> {
    for contest in contests {
        let election_uuid =
            parse_uuid_v4(&contest.election_id).with_context(|| "Error parsing election_id")?;
        let area_uuid = parse_uuid_v4(&contest.area_id).with_context(|| "Error parsing area_id")?;
        let unresolved_count = unresolved_by_area
            .get(&(election_uuid, area_uuid))
            .copied()
            .unwrap_or(0);
        if unresolved_count > 0 {
            return Ok(Some((contest, unresolved_count)));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {

    mod unresolved_areas {
        use super::super::first_unresolved_contest_area;
        use sequent_core::types::hasura::core::TallySessionContest;
        use std::collections::HashMap;
        use uuid::Uuid;

        /// A cast vote as the unresolved-vote guard sees it.
        struct Vote {
            election: Uuid,
            area: Uuid,
            in_progress: bool,
        }

        fn contest(election: Uuid, area: Uuid) -> TallySessionContest {
            TallySessionContest {
                id: Uuid::new_v4().to_string(),
                tenant_id: Uuid::new_v4().to_string(),
                election_event_id: Uuid::new_v4().to_string(),
                area_id: area.to_string(),
                contest_id: None,
                session_id: 1,
                created_at: None,
                last_updated_at: None,
                labels: None,
                annotations: None,
                tally_session_id: Uuid::new_v4().to_string(),
                election_id: election.to_string(),
            }
        }

        /// The guard as it was: one count per contest area, in order.
        fn per_area_reference(
            contests: &[TallySessionContest],
            votes: &[Vote],
        ) -> Option<(String, i64)> {
            contests.iter().find_map(|contest| {
                let count = votes
                    .iter()
                    .filter(|vote| {
                        vote.in_progress
                            && vote.election.to_string() == contest.election_id
                            && vote.area.to_string() == contest.area_id
                    })
                    .count() as i64;
                (count > 0).then(|| (contest.id.clone(), count))
            })
        }

        /// The grouped query, over the same votes.
        fn grouped(votes: &[Vote]) -> HashMap<(Uuid, Uuid), i64> {
            let mut counts = HashMap::new();
            for vote in votes.iter().filter(|vote| vote.in_progress) {
                *counts.entry((vote.election, vote.area)).or_insert(0) += 1;
            }
            counts
        }

        fn grouped_result(
            contests: &[TallySessionContest],
            votes: &[Vote],
        ) -> Option<(String, i64)> {
            first_unresolved_contest_area(contests, &grouped(votes))
                .unwrap()
                .map(|(contest, count)| (contest.id.clone(), count))
        }

        #[test]
        fn grouped_counts_find_the_same_area_as_per_area_counts() {
            let elections: Vec<Uuid> = (0..2).map(|_| Uuid::new_v4()).collect();
            let areas: Vec<Uuid> = (0..50).map(|_| Uuid::new_v4()).collect();
            let contests: Vec<TallySessionContest> = elections
                .iter()
                .flat_map(|election| areas.iter().map(|area| contest(*election, *area)))
                .collect();
            // Votes in areas outside the session and resolved votes count for
            // neither; the guard reports the first contest area in order.
            let other_area = Uuid::new_v4();
            let mut votes: Vec<Vote> = areas
                .iter()
                .map(|area| Vote {
                    election: elections[0],
                    area: *area,
                    in_progress: false,
                })
                .chain([Vote {
                    election: elections[1],
                    area: other_area,
                    in_progress: true,
                }])
                .collect();
            assert_eq!(per_area_reference(&contests, &votes), None);
            assert_eq!(grouped_result(&contests, &votes), None);

            for (election, area, times) in [(1, 30, 2), (0, 40, 1), (1, 5, 3)] {
                for _ in 0..times {
                    votes.push(Vote {
                        election: elections[election],
                        area: areas[area],
                        in_progress: true,
                    });
                }
                let expected = per_area_reference(&contests, &votes);
                assert!(expected.is_some());
                assert_eq!(grouped_result(&contests, &votes), expected);
            }
        }

        #[test]
        fn no_contests_have_no_unresolved_area() {
            assert!(first_unresolved_contest_area(&[], &HashMap::new())
                .unwrap()
                .is_none());
        }

        #[test]
        fn an_unparseable_area_id_is_an_error_as_before() {
            let mut bad = contest(Uuid::new_v4(), Uuid::new_v4());
            bad.area_id = "not-a-uuid".into();
            assert!(first_unresolved_contest_area(&[bad], &HashMap::new()).is_err());
        }
    }

    use crate::services::cast_votes::ElectionCastVotes;
    use crate::services::ceremonies::election_electorates::ElectionElectorates;
    use crate::tasks::execute_tally_session::{
        board_read_decision, count_cast_votes_election_with_census,
        generate_acclaimed_area_contests, get_execution_status, run_inputs, should_compute_results,
        should_force_initial_results, BoardReadDecision, RunInputs,
    };
    use anyhow::anyhow;
    use anyhow::Result;
    use sequent_core::ballot::{BallotStyle, Contest, TallyPartialResultsPolicy};
    use sequent_core::types::hasura::core::{Area, TallySessionContest};

    #[test]
    fn board_is_read_when_it_has_newer_messages() {
        assert_eq!(
            board_read_decision(41, Some(42), false, false),
            BoardReadDecision::Read
        );
        // The first run after the session was created.
        assert_eq!(
            board_read_decision(-1, Some(3), false, false),
            BoardReadDecision::Read
        );
    }

    #[test]
    fn board_is_not_read_when_nothing_was_posted_since_the_last_run() {
        assert_eq!(
            board_read_decision(42, Some(42), false, false),
            BoardReadDecision::NothingNew
        );
        // A board can't shrink, but a lower id must not trigger a read either.
        assert_eq!(
            board_read_decision(42, Some(40), false, false),
            BoardReadDecision::NothingNew
        );
    }

    #[test]
    fn recounts_and_tie_break_reruns_read_an_unchanged_board() {
        assert_eq!(
            board_read_decision(42, Some(42), true, false),
            BoardReadDecision::Read
        );
    }

    #[test]
    fn pending_bookkeeping_reads_an_unchanged_board() {
        assert_eq!(
            board_read_decision(42, Some(42), false, true),
            BoardReadDecision::Read
        );
    }

    #[test]
    fn an_empty_board_is_read_so_its_missing_configuration_is_reported() {
        assert_eq!(
            board_read_decision(-1, None, false, false),
            BoardReadDecision::Read
        );
        assert_eq!(
            board_read_decision(42, None, false, false),
            BoardReadDecision::Read
        );
    }

    #[test]
    fn completed_numeric_run_ignores_late_recount_nudges_before_processing() {
        assert!(get_execution_status(Some("IN_PROGRESS".into()), true).is_none());
        assert!(get_execution_status(Some("SUCCESS".into()), true).is_none());
        // begin_tally_session_recount clears completion before enqueueing work.
        assert!(get_execution_status(Some("IN_PROGRESS".into()), false).is_some());
    }

    #[test]
    fn initial_results_are_forced_only_after_execution_completes() {
        assert!(should_force_initial_results(true, None));
        assert!(!should_force_initial_results(false, None));
        assert!(!should_force_initial_results(
            true,
            Some("existing-results")
        ));
    }

    #[test]
    fn each_run_computes_results_from_partial_input() {
        for completed in [false, true] {
            for rerun in [false, true] {
                assert!(should_compute_results(
                    &TallyPartialResultsPolicy::EACH_RUN,
                    completed,
                    rerun
                ));
            }
        }
    }

    #[test]
    fn when_complete_waits_for_every_batch() {
        assert!(!should_compute_results(
            &TallyPartialResultsPolicy::WHEN_COMPLETE,
            false,
            false
        ));
        assert!(should_compute_results(
            &TallyPartialResultsPolicy::WHEN_COMPLETE,
            true,
            false
        ));
    }

    #[test]
    fn when_complete_still_honours_an_explicit_rerun() {
        // Recounts and tie-break re-runs are only offered on a numerically
        // complete session, but if one ever arrives early it replaces the
        // results it was asked to replace instead of being consumed silently.
        assert!(should_compute_results(
            &TallyPartialResultsPolicy::WHEN_COMPLETE,
            false,
            true
        ));
        assert!(should_compute_results(
            &TallyPartialResultsPolicy::WHEN_COMPLETE,
            true,
            true
        ));
    }

    #[test]
    fn a_deferred_run_builds_no_tally_inputs() {
        let deferred =
            should_compute_results(&TallyPartialResultsPolicy::WHEN_COMPLETE, false, false);
        assert_eq!(
            run_inputs(deferred, false),
            RunInputs {
                tally: false,
                ballot_styles: false
            }
        );
        // the readiness policy still needs the styles, not the rest
        assert_eq!(
            run_inputs(deferred, true),
            RunInputs {
                tally: false,
                ballot_styles: true
            }
        );
    }

    /// Every run that computes results builds every input, so the run that
    /// executes velvet builds them exactly as before.
    #[test]
    fn every_run_that_computes_results_builds_the_tally_inputs() {
        for policy in [
            TallyPartialResultsPolicy::EACH_RUN,
            TallyPartialResultsPolicy::WHEN_COMPLETE,
        ] {
            for completed in [false, true] {
                for explicit_rerun in [false, true] {
                    for uses_readiness in [false, true] {
                        let compute = should_compute_results(&policy, completed, explicit_rerun);
                        let inputs = run_inputs(compute, uses_readiness);
                        assert_eq!(inputs.tally, compute);
                        assert_eq!(inputs.ballot_styles, compute || uses_readiness);
                    }
                }
            }
        }
    }

    #[test]
    fn the_completing_run_of_a_deferred_tally_publishes_initial_results() {
        // Deferred runs keep the previous (absent) results id, so the run that
        // finds every batch is the first one with results and forces a new id.
        assert!(should_compute_results(
            &TallyPartialResultsPolicy::WHEN_COMPLETE,
            true,
            false
        ));
        assert!(should_force_initial_results(true, None));
    }

    #[test]
    fn acclaimed_results_do_not_require_a_tally_session_contest() {
        let contest = Contest {
            id: "acclaimed-contest".to_string(),
            election_id: "election".to_string(),
            is_acclaimed: Some(true),
            ..Default::default()
        };
        let ballot_style = BallotStyle {
            id: "style".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: "election".to_string(),
            num_allowed_revotes: None,
            description: None,
            public_key: None,
            area_id: "area".to_string(),
            area_presentation: None,
            contests: vec![contest],
            election_event_presentation: None,
            election_presentation: None,
            election_dates: None,
            election_event_annotations: None,
            election_annotations: None,
            area_annotations: None,
            multi_contest_encoding_mode: None,
        };
        let area = Area {
            id: "area".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            name: None,
            description: None,
            r#type: None,
            parent_id: None,
            presentation: None,
        };

        let areas = [area];
        let result = generate_acclaimed_area_contests(
            &[std::sync::Arc::new(super::TallyBallotStyle::from(
                ballot_style,
            ))],
            &super::shared_areas_by_id(&areas),
        );

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].contest.id, "acclaimed-contest");
        assert_eq!(result[0].area.id, "area");
        assert!(result[0].plaintext_batches.is_empty());
        assert_eq!(result[0].eligible_voters, 0);
        assert_eq!(result[0].auditable_votes, 0);
        assert!(result[0].votes_by_channel.is_none());
    }

    #[tokio::test]
    async fn test_count_cast_votes_election_with_census() -> Result<()> {
        let tally_session_contest: Vec<TallySessionContest> = vec![
            TallySessionContest {
                id: "da77960c-2982-4ee1-ae31-d78d9fccec5a".into(),
                tenant_id: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5".into(),
                election_event_id: "53c8a9ee-4cce-477b-a3a1-afc193f6a503".into(),
                area_id: "b673d615-d363-47d2-aae9-10334f987ce2".into(),
                contest_id: Some("6b3bff7c-e272-4f34-bbaf-2f27a1fad2d0".into()),
                session_id: 11,
                created_at: None,      // not used for the test
                last_updated_at: None, // not used for the test
                labels: None,
                annotations: Some(serde_json::json!({
                    "casted_ballots": 1,
                    "elegible_voters": 1,
                    "ballots_without_voter": 0
                })),
                tally_session_id: "93d39ddd-f868-4873-86fe-08948ae9e23f".into(),
                election_id: "7c261aae-5918-439a-a298-f4e89d30b5e9".into(),
            },
            TallySessionContest {
                id: "3ae7714d-76d5-4302-98d3-92d77e7162b8".into(),
                tenant_id: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5".into(),
                election_event_id: "53c8a9ee-4cce-477b-a3a1-afc193f6a503".into(),
                area_id: "7903cfd5-b782-4584-abff-0674b8507d9b".into(),
                contest_id: Some("b8bcd18f-7b1f-4c85-bcee-2ab0bf75e022".into()),
                session_id: 27,
                created_at: None,      // not used for the test
                last_updated_at: None, // not used for the test
                labels: None,
                annotations: Some(serde_json::json!({
                    "casted_ballots": 2,
                    "elegible_voters": 2,
                    "ballots_without_voter": 0
                })),
                tally_session_id: "93d39ddd-f868-4873-86fe-08948ae9e23f".into(),
                election_id: "f19bca5f-2104-43ba-a255-87870c9875c8".into(),
            },
            TallySessionContest {
                id: "338485c9-9aad-48c0-bf7c-9ed42da927a0".into(),
                tenant_id: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5".into(),
                election_event_id: "53c8a9ee-4cce-477b-a3a1-afc193f6a503".into(),
                area_id: "7903cfd5-b782-4584-abff-0674b8507d9b".into(),
                contest_id: Some("2d22e285-d9bf-45d0-a42f-86adbae3035f".into()),
                session_id: 33,
                created_at: None,      // not used for the test
                last_updated_at: None, // not used for the test
                labels: None,
                annotations: Some(serde_json::json!({
                    "casted_ballots": 2,
                    "elegible_voters": 2,
                    "ballots_without_voter": 0
                })),
                tally_session_id: "93d39ddd-f868-4873-86fe-08948ae9e23f".into(),
                election_id: "f19bca5f-2104-43ba-a255-87870c9875c8".into(),
            },
            TallySessionContest {
                id: "fa96870c-fc44-42ef-8a3c-b7d31a5a22cb".into(),
                tenant_id: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5".into(),
                election_event_id: "53c8a9ee-4cce-477b-a3a1-afc193f6a503".into(),
                area_id: "b673d615-d363-47d2-aae9-10334f987ce2".into(),
                contest_id: Some("b8bcd18f-7b1f-4c85-bcee-2ab0bf75e022".into()),
                session_id: 42,
                created_at: None,      // not used for the test
                last_updated_at: None, // not used for the test
                labels: None,
                annotations: Some(serde_json::json!({
                    "casted_ballots": 1,
                    "elegible_voters": 1,
                    "ballots_without_voter": 0
                })),
                tally_session_id: "93d39ddd-f868-4873-86fe-08948ae9e23f".into(),
                election_id: "f19bca5f-2104-43ba-a255-87870c9875c8".into(),
            },
            TallySessionContest {
                id: "1605576f-c35e-4af0-8a2b-f98e4295ac17".into(),
                tenant_id: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5".into(),
                election_event_id: "53c8a9ee-4cce-477b-a3a1-afc193f6a503".into(),
                area_id: "b673d615-d363-47d2-aae9-10334f987ce2".into(),
                contest_id: Some("438089fa-2d40-487b-be71-824ba5376212".into()),
                session_id: 47,
                created_at: None,      // not used for the test
                last_updated_at: None, // not used for the test
                labels: None,
                annotations: Some(serde_json::json!({
                    "casted_ballots": 1,
                    "elegible_voters": 1,
                    "ballots_without_voter": 0
                })),
                tally_session_id: "93d39ddd-f868-4873-86fe-08948ae9e23f".into(),
                election_id: "7c261aae-5918-439a-a298-f4e89d30b5e9".into(),
            },
            TallySessionContest {
                id: "527fa899-290c-460d-a76b-326babec03cd".into(),
                tenant_id: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5".into(),
                election_event_id: "53c8a9ee-4cce-477b-a3a1-afc193f6a503".into(),
                area_id: "7903cfd5-b782-4584-abff-0674b8507d9b".into(),
                contest_id: Some("6b3bff7c-e272-4f34-bbaf-2f27a1fad2d0".into()),
                session_id: 48,
                created_at: None,      // not used for the test
                last_updated_at: None, // not used for the test
                labels: None,
                annotations: Some(serde_json::json!({
                    "casted_ballots": 2,
                    "elegible_voters": 2,
                    "ballots_without_voter": 0
                })),
                tally_session_id: "93d39ddd-f868-4873-86fe-08948ae9e23f".into(),
                election_id: "7c261aae-5918-439a-a298-f4e89d30b5e9".into(),
            },
            TallySessionContest {
                id: "547fac16-5af7-4084-ad39-b9b72ea83613".into(),
                tenant_id: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5".into(),
                election_event_id: "53c8a9ee-4cce-477b-a3a1-afc193f6a503".into(),
                area_id: "b673d615-d363-47d2-aae9-10334f987ce2".into(),
                contest_id: Some("2d22e285-d9bf-45d0-a42f-86adbae3035f".into()),
                session_id: 49,
                created_at: None,      // not used for the test
                last_updated_at: None, // not used for the test
                labels: None,
                annotations: Some(serde_json::json!({
                    "casted_ballots": 1,
                    "elegible_voters": 1,
                    "ballots_without_voter": 0
                })),
                tally_session_id: "93d39ddd-f868-4873-86fe-08948ae9e23f".into(),
                election_id: "f19bca5f-2104-43ba-a255-87870c9875c8".into(),
            },
        ];

        let cast_votes_count =
            count_cast_votes_election_with_census(&tally_session_contest, None).await?;
        let election_ee1e1 = cast_votes_count
            .get(0)
            .ok_or(anyhow!("Election1 not found"))?;
        let election_ee1e2 = cast_votes_count
            .get(1)
            .ok_or(anyhow!("Election2 not found"))?;

        assert_eq!(election_ee1e1.census, 3);
        assert_eq!(election_ee1e1.cast_votes, 3);
        assert_eq!(election_ee1e2.census, 3);
        assert_eq!(election_ee1e2.cast_votes, 3);

        Ok(())
    }

    fn counted_area(
        election_id: &str,
        area_id: &str,
        voters: u64,
        cast: u64,
    ) -> TallySessionContest {
        TallySessionContest {
            id: format!("{election_id}-{area_id}"),
            tenant_id: "90505c8a-23a9-4cdf-a26b-4e19f6a097d5".into(),
            election_event_id: "53c8a9ee-4cce-477b-a3a1-afc193f6a503".into(),
            area_id: area_id.into(),
            contest_id: None,
            session_id: 1,
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: Some(serde_json::json!({
                "casted_ballots": cast,
                "elegible_voters": voters,
                "ballots_without_voter": 0
            })),
            tally_session_id: "93d39ddd-f868-4873-86fe-08948ae9e23f".into(),
            election_id: election_id.into(),
        }
    }

    #[tokio::test]
    async fn the_census_is_the_recorded_electorate_and_the_cast_votes_stay() -> Result<()> {
        // Election `post` spans north and south, which are tallied, and an
        // area whose contests are all acclaimed, which has no contest area in
        // the session. Election `acclaimed` is acclaimed everywhere, so the
        // session has nothing of it at all.
        let contests = vec![
            counted_area("post", "north", 3, 2),
            counted_area("post", "south", 2, 1),
        ];
        let electorates =
            ElectionElectorates::from([("post".to_string(), 7), ("acclaimed".to_string(), 4)]);

        let mut counts =
            count_cast_votes_election_with_census(&contests, Some(&electorates)).await?;
        counts.sort_by(|a, b| a.election_id.cmp(&b.election_id));
        assert_eq!(
            counts,
            vec![
                ElectionCastVotes {
                    election_id: "acclaimed".into(),
                    census: 4,
                    cast_votes: 0,
                },
                ElectionCastVotes {
                    election_id: "post".into(),
                    census: 7,
                    cast_votes: 3,
                },
            ]
        );

        // Without a recorded electorate, as for a session extracted before
        // they were recorded, the census stays the contest areas' sum.
        let mut counts = count_cast_votes_election_with_census(&contests, None).await?;
        counts.sort_by(|a, b| a.election_id.cmp(&b.election_id));
        assert_eq!(
            counts,
            vec![ElectionCastVotes {
                election_id: "post".into(),
                census: 5,
                cast_votes: 3,
            }]
        );
        Ok(())
    }

    /// Against the PostgreSQL server named by `HASURA_DB__*` and
    /// `KEYCLOAK_DB__*`, through the process's own pools. Each test writes a
    /// tally session of its own and deletes it at the end.
    mod postgres_tests {
        use crate::services::database::get_hasura_pool;
        use crate::services::pg_lock::PgLock;
        use crate::tasks::execute_tally_session::transactions_wrapper;
        use chrono::Duration;
        use deadpool_postgres::Client;
        use sequent_core::services::date::ISO8601;
        use std::future::Future;
        use std::sync::LazyLock;
        use tokio::runtime::Runtime;
        use uuid::Uuid;

        const TABLES: &str = "
            SELECT pg_advisory_xact_lock(13928);
            CREATE SCHEMA IF NOT EXISTS sequent_backend;
            CREATE TABLE IF NOT EXISTS sequent_backend.lock (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                expiry_date TIMESTAMPTZ,
                last_updated_at TIMESTAMPTZ
            );
            CREATE TABLE IF NOT EXISTS sequent_backend.keys_ceremony (
                id UUID NOT NULL,
                tenant_id UUID NOT NULL,
                election_event_id UUID NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sequent_backend.tally_session (
                id UUID NOT NULL,
                tenant_id UUID NOT NULL,
                election_event_id UUID NOT NULL,
                created_at TIMESTAMPTZ DEFAULT now(),
                last_updated_at TIMESTAMPTZ DEFAULT now(),
                labels JSONB,
                annotations JSONB,
                election_ids UUID[],
                area_ids UUID[],
                is_execution_completed BOOLEAN NOT NULL DEFAULT false,
                keys_ceremony_id UUID NOT NULL,
                execution_status TEXT,
                threshold INTEGER NOT NULL,
                configuration JSONB,
                tally_type TEXT,
                permission_label TEXT[]
            );
            CREATE TABLE IF NOT EXISTS sequent_backend.tally_session_contest (
                id UUID NOT NULL,
                tenant_id UUID NOT NULL,
                election_event_id UUID NOT NULL,
                election_id UUID NOT NULL,
                area_id UUID NOT NULL,
                contest_id UUID,
                session_id INTEGER NOT NULL,
                created_at TIMESTAMPTZ DEFAULT now(),
                last_updated_at TIMESTAMPTZ DEFAULT now(),
                labels JSONB,
                annotations JSONB,
                tally_session_id UUID NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sequent_backend.tally_session_execution (
                id UUID NOT NULL DEFAULT gen_random_uuid(),
                tenant_id UUID NOT NULL,
                election_event_id UUID NOT NULL,
                created_at TIMESTAMPTZ DEFAULT now(),
                last_updated_at TIMESTAMPTZ DEFAULT now(),
                labels JSONB,
                annotations JSONB,
                current_message_id INTEGER NOT NULL,
                tally_session_id UUID NOT NULL,
                session_ids INTEGER[],
                status JSONB,
                results_event_id UUID,
                documents JSONB,
                run_reason TEXT NOT NULL DEFAULT 'NORMAL'
            );";

        /// One runtime for every test: a connection of the process's pools is
        /// driven by the runtime that opened it, and outlives the test.
        static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| Runtime::new().expect("a runtime"));

        fn run<F: Future>(test: F) -> F::Output {
            RUNTIME.block_on(test)
        }

        async fn client() -> Client {
            get_hasura_pool()
                .await
                .get()
                .await
                .expect("a database connection")
        }

        /// A tally session in progress, and the lock its run holds.
        struct Session {
            tenant: Uuid,
            event: Uuid,
            id: Uuid,
            lock: PgLock,
        }

        impl Session {
            async fn new() -> Session {
                let [tenant, event, id] = [(); 3].map(|_| Uuid::new_v4());
                let client = client().await;
                client.batch_execute(TABLES).await.expect("the tables");
                client
                    .execute(
                        "INSERT INTO sequent_backend.tally_session (id, tenant_id,
                             election_event_id, keys_ceremony_id, threshold, execution_status)
                         VALUES ($1, $2, $3, gen_random_uuid(), 1, 'IN_PROGRESS')",
                        &[&id, &tenant, &event],
                    )
                    .await
                    .expect("a tally session");
                // Expired, but held until another run takes it over.
                let lock = PgLock::acquire(
                    format!("execute_tally_session-{tenant}-{event}-{id}"),
                    "this run".to_string(),
                    ISO8601::now() - Duration::seconds(1),
                )
                .await
                .expect("the lock");
                Session {
                    tenant,
                    event,
                    id,
                    lock,
                }
            }

            async fn add_execution(&self) {
                client()
                    .await
                    .execute(
                        r#"INSERT INTO sequent_backend.tally_session_execution (tenant_id,
                               election_event_id, tally_session_id, current_message_id, status)
                           VALUES ($1, $2, $3, 0,
                               '{"logs": [], "trustees": [], "elections_status": []}')"#,
                        &[&self.tenant, &self.event, &self.id],
                    )
                    .await
                    .expect("a tally session execution");
            }

            async fn lose_lock(&self) {
                PgLock::acquire(
                    self.lock.key.clone(),
                    "another run".to_string(),
                    ISO8601::now() + Duration::seconds(120),
                )
                .await
                .expect("another run takes the lock over");
            }

            async fn tally(&self) -> Result<(), String> {
                transactions_wrapper(
                    self.tenant.to_string(),
                    self.event.to_string(),
                    self.id.to_string(),
                    None,
                    None,
                    false,
                    self.lock.clone(),
                )
                .await
                .map_err(|error| error.to_string())
            }

            async fn logged_errors(&self) -> Vec<String> {
                client()
                    .await
                    .query(
                        "SELECT log->>'log_text'
                         FROM sequent_backend.tally_session_execution,
                             jsonb_array_elements(status->'logs') AS log
                         WHERE tally_session_id = $1",
                        &[&self.id],
                    )
                    .await
                    .expect("the session's logs")
                    .iter()
                    .map(|row| row.get(0))
                    .collect()
            }

            async fn delete(self) {
                let client = client().await;
                client
                    .execute(
                        "DELETE FROM sequent_backend.lock WHERE key = $1",
                        &[&self.lock.key],
                    )
                    .await
                    .expect("the lock is deleted");
                for table in ["tally_session_execution", "tally_session"] {
                    client
                        .execute(
                            &format!("DELETE FROM sequent_backend.{table} WHERE tenant_id = $1"),
                            &[&self.tenant],
                        )
                        .await
                        .expect("the session is deleted");
                }
            }
        }

        #[test]
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__* and KEYCLOAK_DB__*"]
        fn a_failed_run_logs_its_error_in_the_session() {
            run(async {
                let session = Session::new().await;
                session.add_execution().await;

                let error = session.tally().await.expect_err("the keys do not exist");

                assert_eq!(session.logged_errors().await, [error]);
                session.delete().await;
            })
        }

        #[test]
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__* and KEYCLOAK_DB__*"]
        fn a_failed_run_that_lost_its_lock_logs_nothing_in_the_session() {
            run(async {
                let session = Session::new().await;
                session.add_execution().await;
                session.lose_lock().await;

                let error = session.tally().await.expect_err("the keys do not exist");

                assert!(error.contains("not found"), "{error}");
                assert!(session.logged_errors().await.is_empty());
                session.delete().await;
            })
        }

        #[test]
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__* and KEYCLOAK_DB__*"]
        fn a_finished_run_is_committed_only_while_it_holds_its_lock() {
            run(async {
                // Without an execution there is nothing to tally, so the run
                // goes straight to its commit.
                let session = Session::new().await;
                assert_eq!(session.tally().await, Ok(()));

                session.lose_lock().await;

                let error = session.tally().await.expect_err("the lock was lost");
                assert!(error.contains("no longer held by this task"), "{error}");
                session.delete().await;
            })
        }
    }
}

#[cfg(test)]
mod area_contest_lookup_tests {
    use super::*;
    use crate::services::ceremonies::tally_ballot_styles::BallotStyleInterner;
    use crate::services::weight_batches::test_messages::{board_message, plaintexts_artifact};
    use sequent_core::ballot::BallotStyle;
    use sequent_core::ballot_codec::multi_ballot::votable_contests;
    use std::time::{Duration, Instant};

    fn area(id: &str, parent_id: Option<&str>) -> Area {
        Area {
            id: id.to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            name: None,
            description: None,
            r#type: None,
            parent_id: parent_id.map(str::to_string),
            presentation: None,
        }
    }

    fn style(id: &str, area_id: &str, election_id: &str, contest_ids: &[&str]) -> BallotStyle {
        BallotStyle {
            id: id.to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: election_id.to_string(),
            num_allowed_revotes: None,
            description: None,
            public_key: None,
            area_id: area_id.to_string(),
            area_presentation: None,
            contests: contest_ids
                .iter()
                .map(|contest_id| Contest {
                    id: contest_id.to_string(),
                    election_id: election_id.to_string(),
                    ..Default::default()
                })
                .collect(),
            election_event_presentation: None,
            election_presentation: None,
            election_dates: None,
            election_event_annotations: None,
            election_annotations: None,
            area_annotations: None,
            multi_contest_encoding_mode: None,
        }
    }

    fn session_contest(
        area_id: &str,
        election_id: &str,
        contest_id: Option<&str>,
        session_id: i32,
    ) -> TallySessionContest {
        TallySessionContest {
            id: format!("{area_id}-{election_id}-{session_id}"),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            area_id: area_id.to_string(),
            contest_id: contest_id.map(str::to_string),
            session_id,
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            tally_session_id: "session".to_string(),
            election_id: election_id.to_string(),
        }
    }

    /// The styles as the tally reads them, equal parts shared.
    fn tally_styles(styles: impl IntoIterator<Item = BallotStyle>) -> Vec<Arc<TallyBallotStyle>> {
        let mut interner = BallotStyleInterner::default();
        styles
            .into_iter()
            .map(|style| Arc::new(interner.intern(style)))
            .collect()
    }

    /// Two styles for (a1, e1) with different contests, one per other pair.
    fn styles() -> Vec<BallotStyle> {
        [
            style("s1", "a1", "e1", &["c1"]),
            style("s2", "a1", "e1", &["c1", "c2"]),
            style("s3", "a2", "e1", &["c3"]),
            style("s4", "a1", "e2", &["c4"]),
            style("s5", "a2", "e1", &["c2"]),
        ]
        .into_iter()
        .collect()
    }

    fn mc_linear<'a>(
        styles: &'a [BallotStyle],
        row: &TallySessionContest,
    ) -> Option<&'a BallotStyle> {
        styles.iter().find(|ballot_style| {
            ballot_style.area_id == row.area_id && ballot_style.election_id == row.election_id
        })
    }

    fn single_linear<'a>(
        styles: &'a [BallotStyle],
        row: &TallySessionContest,
    ) -> Option<&'a BallotStyle> {
        styles.iter().find(|ballot_style| {
            ballot_style.area_id == row.area_id
                && ballot_style.election_id == row.election_id
                && ballot_style
                    .contests
                    .iter()
                    .any(|contest| contest.id == row.contest_id.clone().unwrap_or_default())
        })
    }

    /// One session contest per (area, election, contest), each with an empty
    /// but posted plaintexts batch, plus rows that match no style.
    fn rows_and_plaintexts() -> (Vec<TallySessionContest>, Vec<Message>) {
        let mut rows = Vec::new();
        let mut session_id = 0;
        for area_id in ["a1", "a2", "a3"] {
            for election_id in ["e1", "e2", "e3"] {
                for contest_id in [None, Some("c1"), Some("c2"), Some("c3"), Some("c4")] {
                    rows.push(session_contest(
                        area_id,
                        election_id,
                        contest_id,
                        session_id,
                    ));
                    session_id += 1;
                }
            }
        }
        let messages = (0..session_id as usize)
            .map(|batch| {
                board_message(
                    StatementType::Plaintexts,
                    batch,
                    1,
                    Some(plaintexts_artifact(&[])),
                )
            })
            .collect();
        (rows, messages)
    }

    fn areas() -> Vec<Area> {
        vec![
            area("a1", None),
            area("a2", Some("a1")),
            area("a3", Some("a1")),
        ]
    }

    #[test]
    fn multi_contest_rows_get_the_style_the_linear_search_found() {
        let full_styles = styles();
        let styles = tally_styles(full_styles.clone());
        let areas = areas();
        let areas_map = shared_areas_by_id(&areas);
        let (rows, messages) = rows_and_plaintexts();
        let message_refs: Vec<&Message> = messages.iter().collect();
        let plaintexts = plaintexts_by_batch(&message_refs);

        let actual = generate_area_contests_mc(
            &plaintexts,
            &styles,
            &rows,
            &areas_map,
            sequent_core::types::keycloak::VOTE_WEIGHT_BATCHES,
        )
        .unwrap();

        let mut expected = Vec::new();
        for row in &rows {
            if let Some(ballot_style) = mc_linear(&full_styles, row) {
                for contest in votable_contests(&ballot_style.contests) {
                    expected.push((
                        ballot_style.id.clone(),
                        row.area_id.clone(),
                        contest.id.clone(),
                    ));
                }
            }
        }
        let actual_ids: Vec<_> = actual
            .iter()
            .map(|area_contest| {
                (
                    area_contest.ballot_style.id.clone(),
                    area_contest.area.id.clone(),
                    area_contest.contest.id.clone(),
                )
            })
            .collect();
        assert_eq!(actual_ids, expected);
        assert!(actual_ids.iter().any(|(style_id, ..)| style_id == "s1"));
        assert!(!actual_ids.iter().any(|(style_id, ..)| style_id == "s2"));
        // the style and area are shared, not copied
        assert!(actual.iter().all(|area_contest| styles
            .iter()
            .any(|s| Arc::ptr_eq(s, &area_contest.ballot_style))));
        assert!(actual.iter().all(|area_contest| Arc::ptr_eq(
            &areas_map[area_contest.area.id.as_str()],
            &area_contest.area
        )));
    }

    #[test]
    fn single_contest_rows_get_the_style_the_linear_search_found() {
        let full_styles = styles();
        let styles = tally_styles(full_styles.clone());
        let areas = areas();
        let areas_map = shared_areas_by_id(&areas);
        let (rows, messages) = rows_and_plaintexts();
        let message_refs: Vec<&Message> = messages.iter().collect();
        let plaintexts = plaintexts_by_batch(&message_refs);

        let actual = generate_area_contests(
            &plaintexts,
            &styles,
            &rows,
            &areas_map,
            sequent_core::types::keycloak::VOTE_WEIGHT_BATCHES,
        )
        .unwrap();

        let expected: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                single_linear(&full_styles, row).map(|ballot_style| {
                    (
                        ballot_style.id.clone(),
                        row.area_id.clone(),
                        row.contest_id.clone().unwrap(),
                    )
                })
            })
            .collect();
        let actual_ids: Vec<_> = actual
            .iter()
            .map(|area_contest| {
                (
                    area_contest.ballot_style.id.clone(),
                    area_contest.area.id.clone(),
                    area_contest.contest.id.clone(),
                )
            })
            .collect();
        assert_eq!(actual_ids, expected);
        // c2 in (a1, e1) is only in the second style of the pair
        assert!(actual_ids.contains(&("s2".to_string(), "a1".to_string(), "c2".to_string())));
        assert!(actual_ids.contains(&("s1".to_string(), "a1".to_string(), "c1".to_string())));
    }

    /// Every area's ballot style carries its own copy of each contest. Equal
    /// copies are now held once for all area-contests; a copy that differs
    /// keeps its own value.
    #[test]
    fn area_contests_share_equal_contests_and_keep_different_ones() {
        let mut different = style("s3", "a3", "e1", &["c1", "c2"]);
        different.contests[0].name = Some("a different copy".to_string());
        let mut acclaimed = style("s4", "a1", "e2", &["c4"]);
        acclaimed.contests[0].is_acclaimed = Some(true);
        let mut acclaimed_too = style("s5", "a2", "e2", &["c4"]);
        acclaimed_too.contests[0].is_acclaimed = Some(true);
        let styles = tally_styles([
            style("s1", "a1", "e1", &["c1", "c2"]),
            style("s2", "a2", "e1", &["c1", "c2"]),
            different,
            acclaimed,
            acclaimed_too,
        ]);
        let areas = areas();
        let areas_map = shared_areas_by_id(&areas);
        let mut rows = Vec::new();
        for (index, area_id) in ["a1", "a2", "a3"].into_iter().enumerate() {
            rows.push(session_contest(area_id, "e1", None, index as i32));
        }
        let single_rows: Vec<_> = ["a1", "a2", "a3"]
            .into_iter()
            .flat_map(|area_id| ["c1", "c2"].map(|contest_id| (area_id, contest_id)))
            .enumerate()
            .map(|(index, (area_id, contest_id))| {
                session_contest(area_id, "e1", Some(contest_id), index as i32)
            })
            .collect();
        let messages: Vec<Message> = (0..single_rows.len())
            .map(|batch| {
                board_message(
                    StatementType::Plaintexts,
                    batch,
                    1,
                    Some(plaintexts_artifact(&[])),
                )
            })
            .collect();
        let message_refs: Vec<&Message> = messages.iter().collect();
        let plaintexts = plaintexts_by_batch(&message_refs);
        let weight_batches = sequent_core::types::keycloak::VOTE_WEIGHT_BATCHES;

        let generated = [
            generate_area_contests_mc(&plaintexts, &styles, &rows, &areas_map, weight_batches)
                .unwrap(),
            generate_area_contests(
                &plaintexts,
                &styles,
                &single_rows,
                &areas_map,
                weight_batches,
            )
            .unwrap(),
            generate_acclaimed_area_contests(&styles, &areas_map),
        ];
        for area_contests in &generated {
            // the value of each is still its own style's copy
            for area_contest in area_contests {
                let own = area_contest
                    .ballot_style
                    .contests
                    .iter()
                    .find(|contest| contest.id == area_contest.contest.id)
                    .unwrap();
                assert!(Arc::ptr_eq(&area_contest.contest, own));
            }
        }
        let [mc, single, acclaimed] = &generated;
        assert_eq!(mc.len(), 6);
        assert_eq!(single.len(), 6);
        assert_eq!(acclaimed.len(), 2);
        let find = |area_contests: &[AreaContestDataType], area_id: &str, contest_id: &str| {
            area_contests
                .iter()
                .find(|area_contest| {
                    area_contest.area.id == area_id && area_contest.contest.id == contest_id
                })
                .map(|area_contest| Arc::clone(&area_contest.contest))
                .unwrap()
        };
        for area_contests in [mc, single] {
            for contest_id in ["c1", "c2"] {
                assert!(Arc::ptr_eq(
                    &find(area_contests, "a1", contest_id),
                    &find(area_contests, "a2", contest_id)
                ));
            }
            assert!(!Arc::ptr_eq(
                &find(area_contests, "a1", "c1"),
                &find(area_contests, "a3", "c1")
            ));
            assert!(Arc::ptr_eq(
                &find(area_contests, "a1", "c2"),
                &find(area_contests, "a3", "c2")
            ));
            // c2 is held once: by its three styles, its three area-contests
            // in each of `mc` and `single`, and this lookup
            assert_eq!(
                Arc::strong_count(&find(area_contests, "a1", "c2")),
                3 + 3 + 3 + 1
            );
        }
        assert!(Arc::ptr_eq(
            &find(acclaimed, "a1", "c4"),
            &find(acclaimed, "a2", "c4")
        ));
    }

    /// The board message whose timestamp a run starts from, found from the
    /// message ids alone, is the one the search over the board rows found.
    #[test]
    fn the_message_to_process_is_the_first_after_the_last_processed() {
        let cases: Vec<(Vec<i64>, i64)> = vec![
            (vec![], -1),
            (vec![1, 2, 3], -1),
            (vec![1, 2, 3], 1),
            (vec![1, 2, 3], 3),
            (vec![1, 5, 9], 4),
            (vec![3, 1, 7, 2], 2),
        ];
        for (ids, last_message_id) in cases {
            let by_search = ids.iter().find(|id| **id > last_message_id).map(|id| *id);
            let index = first_message_after(&ids, last_message_id);
            assert_eq!(index.map(|index| ids[index]), by_search);
        }
    }

    fn area_contest(area: Area) -> AreaContestDataType {
        AreaContestDataType {
            plaintext_batches: vec![],
            contest: Arc::new(Contest::default()),
            ballot_style: Arc::new(TallyBallotStyle::from(style("s", &area.id, "e", &[]))),
            eligible_voters: 0,
            auditable_votes: 0,
            votes_by_channel: None,
            area: Arc::new(area),
        }
    }

    /// The check `ensure_areas_in_tree` replaced.
    fn first_outside_by_search(
        area_contests: &[AreaContestDataType],
        tree: &TreeNode<()>,
    ) -> Option<String> {
        area_contests
            .iter()
            .find(|area_contest| tree.find_path_to_area(&area_contest.area.id).is_none())
            .map(|area_contest| area_contest.area.id.clone())
    }

    #[test]
    fn the_area_tree_check_matches_the_tree_search() {
        let tree_areas = vec![
            area("root", None),
            area("child", Some("root")),
            area("grandchild", Some("child")),
            area("other-root", None),
        ];
        let tree = TreeNode::<()>::from_areas(tree_areas.iter().map(|area| area.into()).collect())
            .unwrap();
        let cases: Vec<Vec<&str>> = vec![
            vec![],
            vec!["root", "grandchild", "other-root", "grandchild"],
            vec!["child", "missing", "root", "also-missing"],
            vec!["also-missing"],
        ];
        for case in cases {
            let area_contests: Vec<_> =
                case.iter().map(|id| area_contest(area(id, None))).collect();
            let expected = first_outside_by_search(&area_contests, &tree);
            let actual = ensure_areas_in_tree(&area_contests, &tree);
            match expected {
                None => assert!(actual.is_ok(), "{case:?}"),
                Some(id) => {
                    let message = actual.unwrap_err().to_string();
                    assert!(
                        message.contains(&format!("Area {id} not found in the area tree")),
                        "{case:?}: {message}"
                    );
                }
            }
        }
    }

    /// Every row used to search the whole list of styles, and every area
    /// contest the whole area tree: both quadratic in the number of areas.
    #[test]
    fn matching_area_contests_scales_linearly_in_the_areas() {
        let count = 30_000usize;
        let mut areas = vec![area("root", None)];
        areas.extend((0..count).map(|index| area(&format!("area-{index}"), Some("root"))));
        let styles = tally_styles((0..count).map(|index| {
            style(
                &format!("style-{index}"),
                &format!("area-{index}"),
                "e1",
                &["c1", "c2", "c3"],
            )
        }));
        let rows: Vec<TallySessionContest> = (0..count)
            .map(|index| session_contest(&format!("area-{index}"), "e1", None, index as i32))
            .collect();
        let artifact = plaintexts_artifact(&[]);
        let messages: Vec<Message> = (0..count)
            .map(|batch| board_message(StatementType::Plaintexts, batch, 1, Some(artifact.clone())))
            .collect();
        let message_refs: Vec<&Message> = messages.iter().collect();

        let start = Instant::now();
        let plaintexts = plaintexts_by_batch(&message_refs);
        let areas_map = shared_areas_by_id(&areas);
        let area_contests = generate_area_contests_mc(
            &plaintexts,
            &styles,
            &rows,
            &areas_map,
            sequent_core::types::keycloak::VOTE_WEIGHT_BATCHES,
        )
        .unwrap();
        let tree =
            TreeNode::<()>::from_areas(areas.iter().map(|area| area.into()).collect()).unwrap();
        ensure_areas_in_tree(&area_contests, &tree).unwrap();
        let elapsed = start.elapsed();
        eprintln!(
            "{} area contests of {count} areas matched in {elapsed:?}",
            area_contests.len()
        );
        assert_eq!(area_contests.len(), 3 * count);
        assert!(elapsed < Duration::from_secs(20), "took {elapsed:?}");
    }
}
