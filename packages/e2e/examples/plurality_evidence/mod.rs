// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Only allowlisted diagnostics cross from the native runner to the report writer.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

// Number of *completed* steps. A replay never completes the full manifest.
pub const REPLAY: [(usize, &str); 5] = [
    (1, "imported"),
    (2, "ceremony"),
    (3, "open"),
    (4, "cast"),
    (8, "tally"),
];

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Check {
    SignIn,
    BallotStyle,
    Encrypt,
    CastRequest,
    Receipt,
    ReceiptElection,
    ReceiptEvent,
    ReceiptBallot,
    ReceiptContent,
    ReceiptSignature,
    ReceiptDuplicate,
    ReadStored,
    StoredRows,
    StoredId,
    StoredEvent,
    StoredElection,
    StoredStatus,
    Close,
    WaitSeal,
    StartTally,
    WaitTally,
    ReadResults,
    TallyExecutions,
    ContestRows,
    Electorate(u16),
    TotalBallots,
    ValidBallots,
    BlankBallots,
    InvalidBallots,
    CandidateRows,
    CandidateRoster,
    CandidateVotes(Candidate),
    WinnerPosition(Candidate),
    Checkpoint,
    TallyReport,
    SetupImport,
    SetupLinks,
    Stage,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Candidate {
    Alice,
    Bob,
    Carol,
}

impl Candidate {
    pub const ALL: [Self; 3] = [Self::Alice, Self::Bob, Self::Carol];
    pub fn name(self) -> &'static str {
        match self {
            Self::Alice => "Alice",
            Self::Bob => "Bob",
            Self::Carol => "Carol",
        }
    }
    pub fn count(self) -> u64 {
        match self {
            Self::Alice => 4,
            Self::Bob => 3,
            Self::Carol => 1,
        }
    }
    pub fn position(self) -> Option<u64> {
        match self {
            Self::Alice => Some(1),
            Self::Bob => Some(2),
            Self::Carol => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub enum Observed {
    Missing,
    Null,
    Boolean,
    Number,
    String,
    Array,
    Object,
    Count(u16),
    OverLimit,
    Mismatch,
    Duplicate,
    ZeroSignature,
    NonByte,
    Discarded,
    Failed,
    Cancelled,
    Timeout,
    HttpStatus(u16),
    RequestFailed,
    InvalidResponse,
    ReportSessionMissing,
    ReportEntryInvalidSize,
    ReportNotUtf8,
    ReportWrongTitle,
    ReportMissingCandidates,
    ReportWriteFailed,
    ReportScratchCleanupFailed,
    SealFailed,
    SealPending,
    CliFailed,
    CliRefused,
    MissingSessionId,
    InvalidSessionId,
    SessionPending,
    Unavailable,
}

impl Observed {
    pub fn kind(value: Option<&Value>) -> Self {
        match value {
            None => Self::Missing,
            Some(Value::Null) => Self::Null,
            Some(Value::Bool(_)) => Self::Boolean,
            Some(Value::Number(_)) => Self::Number,
            Some(Value::String(_)) => Self::String,
            Some(Value::Array(_)) => Self::Array,
            Some(Value::Object(_)) => Self::Object,
        }
    }
    pub fn count(n: u64) -> Self {
        if n <= 1000 {
            Self::Count(n as u16)
        } else {
            Self::OverLimit
        }
    }
}

impl fmt::Display for Observed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Count(n) if *n <= 1000 => return write!(f, "{n}"),
            Self::Count(_) | Self::OverLimit => "more than 1000",
            Self::HttpStatus(n) if (100..=599).contains(n) => return write!(f, "HTTP {n}"),
            Self::HttpStatus(_) => "invalid HTTP status",
            Self::Missing => "field missing",
            Self::Null => "JSON null",
            Self::Boolean => "JSON boolean",
            Self::Number => "JSON number of the wrong form",
            Self::String => "JSON string",
            Self::Array => "JSON array",
            Self::Object => "JSON object",
            Self::Mismatch => "present but did not match",
            Self::Duplicate => "duplicate",
            Self::ZeroSignature => "64 zero bytes (unsigned sentinel)",
            Self::NonByte => "array contains a value outside the byte range",
            Self::Discarded => "discarded",
            Self::Failed => "backend reported FAILED",
            Self::Cancelled => "backend reported CANCELLED",
            Self::Timeout => "timed out before success",
            Self::RequestFailed => "request failed before a usable response",
            Self::InvalidResponse => "response did not satisfy the test contract",
            Self::ReportSessionMissing => "synthetic document-download session is unavailable",
            Self::ReportEntryInvalidSize => {
                "report bytes are empty or exceed the fixture size limit"
            }
            Self::ReportNotUtf8 => "report is not UTF-8 HTML",
            Self::ReportWrongTitle => "report does not have the expected electoral results title",
            Self::ReportMissingCandidates => "report does not contain all three fixture candidates",
            Self::ReportWriteFailed => {
                "could not stage the report in the Explorer output directory"
            }
            Self::ReportScratchCleanupFailed => "report staged but private scratch cleanup failed",
            Self::SealFailed => "ballot box seal failed",
            Self::SealPending => "seal not published before deadline",
            Self::CliFailed => "Step CLI process failed",
            Self::CliRefused => "Step CLI reported an error",
            Self::MissingSessionId => "tally session ID missing",
            Self::InvalidSessionId => "invalid tally session ID",
            Self::SessionPending => "session still pending at deadline",
            Self::Unavailable => "step did not finish",
        };
        f.write_str(label)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    pub check: Check,
    pub actual: Observed,
    pub ballot: Option<u8>,
}

impl Failure {
    pub fn new(check: Check, actual: Observed) -> Self {
        Self {
            check,
            actual,
            ballot: None,
        }
    }
    pub fn detail(self) -> String {
        let (label, _) = self.check.describe();
        if let Some(n @ 1..=5) = self.ballot {
            format!("Ballot {n} of 5: {label}")
        } else {
            label
        }
    }
    pub fn expected(self) -> String {
        self.check.describe().1
    }
    pub fn actual_label(self) -> String {
        match (self.check, self.actual) {
            (Check::ReceiptSignature, count @ Observed::Count(_)) => {
                format!("{count} array entries")
            }
            _ => self.actual.to_string(),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (expected {}; observed {})",
            self.detail(),
            self.expected(),
            self.actual_label()
        )
    }
}
impl std::error::Error for Failure {}

impl Check {
    fn describe(self) -> (String, String) {
        let (label, expected) = match self {
            Self::SignIn => ("voter sign-in", "a usable voter session"),
            Self::BallotStyle => (
                "published ballot",
                "one published style for the test contest",
            ),
            Self::Encrypt => ("ballot encryption", "an encrypted ballot for this election"),
            Self::CastRequest => ("cast request", "the cast request succeeds"),
            Self::Receipt => ("receipt response", "a receipt object"),
            Self::ReceiptElection => ("receipt election", "the election used for the cast"),
            Self::ReceiptEvent => ("receipt event", "the event used for the cast"),
            Self::ReceiptBallot => (
                "receipt ballot identifier",
                "matches the submitted identifier",
            ),
            Self::ReceiptContent => ("receipt content", "matches the submitted encrypted ballot"),
            Self::ReceiptSignature => ("receipt signature", "64 bytes and not all zero"),
            Self::ReceiptDuplicate => ("receipt uniqueness", "a distinct receipt for each ballot"),
            Self::ReadStored => (
                "read back the recorded vote",
                "the voter can read their vote",
            ),
            Self::StoredRows => ("recorded vote rows", "1"),
            Self::StoredId => ("recorded vote reference", "matches the receipt"),
            Self::StoredEvent => ("recorded vote event", "the event used for the cast"),
            Self::StoredElection => ("recorded vote election", "the election used for the cast"),
            Self::StoredStatus => ("recorded vote status", "valid"),
            Self::Close => ("close online voting", "event and election report CLOSED"),
            Self::WaitSeal => ("wait for Council ballot box", "one published seal for the election and district"),
            Self::StartTally => ("start electoral tally", "a tally session is created"),
            Self::WaitTally => ("wait for electoral tally", "backend reports SUCCESS"),
            Self::ReadResults => (
                "read persisted tally results",
                "the completed tally has results for this contest",
            ),
            Self::TallyExecutions => ("persisted tally executions with results", "1"),
            Self::ContestRows => ("persisted contest rows", "1"),
            Self::Electorate(n) => return ("eligible voters".into(), n.min(1000).to_string()),
            Self::TotalBallots => ("total ballots", "5"),
            Self::ValidBallots => ("valid ballots", "5"),
            Self::BlankBallots => ("blank ballots", "0"),
            Self::InvalidBallots => ("invalid ballots", "0"),
            Self::CandidateRows => ("candidate result rows", "3"),
            Self::CandidateRoster => (
                "candidate roster",
                "one result each for Alice, Bob and Carol",
            ),
            Self::CandidateVotes(c) => {
                return (
                    format!("{}'s aggregate votes", c.name()),
                    c.count().to_string(),
                )
            }
            Self::WinnerPosition(c) => {
                return (
                    format!("{}'s winner position", c.name()),
                    c.position()
                        .map(|i| i.to_string())
                        .unwrap_or_else(|| "not elected".into()),
                )
            }
            Self::Checkpoint => (
                "independent tally checkpoint",
                "persisted turnout, totals and winner order agree",
            ),
            Self::SetupImport => (
                "portable setup import",
                "a new event with matching channel, candidates and contest rules is imported and staged",
            ),
            Self::SetupLinks => (
                "portable setup relationships",
                "the district and all candidates refer to the imported contest, with one ballot allowed per voter",
            ),
            Self::TallyReport => (
                "aggregate tally report",
                "a safe original report is available",
            ),
            Self::Stage => (
                "scenario operation",
                "the current step finishes successfully",
            ),
        };
        (label.into(), expected.into())
    }
}
