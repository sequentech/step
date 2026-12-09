// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a ballot inclusion check trusts, and from where.
//!
//! - A receipt verifies against the public ballot box key retained for the
//!   event (`public_ballot_keys`) under the receipt's own key ID: the
//!   check never opens the ballot box signing key in the vault. A key
//!   retained from another event's signing scope (an event copied from an
//!   archive) is not this event's, so its receipts stay unresolved.
//! - A tally session's id is editable and an imported session gets a new
//!   one, so it is never taken to be the id the run signed. The session must
//!   have results the tally worker itself recorded for that exact id
//!   (`tally_results_provenance`), counting the ballot's election; and each
//!   board's inputs count only when the board is named for that session and
//!   batch and its `Ballots` message was signed for that board row.

use super::decision::UnavailableReason;
use crate::postgres::tally_provenance::RecordedTallyResults;
use electoral_log::adapters::transfer::PublicBallotVerificationKey;
use protocol_board::BoardName;
use sequent_core::ballot::BallotBoxKey;
use sequent_core::ballot_receipt::ballot_box_key;
use uuid::Uuid;
use voting_crypto::signing::VerificationKey;

/// The public ballot box key retained for `election_event_id` under
/// `key_id`, the key ID a receipt names. `None` when none is retained, or
/// when the retained keys under that ID disagree or do not derive it.
pub fn receipt_key(
    retained: &[PublicBallotVerificationKey],
    election_event_id: &str,
    key_id: &str,
) -> Option<BallotBoxKey> {
    let mut found: Option<BallotBoxKey> = None;
    for retained in retained {
        if retained.ballot_box_key_id != key_id {
            continue;
        }
        if retained.election_event_id != election_event_id {
            return None;
        }
        let public_key = VerificationKey::from_b64_string(&retained.ballot_box_public_key).ok()?;
        let key = ballot_box_key(&public_key).ok()?;
        if key.key_id != key_id {
            return None;
        }
        match &found {
            Some(previous) if *previous != key => return None,
            _ => found = Some(key),
        }
    }
    found
}

/// Whether the run of `election_id` in the session is proven by results
/// the tally worker recorded for the session's own id: none recorded (a
/// legacy or imported session) is no evidence; recorded results that do not
/// count the election are incomplete.
pub fn run_provenance(
    recorded: Option<&RecordedTallyResults>,
    election_id: &str,
) -> Result<(), UnavailableReason> {
    let Some(recorded) = recorded else {
        return Err(UnavailableReason::NoEvidence);
    };
    let Ok(election) = Uuid::parse_str(election_id) else {
        return Err(UnavailableReason::Unresolved);
    };
    let counted = recorded
        .election_ids
        .iter()
        .any(|id| Uuid::parse_str(id).ok() == Some(election));
    if counted {
        Ok(())
    } else {
        Err(UnavailableReason::Incomplete)
    }
}

/// A tally board as stored, with the board row its `Ballots` message says
/// it was signed for.
#[derive(Debug, Clone, Copy)]
pub struct StoredBoard<'a> {
    pub row_id: &'a Uuid,
    pub batch: i64,
    pub name: &'a str,
    pub signed_row_id: &'a Uuid,
}

/// Whether a stored board is the session's own board of its batch: named
/// for `session` and that batch, and its `Ballots` message signed for its
/// own row.
pub fn bound_to_session(session: &Uuid, board: StoredBoard<'_>) -> bool {
    let Ok(name) = BoardName::parse(board.name) else {
        return false;
    };
    name == BoardName::for_tally(session, board.batch) && board.signed_row_id == board.row_id
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use electoral_log::adapters::ballot_box_received::{ReceiptEvidence, ReceivedStatus};
    use sequent_core::ballot_receipt::{sign_received_ballot, ReceivedStatement};
    use voting_crypto::signing::SigningKey;

    const EVENT: &str = "8c2e4a61-3b5d-4f7a-9e1c-2d4b6a8f0c50";
    const OTHER_EVENT: &str = "1d3f5b72-4c6e-4a8b-8f2d-3e5c7b9a1d60";
    const TENANT: &str = "6f1c1b5e-8f0a-4d1e-9a51-0c3f6a2b7d10";
    const ELECTION: &str = "3d2a9c41-7b6e-4f10-8c5d-2e9f1a0b6c70";
    const OTHER_ELECTION: &str = "9e4b7d20-1c3a-4f5e-a6b8-5d0c2f7e9a40";
    const AREA: &str = "5a1f0e3d-2c4b-4a69-8d7e-6f5b4c3a2d10";

    fn retained(event: &str, signing: &SigningKey) -> PublicBallotVerificationKey {
        let public_key = VerificationKey::from_sk(signing).expect("a public key");
        let receipt = ballot_box_key(&public_key).expect("a receipt key");
        PublicBallotVerificationKey {
            election_event_id: event.to_string(),
            board_log_uid: Uuid::nil(),
            board_name: format!("synthetic-{event}"),
            ballot_box_key_id: receipt.key_id,
            system_public_key: receipt.public_key.clone(),
            ballot_box_public_key: receipt.public_key,
        }
    }

    /// A synthetic received ballot of EVENT signed by `signing`.
    fn received(signing: &SigningKey, key_id: &str) -> ReceiptEvidence {
        let received_at = Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap();
        // A voter key distinct from the ballot box key that signs the receipt.
        let voter = SigningKey::generate().expect("a voter key");
        let statement = ReceivedStatement {
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            election_id: ELECTION.to_string(),
            ballot_hash: "ab".repeat(32),
            voter_signing_pk: VerificationKey::from_sk(&voter)
                .and_then(|key| key.to_b64_string())
                .expect("a voter public key"),
            voter_ballot_signature: voter
                .sign(b"ballot")
                .and_then(|signature| signature.to_b64_string())
                .expect("a voter signature"),
            received_at: crate::services::receive_ballot::format_signed_time(&received_at),
            key_id: key_id.to_string(),
        };
        let receipt = sign_received_ballot(signing, statement.clone()).expect("a receipt");
        ReceiptEvidence {
            election_event_id: EVENT.to_string(),
            election_id: ELECTION.to_string(),
            area_id: AREA.to_string(),
            ballot_id: receipt.ballot_id,
            ballot_hash: statement.ballot_hash,
            content: String::new(),
            voter_signing_pk: statement.voter_signing_pk,
            voter_ballot_signature: statement.voter_ballot_signature,
            received_at,
            key_id: statement.key_id,
            received_signature: receipt.received_signature,
            status: ReceivedStatus::Cast,
        }
    }

    #[test]
    fn a_receipt_verifies_against_the_retained_public_key_of_its_key_id() {
        let signing = SigningKey::generate().expect("a key");
        let other = SigningKey::generate().expect("a key");
        let keys = [retained(EVENT, &other), retained(EVENT, &signing)];
        let key_id = keys[1].ballot_box_key_id.clone();
        let key = receipt_key(&keys, EVENT, &key_id).expect("the receipt's key");
        assert_eq!(key.key_id, key_id);
        let receipt = received(&signing, &key_id);
        assert!(super::super::authentic(TENANT, &receipt, &key));
        // Read as another tenant's, the statement does not verify.
        assert!(!super::super::authentic(OTHER_EVENT, &receipt, &key));
    }

    #[test]
    fn a_receipt_key_that_is_not_retained_is_not_found() {
        let signing = SigningKey::generate().expect("a key");
        let other = SigningKey::generate().expect("a key");
        let keys = [retained(EVENT, &other)];
        let key_id = retained(EVENT, &signing).ballot_box_key_id;
        assert_eq!(receipt_key(&keys, EVENT, &key_id), None);
        assert_eq!(receipt_key(&[], EVENT, &key_id), None);
    }

    #[test]
    fn a_receipt_key_retained_for_another_event_or_mislabelled_is_refused() {
        let signing = SigningKey::generate().expect("a key");
        let elsewhere = retained(OTHER_EVENT, &signing);
        let key_id = elsewhere.ballot_box_key_id.clone();
        assert_eq!(receipt_key(&[elsewhere], EVENT, &key_id), None);

        // A row labelled with the key ID of another public key.
        let other = SigningKey::generate().expect("a key");
        let mut mislabelled = retained(EVENT, &other);
        mislabelled.ballot_box_key_id = key_id.clone();
        assert_eq!(receipt_key(&[mislabelled.clone()], EVENT, &key_id), None);
        // Nor does a true row beside it make it agree.
        let keys = [retained(EVENT, &signing), mislabelled];
        assert_eq!(receipt_key(&keys, EVENT, &key_id), None);
    }

    #[test]
    fn a_receipt_signed_by_another_key_is_not_authentic() {
        let signing = SigningKey::generate().expect("a key");
        let forger = SigningKey::generate().expect("a key");
        let keys = [retained(EVENT, &signing)];
        let key_id = keys[0].ballot_box_key_id.clone();
        let key = receipt_key(&keys, EVENT, &key_id).expect("a key");
        let forged = received(&forger, &key.key_id);
        assert!(!super::super::authentic(TENANT, &forged, &key));
    }

    fn recorded(elections: &[&str]) -> RecordedTallyResults {
        RecordedTallyResults {
            results_event_id: OTHER_EVENT.to_string(),
            election_ids: elections.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn a_session_without_recorded_results_proves_nothing() {
        // An imported or legacy session: its local id names no run.
        assert_eq!(
            run_provenance(None, ELECTION),
            Err(UnavailableReason::NoEvidence)
        );
    }

    #[test]
    fn recorded_results_must_count_the_ballots_election() {
        let counted = recorded(&[ELECTION]);
        assert_eq!(run_provenance(Some(&counted), ELECTION), Ok(()));
        let upper = ELECTION.to_uppercase();
        let counted = recorded(&[upper.as_str()]);
        assert_eq!(run_provenance(Some(&counted), ELECTION), Ok(()));
        assert_eq!(
            run_provenance(Some(&recorded(&[OTHER_ELECTION])), ELECTION),
            Err(UnavailableReason::Incomplete)
        );
        assert_eq!(
            run_provenance(Some(&recorded(&[])), ELECTION),
            Err(UnavailableReason::Incomplete)
        );
        assert_eq!(
            run_provenance(Some(&recorded(&[ELECTION])), "not-a-uuid"),
            Err(UnavailableReason::Unresolved)
        );
    }

    #[test]
    fn only_the_sessions_own_board_signed_for_its_row_is_bound() {
        let session = Uuid::new_v4();
        let row = Uuid::new_v4();
        let name = BoardName::for_tally(&session, 3);
        let board = StoredBoard {
            row_id: &row,
            batch: 3,
            name: name.as_str(),
            signed_row_id: &row,
        };
        assert!(bound_to_session(&session, board));

        // Imported under a new local session id: the board names the old.
        assert!(!bound_to_session(&Uuid::new_v4(), board));
        // Another batch's board.
        let other_batch = StoredBoard { batch: 4, ..board };
        assert!(!bound_to_session(&session, other_batch));
        // A message signed for another board row.
        let elsewhere = Uuid::new_v4();
        let resigned = StoredBoard {
            signed_row_id: &elsewhere,
            ..board
        };
        assert!(!bound_to_session(&session, resigned));
        // A name that is no tally board name.
        let unnamed = StoredBoard {
            name: "not a board",
            ..board
        };
        assert!(!bound_to_session(&session, unnamed));
        let dkg = BoardName::for_dkg(&session);
        let dkg = StoredBoard {
            name: dkg.as_str(),
            ..board
        };
        assert!(!bound_to_session(&session, dkg));
    }
}
