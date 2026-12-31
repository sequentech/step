// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The ballots of a tally session's contest areas, as its tally boards carry
//! them: the last valid vote of every eligible voter, split into the weight
//! batches of the area.

use crate::adapters::tally_ceremony::PgTallyCreationReader;
use crate::ports::tally_ceremony::TallyCreationReader;
use crate::postgres::area::get_event_areas;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::protocol_board::{
    get_dkg_board_by_keys_ceremony, get_other_sessions_with_tally_boards,
    get_tally_boards_by_batches, NewTallyBoard,
};
use crate::postgres::tally_session::merge_tally_session_annotation;
use crate::postgres::tally_session_contest::get_tally_session_contests;
use crate::services::ballot_box_reads::count_unresolved_votes;
use crate::services::bounded_tasks::run_in_order_bounded;
use crate::services::cast_vote_seal::SealedBallotsRefused;
use crate::services::cast_votes::find_area_ballots;
use crate::services::celery_app::get_worker_threads;
use crate::services::ceremonies::batch_anonymity::{
    enforce_batch_anonymity, session_divergences, small_batch, PostedBatch,
};
use crate::services::ceremonies::sealed_box_ballots::{
    check_sealed_boxes_tallied, sealed_box_ballots, sealed_elections, SealedBox, SealedBoxLog,
};
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::election::{get_election_event_elections, ElectionHead};
use crate::services::initialization_record::initialization_area_filter;
use crate::services::join::merge_join_csv;
use crate::services::join::read_ballot_voter_ids;
use crate::services::join::{add_channel_count, MergeJoinResult, MultiplicitySource};
use crate::services::protocol_board::board_service;
use crate::services::users::{
    census_voters_from_ballot_identities, count_keycloak_enabled_voters_of_areas,
    list_keycloak_enabled_users_with_identity, CensusIdentity, VoterMultiplicityColumn,
};
use crate::services::vote_privacy::identity_mode;
use crate::services::weight_batches::{contest_weight_batches, weight_batch_offsets};
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Client as DbClient;
use deadpool_postgres::Transaction;
use futures::TryStreamExt;
use protocol_board::{
    BallotCiphertext, BoardHandle, BoardManager, BoardName, BoardService, DkgBoard, HashHex,
    Quorum, SignedBallots, SignedConfiguration, TallyBoard,
};
use sequent_core::ballot::{
    BatchAnonymityPolicy, ContestEncryptionPolicy, DelegatedVotingPolicy, HashableBallot,
    WeightedVotingPolicy,
};
use sequent_core::multi_ballot::HashableMultiBallot;
use sequent_core::serialization::deserialize_with_path::{deserialize_str, deserialize_value};
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::ceremonies::TallyType;
use sequent_core::types::hasura::core::{BallotStyle, TallySession};
use sequent_core::types::hasura::core::{TallySessionContest, TallySessionContestAnnotations};
use sequent_core::types::keycloak::{MAX_TOTAL_VOTE_WEIGHT, VOTE_WEIGHT_BATCHES};
use sequent_core::types::participation::{ParticipationChannel, VotesByChannel};
use sequent_core::types::vote_privacy::BallotIdentity;
use serde_json::Value;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::{ready, Future};
use std::path::Path;
use std::sync::Arc;
use tempfile::NamedTempFile;
use tokio::runtime::Handle;
use tokio::sync::{Mutex, OnceCell};
use tokio::task::spawn_blocking;
use tracing::{event, instrument, Level};
use uuid::Uuid;

fn election_voter_authorization_aliases(
    elections: impl IntoIterator<Item = (String, Option<String>)>,
) -> HashMap<String, String> {
    elections
        .into_iter()
        .map(|(id, external_id)| {
            // Match Keycloak's authorization mapper for missing external IDs.
            let alias = external_id
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| id.clone());
            (id, alias)
        })
        .collect()
}

/// The annotations of a dumped contest area: its counts, the batches its
/// weights fill and, for a sealed ballot box, the seal it was counted from.
pub fn contest_annotations(
    merge_result: &MergeJoinResult,
    weight_bit_mask: Option<u32>,
    ballot_box_seal_hash: Option<String>,
) -> TallySessionContestAnnotations {
    TallySessionContestAnnotations {
        elegible_voters: merge_result.eligible_voters,
        ballots_without_voter: merge_result.ballots_without_voter,
        casted_ballots: merge_result.casted_ballots,
        votes_by_channel: Some(merge_result.casted_ballots_by_channel.clone()),
        weight_bit_mask,
        ballot_box_seal_hash,
    }
}

/// The tally session annotation that records each election's electorate, as
/// a JSON string like the other values of those annotations.
pub const ELECTION_ELECTORATES_ANNOTATION: &str = "election_electorates";

/// Each election's eligible voters, by election id: its enabled voters in
/// every area of the session with a published ballot style for it, whether or
/// not that area has anything to tally.
pub type ElectionElectorates = BTreeMap<String, u64>;

/// How one election's electorate is counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElectorateCount {
    pub election_id: String,
    /// The areas whose voters are counted now, each voter once.
    pub counted_areas: Vec<String>,
    /// The areas counted from their ballot box seals, whose voters are left
    /// out of `counted_areas`.
    pub sealed_areas: Vec<String>,
    /// The voters of `sealed_areas`, as their seals recorded them.
    pub sealed_voters: u64,
}

/// The tally session annotation that records, when the session is created,
/// the areas of each election's ballot styles its contest areas are made
/// from, as a JSON string.
pub const ELECTION_AREAS_ANNOTATION: &str = "election_areas";

/// The areas of each election, by election id.
pub type ElectionAreas = BTreeMap<String, BTreeSet<String>>;

/// The areas of each election of `styles`, as `(election_id, area_id)`.
pub fn election_areas<'a>(styles: impl IntoIterator<Item = (&'a str, &'a str)>) -> ElectionAreas {
    let mut areas = ElectionAreas::new();
    for (election_id, area_id) in styles {
        areas
            .entry(election_id.to_string())
            .or_default()
            .insert(area_id.to_string());
    }
    areas
}

/// The election areas the session recorded when it was created for its
/// elections, or `None` for a session created before they were recorded.
pub fn recorded_election_areas(tally_session: &TallySession) -> Result<Option<ElectionAreas>> {
    let areas = read_recorded::<ElectionAreas>(
        tally_session.annotations.as_ref(),
        ELECTION_AREAS_ANNOTATION,
        &tally_session.id,
    )?;
    if let Some(areas) = &areas {
        of_session(tally_session, ELECTION_AREAS_ANNOTATION, areas.keys())?;
    }
    Ok(areas)
}

/// The `(election_id, area_id)` of a ballot style that was published when the
/// session was created, for a session that did not record them: one published
/// no later than the session.
pub fn published_for_session(
    style: BallotStyle,
    tally_session: &TallySession,
) -> Option<(String, String)> {
    let was_published = match (style.created_at, tally_session.created_at) {
        (Some(style_created), Some(session_created)) => style_created <= session_created,
        _ => true,
    };
    let area_id = style.area_id.filter(|_| was_published)?;
    Some((style.election_id, area_id))
}

/// How each of `election_ids` has its electorate counted, from the areas with
/// a published ballot style for it (`published`, as `(election_id, area_id)`),
/// kept to the session's chosen areas (`area_filter`, as a country-by-country
/// initialization records them), and the session's annotated contest areas.
///
/// A sealed area keeps the census its seal recorded, as the tally counts it.
pub fn electorate_counts(
    election_ids: &[String],
    published: &[(String, String)],
    area_filter: Option<&[String]>,
    contests: &[TallySessionContest],
) -> Result<Vec<ElectorateCount>> {
    let area_filter: Option<HashSet<&str>> =
        area_filter.map(|areas| areas.iter().map(String::as_str).collect());
    let mut published_areas: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for (election_id, area_id) in published {
        let chosen = area_filter
            .as_ref()
            .is_none_or(|area_filter| area_filter.contains(area_id.as_str()));
        if chosen {
            published_areas
                .entry(election_id)
                .or_default()
                .insert(area_id);
        }
    }
    let mut election_contests: HashMap<&str, Vec<&TallySessionContest>> = HashMap::new();
    for contest in contests {
        election_contests
            .entry(&contest.election_id)
            .or_default()
            .push(contest);
    }

    election_ids
        .iter()
        .map(|election_id| {
            let mut areas = published_areas
                .get(election_id.as_str())
                .cloned()
                .unwrap_or_default();
            let mut sealed: BTreeMap<&str, u64> = BTreeMap::new();
            for contest in election_contests
                .get(election_id.as_str())
                .into_iter()
                .flatten()
            {
                areas.insert(&contest.area_id);
                let Some(annotations) = contest.annotations.clone() else {
                    continue;
                };
                let annotations: TallySessionContestAnnotations = deserialize_value(annotations)
                    .with_context(|| {
                        format!("the annotations of tally session contest {}", contest.id)
                    })?;
                if annotations.ballot_box_seal_hash.is_some() {
                    // Every contest of an area reads the same seal.
                    sealed.insert(&contest.area_id, annotations.elegible_voters);
                }
            }
            Ok(ElectorateCount {
                election_id: election_id.clone(),
                counted_areas: areas
                    .into_iter()
                    .filter(|area| !sealed.contains_key(area))
                    .map(str::to_string)
                    .collect(),
                sealed_voters: sealed.values().sum(),
                sealed_areas: sealed.into_keys().map(str::to_string).collect(),
            })
        })
        .collect()
}

/// Counts and records the electorate of each election of the session when its
/// ballots are extracted. `contests` are the session's contest areas as the
/// extraction annotated them.
#[instrument(skip_all, err)]
pub async fn record_election_electorates(
    hasura_transaction: &Transaction<'_>,
    tally_session: &TallySession,
    contests: &[TallySessionContest],
) -> Result<ElectionElectorates> {
    let tenant_id = &tally_session.tenant_id;
    let election_event_id = &tally_session.election_event_id;
    let election_ids = tally_session.election_ids.clone().unwrap_or_default();
    let published: Vec<(String, String)> = match recorded_election_areas(tally_session)? {
        Some(recorded) => recorded
            .into_iter()
            .flat_map(|(election_id, areas)| {
                areas
                    .into_iter()
                    .map(move |area_id| (election_id.clone(), area_id))
            })
            .collect(),
        None => {
            PgTallyCreationReader::new(hasura_transaction)
                .published_ballot_styles(tenant_id, election_event_id, &election_ids)
                .await?
                .try_filter_map(|style| ready(Ok(published_for_session(style, tally_session))))
                .try_collect()
                .await?
        }
    };
    let area_filter = initialization_area_filter(tally_session);
    let aliases = election_voter_authorization_aliases(
        get_election_event_elections(hasura_transaction, tenant_id, election_event_id)
            .await?
            .into_iter()
            .map(|election| (election.id, election.external_id)),
    );
    let realm = get_event_realm(tenant_id, election_event_id);
    let mut keycloak_db_client: DbClient = get_keycloak_pool()
        .await
        .get()
        .await
        .with_context(|| "Error acquiring keycloak connection pool")?;
    let keycloak_transaction = keycloak_db_client
        .transaction()
        .await
        .with_context(|| "Error acquiring keycloak transaction")?;

    let mut electorates = ElectionElectorates::new();
    for count in electorate_counts(&election_ids, &published, area_filter.as_deref(), contests)? {
        let alias = aliases
            .get(&count.election_id)
            .cloned()
            .unwrap_or_else(|| count.election_id.clone());
        let counted = count_keycloak_enabled_voters_of_areas(
            &keycloak_transaction,
            &realm,
            &count.counted_areas,
            &count.sealed_areas,
            &alias,
        )
        .await?;
        electorates.insert(count.election_id, count.sealed_voters + counted);
    }
    merge_tally_session_annotation(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &tally_session.id,
        ELECTION_ELECTORATES_ANNOTATION,
        serde_json::Value::String(serde_json::to_string(&electorates)?),
    )
    .await?;
    Ok(electorates)
}

/// The annotations of an imported tally session, with the elections and areas
/// its recorded electorates and areas name replaced through `replacement`, the import's id
/// map, as the import replaces them everywhere else. An id the map does not
/// have is an error, as it is for the session's own elections and areas.
pub fn remap_recorded_ids(
    annotations: Option<Value>,
    replacement: &HashMap<String, String>,
) -> Result<Option<Value>> {
    let Some(mut annotations) = annotations else {
        return Ok(None);
    };
    let replace = |id: &String| {
        replacement
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow!("Can't find id: {id} in replacement map"))
    };
    if let Some(electorates) = read_recorded::<ElectionElectorates>(
        Some(&annotations),
        ELECTION_ELECTORATES_ANNOTATION,
        "being imported",
    )? {
        let electorates = electorates
            .into_iter()
            .map(|(election_id, electorate)| Ok((replace(&election_id)?, electorate)))
            .collect::<Result<ElectionElectorates>>()?;
        annotations[ELECTION_ELECTORATES_ANNOTATION] =
            Value::String(serde_json::to_string(&electorates)?);
    }
    if let Some(areas) = read_recorded::<ElectionAreas>(
        Some(&annotations),
        ELECTION_AREAS_ANNOTATION,
        "being imported",
    )? {
        let areas = areas
            .into_iter()
            .map(|(election_id, areas)| {
                Ok((
                    replace(&election_id)?,
                    areas
                        .iter()
                        .map(|area_id| replace(area_id))
                        .collect::<Result<BTreeSet<_>>>()?,
                ))
            })
            .collect::<Result<ElectionAreas>>()?;
        annotations[ELECTION_AREAS_ANNOTATION] = Value::String(serde_json::to_string(&areas)?);
    }
    Ok(Some(annotations))
}

/// Reads the session annotation `key`, a JSON string, as `T`.
fn read_recorded<T: serde::de::DeserializeOwned>(
    annotations: Option<&Value>,
    key: &str,
    tally_session_id: &str,
) -> Result<Option<T>> {
    annotations
        .and_then(|annotations| annotations.get(key))
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| anyhow!("not a string"))
                .and_then(|value| Ok(serde_json::from_str(value)?))
                .with_context(|| format!("the {key} of tally session {tally_session_id}"))
        })
        .transpose()
}

/// Refuses a recorded map that names elections other than the session's own:
/// it was recorded for the session's elections, so one that names others is
/// inconsistent, and counting it, or counting without it, would change the
/// session's census silently.
fn of_session<'a>(
    tally_session: &TallySession,
    key: &str,
    mut elections: impl Iterator<Item = &'a String>,
) -> Result<()> {
    let session_elections = tally_session.election_ids.as_deref().unwrap_or_default();
    match elections.find(|election_id| !session_elections.contains(election_id)) {
        None => Ok(()),
        Some(election_id) => Err(anyhow!(
            "The {key} of tally session {} name election {election_id}, which is not one of \
             its elections",
            tally_session.id
        )),
    }
}

/// The electorates the session recorded for its elections, or `None` for a
/// session that recorded none.
pub fn recorded_election_electorates(
    tally_session: &TallySession,
) -> Result<Option<ElectionElectorates>> {
    let electorates = read_recorded::<ElectionElectorates>(
        tally_session.annotations.as_ref(),
        ELECTION_ELECTORATES_ANNOTATION,
        &tally_session.id,
    )?;
    if let Some(electorates) = &electorates {
        of_session(
            tally_session,
            ELECTION_ELECTORATES_ANNOTATION,
            electorates.keys(),
        )?;
    }
    Ok(electorates)
}

/// What counting a sealed ballot box needs, shared by the contest tasks.
pub struct SealedBoxes {
    log: SealedBoxLog,
    /// The elections counted from their seals.
    election_ids: HashSet<String>,
    election_names: HashMap<String, String>,
    area_names: HashMap<String, String>,
}

/// What the execution of a tally session needs to count its sealed ballot
/// boxes, or `None` when it counts none. Electoral results of an event that
/// seals its ballot boxes at close, or whose boxes were sealed, are counted
/// from the seals; everything else selects ballots and voters as it always
/// has. Refuses a session that leaves out a sealed box with ballots: its
/// contests can change between the creation and the execution.
pub async fn sealed_boxes_for_execution(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session: &TallySession,
    event_elections: &[ElectionHead],
) -> Result<Option<SealedBoxes>> {
    let tally_type = tally_session
        .tally_type
        .as_deref()
        .map(|tally_type| TallyType::try_from(tally_type).unwrap_or_default())
        .unwrap_or_default();
    let election_event =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let session_election_ids: HashSet<String> = tally_session
        .election_ids
        .clone()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let election_ids =
        sealed_elections(&election_event, &tally_type, &session_election_ids).await?;
    if election_ids.is_empty() {
        return Ok(None);
    }
    let sealed_boxes = SealedBoxes {
        log: SealedBoxLog::new(hasura_transaction, tenant_id, &election_event).await?,
        election_ids,
        election_names: event_elections
            .iter()
            .map(|election| (election.id.clone(), election.name.clone()))
            .collect(),
        area_names: get_event_areas(hasura_transaction, tenant_id, election_event_id)
            .await?
            .into_iter()
            .map(|area| {
                let name = area.name.unwrap_or_else(|| area.id.clone());
                (area.id, name)
            })
            .collect(),
    };
    check_sealed_boxes_tallied(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &sealed_boxes.election_ids,
        &tally_session.id,
        &sealed_boxes.election_names,
        &sealed_boxes.area_names,
    )
    .await?;
    Ok(Some(sealed_boxes))
}

/// One contest area's ballots, split into the batches its tally boards carry.
#[derive(Debug, Clone)]
pub struct ExtractedContestArea {
    /// The contest area, with the annotations the extraction recorded.
    pub contest: TallySessionContest,
    /// Every batch the area owns, by batch number, with its ballots.
    pub batches: Vec<(i64, Vec<BallotCiphertext>)>,
}

/// The ballot of one stored cast vote the contest area counts.
pub(crate) fn area_ballot(
    content: &str,
    contest_encryption_policy: &ContestEncryptionPolicy,
    tally_session_contest: &TallySessionContest,
) -> Result<BallotCiphertext> {
    match contest_encryption_policy {
        ContestEncryptionPolicy::MULTIPLE_CONTESTS => {
            let ballot: HashableMultiBallot = deserialize_str(content)?;
            BallotCiphertext::parse(&ballot.contests)
        }
        ContestEncryptionPolicy::SINGLE_CONTEST => {
            let contest_id = tally_session_contest.contest_id.as_deref().ok_or_else(|| {
                anyhow!(
                    "tally session contest {} names no contest",
                    tally_session_contest.id
                )
            })?;
            let ballot: HashableBallot = deserialize_str(content)?;
            let entries = ballot
                .contests
                .iter()
                .map(|entry| BallotCiphertext::parse(entry))
                .collect::<Result<Vec<_>>>()?;
            entries
                .into_iter()
                .find(|entry| entry.contest_ids == [contest_id])
                .ok_or_else(|| anyhow!("Could not get ciphertext for contest {contest_id}"))
        }
    }
}

/// An area's ciphertexts for the tallied contest, each held once.
#[derive(Debug, PartialEq)]
struct AreaBallots {
    /// `(ciphertext, multiplicity)`, in the order of the first ballot holding
    /// each ciphertext.
    ballots: Vec<(BallotCiphertext, u64)>,
    /// What the repeats no longer add to the batch, by the channel of the
    /// ballot they came from.
    repeated_by_channel: VotesByChannel,
}

/// The ciphertext each ballot holds for the tallied contest, paired with the
/// ballot's multiplicity. A ciphertext held by more than one ballot is kept
/// once, at its first position, with the smallest multiplicity among those
/// ballots, so repeating it neither counts it again nor adds weight to it.
fn area_ballots(
    ballot_contents: Vec<(String, u64, Option<ParticipationChannel>)>,
    contest_encryption_policy: &ContestEncryptionPolicy,
    tally_session_contest: &TallySessionContest,
) -> Result<AreaBallots> {
    let mut ballots: Vec<(BallotCiphertext, u64, Option<ParticipationChannel>)> = Vec::new();
    let mut positions: HashMap<[u8; 32], usize> = HashMap::new();
    let mut repeated_by_channel = VotesByChannel::new();
    for (ballot_str, multiplicity, channel) in ballot_contents {
        let ballot = area_ballot(
            &ballot_str,
            contest_encryption_policy,
            tally_session_contest,
        )
        .with_context(|| {
            format!(
                "a cast vote of election {} area {}",
                tally_session_contest.election_id, tally_session_contest.area_id
            )
        })?;
        match positions.entry(ballot.fingerprint()) {
            Entry::Occupied(position) => {
                if let Some((_, kept, kept_channel)) = ballots.get_mut(*position.get()) {
                    // The kept ballot drops to the smallest multiplicity, and
                    // the repeat adds nothing.
                    let reduction = kept.saturating_sub(multiplicity);
                    if reduction > 0 {
                        *kept -= reduction;
                        add_channel_count(
                            &mut repeated_by_channel,
                            kept_channel.as_ref(),
                            reduction,
                        )?;
                    }
                }
                add_channel_count(&mut repeated_by_channel, channel.as_ref(), multiplicity)?;
            }
            Entry::Vacant(position) => {
                position.insert(ballots.len());
                ballots.push((ballot, multiplicity, channel));
            }
        }
    }
    Ok(AreaBallots {
        ballots: ballots
            .into_iter()
            .map(|(ballot, multiplicity, _)| (ballot, multiplicity))
            .collect(),
        repeated_by_channel,
    })
}

/// The channel totals of the ballots the tally counts: those cast, less what
/// repeated ciphertexts no longer add. A channel left with nothing is dropped.
fn counted_votes_by_channel(
    mut cast: VotesByChannel,
    repeated: &VotesByChannel,
) -> Result<VotesByChannel> {
    for (channel, repeated_count) in repeated {
        let total = cast.get_mut(channel).ok_or_else(|| {
            anyhow!(
                "Repeated ciphertexts of channel {} that has no ballots",
                channel.as_str()
            )
        })?;
        *total = total.checked_sub(*repeated_count).ok_or_else(|| {
            anyhow!(
                "Repeated ciphertexts exceed the ballots of channel {}",
                channel.as_str()
            )
        })?;
        if *total == 0 {
            cast.remove(channel);
        }
    }
    Ok(cast)
}

/// Every contest area's ballots, by batch, with the annotations the area gets,
/// as `build` turns them into what the caller keeps, in the order of
/// `tally_session_contests`. Nothing is written: the caller records the
/// boards and the annotations together.
///
/// As many areas as the worker has threads are read at once. `build` runs on
/// the thread that read the area, so the ballots of all the areas are never
/// held together unless it keeps them.
#[instrument(skip_all, err)]
pub async fn extract_tally_boards<T, F>(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_contests: Vec<TallySessionContest>,
    tally_session: &TallySession,
    contest_encryption_policy: ContestEncryptionPolicy,
    delegated_voting_policy: DelegatedVotingPolicy,
    weighted_voting_policy: WeightedVotingPolicy,
    batch_anonymity_policy: BatchAnonymityPolicy,
    build: F,
) -> Result<Vec<T>>
where
    T: Send + 'static,
    F: Fn(ExtractedContestArea) -> Result<T> + Send + Sync + 'static,
{
    // A delegate's ballot has no defined weighted semantics, so refuse rather
    // than silently computing weight * (1 + delegate_count). This is a backstop:
    // `create_tally_ceremony` rejects the same combination when the session is
    // created, which is where an operator can still act on it.
    let is_voter_weighted = weighted_voting_policy == WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING;
    if is_voter_weighted && delegated_voting_policy == DelegatedVotingPolicy::ENABLED {
        return Err(anyhow!(
            "Delegated voting and voter-weighted voting cannot both be enabled \
             on the same election event"
        ));
    }

    let event_row =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let identity_mode = identity_mode(&event_row)?;

    let event_elections =
        get_election_event_elections(hasura_transaction, tenant_id, election_event_id).await?;
    let election_ids_alias = election_voter_authorization_aliases(
        event_elections
            .iter()
            .map(|election| (election.id.clone(), election.external_id.clone())),
    );
    let sealed_boxes = sealed_boxes_for_execution(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session,
        &event_elections,
    )
    .await?;
    let multiplicity_column = if delegated_voting_policy == DelegatedVotingPolicy::ENABLED {
        VoterMultiplicityColumn::DelegateCount
    } else if is_voter_weighted {
        VoterMultiplicityColumn::VoteWeight
    } else {
        VoterMultiplicityColumn::None
    };

    let extraction = Arc::new(Extraction {
        tenant_id: tenant_id.to_string(),
        election_event_id: election_event_id.to_string(),
        realm: get_event_realm(tenant_id, election_event_id),
        identity_mode,
        election_ids_alias,
        sealed_boxes,
        contest_encryption_policy,
        weighted_voting_policy,
        batch_anonymity_policy,
        multiplicity_column,
        other_sessions: OtherSessions::default(),
    });
    let build = Arc::new(build);
    let areas = tally_session_contests
        .into_iter()
        .map(|tally_session_contest| {
            let (extraction, build) = (Arc::clone(&extraction), Arc::clone(&build));
            async move {
                spawn_blocking(move || {
                    Handle::current().block_on(async {
                        build(extraction.contest_area(tally_session_contest).await?)
                    })
                })
                .await?
            }
        });
    gather_areas(areas, get_worker_threads()).await
}

/// Runs the extractions of `areas`, at most `limit` at once, and returns the
/// areas in the same order. An area whose sealed ballots are refused doesn't
/// stop the others: the tally session fails with the refusals, so its one
/// failure names every area an operator has to look at rather than one per
/// new session. Any other error does, to be retried.
async fn gather_areas<T, F>(areas: impl IntoIterator<Item = F>, limit: usize) -> Result<Vec<T>>
where
    F: Future<Output = Result<T>>,
{
    let areas = areas.into_iter().map(|area| async move {
        match area.await {
            Ok(area) => Ok(Ok(area)),
            Err(error) => match SealedBallotsRefused::of(&error) {
                Some(refusal) => Ok(Err(refusal.clone())),
                None => Err(error),
            },
        }
    });
    let mut extracted = Vec::new();
    let mut refusals = Vec::new();
    for area in run_in_order_bounded(areas, limit).await? {
        match area {
            Ok(area) => extracted.push(area),
            Err(refusal) => refusals.push(refusal),
        }
    }
    match SealedBallotsRefused::joined(refusals) {
        Some(refused) => Err(refused.into()),
        None => Ok(extracted),
    }
}

/// What the contest areas of one extraction share.
struct Extraction {
    tenant_id: String,
    election_event_id: String,
    realm: String,
    identity_mode: BallotIdentity,
    /// What voters are authorized for each election by, by election id.
    election_ids_alias: HashMap<String, String>,
    sealed_boxes: Option<SealedBoxes>,
    contest_encryption_policy: ContestEncryptionPolicy,
    weighted_voting_policy: WeightedVotingPolicy,
    batch_anonymity_policy: BatchAnonymityPolicy,
    multiplicity_column: VoterMultiplicityColumn,
    other_sessions: OtherSessions,
}

impl Extraction {
    /// One contest area's ballots, by batch, with the annotations it gets.
    async fn contest_area(
        &self,
        tally_session_contest: TallySessionContest,
    ) -> Result<ExtractedContestArea> {
        event!(
            Level::INFO,
            "Extracting ballots for election {}, contest {}, area {} and batch num {}",
            tally_session_contest.election_id,
            tally_session_contest.contest_id.clone().unwrap_or_default(),
            tally_session_contest.area_id,
            tally_session_contest.session_id,
        );
        let is_voter_weighted =
            self.weighted_voting_policy == WeightedVotingPolicy::VOTERS_WEIGHTED_VOTING;

        let mut hasura_db_client: DbClient = get_hasura_pool()
            .await
            .get()
            .await
            .with_context(|| "Error acquiring hasura connection pool")?;
        let hasura_transaction = hasura_db_client
            .transaction()
            .await
            .with_context(|| "Error acquiring hasura transaction")?;

        // Backstop for the tally-session guard: never extract
        // ballots while this contest area has an unresolved vote.
        let tenant_uuid =
            parse_uuid_v4(&self.tenant_id).with_context(|| "Error parsing tenant_id")?;
        let election_event_uuid = parse_uuid_v4(&self.election_event_id)
            .with_context(|| "Error parsing election_event_id")?;
        let election_uuid = parse_uuid_v4(&tally_session_contest.election_id)
            .with_context(|| "Error parsing election_id")?;
        let area_uuid = parse_uuid_v4(&tally_session_contest.area_id)
            .with_context(|| "Error parsing area_id")?;
        let unresolved_count = count_unresolved_votes(
            &hasura_transaction,
            &tenant_uuid,
            &election_event_uuid,
            &election_uuid,
            &area_uuid,
        )
        .await?;
        if unresolved_count > 0 {
            return Err(anyhow!(
                "Refusing to extract ballots for election {} area {}: \
                 {unresolved_count} cast vote(s) have an unresolved Datafix outcome",
                tally_session_contest.election_id,
                tally_session_contest.area_id,
            ));
        }

        let sealed_boxes = self.sealed_boxes.as_ref().filter(|sealed_boxes| {
            sealed_boxes
                .election_ids
                .contains(&tally_session_contest.election_id)
        });
        let (mut merge_result, ballot_box_seal_hash) = match sealed_boxes {
            Some(sealed_boxes) => {
                let election_name = sealed_boxes
                    .election_names
                    .get(&tally_session_contest.election_id)
                    .unwrap_or(&tally_session_contest.election_id);
                let area_name = sealed_boxes
                    .area_names
                    .get(&tally_session_contest.area_id)
                    .unwrap_or(&tally_session_contest.area_id);
                let sealed = sealed_box_ballots(
                    &hasura_transaction,
                    &sealed_boxes.log,
                    &SealedBox {
                        tenant_id: &self.tenant_id,
                        election_event_id: &self.election_event_id,
                        election_id: &tally_session_contest.election_id,
                        area_id: &tally_session_contest.area_id,
                        election_name,
                        area_name,
                        tally_session_id: &tally_session_contest.tally_session_id,
                    },
                    self.weighted_voting_policy.clone(),
                )
                .await?;
                (sealed.merge_result, Some(sealed.seal_hash))
            }
            None => (
                self.ballots_of_the_census(&hasura_transaction, &tally_session_contest)
                    .await?,
                None,
            ),
        };

        let ballot_contents = std::mem::take(&mut merge_result.ballot_contents);
        let ballot_count = ballot_contents.len();
        let AreaBallots {
            ballots: area_ballots,
            repeated_by_channel,
        } = area_ballots(
            ballot_contents,
            &self.contest_encryption_policy,
            &tally_session_contest,
        )?;
        // The channel totals must add up to the ballots the tally
        // counts, or Velvet refuses the area.
        merge_result.casted_ballots_by_channel = counted_votes_by_channel(
            std::mem::take(&mut merge_result.casted_ballots_by_channel),
            &repeated_by_channel,
        )?;
        let repeated_ciphertexts = ballot_count - area_ballots.len();
        if repeated_ciphertexts > 0 {
            event!(
                Level::WARN,
                "{repeated_ciphertexts} ballot(s) for election {}, contest {}, area {} \
                 repeat a ciphertext of another ballot; each ciphertext is counted once",
                tally_session_contest.election_id,
                tally_session_contest.contest_id.clone().unwrap_or_default(),
                tally_session_contest.area_id,
            );
        }

        // Checked before anything is posted, so a run that would
        // be refused does not leave batches on an append-only
        // board. Only weighting can inflate this beyond the ballot
        // count, so the cap must not constrain an election that is
        // not using it. Weighting no longer grows the mix batch --
        // it grows the plaintexts the tally expands after mixing --
        // so this bounds that expansion rather than the shuffle.
        let total_weight: u64 = area_ballots
            .iter()
            .map(|(_, multiplicity)| *multiplicity)
            .sum();
        if is_voter_weighted && total_weight > MAX_TOTAL_VOTE_WEIGHT {
            return Err(anyhow!(
                "Refusing to tally a summed vote weight of \
                 {total_weight} for election {} area {}: the maximum \
                 is {MAX_TOTAL_VOTE_WEIGHT}. This bounds the votes \
                 the tally expands after mixing, not the mix itself. \
                 It cannot be resolved without rescaling the weights \
                 of the voters in this area, which changes the result",
                tally_session_contest.election_id,
                tally_session_contest.area_id,
            ));
        }

        // Which of this area's batches will exist. A weight sets
        // the bits of the batches its voter's ciphertext goes into,
        // so the union over voters is exactly the set of non-empty
        // batches.
        let weight_bit_mask: Option<u32> = if is_voter_weighted {
            let union = area_ballots
                .iter()
                .try_fold(0u64, |acc, (_, weight)| -> Result<u64> {
                    // Same refusal the split makes, so the mask can
                    // never claim a batch the split would not fill.
                    let bits = weight_batch_offsets(*weight)?
                        .map(|bit| 1u64 << bit)
                        .sum::<u64>();
                    Ok(acc | bits)
                })?;
            // No ballots at all: keep the single empty batch this
            // area would have had without weighting, so the tally
            // still has something to wait for.
            let computed = if union == 0 { 1 } else { union as u32 };
            Some(computed)
        } else {
            // Absent for every other policy, which leaves the stored
            // annotations byte-identical to what they were before
            // weighting existed.
            None
        };

        let annotations = contest_annotations(&merge_result, weight_bit_mask, ballot_box_seal_hash);

        // One vector per batch this area owns. Under weighting a
        // voter contributes at most one ciphertext to each, so no
        // batch is larger than the electorate however large the
        // weights are; every other policy fills only the first.
        let mut batches: Vec<Vec<BallotCiphertext>> =
            vec![Vec::new(); VOTE_WEIGHT_BATCHES as usize];
        let mut batch_voters = vec![0usize; VOTE_WEIGHT_BATCHES as usize];
        for (ballot, multiplicity) in area_ballots {
            if is_voter_weighted {
                // The ciphertext appears once in the batch for
                // each bit the weight sets, and the tally
                // multiplies batch `bit` by 2^bit. Summing those
                // multipliers over the set bits reconstructs the
                // weight, so the count is exact -- and because no
                // batch ever holds the same ciphertext twice, the
                // board shows no repetition to read a weight off.
                for bit in weight_batch_offsets(multiplicity)? {
                    batches[bit as usize].push(ballot.clone());
                    batch_voters[bit as usize] += 1;
                }
            } else {
                // Delegated voting still repeats within the one
                // batch, exactly as it did before weighting.
                batches[0].extend(std::iter::repeat_n(ballot, multiplicity as usize));
                batch_voters[0] += 1;
            }
        }

        let mut anonymity_issues: Vec<_> = batch_voters
            .iter()
            .enumerate()
            .filter_map(|(bit, voters)| small_batch(bit as u32, *voters))
            .collect();
        let posted = posted_by_other_sessions(
            &hasura_transaction,
            &tally_session_contest,
            &self.other_sessions,
        )
        .await?;
        if !posted.is_empty() {
            let ciphertexts: Vec<Vec<_>> = batches
                .iter()
                .map(|batch| {
                    batch
                        .iter()
                        .map(|ballot| ballot.ciphertext.clone())
                        .collect()
                })
                .collect();
            anonymity_issues.extend(session_divergences(&ciphertexts, &posted));
        }
        enforce_batch_anonymity(
            &self.batch_anonymity_policy,
            &tally_session_contest.election_id,
            &tally_session_contest.area_id,
            &anonymity_issues,
        )?;

        let base_batch = i64::from(tally_session_contest.session_id);
        let mut area_batches = Vec::new();
        for (bit, ballots) in batches.into_iter().enumerate() {
            // Exactly the batches the mask names, so the tally
            // waits for exactly what gets posted. Every masked
            // batch is non-empty except in the one case the mask
            // is forced to 1: an area with no ballots at all,
            // which posts a single empty batch just as it did
            // before weighting existed. Without weighting the mask
            // is absent and batch 0 is always posted.
            let is_expected = weight_bit_mask
                .map(|mask| mask & (1u32 << bit) != 0)
                .unwrap_or(bit == 0);
            if !is_expected {
                continue;
            }
            event!(
                Level::INFO,
                "insertable_ballots len: {:?} for batch offset {}",
                ballots.len(),
                bit
            );
            area_batches.push((base_batch + bit as i64, ballots));
        }

        Ok(ExtractedContestArea {
            contest: TallySessionContest {
                annotations: Some(serde_json::to_value(&annotations)?),
                ..tally_session_contest
            },
            batches: area_batches,
        })
    }

    /// The last valid ballot of every eligible voter of the contest area.
    async fn ballots_of_the_census(
        &self,
        hasura_transaction: &Transaction<'_>,
        tally_session_contest: &TallySessionContest,
    ) -> Result<MergeJoinResult> {
        // Create a temporary file (auto-deleted when dropped)
        let ballots_temp_file = NamedTempFile::new()
            .map_err(|error| anyhow!("Failed to create temp file {}", error))?;
        event!(
            Level::INFO,
            "Creating temporary file for ballots with path {:?}",
            ballots_temp_file.path()
        );

        find_area_ballots(
            hasura_transaction,
            &self.tenant_id,
            &self.election_event_id,
            &tally_session_contest.area_id,
            &tally_session_contest.election_id,
            &ballots_temp_file.path().to_path_buf(),
        )
        .await?;

        // A delegator's own valid ballot replaces their delegation.
        let voters_with_valid_ballot = voters_replacing_their_delegation(
            self.multiplicity_column,
            &ballots_temp_file.reopen()?,
        )?;
        let store =
            crate::services::electoral_log_board::get_event_store(&self.election_event_id).await?;
        let voters_with_valid_ballot = census_voters_from_ballot_identities(
            &store,
            &self.election_event_id,
            &voters_with_valid_ballot,
        )
        .await?;
        let census_identity = match self.identity_mode {
            BallotIdentity::Pseudonym => CensusIdentity::Pseudonym {
                store: &store,
                event: &self.election_event_id,
            },
            BallotIdentity::VoterId => CensusIdentity::VoterId,
        };

        let ballots_temp_file = ballots_temp_file.reopen()?;

        // Create a temporary file (auto-deleted when dropped)
        let users_temp_file = NamedTempFile::new()
            .map_err(|error| anyhow!("Failed to create temp file: {}", error))?;
        event!(
            Level::INFO,
            "Creating temporary file for users with path {:?}",
            users_temp_file.path()
        );

        let election_alias = self
            .election_ids_alias
            .get(&tally_session_contest.election_id)
            .map(String::as_str)
            .unwrap_or_default();
        self.list_voters(
            &tally_session_contest.area_id,
            election_alias,
            users_temp_file.path(),
            &voters_with_valid_ballot,
            census_identity,
        )
        .await?;

        let users_temp_file = users_temp_file.reopen()?;

        // Use a join function to filter and extract the ballot content
        let ballots_output_index = 1;
        let ballots_channel_index = 2;
        let ballots_join_indexes = 0;
        let users_join_idexes = 0;

        // At most one multiplicity column is emitted by the voter
        // dump, always at index 1.
        let multiplicity_source = match self.multiplicity_column {
            VoterMultiplicityColumn::DelegateCount => Some(MultiplicitySource::DelegateCount(1)),
            VoterMultiplicityColumn::VoteWeight => Some(MultiplicitySource::VoteWeight(1)),
            VoterMultiplicityColumn::None => None,
        };

        merge_join_csv(
            &ballots_temp_file,
            &users_temp_file,
            ballots_join_indexes,
            users_join_idexes,
            ballots_output_index,
            Some(ballots_channel_index),
            multiplicity_source,
        )
    }

    /// Writes the eligible voters of an area to `output_file`. The Keycloak
    /// connection is only held meanwhile: joining the ballots, parsing them and
    /// reading other sessions' boards take longer and don't need it.
    async fn list_voters(
        &self,
        area_id: &str,
        election_alias: &str,
        output_file: &Path,
        voters_with_valid_ballot: &[String],
        census_identity: CensusIdentity<'_>,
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
        list_keycloak_enabled_users_with_identity(
            &keycloak_transaction,
            &self.realm,
            area_id,
            election_alias,
            &output_file.to_path_buf(),
            self.multiplicity_column,
            voters_with_valid_ballot,
            census_identity,
        )
        .await
    }
}

/// Signs the tally boards of a session's contest areas: what every one of its
/// `Ballots` messages has in common.
pub struct TallyBoardSigner {
    pub tally_session_id: Uuid,
    pub dkg: DkgBoard,
    pub public_key_hash: HashHex,
    pub quorum: Quorum,
    pub manager: BoardManager,
}

/// One contest area with its tally boards, not recorded yet.
pub struct SignedContestArea {
    /// The contest area, with the annotations the extraction recorded.
    pub contest: TallySessionContest,
    /// A board per batch the area owns, by batch number.
    pub boards: Vec<NewTallyBoard>,
}

impl TallyBoardSigner {
    /// Signs one `Ballots` message per batch of `area`, each for a database
    /// row of its own.
    pub fn sign(&self, area: ExtractedContestArea) -> Result<SignedContestArea> {
        let boards = area
            .batches
            .into_iter()
            .map(|(batch, ballots)| {
                let row_id = Uuid::new_v4();
                let board = TallyBoard::new(
                    &row_id,
                    &self.tally_session_id,
                    batch,
                    &self.dkg,
                    &self.public_key_hash,
                    &self.quorum,
                    &self.manager,
                    ballots,
                )?;
                Ok(NewTallyBoard {
                    id: row_id,
                    batch,
                    name: board.name,
                    manager_message: board.input.to_bytes(),
                })
            })
            .collect::<Result<_>>()?;
        Ok(SignedContestArea {
            contest: area.contest,
            boards,
        })
    }
}

fn voters_replacing_their_delegation(
    column: VoterMultiplicityColumn,
    ballots_file: &std::fs::File,
) -> Result<Vec<String>> {
    match column {
        // find_area_ballots selects valid ballots in PostgreSQL and emits
        // only voter id, content and channel; there is no status column.
        VoterMultiplicityColumn::DelegateCount => read_ballot_voter_ids(ballots_file, 0),
        VoterMultiplicityColumn::VoteWeight | VoterMultiplicityColumn::None => Ok(Vec::new()),
    }
}

/// A contest area as every tally session of the event knows it: its election,
/// its area and its contest, or none when it stands for all of the election's.
type ContestAreaKey = (String, String, Option<String>);

fn contest_area_key(contest: &TallySessionContest) -> ContestAreaKey {
    (
        contest.election_id.clone(),
        contest.area_id.clone(),
        contest.contest_id.clone(),
    )
}

/// A contest area of a tally session that has recorded its boards.
struct RecordedContestArea {
    /// The first of the batches the contest area owns.
    first_batch: i64,
    /// The batches it has boards for, or why its row can't tell. Only the same
    /// contest area of another session has to care.
    batches: std::result::Result<Vec<i64>, String>,
}

/// The contest areas of one tally session.
type RecordedContestAreas = HashMap<ContestAreaKey, Vec<RecordedContestArea>>;

/// What the event's other tally sessions have posted, as the contest areas of
/// one extraction need it.
#[derive(Default)]
struct OtherSessions {
    /// The contest areas of each session, by its id. Those of a session are
    /// read together, the first time one of them is needed.
    contest_areas: Mutex<HashMap<String, Arc<RecordedContestAreas>>>,
    /// Where their boards are, once there is one to read.
    board_service: OnceCell<BoardService>,
}

impl OtherSessions {
    async fn board(&self, name: BoardName) -> Result<BoardHandle> {
        let service = self
            .board_service
            .get_or_try_init(|| async { board_service() })
            .await?;
        Ok(service.board(name))
    }

    /// The contest areas of a session that has recorded its boards. What each
    /// of them says about its batches is recorded together with the boards, so
    /// it doesn't change any more.
    async fn contest_areas(
        &self,
        transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        tally_session_id: &str,
    ) -> Result<Arc<RecordedContestAreas>> {
        let mut sessions = self.contest_areas.lock().await;
        if let Some(contest_areas) = sessions.get(tally_session_id) {
            return Ok(Arc::clone(contest_areas));
        }
        let mut contest_areas = RecordedContestAreas::new();
        for contest in
            get_tally_session_contests(transaction, tenant_id, election_event_id, tally_session_id)
                .await?
        {
            let batches = contest_weight_batches(&contest)
                .map(|batches| batches.into_iter().map(|(batch, _)| batch).collect())
                .map_err(|error| format!("{error:#}"));
            contest_areas
                .entry(contest_area_key(&contest))
                .or_default()
                .push(RecordedContestArea {
                    first_batch: i64::from(contest.session_id),
                    batches,
                });
        }
        let contest_areas = Arc::new(contest_areas);
        sessions.insert(tally_session_id.to_string(), Arc::clone(&contest_areas));
        Ok(contest_areas)
    }
}

/// The batches other tally sessions have posted for the same election, area
/// and contest as `contest`.
async fn posted_by_other_sessions(
    transaction: &Transaction<'_>,
    contest: &TallySessionContest,
    other_sessions: &OtherSessions,
) -> Result<Vec<PostedBatch>> {
    let (tenant_id, election_event_id) = (&contest.tenant_id, &contest.election_event_id);
    let key = contest_area_key(contest);
    let mut posted = Vec::new();
    for tally_session_id in get_other_sessions_with_tally_boards(
        transaction,
        tenant_id,
        election_event_id,
        &contest.tally_session_id,
    )
    .await?
    {
        let contest_areas = other_sessions
            .contest_areas(transaction, tenant_id, election_event_id, &tally_session_id)
            .await?;
        for other in contest_areas.get(&key).into_iter().flatten() {
            let batches = other.batches.as_ref().map_err(|error| anyhow!("{error}"))?;
            let boards = get_tally_boards_by_batches(
                transaction,
                tenant_id,
                election_event_id,
                &tally_session_id,
                batches,
            )
            .await?;
            for row in boards {
                let batch = row
                    .batch
                    .with_context(|| format!("board {} has no batch", row.name))?;
                let parent = get_dkg_board_by_keys_ceremony(
                    transaction,
                    tenant_id,
                    election_event_id,
                    &row.keys_ceremony_id,
                )
                .await?
                .context("tally board has no DKG parent")?;
                let configuration = SignedConfiguration::parse(&parent.manager_message)?;
                let ballots = SignedBallots::parse(&row.manager_message, &configuration)?;
                let messages = other_sessions
                    .board(BoardName::parse(&row.name)?)
                    .await?
                    .export_messages()
                    .await?;
                if !messages.contains(&ballots.to_bytes()) {
                    continue;
                }
                posted.push(PostedBatch {
                    tally_session_id: tally_session_id.clone(),
                    offset: u32::try_from(batch - other.first_batch)?,
                    ciphertexts: ballots.ciphertexts()?,
                });
            }
        }
    }
    Ok(posted)
}

#[cfg(test)]
mod tests {
    use super::{
        election_areas, election_voter_authorization_aliases, electorate_counts, gather_areas,
        published_for_session, recorded_election_areas, recorded_election_electorates,
        voters_replacing_their_delegation, ElectionElectorates, ElectorateCount,
        ELECTION_AREAS_ANNOTATION, ELECTION_ELECTORATES_ANNOTATION,
    };
    use crate::services::cast_vote_seal::SealedBallotsRefused;
    use crate::services::users::VoterMultiplicityColumn;
    use chrono::{DateTime, Local};
    use sequent_core::types::hasura::core::{BallotStyle, TallySession, TallySessionContest};
    use std::collections::HashMap;
    use std::collections::{BTreeMap, BTreeSet};
    use std::io::Write;

    fn ballots_file() -> tempfile::NamedTempFile {
        let mut ballots = tempfile::NamedTempFile::new().unwrap();
        writeln!(
            ballots,
            "alice,content-a,ONLINE\n\
             bob,content-b,KIOSK"
        )
        .unwrap();
        ballots.flush().unwrap();
        ballots
    }

    #[test]
    fn only_the_delegate_count_reads_the_voters_with_a_valid_ballot() {
        let ballots = ballots_file();
        let voters =
            |column| voters_replacing_their_delegation(column, &ballots.reopen().unwrap()).unwrap();

        assert_eq!(
            voters(VoterMultiplicityColumn::DelegateCount),
            vec!["alice".to_string(), "bob".to_string()]
        );
        assert!(voters(VoterMultiplicityColumn::VoteWeight).is_empty());
        assert!(voters(VoterMultiplicityColumn::None).is_empty());
    }

    #[test]
    fn a_malformed_ballots_file_is_an_error() {
        let mut ballots = tempfile::NamedTempFile::new().unwrap();
        writeln!(ballots, "alice,content-a,ONLINE\nbob").unwrap();
        ballots.flush().unwrap();

        assert!(voters_replacing_their_delegation(
            VoterMultiplicityColumn::DelegateCount,
            &ballots.reopen().unwrap()
        )
        .is_err());
    }

    #[test]
    fn election_authorization_alias_uses_the_election_id_without_an_external_id() {
        let aliases = election_voter_authorization_aliases([("election-uuid".to_string(), None)]);
        assert_eq!(
            aliases,
            HashMap::from([("election-uuid".to_string(), "election-uuid".to_string()),])
        );
    }

    #[test]
    fn election_authorization_alias_preserves_explicit_external_ids() {
        let aliases = election_voter_authorization_aliases([
            ("first-uuid".to_string(), Some("external-alias".to_string())),
            ("second-uuid".to_string(), Some(" ".to_string())),
        ]);
        assert_eq!(
            aliases,
            HashMap::from([
                ("first-uuid".to_string(), "external-alias".to_string()),
                ("second-uuid".to_string(), " ".to_string()),
            ])
        );
    }

    #[test]
    fn election_authorization_alias_uses_the_election_id_for_an_empty_external_id() {
        let aliases = election_voter_authorization_aliases([(
            "election-uuid".to_string(),
            Some(String::new()),
        )]);
        assert_eq!(
            aliases,
            HashMap::from([("election-uuid".to_string(), "election-uuid".to_string()),])
        );
    }

    mod repeated_ciphertexts {
        use super::super::{area_ballots, counted_votes_by_channel, AreaBallots};
        use super::contest_area;
        use crate::services::join::merge_join_csv;
        use protocol_board::BallotCiphertext;
        use sequent_core::ballot::{ContestEncryptionPolicy, VotingStatusChannel};
        use sequent_core::types::participation::{ParticipationChannel, VotesByChannel};
        use std::io::Write;
        use tempfile::NamedTempFile;
        use voting_crypto::ballot::encrypt_payload;
        use voting_crypto::{Context as _, RistrettoCtx};

        const CONTEST_ID: &str = "contest";

        fn ciphertext(contest_id: &str) -> BallotCiphertext {
            let joint_key = RistrettoCtx::random_element();
            let (ciphertext, _) = encrypt_payload(7, &joint_key, &[1; 30]).expect("encrypts");
            BallotCiphertext::new(vec![contest_id.to_string()], ciphertext)
        }

        fn ballot(entries: &[&BallotCiphertext]) -> String {
            serde_json::json!({
                "version": 1,
                "issue_date": "2026-01-01",
                "contests": entries.iter().map(|entry| entry.encode()).collect::<Vec<_>>(),
                "config": "style",
                "ballot_style_hash": "style-hash",
            })
            .to_string()
        }

        fn online() -> ParticipationChannel {
            VotingStatusChannel::ONLINE.into()
        }

        fn kiosk() -> ParticipationChannel {
            VotingStatusChannel::KIOSK.into()
        }

        fn tallied(ballots: Vec<(String, u64, Option<ParticipationChannel>)>) -> AreaBallots {
            area_ballots(
                ballots,
                &ContestEncryptionPolicy::SINGLE_CONTEST,
                &contest_area("election", "area", CONTEST_ID, None),
            )
            .expect("reads the ballots")
        }

        #[test]
        fn a_ciphertext_cast_by_several_voters_enters_the_batch_once() {
            let original = ciphertext(CONTEST_ID);
            let other = ciphertext(CONTEST_ID);
            let ballots = vec![
                (ballot(&[&original]), 3, Some(online())),
                (ballot(&[&original, &ciphertext("x")]), 1, Some(kiosk())),
                (ballot(&[&other]), 2, Some(online())),
            ];

            // The first ballot keeps 1 of its 3, and the repeat adds nothing.
            assert_eq!(
                tallied(ballots),
                AreaBallots {
                    ballots: vec![(original, 1), (other, 2)],
                    repeated_by_channel: VotesByChannel::from([(online(), 2), (kiosk(), 1)]),
                }
            );
        }

        #[test]
        fn distinct_ciphertexts_keep_their_order_and_multiplicity() {
            let entries: Vec<_> = (0..3).map(|_| ciphertext(CONTEST_ID)).collect();
            let ballots = entries
                .iter()
                .zip([1, 4, 2])
                .map(|(entry, multiplicity)| (ballot(&[entry]), multiplicity, Some(online())))
                .collect();

            assert_eq!(
                tallied(ballots),
                AreaBallots {
                    ballots: entries.into_iter().zip([1, 4, 2]).collect(),
                    repeated_by_channel: VotesByChannel::new(),
                }
            );
        }

        /// Velvet refuses an area whose channel totals differ from its counted
        /// and auditable ballots, so a repeat must leave the totals too.
        #[test]
        fn a_repeated_ciphertext_leaves_the_channel_totals() {
            let original = ciphertext(CONTEST_ID);
            let mut ballots_file = NamedTempFile::new().expect("creates the ballots file");
            {
                let mut writer = csv::WriterBuilder::new()
                    .has_headers(false)
                    .from_writer(&mut ballots_file);
                for (voter, content) in [
                    ("voter-a", ballot(&[&original])),
                    ("voter-b", ballot(&[&original])),
                    ("voter-z", ballot(&[&ciphertext(CONTEST_ID)])),
                ] {
                    writer
                        .write_record([voter, content.as_str(), "ONLINE"])
                        .expect("writes a ballot");
                }
                writer.flush().expect("flushes the ballots");
            }
            let mut voters_file = NamedTempFile::new().expect("creates the voters file");
            write!(voters_file, "voter-a\nvoter-b\n").expect("writes the voters");
            voters_file.flush().expect("flushes the voters");

            let merge_result = merge_join_csv(
                &ballots_file.reopen().expect("reopens the ballots"),
                &voters_file.reopen().expect("reopens the voters"),
                0,
                0,
                1,
                Some(2),
                None,
            )
            .expect("joins");
            let area = tallied(merge_result.ballot_contents);
            let votes_by_channel = counted_votes_by_channel(
                merge_result.casted_ballots_by_channel,
                &area.repeated_by_channel,
            )
            .expect("counts the channels");

            let counted: u64 = area
                .ballots
                .iter()
                .map(|(_, multiplicity)| *multiplicity)
                .sum();
            assert_eq!(counted, 1);
            assert_eq!(merge_result.ballots_without_voter, 1);
            assert_eq!(votes_by_channel, VotesByChannel::from([(online(), 2)]));
        }

        #[test]
        fn a_channel_left_with_nothing_is_dropped() {
            let counted = counted_votes_by_channel(
                VotesByChannel::from([(online(), 3), (kiosk(), 1)]),
                &VotesByChannel::from([(kiosk(), 1)]),
            )
            .expect("counts the channels");

            assert_eq!(counted, VotesByChannel::from([(online(), 3)]));
        }

        #[test]
        fn repeats_beyond_the_cast_ballots_are_an_error() {
            assert!(counted_votes_by_channel(
                VotesByChannel::from([(online(), 1)]),
                &VotesByChannel::from([(online(), 2)]),
            )
            .is_err());
            assert!(counted_votes_by_channel(
                VotesByChannel::from([(online(), 1)]),
                &VotesByChannel::from([(kiosk(), 1)]),
            )
            .is_err());
        }
    }

    fn contest_area(
        election_id: &str,
        area_id: &str,
        contest_id: &str,
        annotations: Option<serde_json::Value>,
    ) -> TallySessionContest {
        TallySessionContest {
            id: format!("{election_id}-{area_id}-{contest_id}"),
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            area_id: area_id.into(),
            contest_id: Some(contest_id.into()),
            session_id: 1,
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations,
            tally_session_id: "session".into(),
            election_id: election_id.into(),
        }
    }

    fn census(voters: u64, seal: Option<&str>) -> Option<serde_json::Value> {
        let mut annotations = serde_json::json!({
            "casted_ballots": 0,
            "elegible_voters": voters,
            "ballots_without_voter": 0
        });
        if let Some(seal) = seal {
            annotations["ballot_box_seal_hash"] = seal.into();
        }
        Some(annotations)
    }

    fn published(styles: &[(&str, &str)]) -> Vec<(String, String)> {
        styles
            .iter()
            .map(|(election, area)| (election.to_string(), area.to_string()))
            .collect()
    }

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn an_electorate_counts_every_area_of_the_election_including_those_with_nothing_to_tally() {
        // `post` is published in north, south and an area whose contests are
        // all acclaimed, which therefore has no contest area in the session.
        // north has two contests, so two contest areas. `other` has its own
        // area; `acclaimed` is acclaimed everywhere.
        let styles = published(&[
            ("post", "north"),
            ("post", "south"),
            ("post", "acclaimed-area"),
            ("other", "west"),
            ("acclaimed", "east"),
        ]);
        let contests = vec![
            contest_area("post", "north", "c1", census(3, None)),
            contest_area("post", "north", "c2", census(3, None)),
            contest_area("post", "south", "c1", census(2, None)),
            contest_area("other", "west", "c3", census(1, None)),
        ];

        let counts = electorate_counts(
            &ids(&["post", "acclaimed", "missing"]),
            &styles,
            None,
            &contests,
        )
        .unwrap();

        assert_eq!(
            counts,
            vec![
                ElectorateCount {
                    election_id: "post".into(),
                    counted_areas: ids(&["acclaimed-area", "north", "south"]),
                    sealed_areas: vec![],
                    sealed_voters: 0,
                },
                ElectorateCount {
                    election_id: "acclaimed".into(),
                    counted_areas: ids(&["east"]),
                    sealed_areas: vec![],
                    sealed_voters: 0,
                },
                // An election with no published ballot style has no electorate.
                ElectorateCount {
                    election_id: "missing".into(),
                    counted_areas: vec![],
                    sealed_areas: vec![],
                    sealed_voters: 0,
                },
            ]
        );
    }

    #[test]
    fn a_sealed_area_keeps_the_census_its_seal_recorded() {
        let styles = published(&[
            ("post", "north"),
            ("post", "south"),
            ("post", "acclaimed-area"),
        ]);
        let contests = vec![
            contest_area("post", "north", "c1", census(3, Some("seal-n"))),
            contest_area("post", "north", "c2", census(3, Some("seal-n"))),
            contest_area("post", "south", "c1", census(2, Some("seal-s"))),
        ];

        let counts = electorate_counts(&ids(&["post"]), &styles, None, &contests).unwrap();

        // The seals' 3 + 2 voters, plus the unsealed area's voters counted
        // now, leaving out anyone already in a sealed area.
        assert_eq!(
            counts,
            vec![ElectorateCount {
                election_id: "post".into(),
                counted_areas: ids(&["acclaimed-area"]),
                sealed_areas: ids(&["north", "south"]),
                sealed_voters: 5,
            }]
        );
    }

    #[test]
    fn unreadable_contest_annotations_are_an_error() {
        let contests = vec![contest_area(
            "post",
            "north",
            "c1",
            Some(serde_json::json!({"elegible_voters": "many"})),
        )];
        assert!(electorate_counts(&ids(&["post"]), &[], None, &contests).is_err());
    }

    #[test]
    fn an_electorate_keeps_to_the_areas_a_country_initialization_chose() {
        // A country-by-country initialization session of `post` covers north
        // and the acclaimed area, not south.
        let styles = published(&[
            ("post", "north"),
            ("post", "south"),
            ("post", "acclaimed-area"),
        ]);
        let contests = vec![contest_area("post", "north", "c1", census(3, None))];
        let area_filter = ids(&["acclaimed-area", "north"]);

        let counts = electorate_counts(
            &ids(&["post"]),
            &styles,
            Some(area_filter.as_slice()),
            &contests,
        )
        .unwrap();

        assert_eq!(counts[0].counted_areas, ids(&["acclaimed-area", "north"]));
    }

    #[test]
    fn elections_are_counted_in_the_order_given_each_area_once() {
        let styles = published(&[
            ("post", "south"),
            ("other", "west"),
            ("post", "north"),
            ("post", "south"),
        ]);
        let contests = vec![
            contest_area("post", "north", "c1", census(3, None)),
            contest_area("other", "east", "c2", census(4, Some("seal-e"))),
        ];
        let post = ElectorateCount {
            election_id: "post".into(),
            counted_areas: ids(&["north", "south"]),
            sealed_areas: vec![],
            sealed_voters: 0,
        };
        let other = ElectorateCount {
            election_id: "other".into(),
            counted_areas: ids(&["west"]),
            sealed_areas: ids(&["east"]),
            sealed_voters: 4,
        };

        assert_eq!(
            electorate_counts(&ids(&["post", "other", "post"]), &styles, None, &contests).unwrap(),
            vec![post.clone(), other, post]
        );
    }

    #[test]
    fn an_electorate_only_reads_the_annotations_of_its_own_elections() {
        let unreadable = Some(serde_json::json!({"elegible_voters": "many"}));
        let contests = vec![
            contest_area("other", "west", "c1", unreadable.clone()),
            contest_area("post", "north", "c1", None),
        ];
        let counts = electorate_counts(&ids(&["post"]), &[], None, &contests).unwrap();
        assert_eq!(counts[0].counted_areas, ids(&["north"]));

        let contests = vec![contest_area("post", "north", "c1", unreadable)];
        let error = electorate_counts(&ids(&["post"]), &[], None, &contests).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the annotations of tally session contest post-north-c1"
        );
    }

    /// Looking every published area up in the session's areas one by one
    /// would compare 200 million ids.
    #[test]
    fn an_electorate_of_many_areas_keeps_to_the_chosen_ones() {
        const AREAS: usize = 20_000;
        let area = |index: usize| format!("area-{index:05}");
        let styles: Vec<_> = (0..AREAS)
            .map(|index| ("post".to_string(), area(index)))
            .collect();
        // Every area but the first.
        let area_filter: Vec<_> = (1..AREAS).map(area).collect();

        let counts = electorate_counts(&ids(&["post"]), &styles, Some(&area_filter), &[]).unwrap();

        assert_eq!(counts[0].counted_areas, area_filter);
    }

    fn session(annotations: Option<serde_json::Value>) -> TallySession {
        TallySession {
            id: "session".into(),
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations,
            election_ids: Some(vec!["acclaimed".into(), "other".into(), "post".into()]),
            area_ids: None,
            is_execution_completed: false,
            keys_ceremony_id: "keys".into(),
            execution_status: None,
            threshold: 2,
            configuration: None,
            tally_type: None,
            permission_label: None,
        }
    }

    #[test]
    fn the_recorded_electorates_are_read_back() {
        assert_eq!(recorded_election_electorates(&session(None)).unwrap(), None);
        assert_eq!(
            recorded_election_electorates(&session(Some(
                serde_json::json!({"executer_username": "admin"})
            )))
            .unwrap(),
            None
        );
        let electorates =
            ElectionElectorates::from([("acclaimed".to_string(), 4), ("post".to_string(), 7)]);
        assert_eq!(
            recorded_election_electorates(&session(Some(serde_json::json!({
                "executer_username": "admin",
                ELECTION_ELECTORATES_ANNOTATION: serde_json::to_string(&electorates).unwrap()
            }))))
            .unwrap(),
            Some(electorates)
        );
        for unreadable in [
            serde_json::json!({"post": 7}),
            serde_json::json!("{\"post\": \"many\"}"),
        ] {
            assert!(
                recorded_election_electorates(&session(Some(serde_json::json!({
                    ELECTION_ELECTORATES_ANNOTATION: unreadable
                }))))
                .is_err()
            );
        }
    }

    #[test]
    fn sealed_areas_add_up_as_their_seals_recorded_them() {
        // A voter in both north and south is in both seals' census. A seal
        // records how many voters its census had, not who they were, so the
        // two figures add up and that voter counts twice.
        let styles = published(&[("post", "north"), ("post", "south")]);
        let contests = vec![
            contest_area("post", "north", "c1", census(2, Some("seal-n"))),
            contest_area("post", "south", "c1", census(2, Some("seal-s"))),
        ];

        let counts = electorate_counts(&ids(&["post"]), &styles, None, &contests).unwrap();

        assert_eq!(counts[0].sealed_voters, 4);
        assert!(counts[0].counted_areas.is_empty());
    }

    fn at(time: &str) -> Option<DateTime<Local>> {
        Some(
            DateTime::parse_from_rfc3339(time)
                .unwrap()
                .with_timezone(&Local),
        )
    }

    fn style(area_id: &str, created_at: Option<DateTime<Local>>) -> BallotStyle {
        BallotStyle {
            id: format!("style-{area_id}"),
            tenant_id: "tenant".into(),
            election_id: "post".into(),
            area_id: Some(area_id.into()),
            created_at,
            last_updated_at: None,
            labels: None,
            annotations: None,
            ballot_eml: None,
            ballot_signature: None,
            status: None,
            election_event_id: "event".into(),
            deleted_at: None,
            ballot_publication_id: "publication".into(),
        }
    }

    #[test]
    fn the_areas_are_those_published_when_the_session_was_created() {
        // The session's area-contest links no longer include the acclaimed
        // area, whose link was removed after it was published: it is still
        // published, so it is still the election's.
        let mut session = session(None);
        session.created_at = at("2026-10-10T12:00:00Z");
        session.area_ids = Some(ids(&["north"]));
        let styles = vec![
            style("north", at("2026-10-01T09:00:00Z")),
            style("acclaimed-area", at("2026-10-01T09:00:00Z")),
            // Published after the session was created.
            style("later", at("2026-10-11T09:00:00Z")),
            // Without a time, as far as can be told it was there.
            style("untimed", None),
        ];

        assert_eq!(
            styles
                .into_iter()
                .filter_map(|style| published_for_session(style, &session))
                .collect::<Vec<_>>(),
            published(&[
                ("post", "north"),
                ("post", "acclaimed-area"),
                ("post", "untimed"),
            ])
        );
    }

    #[test]
    fn the_election_areas_recorded_at_creation_are_read_back() {
        // What the session's contest areas were made from, including an area
        // with nothing to tally, each area once.
        let areas = election_areas([
            ("post", "north"),
            ("post", "acclaimed-area"),
            ("post", "north"),
            ("other", "west"),
        ]);
        assert_eq!(
            areas,
            BTreeMap::from([
                ("other".to_string(), BTreeSet::from(["west".to_string()])),
                (
                    "post".to_string(),
                    BTreeSet::from(["acclaimed-area".to_string(), "north".to_string()])
                ),
            ])
        );

        assert_eq!(recorded_election_areas(&session(None)).unwrap(), None);
        let recorded = session(Some(serde_json::json!({
            "executer_username": "admin",
            ELECTION_AREAS_ANNOTATION: serde_json::to_string(&areas).unwrap(),
        })));
        assert_eq!(recorded_election_areas(&recorded).unwrap(), Some(areas));
        assert!(recorded_election_areas(&session(Some(serde_json::json!({
            ELECTION_AREAS_ANNOTATION: {"post": ["north"]}
        }))))
        .is_err());
    }

    #[test]
    fn a_recorded_map_naming_other_elections_is_refused() {
        // Recorded for elections the session does not have: inconsistent.
        let electorates = ElectionElectorates::from([("exported-post".to_string(), 7)]);
        let imported = session(Some(serde_json::json!({
            ELECTION_ELECTORATES_ANNOTATION: serde_json::to_string(&electorates).unwrap(),
        })));
        assert!(recorded_election_electorates(&imported).is_err());
        let areas = election_areas([("exported-post", "north")]);
        let imported = session(Some(serde_json::json!({
            ELECTION_AREAS_ANNOTATION: serde_json::to_string(&areas).unwrap(),
        })));
        assert!(recorded_election_areas(&imported).is_err());
    }

    #[tokio::test]
    async fn refused_areas_are_gathered_and_any_other_error_stops_the_extraction() {
        let refused = |area: &str| -> anyhow::Result<u32> {
            Err(
                anyhow::Error::new(SealedBallotsRefused(format!("{area} refused")))
                    .context("extracting an area"),
            )
        };

        let areas = [Ok(1), refused("area 2"), Ok(3), refused("area 4")];
        let error = gather_areas(areas.map(std::future::ready), 1)
            .await
            .unwrap_err();
        assert_eq!(
            SealedBallotsRefused::of(&error),
            Some(&SealedBallotsRefused(
                "area 2 refused; area 4 refused".into()
            ))
        );

        let areas = [
            refused("area 5"),
            Err(anyhow::anyhow!("the HSM does not answer")),
            Ok(6),
        ];
        let error = gather_areas(areas.map(std::future::ready), 1)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "the HSM does not answer");
        assert_eq!(SealedBallotsRefused::of(&error), None);
    }
}
