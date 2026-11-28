// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the platform and a trustee tell each other out of band: which boards
//! are the trustee's and how they relate, and what the trustee reports about
//! one of them. harvest serves and takes these as JSON, and the trustee reads
//! and sends the same types.

use anyhow::{Context as _, Result};
use sequent_core::types::protocol_board::ProtocolBoardKind;
use serde::{Deserialize, Serialize};
use strum_macros::{Display, EnumString};

use crate::ids::BoardName;
use crate::sealed_keys::{
    ErrorBody, MemberAuthorization, SealedTrusteeKeys, TrusteeKeysErrorCode,
};

/// A board the trustee has work on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrusteeBoard {
    pub name: BoardName,
    pub kind: ProtocolBoardKind,
    /// The DKG board a tally board is the child of.
    pub parent: Option<BoardName>,
}

impl TrusteeBoard {
    /// The entry of board `name`, with its parent's name if it has one: a
    /// board with a parent is a tally board, one without is a DKG board.
    pub fn of(name: &str, parent: Option<&str>) -> Result<TrusteeBoard> {
        let name = BoardName::parse(name)?;
        let (kind, parent) =
            match parent {
                None => (ProtocolBoardKind::DKG, None),
                Some(parent) => (
                    ProtocolBoardKind::TALLY,
                    Some(BoardName::parse(parent).with_context(|| {
                        format!("the parent of board {name}")
                    })?),
                ),
            };
        Ok(TrusteeBoard { name, kind, parent })
    }
}

/// The answer to a trustee asking for its boards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrusteeBoardsResponse {
    pub boards: Vec<TrusteeBoard>,
}

/// One polling response for board discovery and explicitly requested work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrusteeEventUpdates {
    pub boards: Vec<TrusteeBoard>,
    #[serde(default)]
    pub actions: Vec<TrusteeAction>,
    /// The DKG boards whose keys this trustee has sealed to the HSM. Absent
    /// when the platform doesn't say, as older platforms answer; present,
    /// even empty, it is the whole list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_boards: Option<Vec<BoardName>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrusteeAction {
    pub id: String,
    #[serde(flatten)]
    pub action: TrusteeActionKind,
}

/// Extensible actions: an older runner skips future kinds and continues its boards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrusteeActionKind {
    CreateCustodyProof {
        request: crate::CustodyRequest,
    },
    /// Seal to the HSM the keys whose public halves `request` names. The
    /// result is [`TrusteeActionOutcome::Sealed`].
    SealTrusteeKeys {
        request: crate::CustodyRequest,
    },
    /// Have `file` opened with a member's authorization, and answer with the
    /// custody proof of `request`. A tally also holds the opened keys for
    /// `board`.
    OpenTrusteeKeys {
        request: crate::CustodyRequest,
        file: SealedTrusteeKeys,
        authorization: MemberAuthorization,
        /// The tally board the keys are opened for; none for a check.
        #[serde(default)]
        board: Option<BoardName>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrusteeActionOutcome {
    Ready {
        custody_proof_json: String,
    },
    /// The keys were sealed: the sealed file, as JSON text.
    Sealed {
        sealed_trustee_keys_json: String,
    },
    Failed {
        detail: String,
        /// What the member or an operator does about it. Results from
        /// runners that send no code read as `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<TrusteeActionFailure>,
    },
}

/// Why a trustee action failed, as the member or an operator acts on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrusteeActionFailure {
    /// The member's sign-in doesn't authorize the open: they sign in again.
    SignInAgain,
    /// The HSM service refused the file for this member or trustee.
    FileRefused,
    /// The file is not the one the keys were sealed in.
    FileDamaged,
    /// The runner doesn't hold the keys the action needs: they are sealed,
    /// or not the ones the board's Configuration lists.
    KeysNotHeld,
    /// The HSM service could not complete the action. The detail carries
    /// what it answered.
    HsmUnavailable,
    /// A failure a newer runner reports, which this copy doesn't know.
    #[serde(other)]
    Unknown,
}

/// The failure an action reports when the HSM service answered `status` with
/// `body`, or, with no `status`, when it could not be reached. A code this
/// copy knows decides by itself; an answer without one, or with a newer code,
/// is judged by its status, as the service's client contract judges a newer
/// code. The detail keeps the service's status, code and error, so an
/// operator can tell a final refusal from a busy device. Whatever the
/// failure, the open is not repeated: the member's token may already be
/// spent.
pub fn hsm_service_failure(
    status: Option<u16>,
    body: Option<&ErrorBody>,
) -> (TrusteeActionFailure, String) {
    let failure = match body.and_then(ErrorBody::known_code) {
        Some(TrusteeKeysErrorCode::Forbidden) => {
            TrusteeActionFailure::FileRefused
        }
        Some(TrusteeKeysErrorCode::BadRequest) => {
            TrusteeActionFailure::FileDamaged
        }
        Some(TrusteeKeysErrorCode::StepUp | TrusteeKeysErrorCode::Conflict) => {
            TrusteeActionFailure::SignInAgain
        }
        Some(
            TrusteeKeysErrorCode::Device
            | TrusteeKeysErrorCode::Audit
            | TrusteeKeysErrorCode::Startup
            | TrusteeKeysErrorCode::CallerUnknown
            | TrusteeKeysErrorCode::NotFound
            | TrusteeKeysErrorCode::DeviceError
            | TrusteeKeysErrorCode::Credentials,
        ) => TrusteeActionFailure::HsmUnavailable,
        None => match status {
            Some(400) => TrusteeActionFailure::FileDamaged,
            Some(401 | 409) => TrusteeActionFailure::SignInAgain,
            Some(403) => TrusteeActionFailure::FileRefused,
            _ => TrusteeActionFailure::HsmUnavailable,
        },
    };
    let detail = match (status, body) {
        (None, _) => "The HSM service could not be reached".to_string(),
        (Some(status), None) => format!("The HSM service answered {status}"),
        (Some(status), Some(body)) => match &body.code {
            Some(code) => format!(
                "The HSM service answered {status} ({code}): {}",
                body.error
            ),
            None => {
                format!("The HSM service answered {status}: {}", body.error)
            }
        },
    };
    (failure, detail)
}

/// Results only supply a proof; they never authorize or complete a ceremony.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrusteeActionResult {
    pub id: String,
    pub request: crate::CustodyRequest,
    #[serde(flatten)]
    pub outcome: TrusteeActionOutcome,
}

/// What a trustee reports about one of its boards.
#[derive(
    Display,
    EnumString,
    Serialize,
    Deserialize,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
)]
pub enum TrusteeReportKind {
    /// It halted its session over the board.
    HALTED,
}

/// A trustee's report about one of its boards. The trustee it is about is
/// the one that sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrusteeReport {
    pub board: BoardName,
    pub kind: TrusteeReportKind,
    /// braid's error, as the trustee logged it.
    pub detail: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sealed_keys::{TrusteeKeysErrorCode, TrusteeKeysPurpose};
    use serde_json::{json, Value};
    use strum::IntoEnumIterator;

    const DKG_NAME: &str = "dkg_d9792af071b849528aac94bc0fead5f7";
    const TALLY_NAME: &str = "tally_0f6a3b2c9d8e4f10a1b2c3d4e5f60718_3";

    fn board_name(name: &str) -> BoardName {
        BoardName::parse(name).unwrap()
    }

    fn refusal(name: &str, parent: Option<&str>) -> String {
        match TrusteeBoard::of(name, parent) {
            Ok(board) => panic!("expected an error, got {board:?}"),
            Err(err) => format!("{err:#}"),
        }
    }

    #[test]
    fn a_board_without_a_parent_is_listed_as_a_dkg_board() {
        assert_eq!(
            TrusteeBoard::of(DKG_NAME, None).unwrap(),
            TrusteeBoard {
                name: board_name(DKG_NAME),
                kind: ProtocolBoardKind::DKG,
                parent: None,
            }
        );
    }

    #[test]
    fn a_board_with_a_parent_is_listed_as_a_tally_board_of_it() {
        assert_eq!(
            TrusteeBoard::of(TALLY_NAME, Some(DKG_NAME)).unwrap(),
            TrusteeBoard {
                name: board_name(TALLY_NAME),
                kind: ProtocolBoardKind::TALLY,
                parent: Some(board_name(DKG_NAME)),
            }
        );
    }

    #[test]
    fn a_name_the_platform_does_not_mint_is_an_error() {
        let error = refusal("../dkg", None);
        assert!(error.contains("../dkg"), "{error}");

        let error = refusal(TALLY_NAME, Some("dkg board"));
        assert!(error.contains(TALLY_NAME), "{error}");
        assert!(error.contains("dkg board"), "{error}");
    }

    #[test]
    fn the_board_list_and_the_report_have_the_routes_json_shapes() {
        let boards = TrusteeBoardsResponse {
            boards: vec![
                TrusteeBoard::of(DKG_NAME, None).unwrap(),
                TrusteeBoard::of(TALLY_NAME, Some(DKG_NAME)).unwrap(),
            ],
        };
        let boards_json = json!({
            "boards": [
                { "name": DKG_NAME, "kind": "DKG", "parent": null },
                { "name": TALLY_NAME, "kind": "TALLY", "parent": DKG_NAME },
            ]
        });
        assert_eq!(serde_json::to_value(&boards).unwrap(), boards_json);
        assert_eq!(
            serde_json::from_value::<TrusteeBoardsResponse>(boards_json)
                .unwrap(),
            boards
        );

        let report = TrusteeReport {
            board: board_name(DKG_NAME),
            kind: TrusteeReportKind::HALTED,
            detail: "the board was rewritten".to_string(),
        };
        let report_json = json!({
            "board": DKG_NAME,
            "kind": "HALTED",
            "detail": "the board was rewritten",
        });
        assert_eq!(serde_json::to_value(&report).unwrap(), report_json);
        assert_eq!(
            serde_json::from_value::<TrusteeReport>(report_json).unwrap(),
            report
        );
    }

    #[test]
    fn a_report_about_a_name_the_platform_does_not_mint_is_not_read() {
        let report = json!({
            "board": "../dkg",
            "kind": "HALTED",
            "detail": "the board was rewritten",
        });
        assert!(serde_json::from_value::<TrusteeReport>(report).is_err());
    }

    #[test]
    fn updates_deliver_typed_actions_and_keep_boards_in_one_response() {
        let wire = json!({
            "boards": [{"name": DKG_NAME, "kind": "DKG", "parent": null}],
            "actions": [{"id": "action", "kind": "CREATE_CUSTODY_PROOF", "request": {
                "tenant_id": "tenant", "election_event_id": "event",
                "keys_ceremony_id": "ceremony", "tally_session_id": "tally",
                "trustee_name": "alice", "signing_public_key": "signing",
                "share_encryption_public_key": "encryption"
            }}]
        });
        let updates: TrusteeEventUpdates =
            serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(
            updates.boards[0],
            TrusteeBoard::of(DKG_NAME, None).unwrap()
        );
        assert!(matches!(
            updates.actions[0].action,
            TrusteeActionKind::CreateCustodyProof { .. }
        ));
        assert_eq!(serde_json::to_value(updates).unwrap(), wire);
    }

    #[test]
    fn unknown_actions_are_skipped_without_discarding_assigned_boards() {
        let updates: TrusteeEventUpdates = serde_json::from_value(json!({
            "boards": [{"name": DKG_NAME, "kind": "DKG", "parent": null}],
            "actions": [{"id": "future", "kind": "FUTURE_ACTION"}]
        }))
        .unwrap();
        assert_eq!(updates.boards.len(), 1);
        assert!(matches!(
            updates.actions[0].action,
            TrusteeActionKind::Unknown
        ));
    }

    #[test]
    fn action_results_keep_their_scoped_wire_shape_and_require_complete_outcomes(
    ) {
        let request = json!({
            "tenant_id": "tenant", "election_event_id": "event",
            "keys_ceremony_id": "ceremony", "tally_session_id": "tally",
            "trustee_name": "alice", "signing_public_key": "signing",
            "share_encryption_public_key": "encryption"
        });
        for outcome in [
            json!({"status": "READY", "custody_proof_json": "signed-proof"}),
            json!({"status": "FAILED", "detail": "keys unavailable"}),
        ] {
            let mut wire = json!({"id": "action", "request": request});
            wire.as_object_mut()
                .unwrap()
                .extend(outcome.as_object().unwrap().clone());
            let result: TrusteeActionResult =
                serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(result.id, "action");
            assert_eq!(
                result.request.tally_session_id.as_deref(),
                Some("tally")
            );
            match &result.outcome {
                TrusteeActionOutcome::Ready { custody_proof_json } => {
                    assert_eq!(custody_proof_json, "signed-proof")
                }
                TrusteeActionOutcome::Failed { detail, .. } => {
                    assert_eq!(detail, "keys unavailable")
                }
                TrusteeActionOutcome::Sealed { .. } => {
                    panic!("neither case is sealed")
                }
            }
            assert_eq!(serde_json::to_value(&result).unwrap(), wire);
            for field in [
                "id",
                "request",
                "status",
                if outcome["status"] == "READY" {
                    "custody_proof_json"
                } else {
                    "detail"
                },
            ] {
                let mut missing = wire.clone();
                missing.as_object_mut().unwrap().remove(field);
                assert!(
                    serde_json::from_value::<TrusteeActionResult>(missing)
                        .is_err(),
                    "accepted absent {field}"
                );
            }
            wire["status"] = json!("FUTURE_OUTCOME");
            assert!(
                serde_json::from_value::<TrusteeActionResult>(wire).is_err()
            );
        }
    }

    #[test]
    fn older_board_responses_default_to_no_actions_but_malformed_known_work_is_rejected(
    ) {
        let legacy = json!({"boards": [{"name": DKG_NAME, "kind": "DKG", "parent": null}]});
        let updates: TrusteeEventUpdates =
            serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(
            updates.boards,
            vec![TrusteeBoard::of(DKG_NAME, None).unwrap()]
        );
        assert!(updates.actions.is_empty());
        let mut malformed = legacy;
        malformed["actions"] =
            json!([{"id": "action", "kind": "CREATE_CUSTODY_PROOF"}]);
        assert!(
            serde_json::from_value::<TrusteeEventUpdates>(malformed).is_err()
        );
    }

    /// Not a real token: a recognisable text to look for in debug output.
    const TOKEN: &str = "MemberTokenValue6a1d";

    fn custody_request() -> Value {
        json!({
            "tenant_id": "tenant", "election_event_id": "event",
            "keys_ceremony_id": "ceremony", "tally_session_id": null,
            "trustee_name": "alice", "signing_public_key": "signing",
            "share_encryption_public_key": "encryption"
        })
    }

    fn sealed_file() -> Value {
        json!({
            "format": "sequent-trustee-keys-v1", "tenant_id": "tenant",
            "election_event_id": "event", "trustee": "alice",
            "keys_ceremony_id": "ceremony",
            "key_id": "trustee-keys/tenant/alice", "key_version": 1,
            "sealed_at": "2026-11-28T10:00:00Z",
            "sealed": "AAECAwQFBgcICQoLDA0ODw=="
        })
    }

    fn open_action(id: &str, purpose: Value, board: Value) -> Value {
        json!({
            "id": id,
            "kind": "OPEN_TRUSTEE_KEYS",
            "request": custody_request(),
            "file": sealed_file(),
            "authorization": {
                "token": TOKEN, "member": "member-1",
                "election_event_id": "event", "keys_ceremony_id": "ceremony",
                "purpose": purpose
            },
            "board": board
        })
    }

    fn read_action(wire: &Value) -> TrusteeActionKind {
        serde_json::from_value::<TrusteeAction>(wire.clone())
            .unwrap()
            .action
    }

    #[test]
    fn the_new_action_kinds_round_trip_with_their_wire_names() {
        let seal = json!({
            "id": "seal", "kind": "SEAL_TRUSTEE_KEYS",
            "request": custody_request()
        });
        let check = open_action("check", json!({"type": "check"}), Value::Null);
        let tally = open_action(
            "tally",
            json!({"type": "tally", "tally_session_id": "tally"}),
            json!(TALLY_NAME),
        );
        for wire in [&seal, &check, &tally] {
            let action: TrusteeAction =
                serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(&serde_json::to_value(&action).unwrap(), wire);
        }

        assert!(matches!(
            read_action(&seal),
            TrusteeActionKind::SealTrusteeKeys { .. }
        ));
        match read_action(&tally) {
            TrusteeActionKind::OpenTrusteeKeys {
                board,
                authorization,
                ..
            } => {
                assert_eq!(board, Some(board_name(TALLY_NAME)));
                assert_eq!(
                    authorization.purpose,
                    TrusteeKeysPurpose::Tally {
                        tally_session_id: "tally".to_string()
                    }
                );
            }
            other => panic!("expected an open, got {other:?}"),
        }
        // A check names no board, and may leave the field out.
        let mut without_board = check;
        without_board.as_object_mut().unwrap().remove("board");
        assert!(matches!(
            read_action(&without_board),
            TrusteeActionKind::OpenTrusteeKeys { board: None, .. }
        ));
    }

    /// An action of a kind this copy doesn't know is skipped, whatever it
    /// carries, and the known ones beside it still read.
    #[test]
    fn an_unrecognized_kind_parses_as_unknown_next_to_the_new_kinds() {
        let updates: TrusteeEventUpdates = serde_json::from_value(json!({
            "boards": [],
            "actions": [
                {"id": "future", "kind": "FUTURE_ACTION",
                    "request": custody_request()},
                {"id": "seal", "kind": "SEAL_TRUSTEE_KEYS",
                    "request": custody_request()}
            ]
        }))
        .unwrap();
        assert!(matches!(
            updates.actions[0].action,
            TrusteeActionKind::Unknown
        ));
        assert!(matches!(
            updates.actions[1].action,
            TrusteeActionKind::SealTrusteeKeys { .. }
        ));
    }

    #[test]
    fn an_open_action_shows_no_token_in_debug_output() {
        let action: TrusteeAction = serde_json::from_value(open_action(
            "check",
            json!({"type": "check"}),
            Value::Null,
        ))
        .unwrap();
        let debug = format!("{action:?}");
        assert!(!debug.contains(TOKEN), "{debug}");
        assert!(debug.contains("OpenTrusteeKeys"), "{debug}");
    }

    /// Results written before failures had codes, and their stored copies,
    /// read and write unchanged.
    #[test]
    fn a_failure_without_a_code_reads_and_writes_as_before() {
        let wire = json!({
            "id": "action", "request": custody_request(),
            "status": "FAILED", "detail": "keys unavailable"
        });
        let failed = TrusteeActionOutcome::Failed {
            detail: "keys unavailable".to_string(),
            code: None,
        };
        let result: TrusteeActionResult =
            serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(result.outcome, failed);
        assert_eq!(serde_json::to_value(&result).unwrap(), wire);

        let mut null_code = wire;
        null_code["code"] = Value::Null;
        let result: TrusteeActionResult =
            serde_json::from_value(null_code).unwrap();
        assert_eq!(result.outcome, failed);
    }

    /// A failure code a newer runner sends reads as `Unknown`, so the result
    /// is still taken.
    #[test]
    fn failure_codes_round_trip_and_a_newer_one_reads_as_unknown() {
        let wire = |code: &str| {
            json!({
                "id": "action", "request": custody_request(),
                "status": "FAILED", "detail": "keys unavailable",
                "code": code
            })
        };
        let outcome = |code| TrusteeActionOutcome::Failed {
            detail: "keys unavailable".to_string(),
            code: Some(code),
        };
        for (name, code) in [
            ("SIGN_IN_AGAIN", TrusteeActionFailure::SignInAgain),
            ("FILE_REFUSED", TrusteeActionFailure::FileRefused),
            ("FILE_DAMAGED", TrusteeActionFailure::FileDamaged),
            ("KEYS_NOT_HELD", TrusteeActionFailure::KeysNotHeld),
            ("HSM_UNAVAILABLE", TrusteeActionFailure::HsmUnavailable),
        ] {
            let result: TrusteeActionResult =
                serde_json::from_value(wire(name)).unwrap();
            assert_eq!(result.outcome, outcome(code), "{name}");
            assert_eq!(serde_json::to_value(&result).unwrap(), wire(name));
        }
        let result: TrusteeActionResult =
            serde_json::from_value(wire("A_NEWER_FAILURE")).unwrap();
        assert_eq!(result.outcome, outcome(TrusteeActionFailure::Unknown));
    }

    #[test]
    fn a_sealed_outcome_carries_the_sealed_file_as_json_text() {
        let file = sealed_file().to_string();
        let wire = json!({
            "id": "seal", "request": custody_request(),
            "status": "SEALED", "sealed_trustee_keys_json": file
        });
        let result: TrusteeActionResult =
            serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(
            result.outcome,
            TrusteeActionOutcome::Sealed {
                sealed_trustee_keys_json: file
            }
        );
        assert_eq!(serde_json::to_value(&result).unwrap(), wire);

        let mut missing = wire;
        missing
            .as_object_mut()
            .unwrap()
            .remove("sealed_trustee_keys_json");
        assert!(serde_json::from_value::<TrusteeActionResult>(missing).is_err());
    }

    #[test]
    fn updates_without_sealed_boards_read_as_none_and_write_without_them() {
        let legacy = json!({
            "boards": [{"name": DKG_NAME, "kind": "DKG", "parent": null}],
            "actions": []
        });
        let updates: TrusteeEventUpdates =
            serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(updates.sealed_boards, None);
        assert_eq!(serde_json::to_value(&updates).unwrap(), legacy);

        let mut sealed = legacy;
        sealed["sealed_boards"] = json!([DKG_NAME]);
        let updates: TrusteeEventUpdates =
            serde_json::from_value(sealed.clone()).unwrap();
        assert_eq!(updates.sealed_boards, Some(vec![board_name(DKG_NAME)]));
        assert_eq!(serde_json::to_value(&updates).unwrap(), sealed);

        sealed["sealed_boards"] = json!(["../dkg"]);
        assert!(serde_json::from_value::<TrusteeEventUpdates>(sealed).is_err());
    }

    /// An empty list is an answer: none of the trustee's boards are sealed.
    /// It reads as such and is written back.
    #[test]
    fn updates_with_an_empty_sealed_boards_list_read_and_write_it() {
        let wire = json!({
            "boards": [{"name": DKG_NAME, "kind": "DKG", "parent": null}],
            "actions": [],
            "sealed_boards": []
        });
        let updates: TrusteeEventUpdates =
            serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(updates.sealed_boards, Some(Vec::new()));
        assert_eq!(serde_json::to_value(&updates).unwrap(), wire);
    }

    const SERVICE_ERROR: &str = "the key service said so";

    fn error_body(code: Option<&str>) -> ErrorBody {
        ErrorBody {
            error: SERVICE_ERROR.to_string(),
            code: code.map(str::to_string),
        }
    }

    /// A code this copy knows decides by itself, whatever the status. The
    /// service's code, its status and its error stay in the detail, so an
    /// operator can tell a final refusal from a busy device.
    #[test]
    fn a_known_code_decides_the_failure_an_action_reports() {
        let cases = [
            (403, "forbidden", TrusteeActionFailure::FileRefused),
            (400, "bad_request", TrusteeActionFailure::FileDamaged),
            (401, "step_up", TrusteeActionFailure::SignInAgain),
            (409, "conflict", TrusteeActionFailure::SignInAgain),
            (503, "device", TrusteeActionFailure::HsmUnavailable),
            (503, "audit", TrusteeActionFailure::HsmUnavailable),
            (503, "startup", TrusteeActionFailure::HsmUnavailable),
            (503, "caller_unknown", TrusteeActionFailure::HsmUnavailable),
            (404, "not_found", TrusteeActionFailure::HsmUnavailable),
            (500, "device_error", TrusteeActionFailure::HsmUnavailable),
            (500, "credentials", TrusteeActionFailure::HsmUnavailable),
        ];
        // A code without a row here fails.
        assert_eq!(cases.len(), TrusteeKeysErrorCode::iter().count());
        for (status, code, failure) in cases {
            let body = error_body(Some(code));
            let (mapped, detail) =
                hsm_service_failure(Some(status), Some(&body));
            assert_eq!(mapped, failure, "{code}");
            let status_text = status.to_string();
            for kept in [code, status_text.as_str(), SERVICE_ERROR] {
                assert!(detail.contains(kept), "{code}: {detail}");
            }
        }
        // The code, not the status, decides.
        let (mapped, _) =
            hsm_service_failure(Some(403), Some(&error_body(Some("device"))));
        assert_eq!(mapped, TrusteeActionFailure::HsmUnavailable);
        let (mapped, _) = hsm_service_failure(
            Some(500),
            Some(&error_body(Some("forbidden"))),
        );
        assert_eq!(mapped, TrusteeActionFailure::FileRefused);
    }

    /// An answer without a code, or with a newer one, is judged by its HTTP
    /// status; no answer at all is the service being unavailable.
    #[test]
    fn an_answer_without_a_known_code_is_judged_by_its_status() {
        let statuses = [
            (400, TrusteeActionFailure::FileDamaged),
            (401, TrusteeActionFailure::SignInAgain),
            (403, TrusteeActionFailure::FileRefused),
            (409, TrusteeActionFailure::SignInAgain),
            (404, TrusteeActionFailure::HsmUnavailable),
            (500, TrusteeActionFailure::HsmUnavailable),
            (503, TrusteeActionFailure::HsmUnavailable),
        ];
        let without_code = error_body(None);
        let newer_code = error_body(Some("a_newer_code"));
        for (status, failure) in statuses {
            let status_text = status.to_string();
            for (body, kept) in [
                (None, vec![status_text.as_str()]),
                (
                    Some(&without_code),
                    vec![status_text.as_str(), SERVICE_ERROR],
                ),
                (
                    Some(&newer_code),
                    vec![status_text.as_str(), "a_newer_code", SERVICE_ERROR],
                ),
            ] {
                let (mapped, detail) = hsm_service_failure(Some(status), body);
                assert_eq!(mapped, failure, "{status} {body:?}");
                for kept in kept {
                    assert!(detail.contains(kept), "{status}: {detail}");
                }
            }
        }

        // No answer at all: the service could not be reached.
        for body in [None, Some(&newer_code)] {
            let (mapped, _) = hsm_service_failure(None, body);
            assert_eq!(mapped, TrusteeActionFailure::HsmUnavailable);
        }
    }
}
