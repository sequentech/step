// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The ballot box receives a ballot at review: it runs the cast checks, stores
//! the ballot in the event's ballot box and signs that it has it. It answers
//! only once the ballot is stored, so the Ballot ID a voter sees is proof of
//! storage.

use crate::postgres::area::get_area_by_id;
use crate::postgres::ballot_style::get_published_ballot_eml;
use crate::postgres::election_event::get_election_event_by_id;
use crate::services::ballot_box_key::{get_ballot_box_signing_key, published_key};
use crate::services::database::get_hasura_pool;
use crate::services::electoral_log_board::get_event_store;
use crate::services::insert_cast_vote::{
    ballot_tracker_context, check_status, deserialize_and_check_ballot,
    deserialize_and_check_multi_ballot, vitrine_target, CastVitrine,
    CastVoteError, CastVoteIds, InsertCastVoteInput,
};
use crate::services::insert_cast_vote::{
    ballot_tracking, event_vrf_key, tracking_answer, TrackedBallot, VitrineTarget,
};
use chrono::{DateTime, TimeZone, Utc};
use dashmap::DashMap;
use deadpool_postgres::{Client as DbClient, Transaction};
use electoral_log::adapters::ballot_box_received::{
    ReceiveBallot, ReceiveOutcome, ReceivedBallot as StoredReceivedBallot, ReceivedSignature,
};
use once_cell::sync::Lazy;
use sequent_core::ballot::{
    AreaPresentation, BallotStyle, ContestEncryptionPolicy, ReceiptsPolicy, VotingStatusChannel,
};
use sequent_core::ballot_receipt::{
    sign_received_ballot, BallotTrackingV3, ReceivedBallot, ReceivedStatement,
};
use sequent_core::encrypt::hash_ballot_style;
use sequent_core::serialization::deserialize_with_path::{deserialize_str, deserialize_value};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use uuid::Uuid;
use voting_crypto::signing::SigningKey;

/// A ballot sent at review, with the `ballots` checkpoint the voter's device
/// fetched before it encrypted the ballot (head0), as the note's text.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ReceiveBallotInput {
    pub ballot_id: String,
    pub election_id: Uuid,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head0: Option<String>,
}

impl ReceiveBallotInput {
    /// The ballot, as the cast checks take it.
    pub fn ballot(&self) -> InsertCastVoteInput {
        InsertCastVoteInput {
            ballot_id: self.ballot_id.clone(),
            election_id: self.election_id,
            content: self.content.clone(),
        }
    }
}

/// The ballot box's receipt and the ballot's Tracking ID v3 with its proof,
/// which the device checks before it shows the ID. `tracking` is `None` when
/// the event's transparency is off or the ID couldn't be computed.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ReceiveBallotOutput {
    #[serde(flatten)]
    pub received: ReceivedBallot,
    pub tracking: Option<BallotTrackingV3>,
}

/// A received ballot, with the Vitrine entry that went into the event's `ballots` log
/// in the same transaction, for the caller to wait for its receipt. `None` when the
/// event's transparency is off.
pub type ReceiveBallotResult = (ReceiveBallotOutput, Option<CastVitrine>);

/// The authenticated owner may audit a received ballot, which permanently
/// prevents casting it. No signing key or user identity is input. Nothing is
/// published: the voter's device opens the audited ballot itself, from the
/// public part anyone can look up by its Tracking ID and the seed it kept.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct AuditBallotInput {
    pub election_id: Uuid,
    pub ballot_id: String,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AuditBallotStatus {
    Audited,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AuditBallotOutput {
    pub ballot_id: String,
    pub status: AuditBallotStatus,
}

/// What auditing a ballot did: the outcome, and the `audited` entry when the
/// event keeps a Vitrine `ballots` log.
pub type AuditBallotResult = (
    electoral_log::adapters::ballot_box_received::AuditOutcome,
    Option<CastVitrine>,
);

/// Resolves only the authenticated caller internally; an unknown or purged
/// mapping is indistinguishable from an unowned receipt.
#[instrument(skip_all)]
pub async fn audit_ballot_for_voter(
    store: &electoral_log::adapters::postgres::PostgresStore,
    hasura_transaction: &mut Transaction<'_>,
    tenant_id: &str,
    event: &sequent_core::types::hasura::core::ElectionEvent,
    area: &str,
    voter: &str,
    input: &AuditBallotInput,
) -> anyhow::Result<AuditBallotResult> {
    use electoral_log::adapters::ballot_box_received::AuditOutcome;
    use electoral_log::adapters::privacy::BallotIdentity;
    let mode = match crate::services::vote_privacy::identity_mode(event)? {
        sequent_core::types::vote_privacy::BallotIdentity::VoterId => BallotIdentity::VoterId,
        sequent_core::types::vote_privacy::BallotIdentity::Pseudonym => BallotIdentity::Pseudonym,
    };
    let identity = if mode == BallotIdentity::Pseudonym {
        let Some(identity) = store.voter_pseudonym(&event.id, voter).await? else {
            return Ok((AuditOutcome::NotFound, None));
        };
        identity
    } else {
        voter.to_owned()
    };
    let election = input.election_id.to_string();
    // With transparency on, a log that can't be read now fails the audit
    // (the voter retries): an audit without its `audited` entry would leave
    // the ballot's ID looking castable to monitors.
    let target = vitrine_target(
        hasura_transaction,
        CastVoteIds {
            election_event_id: &event.id,
            tenant_id,
            voter_id: voter,
            area_id: area,
        },
        event,
    )
    .await
    .map_err(|reason| anyhow::anyhow!("tracking-unavailable: {reason}"))?;
    let logged = matches!(
        target,
        crate::services::insert_cast_vote::VitrineTarget::Log { .. }
    );
    // The `audited` entry carries the ballot's stored Tracking ID v3; a ballot
    // received before v3 has none and is audited without an entry.
    let queue = if logged {
        store
            .received_ballot_for_owner(&event.id, &election, area, voter, &input.ballot_id, mode)
            .await?
            .and_then(|received| received.tracking)
            .and_then(|tracking| {
                target.queue(Utc::now().timestamp(), Some(tracking.tracking_id), None)
            })
    } else {
        None
    };
    crate::services::ballot_box::request_sequencer(&event.id).await?;
    let (outcome, entry) = store
        .audit_received_ballot_with_vitrine(
            &event.id,
            &election,
            area,
            &identity,
            &input.ballot_id,
            queue,
        )
        .await?;
    Ok((outcome, target.cast(entry)))
}

/// The format of the times the ballot box signs: `ReceivedStatement::received_at`
/// and `CastReceiptStatement::cast_at`.
const SIGNED_TIME_FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.3fZ";

pub fn format_signed_time(time: &DateTime<Utc>) -> String {
    time.format(SIGNED_TIME_FORMAT).to_string()
}

/// The election a ballot is received in, and the ballot's hash as the voter
/// sent it.
pub struct ReceivedBallotScope<'a> {
    pub tenant_id: &'a Uuid,
    pub election_event_id: &'a Uuid,
    pub election_id: &'a Uuid,
    pub ballot_hash: &'a str,
}

/// The hash of a ballot style never changes once it is published.
static BALLOT_STYLE_HASHES: Lazy<DashMap<Uuid, (String, BallotStyle)>> = Lazy::new(DashMap::new);

/// What a ballot says about the ballot style it was made with and about its
/// voter's key. Single and multi-contest ballots share these fields.
#[derive(Deserialize)]
struct BallotEnvelope {
    config: String,
    ballot_style_hash: String,
    voter_signing_pk: Option<String>,
    voter_ballot_signature: Option<String>,
}

/// Whether a ballot must have been received by the ballot box before it is
/// cast. Telephone voting has no voter device to check a receipt, so it keeps
/// casting directly.
pub fn must_be_received(policy: &ReceiptsPolicy, voting_channel: VotingStatusChannel) -> bool {
    match policy {
        ReceiptsPolicy::DISABLED => false,
        ReceiptsPolicy::SIGNED_BY_BALLOT_BOX => voting_channel != VotingStatusChannel::TELEPHONE,
    }
}

/// The full Tracking ID of a stored ballot, from its hash and the voter's key as the
/// stored ballot carries it. `None` when the stored ballot can't be read.
pub(crate) fn tracking_id_of_content(ballot_hash: &str, content: &str) -> Option<String> {
    let envelope: BallotEnvelope = deserialize_str(content).ok()?;
    sequent_core::ballot_receipt::tracking_id(ballot_hash, envelope.voter_signing_pk.as_deref())
        .ok()
}

fn voter_signature(envelope: &BallotEnvelope) -> Result<(String, String), CastVoteError> {
    match (
        envelope.voter_signing_pk.clone(),
        envelope.voter_ballot_signature.clone(),
    ) {
        (Some(public_key), Some(signature)) => Ok((public_key, signature)),
        _ => Err(CastVoteError::BallotVoterSignatureRequired),
    }
}

fn check_ballot_style_hash(
    envelope: &BallotEnvelope,
    published_hash: &str,
) -> Result<(), CastVoteError> {
    if envelope.ballot_style_hash == published_hash {
        Ok(())
    } else {
        Err(CastVoteError::BallotStyleMismatch(format!(
            "Ballot style {} has hash {published_hash}, the ballot says {}",
            envelope.config, envelope.ballot_style_hash
        )))
    }
}

fn hash_published_ballot_eml(ballot_eml: &str) -> Result<String, CastVoteError> {
    let ballot_style: BallotStyle = deserialize_str(ballot_eml)
        .map_err(|err| CastVoteError::CheckStatusInternalFailed(err.to_string()))?;
    hash_ballot_style(&ballot_style)
        .map_err(|err| CastVoteError::CheckStatusInternalFailed(err.to_string()))
}

/// The ballot must name the ballot style published for the voter's area and
/// election, and carry that style's hash.
#[instrument(skip_all)]
async fn check_ballot_style(
    hasura_transaction: &Transaction<'_>,
    scope: &ReceivedBallotScope<'_>,
    area_id: &Uuid,
    envelope: &BallotEnvelope,
) -> Result<BallotStyle, CastVoteError> {
    let unknown_style = || {
        CastVoteError::BallotStyleMismatch(format!(
            "Ballot style {} is not published for the voter",
            envelope.config
        ))
    };
    let ballot_style_id = parse_uuid_v4(&envelope.config).map_err(|_| unknown_style())?;
    let cached_hash = BALLOT_STYLE_HASHES
        .get(&ballot_style_id)
        .map(|hash| hash.value().clone());

    let published = get_published_ballot_eml(
        hasura_transaction,
        scope.tenant_id,
        scope.election_event_id,
        scope.election_id,
        area_id,
        &ballot_style_id,
        cached_hash.is_none(),
    )
    .await
    .map_err(|err| CastVoteError::CheckStatusInternalFailed(err.to_string()))?
    .ok_or_else(unknown_style)?;

    let (published_hash, style) = match (cached_hash, published) {
        (Some(cached), _) => cached,
        (None, Some(ballot_eml)) => {
            let hash = hash_published_ballot_eml(&ballot_eml)?;
            let style: BallotStyle = deserialize_str(&ballot_eml)
                .map_err(|err| CastVoteError::CheckStatusInternalFailed(err.to_string()))?;
            BALLOT_STYLE_HASHES.insert(ballot_style_id, (hash.clone(), style.clone()));
            (hash, style)
        }
        (None, None) => return Err(unknown_style()),
    };
    check_ballot_style_hash(envelope, &published_hash)?;
    Ok(style)
}

/// Shared by receive and cast, including casting without signed receipts.
#[instrument(skip_all)]
pub(crate) async fn check_published_ballot(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    area_id: &str,
    input: &InsertCastVoteInput,
    policy: ContestEncryptionPolicy,
) -> Result<(), CastVoteError> {
    let envelope: BallotEnvelope = deserialize_str(&input.content)
        .map_err(|error| CastVoteError::DeserializeBallotFailed(error.to_string()))?;
    let tenant = parse_uuid_field(tenant_id, "tenant_id")?;
    let event = parse_uuid_field(election_event_id, "election_event_id")?;
    let area = parse_uuid_field(area_id, "area_id")?;
    let scope = ReceivedBallotScope {
        tenant_id: &tenant,
        election_event_id: &event,
        election_id: &input.election_id,
        ballot_hash: &input.ballot_id,
    };
    let style = check_ballot_style(transaction, &scope, &area, &envelope).await?;
    let entries = match policy {
        ContestEncryptionPolicy::SINGLE_CONTEST => {
            let ballot: sequent_core::ballot::SignedHashableBallot =
                deserialize_str(&input.content)
                    .map_err(|error| CastVoteError::DeserializeBallotFailed(error.to_string()))?;
            ballot
                .deserialize_contests()
                .map_err(|error| CastVoteError::DeserializeContestsFailed(error.to_string()))?
        }
        ContestEncryptionPolicy::MULTIPLE_CONTESTS => {
            let ballot: sequent_core::multi_ballot::SignedHashableMultiBallot =
                deserialize_str(&input.content)
                    .map_err(|error| CastVoteError::DeserializeBallotFailed(error.to_string()))?;
            vec![ballot
                .deserialize_contests()
                .map_err(|error| CastVoteError::DeserializeContestsFailed(error.to_string()))?]
        }
    };
    sequent_core::encrypt::verify_ballot_ciphertexts(&entries, &style, policy)
        .map_err(|error| CastVoteError::PokValidationFailed(error.to_string()))
}

fn parse_uuid_field(value: &str, field: &str) -> Result<Uuid, CastVoteError> {
    parse_uuid_v4(value)
        .map_err(|e| CastVoteError::UuidParseFailed(e.to_string(), field.to_string()))
}

pub(crate) fn truncate_to_milliseconds(
    time: DateTime<Utc>,
) -> Result<DateTime<Utc>, CastVoteError> {
    Utc.timestamp_millis_opt(time.timestamp_millis())
        .single()
        .ok_or_else(|| CastVoteError::BallotSignFailed("Invalid received time".to_string()))
}

fn sign_received(
    signing_key: &SigningKey,
    scope: &ReceivedBallotScope<'_>,
    voter_signing_pk: &str,
    voter_ballot_signature: &str,
    received_at: &DateTime<Utc>,
) -> Result<ReceivedBallot, CastVoteError> {
    let key_id = published_key(signing_key)
        .map_err(|err| CastVoteError::BallotSignFailed(err.to_string()))?
        .key_id;
    sign_received_ballot(
        signing_key,
        ReceivedStatement {
            tenant_id: scope.tenant_id.to_string(),
            election_event_id: scope.election_event_id.to_string(),
            election_id: scope.election_id.to_string(),
            ballot_hash: scope.ballot_hash.to_string(),
            voter_signing_pk: voter_signing_pk.to_string(),
            voter_ballot_signature: voter_ballot_signature.to_string(),
            received_at: format_signed_time(received_at),
            key_id,
        },
    )
    .map_err(|err| CastVoteError::BallotSignFailed(err.to_string()))
}

/// The receipt the ballot box signed for a stored received ballot.
pub(crate) fn stored_receipt(tenant_id: &Uuid, stored: StoredReceivedBallot) -> ReceivedBallot {
    ReceivedBallot {
        statement: ReceivedStatement {
            tenant_id: tenant_id.to_string(),
            election_event_id: stored.election_event_id,
            election_id: stored.election_id,
            ballot_hash: stored.ballot_hash,
            voter_signing_pk: stored.voter_signing_pk,
            voter_ballot_signature: stored.voter_ballot_signature,
            received_at: format_signed_time(&stored.received_at),
            key_id: stored.key_id,
        },
        received_signature: stored.received_signature,
        ballot_id: stored.ballot_id,
    }
}

/// Unknown envelope fields are outside the voter's verified ballot signature.
/// Private evidence therefore stores only the typed signed envelope, preventing
/// client-added identity/network fields from being copied into public log bytes.
fn storage_ballot_content(
    content: &str,
    mode: sequent_core::types::vote_privacy::BallotIdentity,
    multi: bool,
) -> Result<String, CastVoteError> {
    if mode == sequent_core::types::vote_privacy::BallotIdentity::VoterId {
        return Ok(content.to_owned());
    }
    let sanitized = if multi {
        serde_json::from_str::<sequent_core::multi_ballot::SignedHashableMultiBallot>(content)
            .and_then(|ballot| serde_json::to_string(&ballot))
    } else {
        serde_json::from_str::<sequent_core::ballot::SignedHashableBallot>(content)
            .and_then(|ballot| serde_json::to_string(&ballot))
    };
    sanitized.map_err(|_| {
        CastVoteError::DeserializeBallotFailed("Invalid signed ballot envelope".into())
    })
}

#[instrument(skip_all)]
pub async fn try_receive_ballot(
    input: ReceiveBallotInput,
    tenant_id: &str,
    voter_id: &str,
    area_id: &str,
    voting_channel: VotingStatusChannel,
    auth_time: &Option<i64>,
) -> Result<ReceiveBallotResult, CastVoteError> {
    try_receive_ballot_with_network(
        input,
        tenant_id,
        voter_id,
        area_id,
        voting_channel,
        auth_time,
        None,
    )
    .await
}

#[instrument(skip_all)]
pub async fn try_receive_ballot_with_network(
    received_input: ReceiveBallotInput,
    tenant_id: &str,
    voter_id: &str,
    area_id: &str,
    voting_channel: VotingStatusChannel,
    auth_time: &Option<i64>,
    network: Option<(&str, Option<&str>, Option<&str>)>,
) -> Result<ReceiveBallotResult, CastVoteError> {
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|e| CastVoteError::GetDbClientFailed(e.to_string()))?;
    let input = received_input.ballot();
    let mut hasura_transaction = hasura_db_client
        .transaction()
        .await
        .map_err(|e| CastVoteError::GetTransactionFailed(e.to_string()))?;

    let area = get_area_by_id(&hasura_transaction, tenant_id, area_id)
        .await
        .map_err(|e| CastVoteError::GetAreaIdFailed(e.to_string()))?
        .ok_or(CastVoteError::AreaNotFound)?;
    let election_event =
        get_election_event_by_id(&hasura_transaction, tenant_id, &area.election_event_id)
            .await
            .map_err(|e| CastVoteError::ElectionEventNotFound(e.to_string()))?;
    let presentation = election_event
        .get_presentation()
        .map_err(|e| CastVoteError::ElectionEventNotFound(e.to_string()))?
        .unwrap_or_default();
    if !must_be_received(&presentation.receipts_policy(), voting_channel) {
        return Err(CastVoteError::CheckStatusFailed(
            "The ballot box does not receive ballots at review in this election event".to_string(),
        ));
    }

    let is_multi_contest =
        presentation.contest_encryption_policy == Some(ContestEncryptionPolicy::MULTIPLE_CONTESTS);
    let (ballot_tracker_policy, published_ballot_styles) = ballot_tracker_context(
        &hasura_transaction,
        Some(&presentation),
        tenant_id,
        &area.election_event_id,
        area_id,
        &input.election_id.to_string(),
    )
    .await?;
    if is_multi_contest {
        deserialize_and_check_multi_ballot(
            &input,
            voter_id,
            &ballot_tracker_policy,
            &published_ballot_styles,
        )?;
    } else {
        deserialize_and_check_ballot(
            &input,
            voter_id,
            &ballot_tracker_policy,
            &published_ballot_styles,
        )?;
    }
    let envelope: BallotEnvelope = deserialize_str(&input.content)
        .map_err(|e| CastVoteError::DeserializeBallotFailed(e.to_string()))?;
    let (voter_signing_pk, voter_ballot_signature) = voter_signature(&envelope)?;

    let election_id = input.election_id.to_string();
    let tenant_uuid = parse_uuid_field(tenant_id, "tenant_id")?;
    let election_event_uuid = parse_uuid_field(&election_event.id, "election_event_id")?;
    let area_uuid = parse_uuid_field(area_id, "area_id")?;
    let scope = ReceivedBallotScope {
        tenant_id: &tenant_uuid,
        election_event_id: &election_event_uuid,
        election_id: &input.election_id,
        ballot_hash: &input.ballot_id,
    };

    check_published_ballot(
        &hasura_transaction,
        tenant_id,
        &election_event.id,
        area_id,
        &input,
        presentation
            .contest_encryption_policy
            .clone()
            .unwrap_or_default(),
    )
    .await?;

    let area_presentation: AreaPresentation = match area.presentation {
        Some(presentation) => deserialize_value(presentation)
            .map_err(|e| CastVoteError::DeserializeAreaPresentationFailed(e.to_string()))?,
        None => AreaPresentation::default(),
    };
    check_status(
        tenant_id,
        &election_event.id,
        &election_id,
        &area_uuid,
        &hasura_transaction,
        &election_event,
        auth_time,
        voting_channel,
        area_presentation.is_early_voting(),
    )
    .await?;

    let signing_key = get_ballot_box_signing_key(&hasura_transaction, &election_event)
        .await
        .map_err(|e| CastVoteError::BallotSignFailed(e.to_string()))?
        .ok_or_else(|| {
            CastVoteError::BallotSignFailed(
                "The election event has no ballot box key; publish its ballots".to_string(),
            )
        })?;
    let target = vitrine_target(
        &mut hasura_transaction,
        CastVoteIds {
            election_event_id: &election_event.id,
            tenant_id,
            voter_id,
            area_id,
        },
        &election_event,
    )
    .await
    .map_err(CastVoteError::TrackingUnavailable)?;
    hasura_transaction
        .commit()
        .await
        .map_err(|e| CastVoteError::CommitFailed(e.to_string()))?;
    drop(hasura_db_client);
    // Read (or created and committed) on a connection of its own.
    let tracking_required = matches!(target, VitrineTarget::Log { .. });
    let vrf_key = if tracking_required {
        Some(event_vrf_key(&election_event).await)
    } else {
        None
    };

    let store = get_event_store(&election_event.id)
        .await
        .map_err(|e| CastVoteError::InsertFailed(format!("{e:#}")))?;
    crate::services::vote_privacy::require_signed_receipts(&election_event, Some(voting_channel))
        .map_err(|_| CastVoteError::CheckStatusFailed("Incompatible ballot privacy policy".into()))?;
    let storage_identity =
        crate::services::vote_privacy::ballot_identity(&election_event, voter_id)
            .await
            .map_err(|_| {
                CastVoteError::CheckStatusFailed("Voter privacy registration is not ready".into())
            })?;
    crate::services::electoral_log_board::get_event_databases()
        .await
        .map_err(|_| CastVoteError::InsertFailed("Ballot registration unavailable".into()))?
        .mark_ballot_activity(
            &election_event.id,
            electoral_log::adapters::events::ActivityMark::Throttled,
        )
        .await
        .map_err(|_| CastVoteError::InsertFailed("Ballot registration unavailable".into()))?;
    let stored_content = storage_ballot_content(
        &input.content,
        crate::services::vote_privacy::identity_mode(&election_event).map_err(|_| {
            CastVoteError::CheckStatusFailed("Invalid ballot privacy policy".into())
        })?,
        is_multi_contest,
    )?;
    let network = if presentation.ballot_identity
        == Some(sequent_core::types::vote_privacy::BallotIdentity::Pseudonym)
        && presentation.network_data_policy
            == Some(sequent_core::types::vote_privacy::NetworkDataPolicy::ForensicStore)
    {
        network.map(|(ip, country, user_agent)| {
            electoral_log::adapters::ballot_box_received::ReceivedNetwork {
                ip,
                country,
                user_agent,
            }
        })
    } else {
        None
    };
    let mut first_received_at = truncate_to_milliseconds(Utc::now())?;
    // Tracking ID v3: the ballot box commits to the ballot, its voter key and
    // head0, and proves the commitment with the event's VRF key. A retry
    // answers with the stored one. On an event that logs its ballots, a ballot
    // without one is not stored (`TrackingUnavailable`, and the voter retries),
    // and a stored one that has none gets this one.
    let tracked = match &vrf_key {
        Some(Err(reason)) => Err(reason.clone()),
        Some(Ok(vrf_key)) => {
            ballot_tracking(
                &target,
                Some(vrf_key),
                &TrackedBallot {
                    election_event_id: &election_event.id,
                    election_id: &election_id,
                    ballot_hash: &input.ballot_id,
                    voter_signing_pk: Some(&voter_signing_pk),
                },
                received_input.head0.as_deref(),
                first_received_at.timestamp(),
            )
            .await
        }
        None => Ok(None),
    };
    let (tracking, no_tracking) = match tracked {
        Ok(Some(tracked)) => {
            // The log's clock is ahead of the box's: the ballot is received at
            // head0's time, so that its entry's head is not from the future.
            if tracked.accepted_at > first_received_at.timestamp() {
                first_received_at = DateTime::<Utc>::from_timestamp(tracked.accepted_at, 0)
                    .ok_or_else(|| {
                        CastVoteError::InsertFailed("The head's time is out of range".into())
                    })?;
            }
            (Some(tracked.stored), None)
        }
        Ok(None) => (None, None),
        Err(reason) => (None, Some(reason)),
    };
    let outcome = store
        .receive_ballot_with_network(
            &ReceiveBallot {
                election_event_id: &election_event.id,
                election_id: &election_id,
                area_id,
                voter_id: &storage_identity,
                ballot_hash: &input.ballot_id,
                content: &stored_content,
                voter_signing_pk: &voter_signing_pk,
                voter_ballot_signature: &voter_ballot_signature,
                // The `received` entry is queued with the ballot, in one transaction. Its
                // `ballot_id` is the Tracking ID v3, with its proof.
                vitrine: tracking.as_ref().and_then(|tracking| {
                    target.queue(
                        first_received_at.timestamp(),
                        Some(tracking.tracking_id),
                        Some(tracking.proof.clone()),
                    )
                }),
                tracking,
                max_received: Some(
                    electoral_log::adapters::ballot_box_received::ReceivedLimit {
                        max: presentation.max_received_ballots(),
                        window_seconds: i64::from(presentation.max_received_window_seconds()),
                    },
                ),
                tracking_required,
            },
            first_received_at,
            network.as_ref(),
            |received_at| {
                let received = sign_received(
                    &signing_key,
                    &scope,
                    &voter_signing_pk,
                    &voter_ballot_signature,
                    &received_at,
                )
                .map_err(anyhow::Error::msg)?;
                Ok(ReceivedSignature {
                    ballot_id: received.ballot_id,
                    key_id: received.statement.key_id,
                    received_signature: received.received_signature,
                })
            },
        )
        .await
        .map_err(|error| match error.downcast::<CastVoteError>() {
            Ok(error) => error,
            Err(error) => CastVoteError::InsertFailed(format!("{error:#}")),
        })?;

    match outcome {
        ReceiveOutcome::Received(mut stored) | ReceiveOutcome::AlreadyReceived(mut stored) => {
            let entry = stored.vitrine.take();
            let tracking = stored.tracking.as_ref().map(tracking_answer);
            Ok((
                ReceiveBallotOutput {
                    received: stored_receipt(&tenant_uuid, stored),
                    tracking,
                },
                target.cast(entry),
            ))
        }
        ReceiveOutcome::NoFreeBallotId => Err(CastVoteError::InsertFailed(
            "No free Ballot ID for the received ballot".to_string(),
        )),
        ReceiveOutcome::TooManyReceived => Err(CastVoteError::TooManyReceived),
        ReceiveOutcome::TrackingUnavailable => Err(CastVoteError::TrackingUnavailable(
            no_tracking.unwrap_or_else(|| "no Tracking ID for the stored ballot".to_string()),
        )),
    }
}

#[cfg(test)]
#[path = "receive_ballot_tests.rs"]
mod tests;
