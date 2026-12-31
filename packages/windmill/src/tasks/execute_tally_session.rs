// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::adapters::tally_execution::{PgTallyExecution, RandomTrusteeOrder, TallyExecutionLogs};
use crate::domain::tally_execution::{execution_conclusion, TrusteeSelection};
use crate::domain::trustee_signatures::TrusteeSignatures;
use crate::ports::tally_execution::{ExecutionRecord, ExecutionScope};
use crate::postgres::area::get_event_areas;
use crate::postgres::election::set_election_initialization_report_generated;
use crate::postgres::election_event::{get_election_event_by_id, update_election_event_status};
use crate::postgres::keys_ceremony::get_keys_ceremony_by_id;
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
use crate::services::ballot_box_reads::count_unresolved_votes_by_area;
use crate::services::cast_vote_seal::SealedBallotsRefused;
use crate::services::cast_votes::ElectionCastVotes;
use crate::services::celery_app::get_celery_app;
use crate::services::ceremonies::results::populate_results_tables;
use crate::services::ceremonies::serialize_logs::{append_tally_finished, append_tally_updated};
use crate::services::ceremonies::tally_ballot_styles::{
    load_tally_ballot_styles, TallyBallotStyle,
};
use crate::services::ceremonies::tally_boards::{
    extract_tally_boards, record_election_electorates, recorded_election_electorates,
    ElectionElectorates,
};
use crate::services::ceremonies::tally_ceremony::find_last_tally_session_execution_and_all_related_data;
use crate::services::ceremonies::tally_ceremony::{
    get_tally_ceremony_status, set_tally_session_completed,
};
use crate::services::ceremonies::tally_execution::{
    persist_execution_with, select_execution_trustees_with,
};
use crate::services::ceremonies::tally_resolution::{
    build_tie_resolutions_map, handle_pending_irv_resolutions,
};
use crate::services::ceremonies::tally_session_error::{
    fail_tally_session_over_sealed_ballots, handle_tally_session_error,
};
use crate::services::ceremonies::velvet_tally::run_velvet_tally;
use crate::services::ceremonies::velvet_tally::AreaContestDataType;
use crate::services::cpu_bound::run_in_place_cpu_bound;
use crate::services::database::get_hasura_pool;
use crate::services::election::get_election_event_elections;
use crate::services::election_event_board::get_election_event_board;
use crate::services::election_event_status::get_election_event_status;
use crate::services::electoral_log::ElectoralLog;
use crate::services::initialization_record::stage_initialization_log;
use crate::services::pg_lock::{
    run_while_held, LeaseKeeper, LeaseOutcome, PgLock, DEFAULT_LEASE_SECONDS,
};
use crate::services::protocol_board::{
    apply_tally_event, board_handle, insert_tally_board, load_dkg_board_row, load_manager,
    load_tally_boards,
};
use crate::services::reports::electoral_results::ElectoralResults;
use crate::services::reports::initialization::InitializationTemplate;
use crate::services::reports::template_renderer::{
    ReportOriginatedFrom, ReportOrigins, TemplateRenderer,
};
use crate::services::reports::utils::get_public_asset_template;
use crate::services::signing::actions::reports::start_held_tally_reports;
use crate::services::signing::custody_proofs::tally_trustee_signatures;
use crate::services::signing::operational_policy::{
    direct_hsm_approval_build, verified_automated_zero_report,
};
use crate::services::tally_sheets::validation::validate_tally_sheet;
use crate::services::tasks_semaphore::acquire_semaphore;
use crate::services::temp_path::{
    PUBLIC_ASSETS_ELECTORAL_RESULTS_TEMPLATE_SYSTEM, PUBLIC_ASSETS_INITIALIZATION_TEMPLATE_SYSTEM,
};
use crate::services::users::list_users;
use crate::services::users::ListUsersFilter;
use crate::services::weight_batches::{collect_weighted_payloads, contest_weight_batches};
use crate::tasks::signing_log_outbox::kick_signing_log_outbox;
use crate::types::error::{Error, Result};
use anyhow::{anyhow, Context, Result as AnyhowResult};
use celery::prelude::TaskError;
use chrono::{DateTime, Duration, Utc};
use deadpool_postgres::Client as DbClient;
use deadpool_postgres::Transaction;
use protocol_board::{
    BoardName, DkgBoard, ElementPayload, HashHex, Quorum, TallyBoard, TallyBoardRef, TallyEvent,
    TallySessionState, TallyView,
};
use rand::rngs::StdRng;
use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use sequent_core::ballot::Contest;
use sequent_core::ballot::ContestEncryptionPolicy;
use sequent_core::ballot::Weight;
use sequent_core::ballot::WeightedVotingPolicy;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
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
use sequent_core::types::ceremonies::{
    CeremoniesPolicy, KeysCeremonyExecutionStatus, TallyCeremonyStatus,
};
use sequent_core::types::ceremonies::{
    TallySessionResolution, TallySessionResolutionData, TallySessionResolutionStatus,
    TallySessionResolutionType, TieBreakingMethod,
};
use sequent_core::types::hasura::core::Area;
use sequent_core::types::hasura::core::ElectionEvent;
use sequent_core::types::hasura::core::KeysCeremony;
use sequent_core::types::hasura::core::ProtocolBoard;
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
use tempfile::tempdir;
use tracing::{debug, event, info, instrument, warn, Level};
use uuid::Uuid;

// TODO(old core removal): `current_message_id` was the old board's message id
// and means nothing on the new core; the column goes with the old core.
const NO_BOARD_MESSAGE_ID: i32 = 0;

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
                plaintexts: Vec::new(),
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

/// Each area, shared by all of its area-contests.
fn shared_areas_by_id(areas: &[Area]) -> HashMap<&str, Arc<Area>> {
    areas
        .iter()
        .map(|area| (area.id.as_str(), Arc::new(area.clone())))
        .collect()
}

/// The positions of the ballot styles of each (area id, election id), in
/// list order: an area's first style in the list is the one it is tallied
/// with.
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
    decrypted: &HashMap<i64, Vec<ElementPayload>>,
    ballot_styles: &[Arc<TallyBallotStyle>],
    tally_session_contest: &[TallySessionContest],
    areas_map: &HashMap<&str, Arc<Area>>,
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
        let mut pending_plaintexts: Option<Vec<ElementPayload>> =
            collect_weighted_payloads(session_election, decrypted)?;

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
            let plaintexts = if let Some(plaintexts) = pending_plaintexts.take() {
                info!(
                    "Multi Contests: Adding {} plaintexts for area {} and election {}",
                    plaintexts.len(),
                    area_id,
                    election_id
                );
                plaintexts
            } else {
                vec![]
            };

            almost_vec.push(AreaContestDataType {
                plaintexts,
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
    decrypted: &HashMap<i64, Vec<ElementPayload>>,
    ballot_styles: &[Arc<TallyBallotStyle>],
    tally_session_contest: &[TallySessionContest],
    areas_map: &HashMap<&str, Arc<Area>>,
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
    // session, and would hold every area's expanded plaintexts at once.
    let mut almost_vec: Vec<AreaContestDataType> = vec![];
    for session_contest in tally_session_contest.iter() {
        let session_contest_id = session_contest.contest_id.as_deref().unwrap_or_default();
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
        let Some(plaintexts) = collect_weighted_payloads(session_contest, decrypted)? else {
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
            plaintexts,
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
fn process_plaintexts(
    decrypted: &HashMap<i64, Vec<ElementPayload>>,
    ballot_styles: &[Arc<TallyBallotStyle>],
    tally_session_contest: &[TallySessionContest],
    areas: &[Area],
    contest_encryption_policy: ContestEncryptionPolicy,
) -> Result<Vec<AreaContestDataType>> {
    event!(
        Level::WARN,
        "Num sequent_backend_tally_session_contest = {}",
        &tally_session_contest.len()
    );
    let areas_map = shared_areas_by_id(areas);
    let mut almost_vec = match contest_encryption_policy {
        ContestEncryptionPolicy::MULTIPLE_CONTESTS => {
            generate_area_contests_mc(decrypted, ballot_styles, tally_session_contest, &areas_map)?
        }
        ContestEncryptionPolicy::SINGLE_CONTEST => {
            generate_area_contests(decrypted, ballot_styles, tally_session_contest, &areas_map)?
        }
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
}

#[instrument(skip_all)]
fn get_execution_status(execution_status: Option<String>) -> Option<TallyExecutionStatus> {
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
            validate_tally_sheet(tally_sheet, contest)?;

            Ok(tally_sheet.clone())
        })
        .collect::<Result<Vec<TallySheet>>>()
}

/// Whether the session, as its locked reload left it, is still this task's to
/// run.
fn is_in_progress(execution: &TallyExecutionStatus) -> bool {
    match execution {
        TallyExecutionStatus::IN_PROGRESS => true,
        TallyExecutionStatus::STARTED
        | TallyExecutionStatus::CONNECTED
        | TallyExecutionStatus::AWAITING_INPUT
        | TallyExecutionStatus::SUCCESS
        | TallyExecutionStatus::FAILED
        | TallyExecutionStatus::CANCELLED => false,
    }
}

fn is_decrypted(view: &TallyView) -> bool {
    match view {
        TallyView::Decrypted { .. } => true,
        TallyView::BallotsPending
        | TallyView::BallotsPosted
        | TallyView::Mixing
        | TallyView::Decrypting
        | TallyView::Unusable { .. } => false,
    }
}

fn is_automated_hsm_report(
    dedicated: bool,
    tally_type: Option<&str>,
    policy: CeremoniesPolicy,
) -> bool {
    dedicated
        && tally_type.and_then(|kind| TallyType::try_from(kind).ok())
            == Some(TallyType::INITIALIZATION_REPORT)
        && policy == CeremoniesPolicy::AUTOMATED_CEREMONIES
}

fn check_automated_report_has_no_ballots<'a, B: 'a>(
    automatic_hsm_report: bool,
    mut areas: impl Iterator<Item = &'a [(i64, Vec<B>)]>,
) -> AnyhowResult<()> {
    // Extraction deliberately returns an empty batch for an area
    // even when no ballot exists. Keep that normal board protocol.
    anyhow::ensure!(
        !automatic_hsm_report
            || !areas.any(|batches| batches.iter().any(|(_, ballots)| !ballots.is_empty())),
        "Automated HSM initialization requires zero ballots"
    );
    Ok(())
}

#[cfg(test)]
mod automatic_hsm_report_tests {
    use super::*;

    #[test]
    fn dedicated_automatic_zero_report_does_not_replace_any_other_custody_path() {
        let automatic = CeremoniesPolicy::AUTOMATED_CEREMONIES;
        assert!(is_automated_hsm_report(
            true,
            Some("INITIALIZATION_REPORT"),
            automatic.clone()
        ));
        assert!(!is_automated_hsm_report(
            true,
            Some("INITIALIZATION_REPORT"),
            CeremoniesPolicy::MANUAL_CEREMONIES,
        ));
        assert!(!is_automated_hsm_report(
            true,
            Some("ELECTORAL_RESULTS"),
            automatic.clone()
        ));
        assert!(!is_automated_hsm_report(
            true,
            Some("unrecognized"),
            automatic.clone()
        ));
        assert!(!is_automated_hsm_report(
            false,
            Some("INITIALIZATION_REPORT"),
            automatic
        ));
        let empty_batch: &[(i64, Vec<u8>)] = &[(1, vec![])];
        let another_empty_batch: &[(i64, Vec<u8>)] = &[(2, vec![])];
        let one_ciphertext: &[(i64, Vec<u8>)] = &[(3, vec![1])];
        assert!(check_automated_report_has_no_ballots(
            true,
            [empty_batch, another_empty_batch].into_iter(),
        )
        .is_ok());
        assert!(check_automated_report_has_no_ballots(
            true,
            [empty_batch, one_ciphertext].into_iter()
        )
        .is_err());
        assert!(check_automated_report_has_no_ballots(
            false,
            [empty_batch, one_ciphertext].into_iter()
        )
        .is_ok());
    }

    #[test]
    fn zero_report_keeps_the_dkg_threshold_and_manual_signed_custody() {
        use crate::domain::tally_execution::{eligible_trustees, select_trustees};
        use sequent_core::types::ceremonies::TallyTrustee;

        let trustees = ["alice", "bob"].map(|name| TallyTrustee {
            name: name.to_owned(),
            status: TallyTrusteeStatus::CUSTODY_CONFIRMED,
        });
        let auto = CeremoniesPolicy::AUTOMATED_CEREMONIES;
        let available = eligible_trustees(
            trustees.to_vec(),
            auto.clone(),
            &TrusteeSignatures::NotNeeded,
        );
        assert_eq!(
            select_trustees(available, 2),
            TrusteeSelection::Ready(vec!["alice".to_owned(), "bob".to_owned()])
        );
        let only_one =
            eligible_trustees(trustees[..1].to_vec(), auto, &TrusteeSignatures::NotNeeded);
        assert_eq!(
            select_trustees(only_one, 2),
            TrusteeSelection::Insufficient {
                available: 1,
                threshold: 2
            }
        );
        let only_one = eligible_trustees(
            trustees.to_vec(),
            CeremoniesPolicy::MANUAL_CEREMONIES,
            &TrusteeSignatures::Needed {
                signed: ["alice".to_owned()].into_iter().collect(),
                signing: None,
            },
        );
        assert_eq!(
            select_trustees(only_one, 2),
            TrusteeSelection::Insufficient {
                available: 1,
                threshold: 2
            }
        );
    }
}

/// Choose the session's quorum, extract its ballots into one signed `Ballots`
/// message per batch, and record the boards together with the contest areas'
/// annotations and each election's electorate. Nothing is published here: a
/// board is posted once its row is committed.
///
/// `None` when fewer trustees than the threshold are available.
#[instrument(skip_all, err)]
async fn create_tally_boards(
    hasura_transaction: &Transaction<'_>,
    ceremony_status: &TallyCeremonyStatus,
    keys_ceremony: &KeysCeremony,
    tally_session: &TallySession,
    tally_session_contests: &[TallySessionContest],
    dkg_row: &ProtocolBoard,
    dkg: &DkgBoard,
) -> AnyhowResult<Option<(TallySessionState, ElectionElectorates)>> {
    let tenant_id = &tally_session.tenant_id;
    let election_event_id = &tally_session.election_event_id;

    let automatic_hsm_report = is_automated_hsm_report(
        direct_hsm_approval_build(),
        tally_session.tally_type.as_deref(),
        keys_ceremony.policy(),
    );
    let signatures = if automatic_hsm_report {
        // The worker uses the stored linked ceremony, not a requester's
        // asserted policy. The normal automated DKG threshold still applies.
        anyhow::ensure!(
            keys_ceremony.id == tally_session.keys_ceremony_id
                && keys_ceremony.tenant_id == *tenant_id
                && keys_ceremony.election_event_id == *election_event_id
                && keys_ceremony.threshold > 0
                && keys_ceremony.execution_status()? == KeysCeremonyExecutionStatus::SUCCESS,
            "Automated initialization needs its exact successful keys ceremony"
        );
        let Some([post]) = tally_session.election_ids.as_deref() else {
            anyhow::bail!("Automated initialization needs exactly one authorized Post");
        };
        if !verified_automated_zero_report(
            hasura_transaction,
            Uuid::parse_str(tenant_id)?,
            Uuid::parse_str(election_event_id)?,
            Uuid::parse_str(post)?,
            Uuid::parse_str(&tally_session.id)?,
        )
        .await?
        {
            return Ok(None);
        }
        TrusteeSignatures::NotNeeded
    } else {
        // Manual and non-initialization tally custody use the original
        // strict guard (including required human proof in this build).
        tally_trustee_signatures(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &tally_session.id,
        )
        .await?
    };
    let trustee_names = match select_execution_trustees_with(
        &PgTallyExecution {
            transaction: hasura_transaction,
        },
        &RandomTrusteeOrder,
        tenant_id,
        election_event_id,
        keys_ceremony,
        ceremony_status.clone(),
        &signatures,
    )
    .await?
    {
        TrusteeSelection::Ready(names) => names,
        TrusteeSelection::NoCeremony => return Ok(None),
        TrusteeSelection::Insufficient {
            available,
            threshold,
        } => {
            info!(available, threshold, "Waiting for eligible trustees");
            return Ok(None);
        }
    };

    let keys_ceremony_status = keys_ceremony.status()?;
    let committee_names: Vec<String> = keys_ceremony_status
        .trustees
        .iter()
        .map(|trustee| trustee.name.clone())
        .collect();
    let quorum = Quorum::of_names(dkg, &committee_names, &trustee_names)?;
    let public_key_hash = keys_ceremony_status
        .public_key_hash
        .as_deref()
        .ok_or_else(|| anyhow!("keys ceremony {} has no public key hash", keys_ceremony.id))
        .and_then(HashHex::parse)
        .with_context(|| format!("the public key of keys ceremony {}", keys_ceremony.id))?;
    let manager = load_manager(hasura_transaction, tenant_id, election_event_id, &dkg.name).await?;
    let tally_session_uuid = Uuid::parse_str(&tally_session.id)
        .with_context(|| format!("tally session {} has an unreadable id", tally_session.id))?;

    let configuration = tally_session.configuration.clone().unwrap_or_default();
    let extracted = extract_tally_boards(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_contests.to_vec(),
        tally_session,
        configuration.get_contest_encryption_policy(),
        configuration.get_delegated_voting_policy(),
        configuration.get_weighted_voting_policy(),
        configuration.get_batch_anonymity_policy(),
    )
    .await?;

    check_automated_report_has_no_ballots(
        automatic_hsm_report,
        extracted.iter().map(|area| area.batches.as_slice()),
    )?;
    let mut boards: Vec<TallyBoardRef> = vec![];
    let mut annotated_contests: Vec<TallySessionContest> = Vec::with_capacity(extracted.len());
    for area in extracted {
        for (batch, ballots) in area.batches {
            let row_id = Uuid::new_v4();
            let board = TallyBoard::new(
                &row_id,
                &tally_session_uuid,
                batch,
                dkg,
                &public_key_hash,
                &quorum,
                &manager,
                ballots,
            )?;
            insert_tally_board(
                hasura_transaction,
                dkg_row,
                &row_id,
                &tally_session.id,
                batch,
                &board,
            )
            .await?;
            boards.push(TallyBoardRef {
                name: board.name,
                election_id: area.contest.election_id.clone(),
                area_id: area.contest.area_id.clone(),
                contest_id: area.contest.contest_id.clone(),
                batch,
            });
        }
        annotated_contests.push(area.contest);
    }
    update_tally_session_contests_annotations(hasura_transaction, &annotated_contests).await?;
    let electorates =
        record_election_electorates(hasura_transaction, tally_session, &annotated_contests).await?;
    event!(
        Level::INFO,
        "Recorded {} tally boards for tally session {}",
        boards.len(),
        tally_session.id
    );

    apply_tally_event(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &tally_session.id,
        TallyEvent::BoardsCreated(boards),
    )
    .await?;
    let state = apply_tally_event(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &tally_session.id,
        TallyEvent::QuorumObserved(trustee_names),
    )
    .await?;
    Ok(Some((state, electorates)))
}

/// Read every board of the session, post the stored `Ballots` message of each
/// board that does not carry it, and record the readings.
///
/// `None` on an outage: nothing is written, and the next beat reads again.
#[instrument(skip_all, err)]
async fn read_tally_boards(
    hasura_transaction: &Transaction<'_>,
    tally_session: &TallySession,
    dkg: &DkgBoard,
    keys_ceremony: &KeysCeremony,
) -> AnyhowResult<Option<(TallySessionState, Vec<(i64, BoardName, TallyView)>)>> {
    let tenant_id = &tally_session.tenant_id;
    let election_event_id = &tally_session.election_event_id;
    let boards = load_tally_boards(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &tally_session.id,
        &dkg.configuration,
    )
    .await?;
    let committee_names: Vec<String> = keys_ceremony
        .status()?
        .trustees
        .into_iter()
        .map(|trustee| trustee.name)
        .collect();
    if let Some((_, first)) = boards.first() {
        let quorum = first.quorum_names(&committee_names)?;
        for (_, ballots) in &boards {
            anyhow::ensure!(
                ballots.quorum_names(&committee_names)? == quorum,
                "tally boards have different selected quorums"
            );
        }
        apply_tally_event(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &tally_session.id,
            TallyEvent::QuorumObserved(quorum),
        )
        .await?;
    }
    let parent = board_handle(&dkg.name)?;

    let mut views = Vec::with_capacity(boards.len());
    for (row, ballots) in &boards {
        let batch = row
            .as_tally()?
            .ok_or_else(|| anyhow!("board {} is not a tally board", row.name))?
            .batch;
        let name = BoardName::parse(&row.name)?;
        let board = board_handle(&name)?;
        let view = match board
            .fetch_tally_status(&parent, &dkg.configuration, ballots)
            .await
        {
            Ok(view) => view,
            Err(err) => {
                // Nothing is written on an outage: the next beat tries again.
                warn!("board {name} is not reachable: {err:#}");
                return Ok(None);
            }
        };
        match &view {
            TallyView::BallotsPending => {
                if let Err(err) = board.publish_ballots(ballots).await {
                    warn!("board {name} is not reachable: {err:#}");
                    return Ok(None);
                }
                info!("posted the Ballots message of board {name}");
            }
            TallyView::BallotsPosted
            | TallyView::Mixing
            | TallyView::Decrypting
            | TallyView::Decrypted { .. }
            | TallyView::Unusable { .. } => {}
        }
        views.push((batch, name, view));
    }

    let readings = views
        .iter()
        .map(|(_, name, view)| (name.clone(), view.reading()))
        .collect();
    let state = apply_tally_event(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &tally_session.id,
        TallyEvent::ReadBoards(readings),
    )
    .await?;
    Ok(Some((state, views)))
}

/// Whether the ballot codec can read `payload`, whose first byte it reads as
/// the length of the bytes that follow.
fn is_codec_payload(payload: &ElementPayload) -> bool {
    usize::from(payload[0]) < payload.len()
}

/// The payloads of every decrypted board by batch, keeping only those the
/// ballot codec can read; and the batches some payloads were dropped from.
fn codec_payloads(
    views: Vec<(i64, BoardName, TallyView)>,
) -> (HashMap<i64, Vec<ElementPayload>>, HashSet<i64>) {
    let mut decrypted = HashMap::new();
    let mut dropped_from = HashSet::new();
    let mut total_payloads = 0;
    for (batch, name, view) in views {
        let payloads = match view {
            TallyView::Decrypted { payloads } => payloads,
            TallyView::BallotsPending
            | TallyView::BallotsPosted
            | TallyView::Mixing
            | TallyView::Decrypting
            | TallyView::Unusable { .. } => continue,
        };
        for (index, payload) in payloads.iter().enumerate() {
            debug!(
                "board {name} payload {index}: {} {:?}",
                hex::encode(payload),
                String::from_utf8_lossy(payload)
            );
        }

        // A valid ciphertext can decrypt to an invalid ballot payload. Guard
        // the codec's length byte before decoding untrusted plaintexts; a
        // malformed payload cannot be assigned to a voting channel.
        let total = payloads.len();
        total_payloads += total;
        let readable: Vec<ElementPayload> = payloads.into_iter().filter(is_codec_payload).collect();
        let dropped = total - readable.len();
        if dropped > 0 {
            warn!(
                "{dropped} of {total} payloads of board {name} are not ballot-codec payloads, \
                 dropped; their contest area is tallied without channel counts"
            );
            dropped_from.insert(batch);
        }
        decrypted.insert(batch, readable);
    }
    info!(
        "{total_payloads} payloads on {} decrypted boards",
        decrypted.len()
    );
    (decrypted, dropped_from)
}

/// Leave out the channel counts of every area contest whose batches lost
/// payloads to the codec guard: the channel of a mixed ballot cannot be known,
/// and velvet refuses channel counts that differ from the ballots it decodes.
fn drop_channel_counts(
    area_contests: &mut [AreaContestDataType],
    tally_session_contests: &[TallySessionContest],
    dropped_from: &HashSet<i64>,
) -> AnyhowResult<()> {
    // Without a contest, every contest of the election in the area.
    let mut lost: HashSet<(&str, &str, Option<&str>)> = HashSet::new();
    for session_contest in tally_session_contests {
        let lost_payloads = contest_weight_batches(session_contest)?
            .iter()
            .any(|(batch, _)| dropped_from.contains(batch));
        if lost_payloads {
            lost.insert((
                &session_contest.election_id,
                &session_contest.area_id,
                session_contest.contest_id.as_deref(),
            ));
        }
    }
    for area_contest in area_contests {
        let (election_id, area_id, contest_id) = (
            area_contest.contest.election_id.as_str(),
            area_contest.area.id.as_str(),
            area_contest.contest.id.as_str(),
        );
        if lost.contains(&(election_id, area_id, None))
            || lost.contains(&(election_id, area_id, Some(contest_id)))
        {
            area_contest.votes_by_channel = None;
        }
    }
    Ok(())
}

/// The first of `contests`, in order, whose election and area have unresolved
/// votes in `unresolved_by_area`, as [`count_unresolved_votes_by_area`] counts
/// them, with their number.
fn first_unresolved_contest_area<'a>(
    contests: &'a [TallySessionContest],
    unresolved_by_area: &HashMap<(Uuid, Uuid), i64>,
) -> AnyhowResult<Option<(&'a TallySessionContest, i64)>> {
    for contest in contests {
        let election_uuid =
            parse_uuid_v4(&contest.election_id).with_context(|| "Error parsing election_id")?;
        let area_uuid = parse_uuid_v4(&contest.area_id).with_context(|| "Error parsing area_id")?;
        let unresolved_count = unresolved_by_area.get(&(election_uuid, area_uuid)).copied();
        if let Some(unresolved_count) = unresolved_count.filter(|count| *count > 0) {
            return Ok(Some((contest, unresolved_count)));
        }
    }
    Ok(None)
}

#[instrument(skip_all, err)]
async fn map_plaintext_data(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    ceremony_status: TallyCeremonyStatus,
    keys_ceremony: &KeysCeremony,
    tally_session: TallySession,
    tally_session_execution: TallySessionExecution,
    tally_session_contest: Vec<TallySessionContest>,
    election_ids: &[String],
    force_recount: bool,
) -> Result<
    Option<(
        Vec<AreaContestDataType>,
        bool,
        TallyCeremonyStatus,
        Option<Vec<i64>>,
        Vec<ElectionCastVotes>,
        Vec<TallySheet>,
        ElectionEvent,
        TallySession,
        Vec<Area>,
    )>,
> {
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

    let Some(execution_status) = get_execution_status(tally_session.execution_status.clone())
    else {
        event!(
            Level::INFO,
            "Election Event {} Tally execution status not found",
            election_event_id.clone()
        );
        return Ok(None);
    };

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
    // A session without contest areas has no ballot box to ask.
    if !tally_session_contest.is_empty() {
        let unresolved_by_area =
            count_unresolved_votes_by_area(hasura_transaction, &tenant_uuid, &election_event_uuid)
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
    }

    // `create_tally_ceremony` refuses this combination when a session is
    // created, but a recount re-executes an existing session without going
    // through it, and ballots can be republished between creation and
    // execution. Velvet applies an area weight unconditionally, so without this
    // every ballot in a weighted area would be counted area_weight times on top
    // of its per-voter weight.
    //
    // This runs before the ballots are extracted, because publishing the
    // batches is what makes each voter's weight public, and a published board
    // cannot be withdrawn.
    //
    // The ballot styles are read here only for this policy, so that no other
    // session pays for them on every board poll: in a large event they are
    // gigabytes. The tally counts with the styles checked here.
    let mut checked_ballot_styles: Option<Vec<Arc<TallyBallotStyle>>> = None;
    if tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_weighted_voting_policy()
        == WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING
    {
        let published_ballot_styles = &*checked_ballot_styles.insert(
            load_tally_ballot_styles(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                election_ids,
            )
            .await?,
        );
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
    }

    let (dkg_row, dkg) = load_dkg_board_row(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &keys_ceremony.id,
    )
    .await?;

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

    // The boards are created once, by the first run, which commits them before
    // anything is published; every later run reads them.
    let (state, views, electorates) = if ceremony_status.boards.is_none() {
        let Some((state, electorates)) = create_tally_boards(
            hasura_transaction,
            &ceremony_status,
            keys_ceremony,
            &tally_session,
            &tally_session_contest,
            &dkg_row,
            &dkg,
        )
        .await?
        else {
            return Ok(None);
        };
        if !is_in_progress(&state.execution) {
            return Ok(None);
        }
        // A session with nothing to decrypt completes on this run.
        match state.status.boards.as_deref() {
            Some([]) => (state, vec![], Some(electorates)),
            Some(_) => {
                event!(Level::INFO, "Tally boards recorded, skipping iteration");
                return Ok(None);
            }
            None => {
                return Err(anyhow!("tally session {tally_session_id} recorded no boards").into())
            }
        }
    } else {
        let Some((state, views)) =
            read_tally_boards(hasura_transaction, &tally_session, &dkg, keys_ceremony).await?
        else {
            return Ok(None);
        };
        if !is_in_progress(&state.execution) {
            event!(
                Level::INFO,
                "Tally session {tally_session_id} is {}, skipping",
                state.execution
            );
            return Ok(None);
        }
        (state, views, recorded_election_electorates(&tally_session)?)
    };

    // Completion is decided by what this run read, not by the recorded
    // phases: a board recorded as decrypted that no longer reads so has no
    // payloads to count.
    let is_execution_completed = views.iter().all(|(_, _, view)| is_decrypted(view));
    if !is_execution_completed && !(tie_break_rerun || force_recount) {
        event!(
            Level::INFO,
            "Not every tally board is decrypted yet, skipping"
        );
        return Ok(None);
    }

    let (decrypted, dropped_from) = codec_payloads(views);
    let mut session_ids: Vec<i64> = decrypted.keys().copied().collect();
    session_ids.sort_unstable();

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

    // get ballot styles, from where we'll get the Contest(s)
    let ballot_styles = match checked_ballot_styles {
        Some(ballot_styles) => ballot_styles,
        None => {
            load_tally_ballot_styles(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                election_ids,
            )
            .await?
        }
    };
    event!(Level::INFO, "Num ballot_styles {}", ballot_styles.len());

    let areas = get_event_areas(hasura_transaction, &tenant_id, &election_event_id).await?;

    let tally_sheet_rows =
        get_approved_tally_sheets_by_event(hasura_transaction, &tenant_id, &election_event_id)
            .await?;

    let contest_encryption_policy = tally_session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();
    // Matching every area contest to its ballot style and plaintexts, and
    // locating every area in the tree, grows with the size of the election.
    let mut plaintexts_data: Vec<AreaContestDataType> = run_in_place_cpu_bound(|| {
        process_plaintexts(
            &decrypted,
            &ballot_styles,
            &tally_session_contest,
            &areas,
            contest_encryption_policy,
        )
    })?;
    drop(decrypted);
    drop_channel_counts(&mut plaintexts_data, &tally_session_contest, &dropped_from)?;
    event!(Level::INFO, "Num plaintexts_data {}", plaintexts_data.len());
    let tally_sheets = clean_tally_sheets(&tally_sheet_rows, &ballot_styles)?;

    let cast_votes_count =
        count_cast_votes_election_with_census(&tally_session_contest, electorates.as_ref()).await?;
    Ok(Some((
        plaintexts_data,
        is_execution_completed,
        state.status,
        Some(session_ids),
        cast_votes_count,
        tally_sheets,
        election_event,
        tally_session,
        areas,
    )))
}

async fn build_reports_template_data(
    tally_type_enum: TallyType,
    tenant_id: String,
    election_event_id: String,
    election_id: &str,
    hasura_transaction: &Transaction<'_>,
) -> Result<(
    Option<String>,
    String,
    Option<PrintToPdfOptionsLocal>,
    Option<String>,
)> {
    // The results report's `report_options.report_title` (e.g. "Election
    // Return"); unset for the initialization report.
    let mut report_title: Option<String> = None;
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
                    Some(template) => {
                        report_title = template
                            .report_options
                            .as_ref()
                            .and_then(|options| options.report_title.clone());
                        (template.document, template.pdf_options)
                    }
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
                                report_title =
                                    default_extra_config.report_options.report_title.clone();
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
    let mut pdf_options = pdf_options.unwrap_or_else(|| PrintToPdfOptionsLocal {
        print_background: Some(true),
        ..Default::default()
    });
    crate::services::reports::template_renderer::apply_page_header_footer(&mut pdf_options, true);
    Ok((
        report_content_template,
        report_system_template,
        Some(pdf_options),
        report_title,
    ))
}

fn should_force_initial_results(
    is_execution_completed: bool,
    previous_results_event_id: Option<&str>,
) -> bool {
    is_execution_completed && previous_results_event_id.is_none()
}

#[instrument(err, skip(hasura_transaction))]
pub async fn execute_tally_session_wrapped(
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    hasura_transaction: &Transaction<'_>,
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
    let (report_content_template, report_system_template, pdf_options, report_title) =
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

    // map plaintexts to contests
    let plaintexts_data_opt = map_plaintext_data(
        hasura_transaction,
        tenant_id.clone(),
        election_event_id.clone(),
        tally_session_id.clone(),
        status,
        &keys_ceremony,
        tally_session,
        tally_session_execution.clone(),
        tally_session_contests,
        &election_ids_default,
        force_new_results_id,
    )
    .await?;

    let Some((
        plaintexts_data,
        is_execution_completed,
        mut new_status,
        session_ids,
        cast_votes_count,
        tally_sheets,
        election_event,
        tally_session,
        areas,
    )) = plaintexts_data_opt
    else {
        event!(Level::INFO, "map_plaintext_data is None, skipping");
        return Ok(());
    };

    event!(Level::INFO, "Num plaintexts_data {}", plaintexts_data.len());

    // base temp folder
    let base_tempdir = tempdir()?;

    let status = if !plaintexts_data.is_empty() {
        match run_velvet_tally(
            base_tempdir.path().to_path_buf(),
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
            report_title.as_deref(),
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

    let step_started = Instant::now();
    let (results_event_id, tally_session_execution_documents) = populate_results_tables(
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
        // Same reasoning as `force_recount` above: a recount must produce a
        // fresh results event even when the celery argument that requested it
        // was lost, so the reason on the execution row counts too.
        force_new_results_id
            || has_resolved_tie_break
            || tally_session_execution.run_reason() == TallyRunReason::RECOUNT
            || should_force_initial_results(
                is_execution_completed,
                tally_session_execution.results_event_id.as_deref(),
            ),
        // Derived initialization artifacts may only use a completed board read,
        // never a forced or partial tally pass.
        is_execution_completed,
        tally_session
            .configuration
            .as_ref()
            .map(|configuration| configuration.get_tally_reports_policy())
            .unwrap_or_default(),
    )
    .await?;
    info!("Results saved in {:?}", step_started.elapsed());
    // The tally folder isn't read from here on, and removing its files takes
    // a while on large tallies.
    tokio::task::spawn_blocking(move || drop(base_tempdir));

    let pending_ties = if let Some(ref result_id) = results_event_id {
        let step_started = Instant::now();
        let pending_resolution_ids = handle_pending_irv_resolutions(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            result_id,
            &tally_session_id,
            election_event.bulletin_board_reference.clone(),
            tally_session.election_ids.clone(),
        )
        .await?;
        info!(
            "Pending tie-break resolutions checked in {:?}",
            step_started.elapsed()
        );
        !pending_resolution_ids.is_empty()
    } else {
        false
    };
    let step_started = Instant::now();
    persist_execution_with(
        &PgTallyExecution {
            transaction: hasura_transaction,
        },
        &TallyExecutionLogs,
        &ExecutionScope {
            tenant_id,
            election_event_id,
            tally_session_id,
        },
        ExecutionRecord {
            current_message_id: NO_BOARD_MESSAGE_ID,
            status: new_status,
            results_event_id,
            session_ids: session_ids.map(|ids| ids.into_iter().map(|id| id as i32).collect()),
            documents: tally_session_execution_documents,
            run_reason: TallyRunReason::NORMAL,
        },
        execution_conclusion(pending_ties, is_execution_completed),
        tally_type_enum,
        election_ids_default,
    )
    .await?;
    info!("Tally execution saved in {:?}", step_started.elapsed());
    Ok(())
}

/// Whether the server's creation-time coverage receipt vouches for this
/// session: one entry for each of the session's Posts and nothing else, all
/// canonical UUIDs. A Post without countries is an explicit empty list.
fn initialization_coverage_vouches(
    tally_session: &TallySession,
    coverage: &std::collections::BTreeMap<String, Vec<String>>,
) -> bool {
    let posts: std::collections::BTreeSet<&str> = tally_session
        .election_ids
        .iter()
        .flatten()
        .map(String::as_str)
        .collect();
    let canonical = |id: &str| Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id);
    !coverage.is_empty()
        && coverage
            .keys()
            .map(String::as_str)
            .eq(posts.iter().copied())
        && coverage
            .iter()
            .all(|(post, countries)| canonical(post) && countries.iter().all(|c| canonical(c)))
}

/// Before an unfinished initialization report reads ballots, finish the
/// event's legitimately staged verified cast vote key (the opening path's
/// checks, HSM self-test, signed pin and completion) in `transaction`.
/// Only a genuine report the tally would execute qualifies: a stored
/// `INITIALIZATION_REPORT` session, not completed, whose execution status is
/// exactly `IN_PROGRESS` (as [`map_plaintext_data`] requires), and which
/// has the server-written immutable coverage receipt from its creation
/// transaction. The session row alone is administrator-editable and is not
/// trusted. Anything else, or an event without a verified job, is
/// untouched, and no voting status changes. [`transactions_wrapper`]
/// commits it before the tally's own transaction and its per-area reads
/// start, so they see the published key. On error the database transaction
/// rolls back; the immutable signed pin is reusable on retry.
#[instrument(err, skip(transaction))]
pub async fn complete_cast_vote_key_before_initialization(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> AnyhowResult<()> {
    use crate::postgres::election_initialization::initialization_report_coverage;
    use crate::postgres::tally_session::get_tally_session_by_id_for_update_if_exist;
    use crate::services::cast_vote_seal::verified_publication::complete_before_initialization_report;
    use crate::services::signing::actions::initialize::is_initialization;

    // Read and lock just this session so a concurrent cancellation cannot
    // slip between the active-state check and the key publication.
    let Some(tally_session) = get_tally_session_by_id_for_update_if_exist(
        transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?
    else {
        return Ok(());
    };
    let initialization = tally_session
        .tally_type
        .as_deref()
        .is_some_and(is_initialization);
    let in_progress = get_execution_status(tally_session.execution_status.clone())
        == Some(TallyExecutionStatus::IN_PROGRESS);
    if !initialization || tally_session.is_execution_completed || !in_progress {
        return Ok(());
    }
    let (Ok(tenant), Ok(event), Ok(session)) = (
        parse_uuid_v4(tenant_id),
        parse_uuid_v4(election_event_id),
        parse_uuid_v4(tally_session_id),
    ) else {
        return Ok(());
    };
    // Only the server's creation transaction can write this receipt.
    let Some(coverage) =
        initialization_report_coverage(transaction, tenant, event, session).await?
    else {
        info!("Initialization report {tally_session_id} has no coverage receipt; the cast vote key is not published by it");
        return Ok(());
    };
    if !initialization_coverage_vouches(&tally_session, &coverage) {
        warn!("Initialization report {tally_session_id} does not match its coverage receipt; the cast vote key is not published by it");
        return Ok(());
    }
    let election_event =
        get_election_event_by_id(transaction, tenant_id, election_event_id).await?;
    if election_event.is_archived {
        return Ok(());
    }
    complete_before_initialization_report(transaction, &election_event).await
}

/// [`complete_cast_vote_key_before_initialization`] in a transaction of its
/// own, committed only when it succeeds and the run still holds `lock`.
async fn commit_cast_vote_key_before_initialization(
    hasura_db_client: &mut DbClient,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    lock: &PgLock,
) -> AnyhowResult<()> {
    let transaction = hasura_db_client
        .transaction()
        .await
        .with_context(|| "Error acquiring hasura transaction")?;
    // On an error the transaction is dropped, rolling back any completion.
    complete_cast_vote_key_before_initialization(
        &transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    lock.ensure_held(&transaction).await?;
    transaction
        .commit()
        .await
        .with_context(|| "Error committing the cast vote key publication")
}

/// Runs one execution of the tally session in a transaction of its own.
/// On success it commits, then starts the held tally reports and stages the
/// initialization log entries. On an error it rolls back and logs the error
/// in the session, with any PostgreSQL error in full, or fails the session
/// if sealed ballots refused the tally.
///
/// It writes only while it holds `lock`: once another run took the session
/// over, this one commits nothing and logs no error there.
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
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .with_context(|| "Error acquiring hasura connection pool")?;
    // The queue type is only a fast path; the preflight checks the
    // persisted session and the independent server receipt before writing.
    if tally_type
        .as_deref()
        .is_some_and(crate::services::signing::actions::initialize::is_initialization)
    {
        if let Err(error) = commit_cast_vote_key_before_initialization(
            &mut hasura_db_client,
            &tenant_id,
            &election_event_id,
            &tally_session_id,
            &lock,
        )
        .await
        {
            drop(hasura_db_client);
            let message = format!("{error:#}");
            tracing::error!("Cast vote key not ready for the initialization report: {message}");
            handle_tally_session_error(
                &message,
                &tenant_id,
                &election_event_id,
                &tally_session_id,
                &lock,
            )
            .await?;
            return Err(error.into());
        }
    }
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .with_context(|| "Error acquiring hasura transaction")?;

    let res = execute_tally_session_wrapped(
        tenant_id.clone(),
        election_event_id.clone(),
        tally_session_id.clone(),
        &hasura_transaction,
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
            if let (Ok(tenant), Ok(event)) = (
                Uuid::parse_str(&tenant_id),
                Uuid::parse_str(&election_event_id),
            ) {
                if let Err(error) =
                    start_held_tally_reports(&mut hasura_db_client, tenant, event).await
                {
                    warn!("held tally reports not started yet: {error:?}");
                }
                match stage_initialization_log(&mut hasura_db_client, tenant, event).await {
                    Ok(0) => {}
                    Ok(_) => {
                        kick_signing_log_outbox();
                    }
                    Err(error) => warn!("initialization log entries not staged yet: {error:?}"),
                }
            }
            Ok(res)
        }
        Err(err) => {
            let message = err.full_message();
            tracing::error!("Error in transactions_wrapper: {message}");
            let hasura_rollback = hasura_transaction.rollback().await;
            let refused = match &err {
                Error::Anyhow(error) => SealedBallotsRefused::of(error),
                _ => None,
            };
            match refused {
                Some(refused) => {
                    fail_tally_session_over_sealed_ballots(
                        &refused.to_string(),
                        &tenant_id,
                        &election_event_id,
                        &tally_session_id,
                        &lock,
                    )
                    .await?
                }
                None => {
                    handle_tally_session_error(
                        &message,
                        &tenant_id,
                        &election_event_id,
                        &tally_session_id,
                        &lock,
                    )
                    .await?
                }
            }
            hasura_rollback?;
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
        ISO8601::now() + Duration::seconds(DEFAULT_LEASE_SECONDS),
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
        Err(err) => Err(Error::String(format!("Error executing loop: {err:?}"))),
    }
}

#[cfg(test)]
mod tests {

    use crate::services::cast_votes::ElectionCastVotes;
    use crate::services::ceremonies::tally_ballot_styles::TallyBallotStyle;
    use crate::services::ceremonies::tally_boards::ElectionElectorates;
    use crate::tasks::execute_tally_session::{
        clean_tally_sheets, count_cast_votes_election_with_census,
        generate_acclaimed_area_contests, shared_areas_by_id, should_force_initial_results,
    };
    use anyhow::anyhow;
    use anyhow::Result;
    use sequent_core::ballot::{BallotStyle, Candidate, Contest};
    use sequent_core::types::hasura::core::{Area, TallySessionContest, TallySheet};
    use sequent_core::types::tally_sheets::{
        AreaContestResults, CandidateResults, InvalidVotes, TallySheetStatus,
    };
    use std::sync::Arc;
    use uuid::Uuid;
    use velvet::fixtures::ballot_styles::get_ballot_style_1;

    #[test]
    fn only_a_matching_coverage_receipt_vouches_for_a_report() {
        use super::initialization_coverage_vouches;
        use sequent_core::types::hasura::core::TallySession;
        use std::collections::BTreeMap;
        let post = uuid::Uuid::new_v4().to_string();
        let other = uuid::Uuid::new_v4().to_string();
        let country = uuid::Uuid::new_v4().to_string();
        let session_of = |election_ids: Option<Vec<String>>| TallySession {
            id: String::new(),
            tenant_id: String::new(),
            election_event_id: String::new(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            election_ids,
            area_ids: None,
            is_execution_completed: false,
            keys_ceremony_id: String::new(),
            execution_status: None,
            threshold: 1,
            configuration: None,
            tally_type: None,
            permission_label: None,
        };
        let session = session_of(Some(vec![post.clone()]));
        let receipt = |entries: &[(&str, Vec<String>)]| -> BTreeMap<String, Vec<String>> {
            entries
                .iter()
                .map(|(post, countries)| (post.to_string(), countries.clone()))
                .collect()
        };
        // Post with countries, and a Post without any (explicit empty list).
        assert!(initialization_coverage_vouches(
            &session,
            &receipt(&[(&post, vec![country.clone()])])
        ));
        assert!(initialization_coverage_vouches(
            &session,
            &receipt(&[(&post, vec![])])
        ));
        // Empty, another Post's, extra Posts, or non-canonical IDs.
        assert!(!initialization_coverage_vouches(&session, &receipt(&[])));
        assert!(!initialization_coverage_vouches(
            &session,
            &receipt(&[(&other, vec![])])
        ));
        assert!(!initialization_coverage_vouches(
            &session,
            &receipt(&[(&post, vec![]), (&other, vec![])])
        ));
        assert!(!initialization_coverage_vouches(
            &session,
            &receipt(&[(&post, vec![country.to_uppercase()])])
        ));
        let no_posts = session_of(None);
        assert!(!initialization_coverage_vouches(
            &no_posts,
            &receipt(&[(&post, vec![])])
        ));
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
            ballot_box_key: None,
            voter_credential_issuer: None,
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

        let result = generate_acclaimed_area_contests(
            &tally_styles([ballot_style]),
            &shared_areas_by_id(&[area]),
        );

        assert_eq!(result.len(), 1);
        assert_eq!(result[0].contest.id, "acclaimed-contest");
        assert_eq!(result[0].area.id, "area");
        assert!(result[0].plaintexts.is_empty());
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

    fn tally_styles<const N: usize>(styles: [BallotStyle; N]) -> [Arc<TallyBallotStyle>; N] {
        styles.map(|style| Arc::new(style.into()))
    }

    /// A published ballot style of contest `contest`, with these candidates.
    fn style_of_contest(area_id: &str, candidate_ids: &[&str]) -> BallotStyle {
        let any = Uuid::nil();
        BallotStyle {
            area_id: area_id.to_string(),
            contests: vec![Contest {
                id: "contest".to_string(),
                election_id: "election".to_string(),
                max_votes: 1,
                candidates: candidate_ids
                    .iter()
                    .map(|id| Candidate {
                        id: id.to_string(),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..get_ballot_style_1(&any, &any, &any, &any)
        }
    }

    /// An approved sheet of area `north` with its ten votes for one
    /// candidate.
    fn sheet_with_votes_for(candidate_id: &str) -> TallySheet {
        TallySheet {
            id: "sheet".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: "election".to_string(),
            contest_id: "contest".to_string(),
            area_id: "north".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            reviewed_at: None,
            reviewed_by_user_id: None,
            content: Some(AreaContestResults {
                area_id: "north".to_string(),
                contest_id: "contest".to_string(),
                total_votes: Some(10),
                total_valid_votes: Some(10),
                invalid_votes: Some(InvalidVotes {
                    total_invalid: Some(0),
                    implicit_invalid: Some(0),
                    explicit_invalid: Some(0),
                }),
                total_blank_votes: Some(0),
                blank_ballots: None,
                census: Some(10),
                candidate_results: [(
                    candidate_id.to_string(),
                    CandidateResults {
                        candidate_id: candidate_id.to_string(),
                        total_votes: Some(10),
                    },
                )]
                .into(),
                annotations: None,
            }),
            channel: Some("PAPER".to_string()),
            deleted_at: None,
            created_by_user_id: "user".to_string(),
            status: TallySheetStatus::APPROVED,
            version: 1,
            import_id: None,
        }
    }

    /// The ballot styles can hold different copies of a contest, when they
    /// were published at different times: the last one decides.
    #[test]
    fn a_tally_sheet_is_checked_against_the_last_copy_of_its_contest() {
        let without_the_candidate = style_of_contest("north", &["first"]);
        let with_the_candidate = style_of_contest("south", &["first", "second"]);
        let sheets = vec![sheet_with_votes_for("second")];

        let accepted = clean_tally_sheets(
            &sheets,
            &tally_styles([without_the_candidate.clone(), with_the_candidate.clone()]),
        );
        assert_eq!(accepted.unwrap(), sheets);

        let refused = clean_tally_sheets(
            &sheets,
            &tally_styles([with_the_candidate, without_the_candidate]),
        );
        let message = refused.unwrap_err().full_message();
        assert!(message.contains("can't find candidate second"), "{message}");
    }

    #[test]
    fn a_tally_sheet_that_does_not_match_its_contest_area_is_refused() {
        let styles = tally_styles([style_of_contest("north", &["first"])]);
        let valid = sheet_with_votes_for("first");
        assert!(clean_tally_sheets(&vec![valid.clone()], &styles).is_ok());

        let without_content = TallySheet {
            content: None,
            ..valid.clone()
        };
        let of_another_area = TallySheet {
            area_id: "south".to_string(),
            ..valid.clone()
        };
        let of_another_contest = TallySheet {
            contest_id: "another".to_string(),
            ..valid.clone()
        };
        let mut of_an_unknown_contest = of_another_contest.clone();
        if let Some(content) = of_an_unknown_contest.content.as_mut() {
            content.contest_id = "another".to_string();
        }
        for (sheet, reason) in [
            (without_content, "content missing"),
            (of_another_area, "area not consistent"),
            (of_another_contest, "contest not consistent"),
            (of_an_unknown_contest, "can't find contest"),
        ] {
            let message = clean_tally_sheets(&vec![valid.clone(), sheet], &styles)
                .unwrap_err()
                .full_message();
            assert!(
                message.starts_with("Invalid tally sheet") && message.ends_with(reason),
                "{reason}: {message}"
            );
        }
    }
}

/// Which ballot style, contest, area and ballots an area contest is counted
/// with.
#[cfg(test)]
mod area_contest_tests {
    use super::*;
    use crate::services::ceremonies::tally_ballot_styles::BallotStyleInterner;
    use sequent_core::ballot::{BallotStyle, VotingStatusChannel};
    use sequent_core::ballot_codec::multi_ballot::votable_contests;
    use serde_json::json;
    use std::time::{Duration, Instant};
    use velvet::fixtures::ballot_styles::get_ballot_style_1;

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

    fn areas() -> Vec<Area> {
        vec![
            area("a1", None),
            area("a2", Some("a1")),
            area("a3", Some("a1")),
        ]
    }

    fn style(id: &str, area_id: &str, election_id: &str, contest_ids: &[&str]) -> BallotStyle {
        let any = Uuid::nil();
        BallotStyle {
            id: id.to_string(),
            election_id: election_id.to_string(),
            area_id: area_id.to_string(),
            contests: contest_ids
                .iter()
                .map(|contest_id| Contest {
                    id: contest_id.to_string(),
                    election_id: election_id.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..get_ballot_style_1(&any, &any, &any, &any)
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

    /// The decrypted board of each row, without ballots.
    fn empty_boards(rows: &[TallySessionContest]) -> HashMap<i64, Vec<ElementPayload>> {
        rows.iter()
            .map(|row| (row.session_id.into(), vec![]))
            .collect()
    }

    /// (area id, contest id, ballot style id) of each area contest.
    fn ids(area_contests: &[AreaContestDataType]) -> Vec<(&str, &str, &str)> {
        area_contests
            .iter()
            .map(|area_contest| {
                (
                    area_contest.area.id.as_str(),
                    area_contest.contest.id.as_str(),
                    area_contest.ballot_style.id.as_str(),
                )
            })
            .collect()
    }

    /// Two styles for (a1, e1) and two for (a2, e1), with different contests.
    fn styles() -> Vec<BallotStyle> {
        vec![
            style("s1", "a1", "e1", &["c1"]),
            style("s2", "a1", "e1", &["c1", "c2"]),
            style("s3", "a2", "e1", &["c3"]),
            style("s4", "a1", "e2", &["c4"]),
            style("s5", "a2", "e1", &["c2"]),
        ]
    }

    /// A row for each area, election and contest, also those of no style.
    fn rows() -> Vec<TallySessionContest> {
        let mut rows = vec![];
        for area_id in ["a1", "a2", "a3"] {
            for election_id in ["e1", "e2", "e3"] {
                for contest_id in [None, Some("c1"), Some("c2"), Some("c3"), Some("c4")] {
                    let session_id = rows.len() as i32;
                    rows.push(session_contest(
                        area_id,
                        election_id,
                        contest_id,
                        session_id,
                    ));
                }
            }
        }
        rows
    }

    /// Searches the list of styles for each row, from its start.
    #[test]
    fn a_multi_contest_row_is_counted_with_the_first_style_of_its_area_and_election() {
        let published = styles();
        let rows = rows();
        let mut expected = vec![];
        for row in &rows {
            let first_style = published
                .iter()
                .find(|style| style.area_id == row.area_id && style.election_id == row.election_id);
            if let Some(style) = first_style {
                for contest in votable_contests(&style.contests) {
                    expected.push((row.area_id.as_str(), contest.id.as_str(), style.id.as_str()));
                }
            }
        }
        assert!(expected.contains(&("a1", "c1", "s1")));

        let areas = areas();
        let area_contests = generate_area_contests_mc(
            &empty_boards(&rows),
            &tally_styles(published.clone()),
            &rows,
            &shared_areas_by_id(&areas),
        )
        .unwrap();

        assert_eq!(ids(&area_contests), expected);
    }

    /// Searches the list of styles for each row, from its start.
    #[test]
    fn a_contest_row_is_counted_with_the_first_style_that_has_its_contest() {
        let published = styles();
        let rows = rows();
        let expected: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                let contest_id = row.contest_id.as_deref()?;
                let style = published.iter().find(|style| {
                    style.area_id == row.area_id
                        && style.election_id == row.election_id
                        && style
                            .contests
                            .iter()
                            .any(|contest| contest.id == contest_id)
                })?;
                Some((row.area_id.as_str(), contest_id, style.id.as_str()))
            })
            .collect();
        // c2 of (a1, e1) is only in the second style of the pair
        assert!(expected.contains(&("a1", "c1", "s1")) && expected.contains(&("a1", "c2", "s2")));

        let areas = areas();
        let area_contests = generate_area_contests(
            &empty_boards(&rows),
            &tally_styles(published.clone()),
            &rows,
            &shared_areas_by_id(&areas),
        )
        .unwrap();

        assert_eq!(ids(&area_contests), expected);
    }

    fn weighted(row: TallySessionContest, weight_bit_mask: u32) -> TallySessionContest {
        TallySessionContest {
            annotations: Some(json!({
                "elegible_voters": 9,
                "ballots_without_voter": 1,
                "casted_ballots": 3,
                "votes_by_channel": {"ONLINE": 3},
                "weight_bit_mask": weight_bit_mask,
            })),
            ..row
        }
    }

    /// Each ballot counts as many times as the multiplier of its batch says,
    /// and an area whose batches aren't all decrypted isn't counted.
    #[test]
    fn an_area_contest_gets_the_weighted_ballots_and_the_counts_of_its_row() {
        let [single, double, other] = [[1u8; 30], [2; 30], [3; 30]];
        let weights_one_and_two = 0b11;
        let rows = |contest_id: Option<&str>| {
            vec![
                weighted(
                    session_contest("a1", "e1", contest_id, 100),
                    weights_one_and_two,
                ),
                weighted(
                    session_contest("a2", "e1", contest_id, 200),
                    weights_one_and_two,
                ),
                session_contest("a3", "e1", contest_id, 300),
            ]
        };
        let decrypted = HashMap::from([
            (100, vec![single]),
            (101, vec![double]),
            (200, vec![other]),
            (300, vec![other]),
        ]);
        let styles = tally_styles(
            ["a1", "a2", "a3"]
                .map(|area_id| style(&format!("style-{area_id}"), area_id, "e1", &["c1", "c2"])),
        );
        let areas = areas();
        let areas_map = shared_areas_by_id(&areas);
        let summary = |area_contests: Vec<AreaContestDataType>| -> Vec<_> {
            area_contests
                .into_iter()
                .map(|area_contest| {
                    (
                        format!("{} {}", area_contest.area.id, area_contest.contest.id),
                        area_contest.plaintexts,
                        area_contest.eligible_voters,
                        area_contest.auditable_votes,
                        area_contest.votes_by_channel.map(|votes| {
                            votes
                                .get(&VotingStatusChannel::ONLINE.into())
                                .copied()
                                .unwrap_or_default()
                        }),
                    )
                })
                .collect()
        };

        let single_contest =
            generate_area_contests(&decrypted, &styles, &rows(Some("c1")), &areas_map).unwrap();
        assert_eq!(
            summary(single_contest),
            vec![
                (
                    "a1 c1".to_string(),
                    vec![single, double, double],
                    9,
                    1,
                    Some(3)
                ),
                ("a3 c1".to_string(), vec![other], 0, 0, None),
            ]
        );

        // A multi-contest ballot is given to the first contest only.
        let multi_contest =
            generate_area_contests_mc(&decrypted, &styles, &rows(None), &areas_map).unwrap();
        assert_eq!(
            summary(multi_contest),
            vec![
                (
                    "a1 c1".to_string(),
                    vec![single, double, double],
                    9,
                    1,
                    Some(3)
                ),
                ("a1 c2".to_string(), vec![], 9, 1, Some(3)),
                ("a3 c1".to_string(), vec![other], 0, 0, None),
                ("a3 c2".to_string(), vec![], 0, 0, None),
            ]
        );
    }

    /// A row that isn't counted can't stop the tally of the others, not even
    /// when its weights are unreadable. One that is counted does.
    #[test]
    fn only_the_rows_that_are_counted_have_their_weights_read() {
        let no_batch = 0;
        let mut only_acclaimed = style("s2", "a2", "e1", &["c2"]);
        only_acclaimed.contests[0].is_acclaimed = Some(true);
        let styles = tally_styles([
            style("s1", "a1", "e1", &["c1"]),
            only_acclaimed,
            style("s3", "outside", "e1", &["c1"]),
        ]);
        let areas = areas();
        let areas_map = shared_areas_by_id(&areas);
        let counted = session_contest("a1", "e1", Some("c1"), 0);
        let decrypted = empty_boards(std::slice::from_ref(&counted));

        let of_no_style = session_contest("a3", "e1", Some("c1"), 1);
        let of_no_area = session_contest("outside", "e1", Some("c1"), 2);
        for skipped in [&of_no_style, &of_no_area] {
            let rows = [weighted(skipped.clone(), no_batch), counted.clone()];
            for area_contests in [
                generate_area_contests(&decrypted, &styles, &rows, &areas_map).unwrap(),
                generate_area_contests_mc(&decrypted, &styles, &rows, &areas_map).unwrap(),
            ] {
                assert_eq!(ids(&area_contests), vec![("a1", "c1", "s1")]);
            }
        }
        // Without a contest to vote in, or of another contest than its style's.
        let nothing_to_count = session_contest("a2", "e1", Some("c1"), 3);
        let rows = [weighted(nothing_to_count, no_batch)];
        for area_contests in [
            generate_area_contests(&decrypted, &styles, &rows, &areas_map).unwrap(),
            generate_area_contests_mc(&decrypted, &styles, &rows, &areas_map).unwrap(),
        ] {
            assert!(area_contests.is_empty());
        }

        let rows = [weighted(counted, no_batch)];
        for refused in [
            generate_area_contests(&decrypted, &styles, &rows, &areas_map),
            generate_area_contests_mc(&decrypted, &styles, &rows, &areas_map),
        ] {
            let message = refused.unwrap_err().to_string();
            assert!(message.contains("names no batch"), "{message}");
        }
    }

    /// The areas' ballot styles each have a copy of the election's contests.
    /// The equal ones are held once for all the area contests, and one that
    /// differs keeps its own value.
    #[test]
    fn area_contests_share_equal_contests_and_keep_different_ones() {
        let mut different = style("s3", "a3", "e1", &["c1", "c2"]);
        different.contests[0].name = Some("a different copy".to_string());
        let [mut acclaimed, mut acclaimed_too] =
            ["a1", "a2"].map(|area_id| style(&format!("{area_id}-e2"), area_id, "e2", &["c4"]));
        acclaimed.contests[0].is_acclaimed = Some(true);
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
        let rows: Vec<_> = ["a1", "a2", "a3"]
            .into_iter()
            .flat_map(|area_id| ["c1", "c2"].map(|contest_id| (area_id, contest_id)))
            .enumerate()
            .map(|(index, (area_id, contest_id))| {
                session_contest(area_id, "e1", Some(contest_id), index as i32)
            })
            .collect();

        let area_contests =
            generate_area_contests(&empty_boards(&rows), &styles, &rows, &areas_map).unwrap();
        let acclaimed = generate_acclaimed_area_contests(&styles, &areas_map);

        for area_contest in area_contests.iter().chain(&acclaimed) {
            let own = area_contest
                .ballot_style
                .contests
                .iter()
                .find(|contest| contest.id == area_contest.contest.id)
                .unwrap();
            assert!(Arc::ptr_eq(&area_contest.contest, own));
            assert!(styles
                .iter()
                .any(|style| Arc::ptr_eq(style, &area_contest.ballot_style)));
            assert!(Arc::ptr_eq(
                &areas_map[area_contest.area.id.as_str()],
                &area_contest.area
            ));
        }
        let contest = |area_contests: &[AreaContestDataType], area_id: &str, contest_id: &str| {
            area_contests
                .iter()
                .find(|area_contest| {
                    area_contest.area.id == area_id && area_contest.contest.id == contest_id
                })
                .map(|area_contest| Arc::clone(&area_contest.contest))
                .unwrap()
        };
        assert!(Arc::ptr_eq(
            &contest(&area_contests, "a1", "c1"),
            &contest(&area_contests, "a2", "c1")
        ));
        assert_eq!(
            contest(&area_contests, "a3", "c1").name.as_deref(),
            Some("a different copy")
        );
        assert!(Arc::ptr_eq(
            &contest(&area_contests, "a1", "c2"),
            &contest(&area_contests, "a3", "c2")
        ));
        assert!(Arc::ptr_eq(
            &contest(&acclaimed, "a1", "c4"),
            &contest(&acclaimed, "a2", "c4")
        ));
    }

    /// The acclaimed contests come after the voted ones, once per area.
    #[test]
    fn acclaimed_contests_are_added_to_the_counted_ones_of_either_policy() {
        let mut published = ["a1", "a2"].map(|area_id| {
            style(
                &format!("style-{area_id}"),
                area_id,
                "e1",
                &["voted", "acclaimed"],
            )
        });
        for style in &mut published {
            style.contests[1].is_acclaimed = Some(true);
        }
        let mut republished = published[0].clone();
        republished.id = "republished-a1".to_string();
        let mut of_an_unknown_area = published[1].clone();
        of_an_unknown_area.area_id = "outside".to_string();
        let styles = tally_styles(
            published
                .into_iter()
                .chain([republished, of_an_unknown_area]),
        );
        let rows: Vec<_> = ["a1", "a2"]
            .into_iter()
            .enumerate()
            .map(|(index, area_id)| session_contest(area_id, "e1", Some("voted"), index as i32))
            .collect();

        for policy in [
            ContestEncryptionPolicy::SINGLE_CONTEST,
            ContestEncryptionPolicy::MULTIPLE_CONTESTS,
        ] {
            let area_contests =
                process_plaintexts(&empty_boards(&rows), &styles, &rows, &areas(), policy).unwrap();
            assert_eq!(
                ids(&area_contests),
                vec![
                    ("a1", "voted", "style-a1"),
                    ("a2", "voted", "style-a2"),
                    ("a1", "acclaimed", "style-a1"),
                    ("a2", "acclaimed", "style-a2"),
                ]
            );
        }
    }

    fn area_contest(area_id: &str) -> AreaContestDataType {
        AreaContestDataType {
            plaintexts: vec![],
            contest: Arc::new(Contest::default()),
            ballot_style: Arc::new(TallyBallotStyle::from(style("s", area_id, "e1", &[]))),
            eligible_voters: 0,
            auditable_votes: 0,
            votes_by_channel: None,
            area: Arc::new(area(area_id, None)),
        }
    }

    /// Searches the tree for each area contest, from its root.
    #[test]
    fn the_first_area_contest_outside_the_area_tree_is_named() {
        let tree = TreeNode::<()>::from_areas(
            [
                area("root", None),
                area("child", Some("root")),
                area("grandchild", Some("child")),
                area("other-root", None),
            ]
            .iter()
            .map(|area| area.into())
            .collect(),
        )
        .unwrap();
        for area_ids in [
            vec![],
            vec!["root", "grandchild", "other-root", "grandchild"],
            vec!["child", "missing", "root", "also-missing"],
            vec!["also-missing"],
        ] {
            let area_contests: Vec<_> = area_ids.iter().map(|id| area_contest(id)).collect();
            let expected = area_ids
                .iter()
                .find(|id| tree.find_path_to_area(id).is_none())
                .map(|id| format!("Area {id} not found in the area tree"));

            let refused = ensure_areas_in_tree(&area_contests, &tree)
                .err()
                .map(|error| error.full_message());
            assert_eq!(refused, expected, "{area_ids:?}");
        }
    }

    /// Searching all the styles for each row, or the area tree for each area
    /// contest, takes minutes with this many areas.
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
        let decrypted = empty_boards(&rows);

        let started = Instant::now();
        let area_contests = process_plaintexts(
            &decrypted,
            &styles,
            &rows,
            &areas,
            ContestEncryptionPolicy::MULTIPLE_CONTESTS,
        )
        .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(area_contests.len(), 3 * count);
        assert!(elapsed < Duration::from_secs(20), "took {elapsed:?}");
    }
}

#[cfg(test)]
mod tally_board_tests {
    use super::*;
    use sequent_core::ballot::{BallotStyle, VotingStatusChannel};
    use sequent_core::types::ceremonies::TallyFailureReason;
    use sequent_core::types::participation::VotesByChannel;
    use std::sync::Mutex;
    use tracing::{Event, Subscriber};
    use tracing_subscriber::layer::{Context as LayerContext, SubscriberExt};
    use tracing_subscriber::Layer;

    /// More areas than a search through all of them for each one can handle.
    const MANY_AREAS: usize = 20_000;

    fn session_contest(
        election_id: &str,
        area_id: &str,
        contest_id: Option<&str>,
        session_id: i32,
    ) -> TallySessionContest {
        TallySessionContest {
            id: format!("{election_id}-{area_id}-{session_id}"),
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            area_id: area_id.into(),
            contest_id: contest_id.map(str::to_string),
            session_id,
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            tally_session_id: "session".into(),
            election_id: election_id.into(),
        }
    }

    /// `contest` with the batches `mask` names, as its extraction records them.
    fn with_batches(contest: TallySessionContest, mask: u32) -> TallySessionContest {
        TallySessionContest {
            annotations: Some(serde_json::json!({
                "elegible_voters": 3,
                "ballots_without_voter": 0,
                "casted_ballots": 2,
                "weight_bit_mask": mask,
            })),
            ..contest
        }
    }

    /// The results of one contest in one area, with its channel counts.
    fn area_contest(election_id: &str, area_id: &str, contest_id: &str) -> AreaContestDataType {
        AreaContestDataType {
            plaintexts: vec![],
            contest: Arc::new(Contest {
                id: contest_id.into(),
                election_id: election_id.into(),
                ..Contest::default()
            }),
            ballot_style: Arc::new(TallyBallotStyle::from(BallotStyle {
                id: format!("style-{area_id}"),
                tenant_id: "tenant".into(),
                election_event_id: "event".into(),
                election_id: election_id.into(),
                num_allowed_revotes: None,
                description: None,
                public_key: None,
                area_id: area_id.into(),
                area_presentation: None,
                contests: vec![],
                election_event_presentation: None,
                election_presentation: None,
                election_dates: None,
                election_event_annotations: None,
                election_annotations: None,
                area_annotations: None,
                multi_contest_encoding_mode: None,
                ballot_box_key: None,
                voter_credential_issuer: None,
            })),
            eligible_voters: 3,
            area: Arc::new(Area {
                id: area_id.into(),
                tenant_id: "tenant".into(),
                election_event_id: "event".into(),
                created_at: None,
                last_updated_at: None,
                labels: None,
                annotations: None,
                name: None,
                description: None,
                r#type: None,
                parent_id: None,
                presentation: None,
            }),
            auditable_votes: 0,
            votes_by_channel: Some(VotesByChannel::from([(
                VotingStatusChannel::ONLINE.into(),
                2,
            )])),
        }
    }

    /// The `(election, area, contest)` of those that keep their channel counts.
    fn with_channel_counts(area_contests: &[AreaContestDataType]) -> Vec<(&str, &str, &str)> {
        area_contests
            .iter()
            .filter(|area_contest| area_contest.votes_by_channel.is_some())
            .map(|area_contest| {
                (
                    area_contest.contest.election_id.as_str(),
                    area_contest.area.id.as_str(),
                    area_contest.contest.id.as_str(),
                )
            })
            .collect()
    }

    fn board(batch: i64) -> BoardName {
        BoardName::for_tally(&Uuid::nil(), batch)
    }

    /// A payload of 30 bytes that says it holds `length` after the first.
    fn payload(length: u8, content: u8) -> ElementPayload {
        let mut payload = [content; 30];
        payload[0] = length;
        payload
    }

    #[test]
    fn payloads_are_kept_by_batch_without_those_the_codec_cannot_read() {
        let decrypted = |payloads| TallyView::Decrypted { payloads };
        let (by_batch, dropped_from) = codec_payloads(vec![
            (
                21,
                board(21),
                decrypted(vec![payload(30, 1), payload(5, 2), payload(255, 3)]),
            ),
            (
                1,
                board(1),
                decrypted(vec![payload(0, 1), payload(29, 2), payload(0, 1)]),
            ),
            (41, board(41), decrypted(vec![])),
        ]);

        assert_eq!(
            by_batch,
            HashMap::from([
                (1, vec![payload(0, 1), payload(29, 2), payload(0, 1)]),
                (21, vec![payload(5, 2)]),
                (41, vec![]),
            ])
        );
        assert_eq!(dropped_from, HashSet::from([21]));
    }

    /// The message and level of every line logged while `f` runs.
    fn logged(f: impl FnOnce()) -> Vec<(Level, String)> {
        struct Lines(Arc<Mutex<Vec<(Level, String)>>>);
        impl<S: Subscriber> Layer<S> for Lines {
            fn on_event(&self, event: &Event<'_>, _: LayerContext<'_, S>) {
                let mut message = String::new();
                event.record(
                    &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                        if field.name() == "message" {
                            message = format!("{value:?}");
                        }
                    },
                );
                let line = (*event.metadata().level(), message);
                self.0.lock().unwrap().push(line);
            }
        }
        let lines = Arc::new(Mutex::new(vec![]));
        let subscriber = tracing_subscriber::registry().with(Lines(Arc::clone(&lines)));
        tracing::subscriber::with_default(subscriber, f);
        let lines = lines.lock().unwrap().clone();
        lines
    }

    /// A session has as many payloads as ballots, so by default the log has
    /// their number and the boards that lost any.
    #[test]
    fn payloads_are_only_logged_one_by_one_for_debugging() {
        let decrypted = |payloads| TallyView::Decrypted { payloads };
        let lines = logged(|| {
            codec_payloads(vec![
                (1, board(1), decrypted(vec![payload(1, b'a'); 3])),
                (2, board(2), TallyView::Mixing),
                (
                    3,
                    board(3),
                    decrypted(vec![payload(1, b'b'), payload(255, b'c')]),
                ),
            ]);
        });

        let (details, summary): (Vec<_>, Vec<_>) = lines
            .into_iter()
            .partition(|(level, _)| *level == Level::DEBUG);
        assert_eq!(details.len(), 5);
        assert_eq!(
            summary,
            [
                (
                    Level::WARN,
                    format!(
                        "1 of 2 payloads of board {} are not ballot-codec payloads, dropped; \
                         their contest area is tallied without channel counts",
                        board(3)
                    )
                ),
                (Level::INFO, "5 payloads on 2 decrypted boards".to_string()),
            ]
        );
    }

    #[test]
    fn a_board_that_is_not_decrypted_has_no_payloads() {
        let (by_batch, dropped_from) = codec_payloads(vec![
            (1, board(1), TallyView::BallotsPending),
            (2, board(2), TallyView::BallotsPosted),
            (3, board(3), TallyView::Mixing),
            (4, board(4), TallyView::Decrypting),
            (
                5,
                board(5),
                TallyView::Unusable {
                    reason: TallyFailureReason::INVALID_BOARD_CONTENT,
                    detail: "unreadable".into(),
                },
            ),
        ]);

        assert_eq!(by_batch, HashMap::new());
        assert_eq!(dropped_from, HashSet::new());
    }

    #[test]
    fn a_lost_payload_leaves_out_the_channel_counts_of_its_contest() {
        let contests = [
            session_contest("mayor", "north", Some("m1"), 1),
            session_contest("mayor", "north", Some("m2"), 21),
            session_contest("mayor", "south", Some("m2"), 41),
            session_contest("council", "north", Some("c1"), 61),
        ];
        let mut area_contests = vec![
            area_contest("mayor", "north", "m1"),
            area_contest("mayor", "north", "m2"),
            area_contest("mayor", "south", "m2"),
            area_contest("council", "north", "c1"),
        ];

        drop_channel_counts(&mut area_contests, &contests, &HashSet::from([21])).unwrap();

        assert_eq!(
            with_channel_counts(&area_contests),
            [
                ("mayor", "north", "m1"),
                ("mayor", "south", "m2"),
                ("council", "north", "c1"),
            ]
        );
    }

    /// A board that carries every contest of an area.
    #[test]
    fn a_lost_payload_of_a_whole_area_leaves_out_all_its_contests() {
        let contests = [
            session_contest("mayor", "north", None, 1),
            session_contest("mayor", "south", None, 21),
            session_contest("council", "north", None, 41),
        ];
        let mut area_contests = vec![
            area_contest("mayor", "north", "m1"),
            area_contest("mayor", "south", "m1"),
            area_contest("council", "north", "c1"),
            area_contest("mayor", "north", "m2"),
        ];

        drop_channel_counts(&mut area_contests, &contests, &HashSet::from([1])).unwrap();

        assert_eq!(
            with_channel_counts(&area_contests),
            [("mayor", "south", "m1"), ("council", "north", "c1")]
        );
    }

    #[test]
    fn a_payload_lost_in_any_batch_of_an_area_counts() {
        // Batches 1 and 3; batch 2 belongs to no contest area.
        let contests = [with_batches(
            session_contest("mayor", "north", Some("m1"), 1),
            0b101,
        )];
        let area_contests = vec![area_contest("mayor", "north", "m1")];

        let mut lost_in_the_second = area_contests.clone();
        drop_channel_counts(&mut lost_in_the_second, &contests, &HashSet::from([3])).unwrap();
        assert!(with_channel_counts(&lost_in_the_second).is_empty());

        let mut lost_elsewhere = area_contests;
        drop_channel_counts(&mut lost_elsewhere, &contests, &HashSet::from([2])).unwrap();
        assert_eq!(
            with_channel_counts(&lost_elsewhere),
            [("mayor", "north", "m1")]
        );
    }

    #[test]
    fn unreadable_batches_are_an_error_whether_or_not_payloads_were_lost() {
        let mut unreadable = session_contest("mayor", "south", Some("m1"), 21);
        unreadable.annotations = Some(serde_json::json!({"weight_bit_mask": "all"}));
        let contests = [session_contest("mayor", "north", Some("m1"), 1), unreadable];

        for dropped_from in [HashSet::new(), HashSet::from([1])] {
            let error = drop_channel_counts(
                &mut [area_contest("mayor", "north", "m1")],
                &contests,
                &dropped_from,
            )
            .unwrap_err();
            assert!(
                error.to_string().contains("mayor-south-21"),
                "{error} names the contest area"
            );
        }
    }

    #[test]
    fn channel_counts_are_left_out_in_many_areas() {
        let area = |index: usize| format!("area-{index:05}");
        let contests: Vec<_> = (0..MANY_AREAS)
            .map(|index| session_contest("mayor", &area(index), Some("m1"), index as i32))
            .collect();
        let mut area_contests: Vec<_> = (0..MANY_AREAS)
            .map(|index| area_contest("mayor", &area(index), "m1"))
            .collect();
        // Every area but the last.
        let dropped_from = (0..MANY_AREAS as i64 - 1).collect();

        drop_channel_counts(&mut area_contests, &contests, &dropped_from).unwrap();

        assert_eq!(
            with_channel_counts(&area_contests),
            [("mayor", area(MANY_AREAS - 1).as_str(), "m1")]
        );
    }

    /// A vote as the check for unresolved votes sees it.
    struct Vote {
        election: Uuid,
        area: Uuid,
        pending: bool,
    }

    fn contest_area(election: Uuid, area: Uuid, session_id: i32) -> TallySessionContest {
        session_contest(&election.to_string(), &area.to_string(), None, session_id)
    }

    /// The first contest area with a pending vote, counting the votes of each
    /// area in turn.
    fn first_unresolved_by_area(
        contests: &[TallySessionContest],
        votes: &[Vote],
    ) -> Option<(i32, i64)> {
        contests.iter().find_map(|contest| {
            let pending = votes
                .iter()
                .filter(|vote| {
                    vote.pending
                        && vote.election.to_string() == contest.election_id
                        && vote.area.to_string() == contest.area_id
                })
                .count();
            (pending > 0).then_some((contest.session_id, pending as i64))
        })
    }

    /// The same, from the counts the database groups by election and area.
    fn first_unresolved_by_group(
        contests: &[TallySessionContest],
        votes: &[Vote],
    ) -> Option<(i32, i64)> {
        let mut counts = HashMap::new();
        for vote in votes.iter().filter(|vote| vote.pending) {
            *counts.entry((vote.election, vote.area)).or_insert(0) += 1;
        }
        first_unresolved_contest_area(contests, &counts)
            .unwrap()
            .map(|(contest, count)| (contest.session_id, count))
    }

    #[test]
    fn the_grouped_counts_find_the_same_contest_area_as_a_count_per_area() {
        let elections = [Uuid::new_v4(), Uuid::new_v4()];
        let areas: Vec<Uuid> = (0..50).map(|_| Uuid::new_v4()).collect();
        let contests: Vec<TallySessionContest> = elections
            .iter()
            .flat_map(|election| areas.iter().map(move |area| (*election, *area)))
            .zip(1..)
            .map(|((election, area), session_id)| contest_area(election, area, session_id))
            .collect();
        // Votes with an outcome, and a pending one in an area the session
        // does not tally.
        let mut votes: Vec<Vote> = areas
            .iter()
            .map(|area| Vote {
                election: elections[0],
                area: *area,
                pending: false,
            })
            .chain([Vote {
                election: elections[1],
                area: Uuid::new_v4(),
                pending: true,
            }])
            .collect();
        assert_eq!(first_unresolved_by_area(&contests, &votes), None);
        assert_eq!(first_unresolved_by_group(&contests, &votes), None);

        for (election, area, times, first) in
            [(1, 30, 2, (81, 2)), (0, 40, 1, (41, 1)), (1, 5, 3, (41, 1))]
        {
            for _ in 0..times {
                votes.push(Vote {
                    election: elections[election],
                    area: areas[area],
                    pending: true,
                });
            }
            assert_eq!(first_unresolved_by_area(&contests, &votes), Some(first));
            assert_eq!(first_unresolved_by_group(&contests, &votes), Some(first));
        }
    }

    #[test]
    fn a_contest_area_with_an_unreadable_id_is_an_error() {
        let id = Uuid::new_v4();
        assert_eq!(
            first_unresolved_contest_area(&[], &HashMap::from([((id, id), 1)])).unwrap(),
            None
        );
        let mut unreadable_election = contest_area(id, id, 1);
        unreadable_election.election_id = "mayor".into();
        let mut unreadable_area = contest_area(id, id, 1);
        unreadable_area.area_id = "north".into();
        for (contest, expected) in [
            (unreadable_election, "Error parsing election_id"),
            (unreadable_area, "Error parsing area_id"),
        ] {
            let error = first_unresolved_contest_area(&[contest], &HashMap::new()).unwrap_err();
            assert_eq!(error.to_string(), expected);
        }
    }
}
