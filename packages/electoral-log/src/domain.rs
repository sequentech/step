// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use strum_macros::{Display, EnumString};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ElectoralLogMessage {
    pub id: i64,
    pub created: i64,
    pub sender_pk: String,
    pub statement_timestamp: i64,
    pub statement_kind: String,
    pub message: Vec<u8>,
    pub version: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub election_id: Option<String>,
    pub area_id: Option<String>,
    pub ballot_id: Option<String>,
    /// The ballot a cast-vote record carries, or the status a ballot-status record
    /// gives it. Present only on those records, which commit to it in their leaf.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ballot: Option<BallotColumns>,
}

/// A ballot as its cast-vote record stores it, in columns of the record so that
/// SQL reads it, as the tally does. The record's signed statement carries the
/// ballot's hash; its leaf ([`crate::proofs::leaf_hash`]) covers these columns.
///
/// A ballot-status record has only `status`: the ballot's status from that record
/// on. A ballot's status is the one of its latest record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BallotColumns {
    pub format: Option<String>,
    pub content: Option<String>,
    /// The voter's signature of the ballot, when the voter signed it.
    pub voter_signature: Option<Vec<u8>>,
    pub voting_channel: Option<String>,
    /// `valid`, `pending` or `rejected`.
    pub status: String,
}

/// Delivery identity is independent of signed bytes: two identical events can
/// be distinct deliveries, while retrying a delivery must be idempotent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LogEntry {
    pub delivery_id: String,
    pub message: ElectoralLogMessage,
}

/// A record an append stored: its delivery was not on the board before.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredRecord {
    pub delivery_id: String,
    /// Key of the record in the database that stores it. Copying the log to another
    /// database, as an import does, changes it.
    pub id: i64,
    /// Identity of the board's log and the record's leaf in it, which a copy of the
    /// log keeps.
    pub log_uid: Uuid,
    pub leaf_index: i64,
}

#[derive(Debug, Clone, Copy, Display, EnumString, PartialEq, Eq, Ord, PartialOrd)]
#[strum(serialize_all = "snake_case")]
pub enum TextColumn {
    StatementKind,
    UserId,
    BallotId,
    Username,
    SenderPk,
    ElectionId,
    AreaId,
    Version,
    /// The signed statement's event type: `USER` or `SYSTEM`.
    EventType,
    /// The signed statement's log type: `INFO` or `ERROR`.
    LogType,
}

pub type ElectoralLogVarCharColumn = TextColumn;

#[derive(Display, Debug, Clone, Copy)]
pub enum SqlCompOperators {
    #[strum(to_string = "=")]
    Equal,
    #[strum(to_string = "!=")]
    NotEqual,
    #[strum(to_string = ">")]
    GreaterThan,
    #[strum(to_string = "<")]
    LessThan,
    #[strum(to_string = ">=")]
    GreaterThanOrEqual,
    #[strum(to_string = "<=")]
    LessThanOrEqual,
    #[strum(to_string = "LIKE")]
    Like,
}

pub type WhereClauseBTreeMap = BTreeMap<TextColumn, (SqlCompOperators, String)>;

#[derive(Debug, Clone, Copy, Display)]
#[strum(serialize_all = "snake_case")]
pub enum NumberColumn {
    Id,
    Created,
    StatementTimestamp,
}

#[derive(Debug, Clone, Copy, Display)]
pub enum NumberComparison {
    #[strum(to_string = "=")]
    Equal,
    #[strum(to_string = ">")]
    GreaterThan,
    #[strum(to_string = ">=")]
    GreaterThanOrEqual,
    #[strum(to_string = "<")]
    LessThan,
    #[strum(to_string = "<=")]
    LessThanOrEqual,
}

#[derive(Debug, Clone)]
pub enum Filter {
    Text(TextColumn, SqlCompOperators, String),
    Number(NumberColumn, NumberComparison, i64),
    /// Entries whose column is one of these values; none when empty.
    TextIn(TextColumn, Vec<String>),
    /// Entries of no election or of one of these elections.
    ElectionScope(Vec<String>),
    /// Entries whose stored message holds this text (UTF-8 bytes), such as
    /// the reference code a voter's error page shows. Sent as a parameter;
    /// callers bound it by length and charset.
    MessageContains(String),
}

#[derive(Debug, Clone, Copy, Display, EnumString, PartialEq, Eq)]
#[strum(serialize_all = "snake_case")]
pub enum OrderColumn {
    Id,
    Created,
    StatementTimestamp,
    StatementKind,
    Message,
    UserId,
    Username,
    BallotId,
    SenderPk,
    ElectionId,
    AreaId,
    Version,
}

#[derive(Debug, Clone, Copy, Display, EnumString)]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
pub enum SortDirection {
    Asc,
    Desc,
}

/// Preserve the existing election/area visibility policy, including general
/// entries whose election and area are both absent. Some(empty) restricts the
/// result to general entries; None means no additional visibility restriction.
#[derive(Debug, Clone)]
pub struct LogVisibility {
    pub election_id: Option<String>,
    pub area_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LogQuery {
    pub filters: Vec<Filter>,
    pub visibility: Option<LogVisibility>,
    pub only_with_user: bool,
    pub order: Vec<(OrderColumn, SortDirection)>,
    pub limit: i64,
    pub offset: i64,
}

impl Default for LogQuery {
    fn default() -> Self {
        Self {
            filters: vec![],
            visibility: None,
            only_with_user: false,
            order: vec![(OrderColumn::Id, SortDirection::Desc)],
            limit: 900,
            offset: 0,
        }
    }
}

impl LogQuery {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.limit >= 0, "Electoral-log limit must be nonnegative");
        ensure!(self.offset >= 0, "Electoral-log offset must be nonnegative");
        Ok(())
    }

    pub fn with_text_filters(mut self, filters: Option<WhereClauseBTreeMap>) -> Self {
        if let Some(filters) = filters {
            self.filters.extend(
                filters
                    .into_iter()
                    .map(|(column, (op, value))| Filter::Text(column, op, value)),
            );
        }
        self
    }
}
