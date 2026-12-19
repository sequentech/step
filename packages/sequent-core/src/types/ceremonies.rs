// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
#![allow(non_camel_case_types)]

use borsh::{BorshDeserialize, BorshSerialize};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::default::Default;
use strum_macros::{Display, EnumIter, EnumString, VariantNames};

#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
)]
pub enum KeysCeremonyExecutionStatus {
    USER_CONFIGURATION, // user can configure the ceremony at this step
    #[default]
    STARTED, /* process starts but the config message hasn't
                         * been added to the board */
    IN_PROGRESS, /* config message has been added to the board and trustees
                  * are working */
    SUCCESS, // successful completion
    /// Terminal failure: the board serves another Configuration, carries
    /// content no joint public key can be taken from, or a trustee halted its
    /// session over it, which fails even a successful ceremony. A failed
    /// ceremony is never resumed; the administrator creates a new one, which
    /// gets a new board.
    FAILED,
    CANCELLED, // cancelation
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Log {
    pub created_date: String,
    pub log_text: String,
}

#[derive(
    Display, Serialize, Deserialize, Debug, PartialEq, Eq, Clone, EnumString,
)]
pub enum TrusteeStatus {
    WAITING,
    /// Posted its DKG dealing (`Shares`) on the board, which is also how a
    /// trustee accepts the board's Configuration.
    SHARES_POSTED,
    /// Posted its derivation of the joint public key (`PublicKey`).
    KEY_GENERATED,
    /// Downloaded its public custody request.
    CUSTODY_REQUEST_RETRIEVED,
    /// Uploaded a valid custody proof bound to this ceremony.
    CUSTODY_CONFIRMED,
    /// Halted its session over the board and reported it.
    HALTED,
}

/// Who holds a trustee's keys.
#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
    Default,
)]
pub enum TrusteeKeysCustody {
    /// The trustee's runner keeps its keys itself.
    #[default]
    SELF_HELD,
    /// The trustee's keys are kept sealed to the HSM.
    HSM_SEALED,
}

impl TrusteeKeysCustody {
    fn is_self_held(&self) -> bool {
        *self == TrusteeKeysCustody::SELF_HELD
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Trustee {
    pub name: String,
    pub status: TrusteeStatus,
    /// Ceremonies stored before keys could be sealed name none: their
    /// trustees hold their own keys. Left out when self-held, so those
    /// stored statuses keep their shape.
    #[serde(default, skip_serializing_if = "TrusteeKeysCustody::is_self_held")]
    pub keys_custody: TrusteeKeysCustody,
}

/// Why a keys ceremony ended in [`KeysCeremonyExecutionStatus::FAILED`].
///
/// None of them is repaired in place: the administrator starts a new ceremony.
/// The failure's detail carries the error as it was reported.
#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
)]
pub enum KeysCeremonyFailureReason {
    /// The board serves a Configuration other than the one recorded for this
    /// ceremony.
    BOARD_CONFIGURATION_MISMATCH,
    /// The board carries something the platform cannot use: e.g. braid refused
    /// what it read, or no joint public key can be taken from it.
    INVALID_BOARD_CONTENT,
    /// A trustee halted its session over the board and reported it; the
    /// detail names the trustee and carries braid's error.
    TRUSTEE_HALTED,
}

/// What ended a keys ceremony, kept so the failure survives the task that saw
/// it and can be shown to the administrator.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct KeysCeremonyFailure {
    pub reason: KeysCeremonyFailureReason,
    /// The error behind the reason, as it was reported.
    pub detail: String,
    pub failed_at: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct KeysCeremonyStatus {
    pub stop_date: Option<String>,
    /// The joint ElGamal public key `y`, as base64 of its canonical bytes.
    pub public_key: Option<String>,
    /// Hash of the `PublicKey` board message that carried `y`, hex encoded.
    /// Every tally of this key names it.
    pub public_key_hash: Option<String>,
    /// Set together with [`KeysCeremonyExecutionStatus::FAILED`].
    pub failure: Option<KeysCeremonyFailure>,
    pub logs: Vec<Log>,
    pub trustees: Vec<Trustee>,
}

/// The `keys_ceremony.settings` document.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct KeysCeremonySettings {
    /// Whether the ceremony needs the trustees' custody steps to complete.
    #[serde(default)]
    pub policy: CeremoniesPolicy,
}

#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum TallyExecutionStatus {
    #[default]
    STARTED,
    CONNECTED,
    IN_PROGRESS,
    AWAITING_INPUT,
    SUCCESS,
    /// Terminal failure: a tally board's parent serves another
    /// Configuration, a board carries content the platform cannot use, or a
    /// trustee halted its session over a board, which fails even a successful
    /// tally. A failed tally session is never resumed; the administrator
    /// creates a new one, which gets new boards.
    FAILED,
    CANCELLED,
}

/// Why a tally session execution was created, recorded on the
/// `tally_session_execution` row itself so that the reason survives the loss of
/// the celery message that would otherwise carry it.
///
/// The task reads the reason from the newest execution row, and a completed run
/// appends a fresh `NORMAL` row -- so finishing the work consumes the reason
/// without a separate clearing step, while a run that bails out early writes no
/// row at all and is therefore retried by the next `process_board` tick.
#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum TallyRunReason {
    /// Advance the tally with board messages that have not been processed yet.
    #[default]
    NORMAL,
    /// Re-run a completed session over the same board messages, producing a
    /// fresh results event.
    RECOUNT,
    /// Re-run after tie-break resolutions were submitted.
    TIE_BREAK_RERUN,
}

#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
)]
pub enum TallyTrusteeStatus {
    #[default]
    WAITING,
    CUSTODY_CONFIRMED,
    /// Halted its session over one of the tally's boards and reported it.
    HALTED,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct TallyTrustee {
    pub name: String,
    pub status: TallyTrusteeStatus,
}

#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
)]
pub enum TallyElectionStatus {
    #[default]
    WAITING,
    MIXING,
    DECRYPTING,
    SUCCESS,
    ERROR,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct TallyElection {
    pub election_id: String,
    pub status: TallyElectionStatus,
    pub progress: f64,
}

/// Why a tally session ended in [`TallyExecutionStatus::FAILED`].
///
/// None of them is repaired in place: the administrator creates a new tally
/// session. The failure's detail carries the error as it was reported.
#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
)]
pub enum TallyFailureReason {
    /// A tally board's parent serves a Configuration other than the one
    /// recorded for the keys ceremony.
    BOARD_CONFIGURATION_MISMATCH,
    /// A tally board carries something the platform cannot use: e.g. braid
    /// refused what it read, a `Ballots` message other than the board's own,
    /// or plaintexts the trustees do not agree on.
    INVALID_BOARD_CONTENT,
    /// A trustee halted its session over a tally board and reported it; the
    /// detail names the trustee and carries braid's error.
    TRUSTEE_HALTED,
    /// Stored cast votes sealed to the election event's HSM key can't be
    /// counted as stored: they don't open, don't match their hashes or their
    /// ballot box's seal, or are stored in plaintext. The detail names the
    /// areas and the ballots.
    SEALED_BALLOTS_REFUSED,
}

/// What ended a tally session, kept so the failure survives the task that saw
/// it and can be shown to the administrator.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct TallyFailure {
    pub reason: TallyFailureReason,
    /// The error behind the reason, as it was reported.
    pub detail: String,
    pub failed_at: String,
}

/// How far one tally board has got, as the platform last read it. A board's
/// phase only ever moves forward.
#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
)]
pub enum TallyBoardPhase {
    /// The board's `Ballots` message is not on the board yet.
    BALLOTS_PENDING,
    /// The `Ballots` message is on the board and no quorum member has mixed.
    BALLOTS_POSTED,
    /// A quorum member has posted a mix.
    MIXING,
    /// A quorum member has posted its partial decryptions.
    DECRYPTING,
    /// The quorum agrees on the plaintexts.
    DECRYPTED,
}

/// One tally board of a session: one contest area's weight batch.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct TallyBoardStatus {
    /// The board name on the board service.
    pub name: String,
    pub election_id: String,
    pub area_id: String,
    /// `None` when the board carries whole ballots rather than one contest.
    pub contest_id: Option<String>,
    pub batch: i64,
    pub phase: TallyBoardPhase,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct TallyCeremonyStatus {
    pub stop_date: Option<String>,
    pub logs: Vec<Log>,
    pub trustees: Vec<TallyTrustee>,
    /// The trustees selected in the stored Ballots messages, in mixing order.
    /// Older sessions acquire this display metadata when their boards are read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quorum: Option<Vec<String>>,
    pub elections_status: Vec<TallyElection>,
    /// The session's tally boards. `None` until the ballots have been
    /// extracted, `Some` and empty for a session with nothing to decrypt.
    #[serde(default)]
    pub boards: Option<Vec<TallyBoardStatus>>,
    /// Set together with [`TallyExecutionStatus::FAILED`].
    #[serde(default)]
    pub failure: Option<TallyFailure>,
}

#[derive(
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum TallyType {
    #[default]
    #[strum(serialize = "ELECTORAL_RESULTS")]
    ELECTORAL_RESULTS,
    #[strum(serialize = "INITIALIZATION_REPORT")]
    INITIALIZATION_REPORT,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct TallySessionDocuments {
    pub sqlite: Option<String>,
    pub xlsx: Option<String>,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    EnumIter,
    Default,
    JsonSchema,
)]
pub enum CeremoniesPolicy {
    #[default]
    #[strum(serialize = "manual-ceremonies")]
    #[serde(rename = "manual-ceremonies")]
    MANUAL_CEREMONIES,
    #[strum(serialize = "automated-ceremonies")]
    #[serde(rename = "automated-ceremonies")]
    AUTOMATED_CEREMONIES,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum AutomaticRecountPolicy {
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    ENABLED,
    #[default]
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    DISABLED,
}

#[derive(
    Debug,
    Display,
    EnumString,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    BorshSerialize,
    BorshDeserialize,
    JsonSchema,
)]
pub enum TallyOperation {
    #[strum(serialize = "process-ballots-all")]
    #[serde(rename = "process-ballots-all")]
    ProcessBallotsAll, /* Process ballots to calculate Candidate Results
                        * and participation
                        * statistics */
    #[strum(serialize = "aggregate-results")]
    #[serde(rename = "aggregate-results")]
    AggregateResults, /* Aggregate results that have been processed in
                       * every area */
    #[strum(serialize = "skip-candidate-results")]
    #[serde(rename = "skip-candidate-results")]
    SkipCandidateResults, /* Needs the ballots to calculate participation
                           * statistics but without the Candidate Results */
}

#[derive(Debug, Display)]
pub enum ScopeOperation {
    Area(TallyOperation),
    Contest(TallyOperation),
}

#[derive(
    Debug,
    Clone,
    Serialize,
    Deserialize,
    BorshSerialize,
    BorshDeserialize,
    JsonSchema,
    PartialEq,
    Eq,
)]
pub enum TieBreakingMethod {
    Random,
    ExternalProcedure,
}

#[derive(
    Debug,
    Clone,
    Serialize,
    Deserialize,
    BorshSerialize,
    BorshDeserialize,
    JsonSchema,
    PartialEq,
    Eq,
)]
pub struct TallySessionResolutionData {
    pub round_number: Option<u64>,
    pub tied_candidate_ids: Vec<String>,
    pub vote_count: u64,
    pub method_used: TieBreakingMethod,
    pub resolved_by_candidate_id: Option<String>,
}

#[derive(
    Debug, Clone, Serialize, Deserialize, PartialEq, Display, EnumString,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum TallySessionResolutionType {
    /// A tie the administrator settles: a full instant-runoff tie or a tie
    /// for the last seats of any count. Stored, and sent over GraphQL, as
    /// `irv_tie_break`, the name it had when only instant-runoff ties
    /// paused a tally: the database's `valid_resolution_type` constraint and
    /// the admin portal know it by that value.
    #[serde(rename = "irv_tie_break")]
    #[strum(serialize = "irv_tie_break")]
    TieBreak,
}

#[derive(
    Debug, Clone, Serialize, Deserialize, PartialEq, Display, EnumString,
)]
#[serde(rename_all = "lowercase")]
#[strum(serialize_all = "lowercase")]
pub enum TallySessionResolutionStatus {
    Pending,
    Resolved,
    /// Set aside: an earlier decision of the same contest changed (an
    /// earlier seat or round), or the tie the record waited for no longer
    /// comes up. Kept for the audit trail, never applied nor decided again;
    /// the tally asks for the seat or round anew.
    Superseded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TallySessionResolution {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub tally_session_id: String,
    pub contest_id: Option<String>,
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_updated_at: Option<chrono::DateTime<chrono::Utc>>,
    pub resolution_type: TallySessionResolutionType,
    pub status: TallySessionResolutionStatus,
    pub resolution_data: Option<TallySessionResolutionData>,
    pub resolved_by_user: Option<String>,
    pub resolved_at: Option<chrono::DateTime<chrono::Utc>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TallyResolution {
    pub contest_id: String,
    pub selected_candidate_id: String,
    /// The tie-break record (`tally_session_resolution.id`) the decision is
    /// for. A tie for several seats left to an external procedure has one
    /// record per seat, so revising any decision but the most recent one
    /// must name its record. Without it the decision goes to the contest's
    /// pending record, else to its most recent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution_id: Option<String>,
}

#[derive(
    Eq,
    PartialEq,
    Debug,
    EnumString,
    Display,
    // `election_config::validate` reads `VARIANTS` as the list of admissible values.
    VariantNames,
    Default,
    Serialize,
    Deserialize,
    BorshSerialize,
    BorshDeserialize,
    JsonSchema,
    Clone,
    Copy,
)]
// Stored as free text on the Hasura `contest.counting_algorithm` column, so
// parsing tolerates case that differs from the canonical form rather than
// silently falling through to the default.
#[strum(ascii_case_insensitive)]
pub enum CountingAlgType {
    #[strum(serialize = "plurality-at-large")]
    #[serde(rename = "plurality-at-large")]
    #[default]
    PluralityAtLarge,
    #[strum(serialize = "instant-runoff")]
    #[serde(rename = "instant-runoff")]
    InstantRunoff,
    #[strum(serialize = "borda-nauru")]
    #[serde(rename = "borda-nauru")]
    BordaNauru,
    #[strum(serialize = "borda")]
    #[serde(rename = "borda")]
    Borda,
    #[strum(serialize = "borda-mas-madrid")]
    #[serde(rename = "borda-mas-madrid")]
    BordaMasMadrid,
    #[strum(serialize = "pairwise-beta")]
    #[serde(rename = "pairwise-beta")]
    PairwiseBeta,
    #[strum(serialize = "desborda3")]
    #[serde(rename = "desborda3")]
    Desborda3,
    #[strum(serialize = "desborda2")]
    #[serde(rename = "desborda2")]
    Desborda2,
    #[strum(serialize = "desborda")]
    #[serde(rename = "desborda")]
    Desborda,
    #[strum(serialize = "cumulative")]
    #[serde(rename = "cumulative")]
    Cumulative,
}

impl CountingAlgType {
    /// Returns true if the counting algorithm is preferential (ranked-choice).
    pub fn is_preferential(&self) -> bool {
        matches!(
            self,
            CountingAlgType::InstantRunoff
                | CountingAlgType::Borda
                | CountingAlgType::BordaNauru
                | CountingAlgType::BordaMasMadrid
                | CountingAlgType::PairwiseBeta
                | CountingAlgType::Desborda
                | CountingAlgType::Desborda2
                | CountingAlgType::Desborda3
        )
    }

    /// Returns true if a voter may give multiple points to the same
    /// candidate, so per-candidate marks must be bounded by a checkbox
    /// budget instead of a single mark per ballot.
    pub fn is_cumulative(&self) -> bool {
        matches!(self, CountingAlgType::Cumulative)
    }

    pub fn get_default_tally_operation_for_contest(&self) -> TallyOperation {
        if self.is_preferential() {
            TallyOperation::ProcessBallotsAll
        } else {
            TallyOperation::AggregateResults
        }
    }

    pub fn get_default_tally_operation_for_area(&self) -> TallyOperation {
        if self.is_preferential() {
            TallyOperation::SkipCandidateResults
        } else {
            TallyOperation::ProcessBallotsAll
        }
    }
}

/// Logical ballot batch number, independent of bulletin board storage.
pub type BatchNumber = u64;
