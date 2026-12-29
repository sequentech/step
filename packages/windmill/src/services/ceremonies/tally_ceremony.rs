// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::tally_validation::{validate_tally_elections, TallyValidationError};
use crate::postgres::area::get_event_areas;
use crate::postgres::area_contest::export_area_contests;
use crate::postgres::ballot_publication::lock_publication_event;
use crate::postgres::ballot_style::{
    get_ballot_styles_by_elections, get_published_ballot_eml_page,
};
use crate::postgres::contest::export_contests;
use crate::postgres::election::{export_elections, get_election_by_id};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::keys_ceremony::get_keys_ceremony_by_id;
use crate::postgres::tally_session::{
    get_tally_session_by_id, insert_tally_session, lock_tally_session_for_update,
    set_tally_session_completed as set_tally_session_completed_in_db, update_tally_session_status,
};
use crate::postgres::tally_session_contest::{
    get_tally_session_contests, get_tally_session_highest_batch, insert_many_tally_session_contests,
};
use crate::postgres::tally_session_execution::{
    get_last_tally_session_execution, insert_tally_session_execution,
};
use crate::postgres::tally_sheet::get_approved_tally_sheets_by_event;
use crate::services::ceremonies::election_electorates::{
    election_areas, ELECTION_AREAS_ANNOTATION,
};
use crate::services::ceremonies::keys_ceremony::find_trustee_private_key;
use crate::services::ceremonies::serialize_logs::{
    append_tally_recount_log, append_tally_trustee_log, generate_tally_initial_log,
};
use crate::services::election_event_board::get_election_event_board;
use crate::services::election_event_status::get_election_status;
use crate::services::electoral_log::ElectoralLog;
use crate::services::electoral_log_outbox::{store_event, PendingLogEvent};
use crate::services::protocol_manager::get_event_board;
use anyhow::{anyhow, Context, Result};
use b3::messages::newtypes::BatchNumber;
use chrono::Local;
use deadpool_postgres::{Client as DbClient, Transaction};
use futures::try_join;
use sequent_core::ballot::{
    BallotStyle as SequentBallotStyle, ContestEncryptionPolicy, DecodedBallotsInclusionPolicy,
    DelegatedVotingPolicy, Weight, WeightedVotingPolicy,
};
use sequent_core::ballot_codec::multi_ballot::votable_contests;
use sequent_core::serialization::deserialize_with_path::*;
use sequent_core::services::area_tree::ContestsData;
use sequent_core::services::area_tree::TreeNode;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::ceremonies::*;
use sequent_core::types::hasura::core::KeysCeremony;
use sequent_core::types::hasura::core::{AreaContest, TallySessionConfiguration};
use sequent_core::types::hasura::core::{
    BallotStyle, Election, TallySession, TallySessionContest, TallySessionExecution,
};
use sequent_core::types::hasura::core::{Contest, ElectionEvent};
use sequent_core::types::keycloak::VOTE_WEIGHT_BATCHES;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::collections::HashSet;
use std::str::FromStr;
use tracing::{event, instrument, Level};
use uuid::Uuid;

#[instrument(skip(hasura_transaction), err)]
pub async fn find_last_tally_session_execution_and_all_related_data(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    election_ids: Vec<String>,
) -> Result<
    Option<(
        TallySessionExecution,
        TallySession,
        Vec<TallySessionContest>,
        Vec<BallotStyle>,
    )>,
> {
    // get all data for the execution: the last tally session execution,
    // the list of tally_session_contest, and the ballot styles

    let tally_session_execution = get_last_tally_session_execution(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;

    let tally_session_execution = match tally_session_execution {
        Some(tally_session_execution) => tally_session_execution,
        None => {
            return Ok(None);
        }
    };

    let tally_session = get_tally_session_by_id(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;

    let tally_session_contest = get_tally_session_contests(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;

    let ballot_style = get_ballot_styles_by_elections(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &election_ids,
        None,
    )
    .await?;

    Ok(Some((
        tally_session_execution,
        tally_session,
        tally_session_contest,
        ballot_style,
    )))
}

#[instrument(skip_all, err)]
pub fn get_tally_ceremony_status(input: Option<Value>) -> Result<TallyCeremonyStatus> {
    input
        .map(|value| {
            deserialize_value(value)
                .map_err(|err| anyhow!("Error parsing tally ceremony status: {:?}", err))
        })
        .ok_or(anyhow!("Missing tally ceremony status"))
        .flatten()
}

#[instrument(skip(transaction, elections), fields(elections = elections.len()), err)]
pub async fn find_keys_ceremony(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    elections: &Vec<Election>,
) -> Result<KeysCeremony> {
    let keys_ceremonies_set: HashSet<String> = elections
        .clone()
        .into_iter()
        .filter_map(|election| election.keys_ceremony_id.clone())
        .collect();

    if 1 != keys_ceremonies_set.len() {
        if 0 == keys_ceremonies_set.len() {
            return Err(
                TallyValidationError::new("The selected elections have no keys ceremony").into(),
            );
        } else {
            return Err(
                TallyValidationError::new("Elections have different keys ceremonies").into(),
            );
        }
    }

    let Some(keys_ceremony_id) = elections[0].keys_ceremony_id.clone() else {
        return Err(TallyValidationError::new("Election has no keys ceremony").into());
    };

    let keys_ceremony = get_keys_ceremony_by_id(
        transaction,
        &tenant_id,
        &election_event_id,
        &keys_ceremony_id,
    )
    .await?;

    let status_str = keys_ceremony.execution_status.clone().unwrap_or_default();
    if KeysCeremonyExecutionStatus::from_str(&status_str).ok()
        != Some(KeysCeremonyExecutionStatus::SUCCESS)
    {
        return Err(TallyValidationError::new("Invalid keys ceremony").into());
    }

    Ok(keys_ceremony)
}

#[instrument(skip_all)]
fn generate_initial_tally_status(
    election_ids: &Vec<String>,
    keys_ceremony_status: &KeysCeremonyStatus,
) -> TallyCeremonyStatus {
    TallyCeremonyStatus {
        stop_date: None,
        logs: generate_tally_initial_log(election_ids),
        trustees: keys_ceremony_status
            .trustees
            .iter()
            .map(|trustee| TallyTrustee {
                name: trustee.name.clone(),
                status: TallyTrusteeStatus::WAITING,
            })
            .collect(),
        elections_status: election_ids
            .iter()
            .map(|election_id| TallyElection {
                election_id: election_id.clone(),
                status: TallyElectionStatus::WAITING,
                progress: 0.0,
            })
            .collect(),
    }
}

/// How many tally session contests are inserted in one statement.
const TALLY_SESSION_CONTESTS_INSERT_CHUNK: usize = 5000;

/// How many published ballot styles are read and parsed at a time.
const PUBLISHED_STYLES_PAGE_SIZE: i64 = 64;

/// What starting a tally needs from one published ballot style. A ballot style
/// carries every contest, candidate and presentation of its area, and a large
/// event has thousands of them, so only this much of each is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PublishedStyleSummary {
    election_id: String,
    area_id: String,
    /// The area carries a weight other than the default one.
    has_area_weight: bool,
    /// The contests that are not acclaimed, and so are encrypted and tallied.
    votable_contest_ids: Vec<String>,
    /// The votable contests whose counting algorithm is not
    /// plurality-at-large.
    non_plurality_contest_ids: Vec<String>,
}

impl From<&SequentBallotStyle> for PublishedStyleSummary {
    fn from(ballot_style: &SequentBallotStyle) -> Self {
        // An absent weight and an explicit 1 are the same value.
        let has_area_weight = ballot_style
            .area_annotations
            .as_ref()
            .map(|annotations| annotations.get_weight())
            .is_some_and(|weight| weight != Weight::default());
        PublishedStyleSummary {
            election_id: ballot_style.election_id.clone(),
            area_id: ballot_style.area_id.clone(),
            has_area_weight,
            votable_contest_ids: votable_contests(&ballot_style.contests)
                .map(|contest| contest.id.clone())
                .collect(),
            non_plurality_contest_ids: votable_contests(&ballot_style.contests)
                .filter(|contest| {
                    contest.get_counting_algorithm() != CountingAlgType::PluralityAtLarge
                })
                .map(|contest| contest.id.clone())
                .collect(),
        }
    }
}

/// The summary of one stored ballot style, read from its `ballot_eml`. The
/// style is parsed in full, as the tally execution does when it loads it, so
/// that a style the execution cannot read stops the tally from starting.
fn summarize_published_style(ballot_eml: &str) -> Result<PublishedStyleSummary> {
    let ballot_style: SequentBallotStyle =
        deserialize_str(ballot_eml).map_err(|error| anyhow!("{error:?}"))?;
    Ok(PublishedStyleSummary::from(&ballot_style))
}

/// Reads the published ballot styles of the elections a page at a time and
/// keeps a summary of each, so that memory grows with the number of styles and
/// not with their serialized size.
#[instrument(skip(hasura_transaction), err)]
async fn get_published_style_summaries(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: &[String],
) -> Result<Vec<PublishedStyleSummary>> {
    let mut summaries = Vec::new();
    let mut after_id = None;
    loop {
        let page = get_published_ballot_eml_page(
            hasura_transaction,
            tenant_id,
            election_event_id,
            election_ids,
            after_id,
            PUBLISHED_STYLES_PAGE_SIZE,
        )
        .await?;
        let Some(last_id) = page.last().map(|(id, _)| *id) else {
            return Ok(summaries);
        };
        after_id = Some(last_id);
        for (id, ballot_eml) in page {
            let ballot_eml = ballot_eml
                .ok_or_else(|| anyhow!("Published ballot style {id} has no ballot EML"))?;
            summaries.push(
                summarize_published_style(&ballot_eml).map_err(|error| {
                    anyhow!("Could not read published ballot style {id}: {error}")
                })?,
            );
        }
    }
}

#[instrument(
    err,
    skip(hasura_transaction, published_ballot_styles),
    fields(published_ballot_styles = published_ballot_styles.len())
)]
pub async fn insert_tally_session_contests(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    published_ballot_styles: &[PublishedStyleSummary],
    configuration: &TallySessionConfiguration,
) -> Result<()> {
    // Each contest area owns `VOTE_WEIGHT_BATCHES` consecutive batches starting
    // at its `session_id`. Only `VOTERS_WEIGHTED_VOTING` fills more than the
    // first, but the stride is unconditional so that a session created under
    // one policy can never allocate a batch inside a run created under another.
    // Sessions created before the layout widened own fewer batches per area,
    // and `get_tally_session_highest_batch` steps past their last run too.
    let mut batch: BatchNumber =
        get_tally_session_highest_batch(hasura_transaction, tenant_id, election_event_id).await?;

    // The ids and timestamps the table would default to are set here, because
    // the batched insert writes every column.
    let now = Local::now();
    let mut contests: Vec<TallySessionContest> = Vec::new();
    for (election_id, area_id, contest_id) in required_decryption_sets(
        published_ballot_styles,
        configuration.get_contest_encryption_policy(),
    ) {
        contests.push(TallySessionContest {
            id: Uuid::new_v4().to_string(),
            tenant_id: tenant_id.to_string(),
            election_event_id: election_event_id.to_string(),
            area_id,
            contest_id,
            session_id: batch as i32,
            created_at: Some(now),
            last_updated_at: Some(now),
            labels: None,
            annotations: None,
            tally_session_id: tally_session_id.to_string(),
            election_id,
        });
        batch += VOTE_WEIGHT_BATCHES as BatchNumber;
    }
    // One statement per chunk instead of one per row: an event with thousands
    // of areas has tens of thousands of rows.
    for chunk in contests.chunks(TALLY_SESSION_CONTESTS_INSERT_CHUNK) {
        insert_many_tally_session_contests(hasura_transaction, chunk.to_vec()).await?;
    }
    Ok(())
}

/// Returns the encrypted payloads that must go through the decryption
/// ceremony. Acclaimed contests are present in the published ballot style but
/// deliberately absent from its ciphertext.
fn required_decryption_sets(
    ballot_styles: &[PublishedStyleSummary],
    policy: ContestEncryptionPolicy,
) -> HashSet<(String, String, Option<String>)> {
    match policy {
        ContestEncryptionPolicy::SINGLE_CONTEST => ballot_styles
            .iter()
            .flat_map(|ballot_style| {
                ballot_style.votable_contest_ids.iter().map(|contest_id| {
                    (
                        ballot_style.election_id.clone(),
                        ballot_style.area_id.clone(),
                        Some(contest_id.clone()),
                    )
                })
            })
            .collect(),
        ContestEncryptionPolicy::MULTIPLE_CONTESTS => ballot_styles
            .iter()
            .filter(|ballot_style| !ballot_style.votable_contest_ids.is_empty())
            .map(|ballot_style| {
                (
                    ballot_style.election_id.clone(),
                    ballot_style.area_id.clone(),
                    None,
                )
            })
            .collect(),
    }
}

fn get_area_contests_for_election_ids(
    contests_map: &HashMap<String, Contest>,
    area_contests_tree: &TreeNode<ContestsData>,
    election_ids: &Vec<String>,
) -> HashSet<AreaContest> {
    let contest_ids: HashSet<String> = contests_map
        .values()
        .filter(|contest| election_ids.contains(&contest.election_id))
        .map(|contest| contest.id.clone())
        .collect();
    area_contests_tree.get_contest_matches(&contest_ids)
}

#[instrument(err, skip(transaction))]
pub async fn create_tally_ceremony(
    transaction: &Transaction<'_>,
    tenant_id: String,
    user_id: &str,
    election_event_id: String,
    election_ids: Vec<String>,
    configuration: Option<TallySessionConfiguration>,
    tally_type: String,
    permission_labels: &Vec<String>,
    username: String,
) -> Result<(String, PendingLogEvent)> {
    // Publishing takes the same lock, so nothing read below can be changed by
    // a publish until this transaction ends, including between two pages of
    // the published styles.
    lock_publication_event(transaction, &tenant_id, &election_event_id).await?;
    let (election_event, all_elections, all_contests, areas, all_area_contests) = try_join!(
        get_election_event_by_id(&transaction, &tenant_id, &election_event_id),
        export_elections(&transaction, &tenant_id, &election_event_id),
        export_contests(&transaction, &tenant_id, &election_event_id),
        get_event_areas(&transaction, &tenant_id, &election_event_id),
        export_area_contests(&transaction, &tenant_id, &election_event_id),
    )?;
    let parsed_tally_type = TallyType::try_from(tally_type.as_str())
        .map_err(|_| TallyValidationError::new("Invalid tally type"))?;
    validate_tally_elections(&all_elections, &election_ids, parsed_tally_type)?;
    let contest_encryption_policy = election_event.get_contest_encryption_policy();
    let decoded_ballots_inclusion_policy = election_event.get_decoded_ballots_inclusion_policy();
    let delegated_voting_policy = election_event.get_delegated_voting_policy();
    let weighted_voting_policy = election_event.get_weighted_voting_policy();
    let published_ballot_styles =
        get_published_style_summaries(transaction, &tenant_id, &election_event_id, &election_ids)
            .await?;
    if weighted_voting_policy == WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING {
        // A delegate's ballot has no defined weighted semantics, and applying
        // both would silently compute weight * (1 + delegate_count).
        if delegated_voting_policy == DelegatedVotingPolicy::ENABLED {
            return Err(TallyValidationError::new(
                "Delegated voting and voter-weighted voting cannot both be \
                 enabled on the same election event",
            )
            .into());
        }
        // Each weight batch is decoded on its own, so a voter's ballot is
        // decoded once per bit of their weight. Published, those ballots would
        // not be one per voter, and matching them across batches would read
        // each voter's weight straight off the results. This closes the most
        // direct disclosure; it does not make the scheme secret-ballot safe on
        // its own, since every batch is public on the board.
        if decoded_ballots_inclusion_policy == DecodedBallotsInclusionPolicy::INCLUDED {
            return Err(TallyValidationError::new(format!(
                "Decoded ballots cannot be included in the results when \
                 voter-weighted voting is enabled, because each ballot is \
                 decoded once per weight batch it was mixed in, which would \
                 reveal each voter's weight"
            ))
            .into());
        }

        // A tally sheet reports a count of paper ballots and has nowhere to
        // carry a weight, so velvet adds its votes to the weighted electronic
        // totals at one vote each. That does not just under-count them: it
        // decides contests, since a few hundred paper ballots worth 1 land
        // beside electronic ballots worth thousands. It also breaks the
        // published percentages, because a sheet contributes to the candidate
        // totals but not to the weighted base they are divided by.
        // Scoped to the elections being tallied, like the two refusals below.
        // An approved sheet belonging to a different election in the same event
        // says nothing about this tally, and refusing on it would name a remedy
        // -- withdraw the sheet -- that destroys that other election's paper
        // count.
        let approved_tally_sheets: Vec<_> =
            get_approved_tally_sheets_by_event(&transaction, &tenant_id, &election_event_id)
                .await?
                .into_iter()
                // An empty list needs no fallback: a session that names no
                // elections has no contest rows, so there is no tally for a
                // sheet to be counted into.
                .filter(|sheet| election_ids.contains(&sheet.election_id))
                .collect();
        if !approved_tally_sheets.is_empty() {
            return Err(TallyValidationError::new(format!(
                "Approved tally sheets cannot be counted when voter-weighted \
                 voting is enabled: a tally sheet reports a ballot count with no \
                 weight, so its votes would be added to the weighted totals at a \
                 weight of one each. {} approved tally sheet(s) exist for this \
                 election event",
                approved_tally_sheets.len()
            ))
            .into());
        }

        // Nothing downstream stops an area weight being applied on top of the
        // per-voter weight, so this refusal is the only thing that does.
        // It reads the ballot style snapshot frozen at publication, because
        // that is the value velvet will use: clearing the live area row without
        // republishing would otherwise satisfy the check while the tally still
        // double-counted every ballot.
        let mut weighted_areas: Vec<String> = Vec::new();
        let mut unsupported_contests: Vec<String> = Vec::new();
        for ballot_style in &published_ballot_styles {
            // Only a weight that would actually multiply is a conflict.
            if ballot_style.has_area_weight && !weighted_areas.contains(&ballot_style.area_id) {
                weighted_areas.push(ballot_style.area_id.clone());
            }

            // Duplicating a ballot is only defined for the algorithm this
            // feature was specified and tested for. Others would silently
            // accept repeated ballots with untested quota and elimination
            // behaviour. An unset algorithm resolves to plurality-at-large, and
            // could not have been published otherwise.
            // An acclaimed contest is never tallied, so its counting
            // algorithm cannot make a ballot style unsupported.
            for contest_id in &ballot_style.non_plurality_contest_ids {
                if !unsupported_contests.contains(contest_id) {
                    unsupported_contests.push(contest_id.clone());
                }
            }
        }
        if !weighted_areas.is_empty() {
            return Err(TallyValidationError::new(format!(
                "Voter-weighted voting cannot be used while published ballots \
                 still carry an area weight, because the two would multiply: \
                 {}. This has to be corrected \
                 before the ballots are published: set the weighted voting \
                 policy back to areas-weighted voting, which makes the weight \
                 editable again, clear it on these areas, set the policy to \
                 voters-weighted voting and publish. Once voting has begun the \
                 ballots cannot be republished, so at this point there is no \
                 remedy left",
                weighted_areas.join(", ")
            ))
            .into());
        }

        if !unsupported_contests.is_empty() {
            return Err(TallyValidationError::new(format!(
                "Voter-weighted voting only supports the plurality-at-large \
                 counting algorithm. These contests use another algorithm: {}",
                unsupported_contests.join(", ")
            ))
            .into());
        }
    }

    let mut final_configuration = configuration.clone().unwrap_or_default();
    final_configuration.contest_encryption_policy = Some(contest_encryption_policy);
    final_configuration.decoded_ballots_inclusion_policy = Some(decoded_ballots_inclusion_policy);
    final_configuration.delegated_voting_policy = Some(delegated_voting_policy);
    // Recorded so that the dump keeps using the batch layout this session's
    // contest areas are allocated below, whatever a later release widens it to.
    final_configuration.vote_weight_batches = (weighted_voting_policy
        == WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING)
        .then_some(VOTE_WEIGHT_BATCHES);
    final_configuration.weighted_voting_policy = Some(weighted_voting_policy);
    let contests: Vec<Contest> = all_contests
        .into_iter()
        .filter(|contest| election_ids.contains(&contest.election_id))
        .collect();

    let elections: Vec<Election> = all_elections
        .into_iter()
        .filter(|election| {
            if election_ids.contains(&election.id) {
                let status = get_election_status(election.status.clone()).unwrap_or_default();
                if let Some(is_published) = status.is_published {
                    is_published // Include only if `is_published` is true
                } else {
                    false
                }
            } else {
                false
            }
        })
        .collect();

    let mut selected_elections_permission_labels = HashSet::new();

    let permission_label_filtered_elections: Vec<_> = elections
        .clone()
        .into_iter()
        .filter(|election| {
            if permission_labels.is_empty() {
                return true;
            }

            if let Some(election_perm_label) = &election.permission_label {
                selected_elections_permission_labels.insert(election_perm_label.clone()); // Collect unique labels
                permission_labels.contains(election_perm_label)
            } else {
                true
            }
        })
        .collect();

    if permission_label_filtered_elections.len() != election_ids.len() {
        return Err(TallyValidationError::new(
            "Some elections don't have the required permission label or are not published",
        )
        .into());
    }

    // Convert HashSet to Vec if needed
    let tally_permission_labels: Vec<String> =
        selected_elections_permission_labels.into_iter().collect();

    let contest_ids: Vec<String> = contests.clone().into_iter().map(|c| c.id.clone()).collect();
    let area_contests: Vec<AreaContest> = all_area_contests
        .into_iter()
        .filter(|area_contest| contest_ids.contains(&area_contest.contest_id))
        .collect();

    let contests_map: HashMap<String, Contest> = contests
        .into_iter()
        .map(|contest| (contest.id.clone(), contest.clone()))
        .collect();

    let basic_areas = areas.iter().map(|area| area.into()).collect();
    let areas_tree = TreeNode::<()>::from_areas(basic_areas)?;

    let area_contests_tree = areas_tree.get_contests_data_tree(&area_contests);

    let relevant_area_contests =
        get_area_contests_for_election_ids(&contests_map, &area_contests_tree, &election_ids);
    // Counts only: on an event with thousands of areas each of these is
    // megabytes when formatted.
    event!(
        Level::INFO,
        contests = contests_map.len(),
        areas = areas.len(),
        area_contests = area_contests.len(),
        relevant_area_contests = relevant_area_contests.len(),
        published_ballot_styles = published_ballot_styles.len(),
        "Tally scope"
    );
    let area_ids: Vec<String> = relevant_area_contests
        .iter()
        .map(|area_contest| area_contest.area_id.clone())
        .collect::<HashSet<String>>()
        .iter()
        .map(|val| val.clone())
        .collect();

    let keys_ceremony =
        find_keys_ceremony(transaction, &tenant_id, &election_event_id, &elections).await?;
    let keys_ceremony_status = keys_ceremony.status()?;
    let keys_ceremony_id = keys_ceremony.id.clone();
    let initial_status = generate_initial_tally_status(&election_ids, &keys_ceremony_status);
    let tally_session_id: String = Uuid::new_v4().to_string();

    let annotations: Value = json!({
        "result_readiness_version": 1,
        "executer_username": username,
        "executer_user_id": user_id,
        ELECTION_AREAS_ANNOTATION: serde_json::to_string(&election_areas(
            published_ballot_styles
                .iter()
                .map(|style| (style.election_id.as_str(), style.area_id.as_str())),
        ))?,
    });

    let keys_ceremony_policy = keys_ceremony.policy();

    let tally_execution_status = match keys_ceremony_policy {
        CeremoniesPolicy::AUTOMATED_CEREMONIES => TallyExecutionStatus::IN_PROGRESS,
        _ => TallyExecutionStatus::STARTED,
    };

    let _tally_session = insert_tally_session(
        transaction,
        &tenant_id,
        &election_event_id,
        election_ids.clone(),
        area_ids.clone(),
        &tally_session_id,
        &keys_ceremony_id,
        tally_execution_status,
        keys_ceremony.threshold as i32,
        Some(final_configuration.clone()),
        &tally_type,
        annotations,
        tally_permission_labels,
    )
    .await?;

    let _tally_session_execution = insert_tally_session_execution(
        transaction,
        &tenant_id,
        &election_event_id,
        -1,
        &tally_session_id,
        Some(initial_status),
        None,
        None,
        None,
        TallyRunReason::NORMAL,
    )
    .await?;

    insert_tally_session_contests(
        transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
        &published_ballot_styles,
        &final_configuration,
    )
    .await?;

    // get the election event
    let election_event =
        get_election_event_by_id(transaction, &tenant_id, &election_event_id).await?;

    // Store its electoral-log entry
    let board_name = get_election_event_board(election_event.bulletin_board_reference.clone())
        .with_context(|| "missing bulletin board")?;

    let electoral_log = ElectoralLog::for_admin_user(
        transaction,
        &board_name,
        &tenant_id,
        &election_event_id,
        user_id,
        Some(username.clone()),
    )
    .await?;
    let event = electoral_log
        .key_insertion_start_event(
            &tenant_id,
            election_event_id.clone(),
            Some(user_id.to_string()),
            Some(username),
            Some(election_ids),
        )
        .with_context(|| "Error building the electoral log entry")?;
    let log_entry = store_event(transaction, event).await?;

    Ok((tally_session_id, log_entry))
}

/// Changes the status of a tally ceremony. Starting the tally stores its
/// electoral-log entry, which the caller dispatches once `hasura_transaction`
/// commits.
#[instrument(err, skip(hasura_transaction))]
pub async fn update_tally_ceremony(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    tally_session: TallySession,
    new_execution_status: TallyExecutionStatus,
    user_id: String,
    username: String,
) -> Result<Option<PendingLogEvent>> {
    lock_tally_session_for_update(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session.id,
    )
    .await?;
    let tally_session = get_tally_session_by_id(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session.id,
    )
    .await?;
    // Numeric completion remains terminal for cancellation while reports finalize.
    if super::result_readiness::is_numerically_complete(&tally_session) {
        return Err(TallyValidationError::new("Cannot change a completed tally's status").into());
    }
    let current_status = tally_session
        .execution_status
        .clone()
        .map(|value| {
            TallyExecutionStatus::from_str(&value).unwrap_or(TallyExecutionStatus::STARTED)
        })
        .unwrap_or(TallyExecutionStatus::STARTED);

    let expected_status: Vec<TallyExecutionStatus> = match current_status {
        TallyExecutionStatus::STARTED => vec![TallyExecutionStatus::CANCELLED],
        TallyExecutionStatus::CONNECTED => vec![
            TallyExecutionStatus::IN_PROGRESS,
            TallyExecutionStatus::CANCELLED,
        ],
        TallyExecutionStatus::IN_PROGRESS => vec![TallyExecutionStatus::CANCELLED],
        TallyExecutionStatus::AWAITING_INPUT => vec![
            TallyExecutionStatus::IN_PROGRESS,
            TallyExecutionStatus::CANCELLED,
        ],
        TallyExecutionStatus::SUCCESS => vec![],
        TallyExecutionStatus::CANCELLED => vec![],
    };

    if !expected_status.contains(&new_execution_status) {
        return Err(TallyValidationError::new(format!(
            "Cannot change tally status from {current_status} to {new_execution_status}."
        ))
        .into());
    }

    if new_execution_status == TallyExecutionStatus::IN_PROGRESS {
        let elections = crate::postgres::election::get_elections_by_ids(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            &tally_session.election_ids.clone().unwrap_or_default(),
        )
        .await?;
        let tally_type = tally_session
            .tally_type
            .as_deref()
            .map(TallyType::try_from)
            .transpose()
            .map_err(|_| TallyValidationError::new("Invalid tally type"))?
            .unwrap_or_default();
        validate_tally_elections(
            &elections,
            &tally_session.election_ids.clone().unwrap_or_default(),
            tally_type,
        )?;
    }

    let Some((tally_session_execution, _, _, _)) =
        find_last_tally_session_execution_and_all_related_data(
            hasura_transaction,
            tenant_id.clone(),
            election_event_id.clone(),
            tally_session.id.clone(),
            tally_session.election_ids.clone().unwrap_or_default(),
        )
        .await?
    else {
        event!(Level::INFO, "Can't find last execution status, skipping");
        return Ok(None);
    };

    let status = get_tally_ceremony_status(tally_session_execution.status)?;
    let num_connected_trustees = status
        .trustees
        .iter()
        .filter(|trustee| trustee.status == TallyTrusteeStatus::KEY_RESTORED)
        .collect::<Vec<_>>()
        .len();

    if tally_session.threshold > num_connected_trustees as i64
        && new_execution_status != TallyExecutionStatus::CANCELLED
    {
        return Err(TallyValidationError::new(format!(
            "Insufficient number of connected trustees {}. Required threshold {}.",
            num_connected_trustees, tally_session.threshold
        ))
        .into());
    }

    println!(
        "Updating tally session execution status: {:?}",
        &new_execution_status
    );

    println!("new_execution_status:: {:?}", &new_execution_status);

    update_tally_session_status(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session.id,
        new_execution_status.clone(),
        new_execution_status == TallyExecutionStatus::SUCCESS,
    )
    .await?;

    if new_execution_status != TallyExecutionStatus::IN_PROGRESS {
        return Ok(None);
    }

    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name: String = get_event_board(&tenant_id, &election_event_id, &slug);
    let electoral_log = ElectoralLog::for_admin_user(
        hasura_transaction,
        board_name.as_str(),
        &tenant_id,
        &election_event_id,
        &user_id,
        Some(username.clone()),
    )
    .await?;
    let event = electoral_log
        .tally_open_event(
            &tenant_id,
            election_event_id.to_string(),
            tally_session.election_ids.clone(),
            Some(user_id),
            Some(username),
        )
        .with_context(|| "Error building the electoral log entry")?;
    Ok(Some(store_event(hasura_transaction, event).await?))
}

/// Checks a trustee's private key and, when it is the right one and was not
/// restored yet, restores it and stores its electoral-log entry, which the
/// caller dispatches once `transaction` commits.
#[instrument(err, skip(transaction, claims, private_key_base64))]
pub async fn set_private_key(
    transaction: &Transaction<'_>,
    claims: &JwtClaims,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    private_key_base64: &str,
) -> Result<(RestorePrivateKeyOutcome, Option<PendingLogEvent>)> {
    lock_tally_session_for_update(transaction, tenant_id, election_event_id, tally_session_id)
        .await?;

    let tally_session = get_tally_session_by_id(
        transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;

    // The trustee name is simply the username of the user
    let trustee_name = claims
        .trustee
        .clone()
        .ok_or(anyhow!("trustee name not found"))?;

    let Some((tally_session_execution, tally_session, _, _)) =
        find_last_tally_session_execution_and_all_related_data(
            transaction,
            tenant_id.to_string(),
            election_event_id.to_string(),
            tally_session_id.to_string(),
            tally_session.election_ids.clone().unwrap_or_default(),
        )
        .await?
    else {
        return Err(anyhow!(
            "Can't find tally session or tally session execution"
        ));
    };

    let current_status = tally_session
        .execution_status
        .map(|value| {
            TallyExecutionStatus::from_str(&value).unwrap_or(TallyExecutionStatus::STARTED)
        })
        .unwrap_or(TallyExecutionStatus::STARTED);

    // get the keys ceremonies for this election event
    let keys_ceremony = get_keys_ceremony_by_id(
        transaction,
        &tenant_id,
        &election_event_id,
        &tally_session.keys_ceremony_id,
    )
    .await?;

    let tally_ceremony_status = get_tally_ceremony_status(tally_session_execution.status.clone())?;

    let found_trustee_opt = tally_ceremony_status
        .trustees
        .clone()
        .into_iter()
        .find(|trustee| trustee.name == trustee_name);

    let Some(found_trustee) = found_trustee_opt else {
        return Err(anyhow!(
            "Trustee not part of the keys ceremony or has invalid state"
        ));
    };

    // get the encrypted private key
    let encrypted_private_key = find_trustee_private_key(
        transaction,
        &tenant_id,
        &election_event_id,
        &trustee_name,
        &keys_ceremony,
    )
    .await?;

    match classify_private_key_restore(
        &encrypted_private_key,
        private_key_base64,
        &found_trustee.status,
    ) {
        RestorePrivateKeyOutcome::Restored => {}
        outcome => return Ok((outcome, None)),
    }

    if TallyExecutionStatus::STARTED != current_status
        && TallyExecutionStatus::CONNECTED != current_status
    {
        return Err(anyhow!("Unexpected status {}", current_status.to_string()));
    }

    if TallyTrusteeStatus::WAITING != found_trustee.status {
        return Err(anyhow!(
            "Unexpected trustee status {}",
            found_trustee.status.to_string()
        ));
    }
    let mut new_status = tally_ceremony_status.clone();
    new_status.logs = append_tally_trustee_log(&new_status.logs, &trustee_name);
    new_status.trustees = new_status
        .trustees
        .iter()
        .map(|trustee| {
            if trustee.name == found_trustee.name {
                let mut new_trustee = trustee.clone();
                new_trustee.status = TallyTrusteeStatus::KEY_RESTORED;
                new_trustee
            } else {
                trustee.clone()
            }
        })
        .collect();
    insert_tally_session_execution(
        transaction,
        &tenant_id,
        &election_event_id,
        tally_session_execution.current_message_id,
        &tally_session_id,
        Some(new_status.clone()),
        None,
        None,
        None,
        TallyRunReason::NORMAL,
    )
    .await?;

    let connected_trustees = new_status
        .trustees
        .iter()
        .filter(|trustee| TallyTrusteeStatus::KEY_RESTORED == trustee.status)
        .collect::<Vec<_>>();

    // enough trustees connected, so change tally execution status to connected
    if connected_trustees.len() as i64 >= keys_ceremony.threshold {
        update_tally_session_status(
            transaction.clone(),
            &tenant_id,
            &election_event_id,
            &tally_session_id,
            TallyExecutionStatus::CONNECTED,
            false,
        )
        .await?;
    }
    println!("after update status");
    // get the election event
    let election_event =
        get_election_event_by_id(transaction, &tenant_id, &election_event_id).await?;

    // Store its electoral-log entry
    let board_name = get_election_event_board(election_event.bulletin_board_reference.clone())
        .with_context(|| "missing bulletin board")?;

    let user_id = &claims.hasura_claims.user_id;
    let username = &claims.preferred_username;

    let tally_elections_ids = tally_session.election_ids.clone();

    let electoral_log = ElectoralLog::for_admin_user(
        transaction,
        &board_name,
        &tenant_id,
        election_event_id,
        user_id,
        username.clone(),
    )
    .await?;
    let event = electoral_log
        .key_insertion_event(
            tenant_id,
            election_event_id.to_string(),
            found_trustee.name.clone(),
            Some(user_id.to_string()),
            username.clone(),
            tally_elections_ids,
        )
        .with_context(|| "Error building the electoral log entry")?;
    let log_entry = store_event(transaction, event).await?;

    Ok((RestorePrivateKeyOutcome::Restored, Some(log_entry)))
}

fn classify_private_key_restore(
    expected_private_key: &str,
    submitted_private_key: &str,
    trustee_status: &TallyTrusteeStatus,
) -> RestorePrivateKeyOutcome {
    if expected_private_key != submitted_private_key {
        RestorePrivateKeyOutcome::Invalid
    } else if trustee_status == &TallyTrusteeStatus::KEY_RESTORED {
        RestorePrivateKeyOutcome::AlreadyRestored
    } else {
        RestorePrivateKeyOutcome::Restored
    }
}

/// Completes a tally session. The first completion stores its electoral-log
/// entry, which the caller dispatches once `hasura_transaction` commits.
#[instrument(err, skip(hasura_transaction))]
pub async fn set_tally_session_completed(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    has_results: bool,
) -> Result<Option<PendingLogEvent>> {
    let session = get_tally_session_by_id(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;
    // Existing tallies retain their original completion semantics.
    let execution_status =
        if super::result_readiness::uses_readiness_policy(session.annotations.as_ref())
            && has_results
        {
            TallyExecutionStatus::IN_PROGRESS
        } else {
            TallyExecutionStatus::SUCCESS
        };

    let is_updated = match set_tally_session_completed_in_db(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
        execution_status,
    )
    .await
    {
        Ok(updated) => updated,
        Err(error) => return Err(error),
    };

    if super::result_readiness::uses_readiness_policy(session.annotations.as_ref()) && !has_results
    {
        crate::postgres::tally_session::set_post_tally_task_completed(
            hasura_transaction,
            &tenant_id,
            &election_event_id,
            &tally_session_id,
        )
        .await?;
    }
    if !is_updated {
        return Ok(None);
    }
    let election_event =
        get_election_event_by_id(hasura_transaction, &tenant_id, &election_event_id).await?;

    let tally_session = get_tally_session_by_id(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;

    let annotations = match tally_session.annotations {
        Some(annotations) => annotations,
        None => json!({}),
    };

    let username = annotations
        .get("executer_username")
        .and_then(|val| val.as_str().map(|s| s.to_string()));
    let user_id = annotations
        .get("executer_user_id")
        .and_then(|val| val.as_str().map(|s| s.to_string()));
    let board_name = get_election_event_board(election_event.bulletin_board_reference.clone())
        .with_context(|| "missing bulletin board")?;

    let electoral_log = ElectoralLog::new(
        hasura_transaction,
        &tenant_id,
        Some(&election_event_id),
        board_name.as_str(),
    )
    .await?;

    let tally_elections_ids = tally_session.election_ids.clone();

    let event = electoral_log
        .tally_close_event(
            &tenant_id,
            election_event_id.to_string(),
            tally_elections_ids,
            user_id,
            username,
        )
        .with_context(|| "Error building the electoral log entry")?;
    Ok(Some(store_event(hasura_transaction, event).await?))
}

/// Marks a completed tally session as `IN_PROGRESS` for a recount (manual or
/// automatic): inserts a fresh `tally_session_execution` row with
/// `elections_status` reset to `WAITING`/0% and a "recount launched" log
/// entry appended, then flips the session status. Without this, the tally
/// session details keep showing the previous completed run (status, progress,
/// results) until the celery task produces its own first update, which can
/// be a long time (or never, if it bails out early).
///
/// Returns `false` if the session is no longer completed and eligible, or has
/// no `tally_session_execution` row at all.
/// `insert_tally_session` and the first `insert_tally_session_execution`
/// always land in the same transaction (see `create_tally_ceremony` below),
/// so a session created here can't reach `SUCCESS`/completed without one;
/// a session whose status disagrees with its execution history never
/// actually ran, and so has nothing to recount.
///
#[instrument(skip(hasura_transaction), err)]
pub async fn begin_tally_session_recount(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    election_ids: &[String],
) -> Result<bool> {
    // Serialize the state transition with post-tally finalization. The task
    // itself has a different, long-lived lock; this short row lock protects
    // only writers that can change which execution is considered latest.
    lock_tally_session_for_update(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;

    // Callers inspect the session before opening this transition, but another
    // recount can complete that read and acquire the lock first. Re-check only
    // after the lock is held so a stale caller cannot append a second marker.
    let tally_session = get_tally_session_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    if !super::result_readiness::is_numerically_complete(&tally_session) {
        return Ok(false);
    }

    let Some(last_execution) = get_last_tally_session_execution(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?
    else {
        return Ok(false);
    };

    let original_status = get_tally_ceremony_status(last_execution.status.clone())?;

    let mut recount_status = original_status.clone();
    let election_ids_vec = election_ids.to_vec();
    recount_status.logs = append_tally_recount_log(&recount_status.logs, &election_ids_vec);
    recount_status.elections_status = election_ids_vec
        .iter()
        .map(|election_id| TallyElection {
            election_id: election_id.clone(),
            status: TallyElectionStatus::WAITING,
            progress: 0.0,
        })
        .collect();

    insert_tally_session_execution(
        hasura_transaction,
        tenant_id,
        election_event_id,
        last_execution.current_message_id,
        tally_session_id,
        Some(recount_status),
        None,
        None,
        None,
        // The durable record that a recount was asked for. The celery message
        // this function's callers send afterwards is only a nudge: if it is
        // lost -- expired while no worker was consuming, or dropped because a
        // concurrent run held the lock -- the next process_board tick reads
        // this row and performs the recount anyway.
        TallyRunReason::RECOUNT,
    )
    .await?;

    update_tally_session_status(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
        TallyExecutionStatus::IN_PROGRESS,
        false,
    )
    .await?;

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::ballot::{AreaAnnotations, Contest as SequentContest};

    fn contest(id: &str, is_acclaimed: bool) -> SequentContest {
        SequentContest {
            id: id.to_string(),
            election_id: "election".to_string(),
            is_acclaimed: Some(is_acclaimed),
            ..Default::default()
        }
    }

    fn ballot_style(area_id: &str, contests: Vec<SequentContest>) -> SequentBallotStyle {
        SequentBallotStyle {
            id: format!("style-{area_id}"),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: "election".to_string(),
            num_allowed_revotes: None,
            description: None,
            public_key: None,
            area_id: area_id.to_string(),
            area_presentation: None,
            contests,
            election_event_presentation: None,
            election_presentation: None,
            election_dates: None,
            election_event_annotations: None,
            election_annotations: None,
            area_annotations: None,
            multi_contest_encoding_mode: None,
        }
    }

    fn summaries(styles: &[SequentBallotStyle]) -> Vec<PublishedStyleSummary> {
        styles.iter().map(summary).collect()
    }

    /// The summary read back from the style as it is stored.
    fn summary(style: &SequentBallotStyle) -> PublishedStyleSummary {
        summarize_published_style(&serde_json::to_string(style).unwrap()).unwrap()
    }

    #[test]
    fn style_summary_keeps_only_what_the_tally_start_reads() {
        let mut ranked = contest("ranked", false);
        ranked.counting_algorithm = Some(CountingAlgType::InstantRunoff);
        let mut acclaimed_ranked = contest("acclaimed-ranked", true);
        acclaimed_ranked.counting_algorithm = Some(CountingAlgType::InstantRunoff);
        let mut style = ballot_style(
            "area",
            vec![contest("plurality", false), ranked, acclaimed_ranked],
        );
        assert_eq!(
            PublishedStyleSummary {
                election_id: "election".to_string(),
                area_id: "area".to_string(),
                has_area_weight: false,
                votable_contest_ids: vec!["plurality".to_string(), "ranked".to_string()],
                non_plurality_contest_ids: vec!["ranked".to_string()],
            },
            summary(&style)
        );

        style.area_annotations = Some(AreaAnnotations {
            weight: Some(Weight::default()),
            ..Default::default()
        });
        assert!(!summary(&style).has_area_weight);
    }

    #[test]
    fn style_summary_refuses_a_style_the_tally_execution_cannot_read() {
        assert!(
            summarize_published_style(r#"{"election_id": "election", "contests": []}"#).is_err()
        );
        assert!(summarize_published_style("not json").is_err());

        // A part the summary does not keep still has to parse.
        let style = ballot_style("area", vec![contest("votable", false)]);
        let mut stored = serde_json::to_value(&style).unwrap();
        assert!(summarize_published_style(&stored.to_string()).is_ok());
        stored["contests"][0]["candidates"] = json!("not a list");
        assert!(summarize_published_style(&stored.to_string()).is_err());
    }

    #[test]
    fn single_contest_decryption_sets_exclude_acclaimed_contests() {
        let styles = vec![
            ballot_style(
                "mixed-area",
                vec![contest("acclaimed", true), contest("votable", false)],
            ),
            ballot_style("acclaimed-area", vec![contest("also-acclaimed", true)]),
        ];

        assert_eq!(
            HashSet::from([(
                "election".to_string(),
                "mixed-area".to_string(),
                Some("votable".to_string()),
            )]),
            required_decryption_sets(&summaries(&styles), ContestEncryptionPolicy::SINGLE_CONTEST)
        );
    }

    #[test]
    fn multi_contest_decryption_sets_exclude_fully_acclaimed_areas() {
        let styles = vec![
            ballot_style(
                "mixed-area",
                vec![contest("acclaimed", true), contest("votable", false)],
            ),
            ballot_style("acclaimed-area", vec![contest("also-acclaimed", true)]),
        ];

        assert_eq!(
            HashSet::from([("election".to_string(), "mixed-area".to_string(), None,)]),
            required_decryption_sets(
                &summaries(&styles),
                ContestEncryptionPolicy::MULTIPLE_CONTESTS
            )
        );
    }

    #[test]
    fn private_key_restore_classifies_new_valid_key() {
        assert_eq!(
            RestorePrivateKeyOutcome::Restored,
            classify_private_key_restore(
                "private-key",
                "private-key",
                &TallyTrusteeStatus::WAITING
            )
        );
    }

    #[test]
    fn private_key_restore_classifies_matching_restored_key_as_idempotent() {
        assert_eq!(
            RestorePrivateKeyOutcome::AlreadyRestored,
            classify_private_key_restore(
                "private-key",
                "private-key",
                &TallyTrusteeStatus::KEY_RESTORED,
            )
        );
    }

    #[test]
    fn private_key_restore_rejects_wrong_key_even_when_already_restored() {
        assert_eq!(
            RestorePrivateKeyOutcome::Invalid,
            classify_private_key_restore(
                "private-key",
                "different-key",
                &TallyTrusteeStatus::KEY_RESTORED,
            )
        );
    }
}
