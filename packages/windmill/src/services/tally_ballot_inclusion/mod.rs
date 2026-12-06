// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Whether the ballot behind a voter's printed Ballot ID is among the inputs
//! a tally session actually counted.
//!
//! The printed Ballot ID is the ballot box's signed short receipt, not a
//! prefix of the ballot hash. It is resolved only when it names exactly one
//! received ballot of the event, whose receipt verifies against the event's
//! ballot box key and whose stored content hashes to the ballot hash the
//! receipt signs. Locating a ballot proves only that it was cast; here the
//! ballot's ciphertexts are looked for among the ciphertexts of each of the
//! session's stored, manager-signed `Ballots` messages: the inputs the
//! trustees mixed and decrypted.
//!
//! The answer is only a status and a reason: never the voter, the area, the
//! contest, the choices or any other ballot data.

pub mod decision;

use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::protocol_board::get_tally_boards_with_dkg;
use crate::postgres::tally_session::get_tally_session_by_id_if_exist;
use crate::postgres::tally_session_contest::get_tally_session_contests;
use crate::services::ballot_box_key::{get_ballot_box_signing_key, published_key};
use crate::services::ballot_box_reads::get_event_ballot_box;
use crate::services::cast_vote_seal::{sealing, Sealing};
use crate::services::ceremonies::tally_boards::area_ballot;
use crate::services::receive_ballot::format_signed_time;
use anyhow::{anyhow, Result};
use cryptography::context::RistrettoCtx;
use cryptography::cryptosystem::naoryung::Ciphertext;
use deadpool_postgres::Transaction;
use decision::{decide, BoardInputs, Inclusion, UnavailableReason};
use electoral_log::adapters::ballot_box_received::{ReceivedBallot, ReceivedStatus};
use protocol_board::{SignedBallots, SignedConfiguration};
use sequent_core::ballot::{
    BallotBoxKey, ContestEncryptionPolicy, HashableBallot, SignedHashableBallot,
};
use sequent_core::ballot_receipt::{
    normalize_ballot_id, verify_received_ballot, ReceivedBallot as SignedReceipt,
    ReceivedStatement,
};
use sequent_core::encrypt::{hash_ballot, hash_multi_ballot};
use sequent_core::multi_ballot::{HashableMultiBallot, SignedHashableMultiBallot};
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::types::ceremonies::TallyExecutionStatus;
use sequent_core::types::hasura::core::TallySessionContest;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tracing::instrument;

/// The answer: `included`, `absent` or `unavailable` with its reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BallotInclusion {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl From<Inclusion> for BallotInclusion {
    fn from(inclusion: Inclusion) -> Self {
        match inclusion {
            Inclusion::Included => BallotInclusion {
                status: "included".to_string(),
                reason: None,
            },
            Inclusion::Absent => BallotInclusion {
                status: "absent".to_string(),
                reason: None,
            },
            Inclusion::Unavailable(reason) => BallotInclusion {
                status: "unavailable".to_string(),
                reason: Some(reason.as_str().to_string()),
            },
        }
    }
}

fn unavailable(reason: UnavailableReason) -> Inclusion {
    Inclusion::Unavailable(reason)
}

/// Whether the receipt verifies against the event's ballot box key and its
/// Ballot ID follows from it.
fn authentic(tenant_id: &str, received: &ReceivedBallot, key: &BallotBoxKey) -> bool {
    let receipt = SignedReceipt {
        statement: ReceivedStatement {
            tenant_id: tenant_id.to_string(),
            election_event_id: received.election_event_id.clone(),
            election_id: received.election_id.clone(),
            ballot_hash: received.ballot_hash.clone(),
            voter_signing_pk: received.voter_signing_pk.clone(),
            voter_ballot_signature: received.voter_ballot_signature.clone(),
            received_at: format_signed_time(&received.received_at),
            key_id: received.key_id.clone(),
        },
        received_signature: received.received_signature.clone(),
        ballot_id: received.ballot_id.clone(),
    };
    verify_received_ballot(key, &receipt).is_ok()
}

/// Whether the stored content hashes to the ballot hash the receipt signs.
fn content_matches_hash(content: &str, ballot_hash: &str, policy: &ContestEncryptionPolicy) -> bool {
    let computed = match policy {
        ContestEncryptionPolicy::MULTIPLE_CONTESTS => {
            deserialize_str::<SignedHashableMultiBallot>(content)
                .ok()
                .and_then(|signed| HashableMultiBallot::try_from(&signed).ok())
                .and_then(|ballot| hash_multi_ballot(&ballot).ok())
        }
        ContestEncryptionPolicy::SINGLE_CONTEST => deserialize_str::<SignedHashableBallot>(content)
            .ok()
            .and_then(|signed| HashableBallot::try_from(&signed).ok())
            .and_then(|ballot| hash_ballot(&ballot).ok()),
    };
    computed.as_deref() == Some(ballot_hash)
}

/// The ciphertexts the ballot gives the session's boards: the contest areas
/// of its election and area, one shared ciphertext under multiple-contest
/// encryption and one per contest under single-contest encryption, the way
/// the tally extracts them.
fn ballot_ciphertexts(
    content: &str,
    received: &ReceivedBallot,
    policy: &ContestEncryptionPolicy,
    contests: &[TallySessionContest],
) -> Result<Vec<Ciphertext<RistrettoCtx, 1>>> {
    let mut seen = HashSet::new();
    let mut ciphertexts = Vec::new();
    for contest in contests.iter().filter(|contest| {
        contest.election_id == received.election_id && contest.area_id == received.area_id
    }) {
        let key = contest.contest_id.clone().unwrap_or_default();
        if !seen.insert(key) {
            continue;
        }
        let ciphertext = area_ballot(content, policy, contest)?.into_ciphertext();
        if !ciphertexts.contains(&ciphertext) {
            ciphertexts.push(ciphertext);
        }
    }
    Ok(ciphertexts)
}

/// Every board's inputs, as its stored `Ballots` message reads once checked
/// against its DKG board's `Configuration`; `None` for one that does not.
async fn session_inputs(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<BoardInputs<Ciphertext<RistrettoCtx, 1>>>> {
    let boards =
        get_tally_boards_with_dkg(hasura_transaction, tenant_id, election_event_id, tally_session_id)
            .await?;
    Ok(boards
        .iter()
        .map(|board| {
            SignedConfiguration::parse(&board.configuration_message)
                .and_then(|configuration| {
                    SignedBallots::parse(&board.ballots_message, &configuration)
                })
                .and_then(|ballots| ballots.ciphertexts())
                .ok()
        })
        .collect())
}

/// Whether `typed`'s ballot is among the inputs of tally session
/// `tally_session_id`. The caller has checked that it may read the session's
/// results.
#[instrument(skip_all, err)]
pub async fn check_inclusion(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    typed: &str,
) -> Result<BallotInclusion> {
    Ok(inclusion(hasura_transaction, tenant_id, election_event_id, tally_session_id, typed)
        .await?
        .into())
}

async fn inclusion(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    typed: &str,
) -> Result<Inclusion> {
    let Some(ballot_id) = normalize_ballot_id(typed) else {
        return Ok(unavailable(UnavailableReason::Unresolved));
    };
    let Some(session) = get_tally_session_by_id_if_exist(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?
    else {
        return Ok(unavailable(UnavailableReason::Unresolved));
    };

    // Resolve the Ballot ID: one received ballot of the event, of an
    // election this session counts, with an authentic receipt.
    let event = get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let Some(signing_key) = get_ballot_box_signing_key(hasura_transaction, &event).await? else {
        return Ok(unavailable(UnavailableReason::Unresolved));
    };
    let key = published_key(&signing_key)?;
    let Some(received) = get_event_ballot_box(hasura_transaction, tenant_id, election_event_id)
        .await?
        .store
        .received_ballot_in_event(election_event_id, &ballot_id)
        .await?
    else {
        return Ok(unavailable(UnavailableReason::Unresolved));
    };
    let in_scope = session
        .election_ids
        .as_deref()
        .unwrap_or_default()
        .contains(&received.election_id)
        && session
            .area_ids
            .as_deref()
            .map_or(true, |areas| areas.is_empty() || areas.contains(&received.area_id));
    if !in_scope || !authentic(tenant_id, &received, &key) {
        return Ok(unavailable(UnavailableReason::Unresolved));
    }
    if received.status != ReceivedStatus::Cast {
        return Ok(unavailable(UnavailableReason::NotCast));
    }
    if sealing(hasura_transaction, tenant_id, election_event_id).await? != Sealing::Legacy {
        return Ok(unavailable(UnavailableReason::Sealed));
    }

    // Only a finished run's inputs are final.
    let finished = session
        .execution_status
        .as_deref()
        .map(|status| status.parse::<TallyExecutionStatus>())
        .transpose()
        .map_err(|err| anyhow!("unreadable tally execution status: {err}"))?
        == Some(TallyExecutionStatus::SUCCESS);
    if !finished {
        return Ok(unavailable(UnavailableReason::Incomplete));
    }

    let policy = session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();
    if !content_matches_hash(&received.content, &received.ballot_hash, &policy) {
        return Ok(unavailable(UnavailableReason::Unresolved));
    }
    let contests =
        get_tally_session_contests(hasura_transaction, tenant_id, election_event_id, tally_session_id)
            .await?;
    let ballot = ballot_ciphertexts(&received.content, &received, &policy, &contests)?;
    let boards =
        session_inputs(hasura_transaction, tenant_id, election_event_id, tally_session_id).await?;
    Ok(decide(&ballot, &boards))
}
