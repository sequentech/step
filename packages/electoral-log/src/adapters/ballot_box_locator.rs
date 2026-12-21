// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The ballot locator's reads: the cast-vote records of an election, across its
//! event's ballot boards, as voters may see them. A status record is not a cast
//! vote, so it is never listed.

use super::ballot_box::canonical_uuid;
use super::postgres::PostgresStore;
use anyhow::{ensure, Context, Result};

/// A cast-vote record as the ballot locator shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedCastVote {
    /// The record's ID.
    pub id: i64,
    pub statement_timestamp: i64,
    pub statement_kind: String,
    pub ballot_id: String,
}

/// What the ballot locator may sort by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocatorOrder {
    Id,
    StatementTimestamp,
    StatementKind,
    BallotId,
}

/// Which way a sort goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocatorDirection {
    Ascending,
    Descending,
}

impl LocatorOrder {
    fn column(self) -> &'static str {
        match self {
            LocatorOrder::Id => "m.id",
            LocatorOrder::StatementTimestamp => "m.statement_timestamp",
            LocatorOrder::StatementKind => "m.statement_kind",
            LocatorOrder::BallotId => "m.ballot_id",
        }
    }
}

/// The cast-vote records of an event's ballot boards, of one election when given.
const CAST_VOTES: &str = "FROM ballot_box_board b \
     JOIN electoral_log_messages m ON m.board_name = b.board_name \
     WHERE b.election_event_id = $1::text::uuid AND m.ballot_content IS NOT NULL \
       AND ($2::text IS NULL OR m.election_id::uuid = $2::text::uuid)";

fn located(row: &tokio_postgres::Row) -> Result<LocatedCastVote> {
    Ok(LocatedCastVote {
        id: row.try_get(0)?,
        statement_timestamp: row.try_get(1)?,
        statement_kind: row.try_get(2)?,
        ballot_id: row.try_get::<_, Option<String>>(3)?.unwrap_or_default(),
    })
}

/// An election's ID in canonical form, or none for every election.
fn election_filter(election_id: Option<&str>) -> Result<Option<String>> {
    election_id
        .filter(|id| !id.is_empty())
        .map(canonical_uuid)
        .transpose()
}

impl PostgresStore {
    /// How many votes were cast in an event, or in one of its elections.
    pub async fn count_cast_votes(
        &self,
        election_event_id: &str,
        election_id: Option<&str>,
    ) -> Result<i64> {
        let event = canonical_uuid(election_event_id)?;
        let election = election_filter(election_id)?;
        Ok(self
            .client()
            .await?
            .query_one(
                &format!("SELECT count(*) {CAST_VOTES}"),
                &[&event, &election],
            )
            .await
            .context("Error counting the cast votes")?
            .try_get(0)?)
    }

    /// A page of an event's cast votes, or of one of its elections', in the given
    /// order, then by record ID.
    pub async fn cast_votes_page(
        &self,
        election_event_id: &str,
        election_id: Option<&str>,
        order: &[(LocatorOrder, LocatorDirection)],
        limit: i64,
        offset: i64,
    ) -> Result<Vec<LocatedCastVote>> {
        ensure!(limit >= 0 && offset >= 0, "A page has no negative bounds");
        let event = canonical_uuid(election_event_id)?;
        let election = election_filter(election_id)?;
        let mut keys: Vec<String> = order
            .iter()
            .map(|(field, direction)| {
                format!(
                    "{} {}",
                    field.column(),
                    match direction {
                        LocatorDirection::Ascending => "ASC",
                        LocatorDirection::Descending => "DESC",
                    }
                )
            })
            .collect();
        keys.push("m.id ASC".to_string());
        let rows = self
            .client()
            .await?
            .query(
                &format!(
                    "SELECT m.id, m.statement_timestamp, m.statement_kind, m.ballot_id \
                     {CAST_VOTES} ORDER BY {} LIMIT $3 OFFSET $4",
                    keys.join(", ")
                ),
                &[&event, &election, &limit, &offset],
            )
            .await
            .context("Error reading the cast votes")?;
        rows.iter().map(located).collect()
    }

    /// A voter's latest cast vote in an event, or in one of its elections, whose
    /// Ballot ID starts with `ballot_id_prefix`, a string of hex digits.
    pub async fn voter_cast_vote(
        &self,
        election_event_id: &str,
        election_id: Option<&str>,
        voter_id: &str,
        ballot_id_prefix: &str,
    ) -> Result<Option<LocatedCastVote>> {
        ensure!(
            ballot_id_prefix.chars().all(|c| c.is_ascii_hexdigit()),
            "A Ballot ID prefix is hex digits"
        );
        let event = canonical_uuid(election_event_id)?;
        let election = election_filter(election_id)?;
        let row = self
            .client()
            .await?
            .query_opt(
                &format!(
                    "SELECT m.id, m.statement_timestamp, m.statement_kind, m.ballot_id \
                     {CAST_VOTES} AND m.user_id = $3 AND m.ballot_id LIKE $4 \
                     ORDER BY m.id DESC LIMIT 1"
                ),
                &[
                    &event,
                    &election,
                    &voter_id,
                    &format!("{}%", ballot_id_prefix.to_ascii_lowercase()),
                ],
            )
            .await
            .context("Error looking for the voter's cast vote")?;
        row.as_ref().map(located).transpose()
    }
}
