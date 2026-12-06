// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Whether the ballot behind a voter's receipt is among the inputs a tally
//! session actually counted.
//!
//! The receipt carries two references, read strictly and resolved apart:
//! the printed short Ballot ID, the ballot box's signed short receipt, which
//! names at most one received ballot of the event; and the full ballot hash
//! the receipt signs, which must name exactly one received ballot of the
//! session's elections. Either way the receipt must verify against the
//! public ballot box key retained for the event under the receipt's key ID
//! (never the signing key), and the ballot must be cast in an election and
//! area of the session. Only the receipt, the ballot's content and status
//! are read: never who received it.
//!
//! Only a finished electoral results tally is checked: an initialization
//! report counts no cast ballot. A session's local id is never taken to be
//! the one its run signed: the tally worker must have recorded results for
//! that exact id counting the ballot's election, and a board's inputs count
//! only when it is named for the session and batch and its `Ballots`
//! message was signed for its own row (see [`provenance`]).
//!
//! Every contest area (election, contest, area) of the session the ballot
//! belongs to must count it, each from its own evidence, never another's:
//! - a contest area its run counted from a sealed ballot box answers from
//!   the stored, immutable seal whose hash the run recorded: the ballot is
//!   counted when the manifest counts its ballot hash. This holds for sealed
//!   cast votes as well, whose content only the HSM opens;
//! - when the ballot's content is readable (the event does not seal cast
//!   votes and the content hashes to the signed ballot hash), its
//!   ciphertext is looked for among the ciphertexts of the area's own
//!   batches' stored, manager-signed `Ballots` messages, the inputs the
//!   trustees mixed and decrypted; a sealed area's seal and boards must
//!   agree;
//! - absence is concluded only when every batch the run recorded posting
//!   for the area was read. A run that recorded no batches for an area
//!   (before its annotations existed) proves inclusion only.
//!
//! The answer is only a status and a reason: never the voter, the area, the
//! contest, the choices or any other ballot data.

pub mod decision;
pub mod provenance;
pub mod seal;

use crate::postgres::protocol_board::get_tally_boards_with_dkg;
use crate::postgres::tally_provenance::latest_session_results_event;
use crate::postgres::tally_session::get_tally_session_by_id_if_exist;
use crate::postgres::tally_session_contest::get_tally_session_contests;
use crate::services::ballot_box_reads::get_event_ballot_box;
use crate::services::cast_vote_seal::{sealing, Sealing};
use crate::services::ceremonies::tally_boards::area_ballot;
use crate::services::public_ballot_keys;
use crate::services::receive_ballot::format_signed_time;
use anyhow::{anyhow, Result};
use cryptography::context::RistrettoCtx;
use cryptography::cryptosystem::naoryung::Ciphertext;
use deadpool_postgres::Transaction;
use decision::{AreaEvidence, BallotReference, Inclusion, UnavailableReason};
use electoral_log::adapters::ballot_box_received::{ReceiptEvidence, ReceivedStatus};
use electoral_log::adapters::ballot_box_seal::{BallotBoxId, SealOutcome};
use electoral_log::adapters::postgres::PostgresStore;
use protocol_board::{SignedBallots, SignedConfiguration};
use provenance::{bound_to_session, receipt_key, run_provenance, StoredBoard};
use seal::{seal_evidence, BoxScope};
use sequent_core::ballot::{
    BallotBoxKey, ContestEncryptionPolicy, HashableBallot, SignedHashableBallot,
};
use sequent_core::ballot_receipt::{
    normalize_ballot_id, verify_received_ballot, ReceivedBallot as SignedReceipt, ReceivedStatement,
};
use sequent_core::encrypt::{hash_ballot, hash_multi_ballot};
use sequent_core::multi_ballot::{HashableMultiBallot, SignedHashableMultiBallot};
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::types::ceremonies::{TallyExecutionStatus, TallyType};
use sequent_core::types::hasura::core::{TallySessionContest, TallySessionContestAnnotations};
use sequent_core::types::keycloak::VOTE_WEIGHT_BATCHES;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use uuid::Uuid;

/// A ballot ciphertext, as the tally boards hold them.
type BoardCiphertext = Ciphertext<RistrettoCtx, 1>;

/// A board of the session: its batch and its inputs, `None` when they
/// cannot be read.
type SessionBoard = (i64, Option<Vec<BoardCiphertext>>);

/// A full ballot hash names one received ballot only if no other of the
/// session's elections has it: two are read to tell.
const BALLOT_HASH_MATCHES_READ: i64 = 2;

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

/// Whether the session is an electoral results tally. A session that names
/// no type predates the initialization report and is one; a type that does
/// not parse is not.
fn is_electoral(tally_type: Option<&str>) -> bool {
    match tally_type {
        None => true,
        Some(tally_type) => {
            TallyType::try_from(tally_type).ok() == Some(TallyType::ELECTORAL_RESULTS)
        }
    }
}

/// Whether the receipt verifies against the event's public ballot box key
/// and its Ballot ID follows from it.
fn authentic(tenant_id: &str, received: &ReceiptEvidence, key: &BallotBoxKey) -> bool {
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
fn content_matches_hash(
    content: &str,
    ballot_hash: &str,
    policy: &ContestEncryptionPolicy,
) -> bool {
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

/// The receipt evidence of the one received ballot `reference` names among
/// the session's elections, if it names exactly one.
async fn resolve(
    store: &PostgresStore,
    election_event_id: &str,
    election_ids: &[String],
    reference: &BallotReference,
) -> Result<Option<ReceiptEvidence>> {
    match reference {
        BallotReference::ShortId(ballot_id) => {
            store
                .receipt_evidence_in_event(election_event_id, ballot_id)
                .await
        }
        BallotReference::BallotHash(ballot_hash) => {
            let mut found = store
                .receipt_evidence_by_hash_in_event(
                    election_event_id,
                    election_ids,
                    ballot_hash,
                    BALLOT_HASH_MATCHES_READ,
                )
                .await?;
            Ok(match found.len() {
                1 => found.pop(),
                _ => None,
            })
        }
    }
}

/// Every board of the session by batch, with its inputs as its stored
/// `Ballots` message reads once checked against its DKG board's
/// `Configuration`, and only when the board is the session's own: named for
/// `session` and its batch, its message signed for its own row. `None` for
/// one that is not, which then never proves absence.
async fn session_boards(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    session: &Uuid,
) -> Result<Vec<SessionBoard>> {
    let boards = get_tally_boards_with_dkg(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &session.to_string(),
    )
    .await?;
    Ok(boards
        .iter()
        .map(|board| {
            let batch = i64::from(board.batch);
            let inputs = SignedConfiguration::parse(&board.configuration_message)
                .and_then(|configuration| {
                    SignedBallots::parse(&board.ballots_message, &configuration)
                })
                .ok()
                .filter(|ballots| {
                    let Ok(signed_row_id) = ballots.board_row_id() else {
                        return false;
                    };
                    let stored = StoredBoard {
                        row_id: &board.tally_board_id,
                        batch,
                        name: &board.tally_board,
                        signed_row_id: &signed_row_id,
                    };
                    bound_to_session(session, stored)
                })
                .and_then(|ballots| ballots.ciphertexts().ok());
            (batch, inputs)
        })
        .collect())
}

/// The manifest bytes of the contest area's stored ballot box seal, if it
/// sealed.
async fn stored_manifest(
    store: &PostgresStore,
    contest: &TallySessionContest,
) -> Result<Option<Vec<u8>>> {
    let ballot_box = BallotBoxId {
        election_event_id: &contest.election_event_id,
        election_id: &contest.election_id,
        area_id: &contest.area_id,
    };
    let seal = store.ballot_box_seal(ballot_box).await?;
    Ok(match seal.map(|seal| seal.outcome) {
        Some(SealOutcome::Sealed { manifest, .. }) => Some(manifest),
        _ => None,
    })
}

/// What the ballot gives one contest area and what the session's boards
/// hold.
struct AreaInputs<'a> {
    contest: &'a TallySessionContest,
    /// The ballot's ciphertext for the area (`None` inside when it gives the
    /// area none), or `None` when the ballot's content is sealed.
    ciphertext: Option<Option<BoardCiphertext>>,
    boards: &'a [SessionBoard],
}

/// One contest area's evidence about the ballot whose signed ballot hash is
/// `ballot_hash`.
async fn area_evidence(
    store: &PostgresStore,
    tenant_id: &str,
    area: AreaInputs<'_>,
    ballot_hash: &str,
) -> Result<AreaEvidence> {
    let contest = area.contest;
    let annotations: Option<TallySessionContestAnnotations> = match &contest.annotations {
        None => None,
        Some(value) => match serde_json::from_value(value.clone()) {
            Ok(annotations) => Some(annotations),
            Err(_) => return Ok(AreaEvidence::Incomplete),
        },
    };
    let base = i64::from(contest.session_id);
    let batches = base..base + i64::from(VOTE_WEIGHT_BATCHES);
    let own_boards: Vec<(i64, Option<&[BoardCiphertext]>)> = area
        .boards
        .iter()
        .filter(|(batch, _)| batches.contains(batch))
        .map(|(batch, inputs)| (*batch, inputs.as_deref()))
        .collect();
    let boards = match &area.ciphertext {
        None => AreaEvidence::Sealed,
        Some(ciphertext) => {
            let expected = annotations
                .as_ref()
                .map(|found| decision::posted_batches(base, found.weight_bit_mask));
            decision::board_evidence(ciphertext.as_ref(), expected.as_deref(), &own_boards)
        }
    };
    let Some(recorded) = annotations.and_then(|found| found.ballot_box_seal_hash) else {
        return Ok(boards);
    };
    let manifest = stored_manifest(store, contest).await?;
    let scope = BoxScope {
        tenant_id,
        election_event_id: &contest.election_event_id,
        election_id: &contest.election_id,
        area_id: &contest.area_id,
    };
    let seal = seal_evidence(&recorded, manifest.as_deref(), scope, ballot_hash);
    Ok(match area.ciphertext {
        None => seal,
        Some(_) => decision::combine(seal, boards),
    })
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
    let inclusion = inclusion(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
        typed,
    )
    .await?;
    Ok(inclusion.into())
}

async fn inclusion(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    typed: &str,
) -> Result<Inclusion> {
    let Some(reference) = decision::parse_reference(typed, normalize_ballot_id) else {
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
    if !is_electoral(session.tally_type.as_deref()) {
        return Ok(unavailable(UnavailableReason::NotElectoral));
    }

    let Ok(session_uuid) = Uuid::parse_str(tally_session_id) else {
        return Ok(unavailable(UnavailableReason::Unresolved));
    };

    // Resolve the reference: one received ballot of an election and area
    // this session counts, with a receipt the public ballot box key retained
    // for the event under the receipt's key ID verifies. The signing key is
    // never read.
    let election_ids = session.election_ids.clone().unwrap_or_default();
    let ballot_box = get_event_ballot_box(hasura_transaction, tenant_id, election_event_id).await?;
    let store = ballot_box.store;
    let received = resolve(&store, election_event_id, &election_ids, &reference).await?;
    let Some(received) = received else {
        return Ok(unavailable(UnavailableReason::Unresolved));
    };
    let retained =
        public_ballot_keys::list(hasura_transaction, tenant_id, election_event_id).await?;
    let Some(key) = receipt_key(&retained, election_event_id, &received.key_id) else {
        return Ok(unavailable(UnavailableReason::Unresolved));
    };
    let in_scope = election_ids.contains(&received.election_id)
        && session
            .area_ids
            .as_deref()
            .is_none_or(|areas| areas.is_empty() || areas.contains(&received.area_id));
    if !in_scope || !authentic(tenant_id, &received, &key) {
        return Ok(unavailable(UnavailableReason::Unresolved));
    }
    if received.status != ReceivedStatus::Cast {
        return Ok(unavailable(UnavailableReason::NotCast));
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

    // The session's local id is editable, and new for an imported session:
    // only results the tally worker recorded for this exact id, counting the
    // ballot's election, prove the run was this session's.
    let recorded = latest_session_results_event(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    if let Err(reason) = run_provenance(recorded.as_ref(), &received.election_id) {
        return Ok(unavailable(reason));
    }

    // The ballot's contest areas in this session, each answering for itself.
    let session_contests = get_tally_session_contests(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    let contests: Vec<&TallySessionContest> = session_contests
        .iter()
        .filter(|contest| {
            contest.election_id == received.election_id && contest.area_id == received.area_id
        })
        .collect();
    if contests.is_empty() {
        return Ok(unavailable(UnavailableReason::Unresolved));
    }

    // A sealed cast vote's content opens only through the HSM: its areas
    // answer from their seals alone. A plaintext one that does not hash to
    // its signed ballot hash is not the ballot the receipt names.
    let policy = session
        .configuration
        .clone()
        .unwrap_or_default()
        .get_contest_encryption_policy();
    let readable = match sealing(hasura_transaction, tenant_id, election_event_id).await? {
        Sealing::Legacy => {
            if !content_matches_hash(&received.content, &received.ballot_hash, &policy) {
                return Ok(unavailable(UnavailableReason::Inconsistent));
            }
            true
        }
        Sealing::Required(_) => false,
    };
    let boards = if readable {
        session_boards(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &session_uuid,
        )
        .await?
    } else {
        Vec::new()
    };

    let mut areas = Vec::with_capacity(contests.len());
    for contest in contests {
        let ciphertext = readable.then(|| {
            area_ballot(&received.content, &policy, contest)
                .ok()
                .map(|ballot| ballot.into_ciphertext())
        });
        let area = AreaInputs {
            contest,
            ciphertext,
            boards: &boards,
        };
        let evidence = area_evidence(&store, tenant_id, area, &received.ballot_hash).await?;
        areas.push(evidence);
    }
    Ok(decision::decide(&areas))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_electoral_results_tally_counts_cast_ballots() {
        assert!(is_electoral(None));
        assert!(is_electoral(Some("ELECTORAL_RESULTS")));
        assert!(!is_electoral(Some("INITIALIZATION_REPORT")));
        assert!(!is_electoral(Some("electoral_results")));
    }

    #[test]
    fn the_answer_carries_only_a_status_and_a_reason() {
        let reason = Inclusion::Unavailable(UnavailableReason::NotElectoral);
        let answer = serde_json::to_value(BallotInclusion::from(reason)).expect("an answer");
        assert_eq!(
            answer,
            serde_json::json!({"status": "unavailable", "reason": "not_electoral"})
        );
        let included = Inclusion::Included;
        let answer = serde_json::to_value(BallotInclusion::from(included)).expect("an answer");
        assert_eq!(answer, serde_json::json!({"status": "included"}));
    }
}
