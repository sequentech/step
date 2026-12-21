// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Changes of a ballot's status after it was accepted, for Datafix events. Their
//! ballots are accepted as pending; Datafix's answer makes them valid or rejected,
//! and disabling a voter rejects the voter's ballots. A rejected ballot no longer
//! counts toward the voter's votes, so the voter may vote again. A change is a
//! `BallotStatusChanged` record on the voter's ballot board: a ballot's status is
//! that of its latest record.

use super::ballot_box::{canonical_uuid, BallotStatus};
use super::ballot_box_reads::StoredBallot;
use super::ballot_box_seal::sealed_or;
use super::postgres::{append_in, PostgresStore};
use crate::domain::{BallotColumns, ElectoralLogMessage, LogEntry};
use crate::messages::message::{Message, SigningData};
use crate::messages::newtypes::{BallotStatusChange, EventIdString};
use crate::signer::SharedSigner;
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet};

/// Which of a voter's ballots in an election event are pending or valid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoterBallotState {
    /// At least one ballot waits for its outcome.
    pub has_pending: bool,
    /// At least one ballot is valid.
    pub has_valid: bool,
}

impl VoterBallotState {
    /// The voter has a ballot the tally will count or that is still resolving.
    pub fn has_active_vote(&self) -> bool {
        self.has_pending || self.has_valid
    }
}

/// A ballot whose outcome is pending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BallotToReview {
    pub election_event_id: String,
    /// The ballot's ID in the ballot box, as returned when it was accepted.
    pub id: String,
}

/// `BallotStatus::Pending`, written into queries so that they use the partial index
/// of pending ballots, whose condition must match the query's.
const PENDING: &str = "pending";

const PENDING_BALLOT: &str = "SELECT id::text, ballot_id, election_id::text, area_id::text, \
     voter_id, status, voting_channel, (extract(epoch FROM accepted_at) * 1000000)::bigint \
     FROM cast_vote_records \
     WHERE election_event_id = $1::text::uuid AND id = $2::text::uuid AND cast_status = 'pending' AND status = 'pending'";

/// The ballots of a voter on a board whose status is one of `$4`, with what a
/// status record names, for the voter's event `$1`.
const VOTER_BALLOTS: &str = "SELECT id::text, election_id::text, area_id::text, ballot_id, status \
     FROM cast_vote_records \
     WHERE election_event_id = $1::text::uuid AND board_name = $2 AND voter_id = $3 \
       AND status = ANY($4) ORDER BY seq";

/// Gives back a voter's votes in an election.
const RELEASE_VOTES: &str = "UPDATE ballot_box_voter SET votes = votes - $4, updated_at = now() \
     WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid AND voter_id = $3";

/// A ballot whose status a record changes.
struct Change {
    id: String,
    election_id: String,
    area_id: String,
    ballot_id: String,
}

fn change(row: &tokio_postgres::Row) -> Result<Change> {
    Ok(Change {
        id: row.try_get(0)?,
        election_id: row.try_get(1)?,
        area_id: row.try_get(2)?,
        ballot_id: row.try_get(3)?,
    })
}

/// The record that changes a ballot's status.
fn status_record(
    election_event_id: &str,
    voter_id: &str,
    ballot: &Change,
    next: BallotStatus,
    reason: &str,
    system: &SharedSigner,
) -> Result<LogEntry> {
    let status = match next {
        BallotStatus::Valid => BallotStatusChange::Valid,
        BallotStatus::Rejected => BallotStatusChange::Rejected,
        BallotStatus::Pending => bail!("A ballot does not become pending again"),
    };
    let sd = SigningData::with_signers(system.clone(), voter_id, system.clone());
    let message = Message::ballot_status_changed_message(
        EventIdString(election_event_id.to_string()),
        &ballot.election_id,
        &ballot.area_id,
        voter_id,
        &ballot.ballot_id,
        status,
        reason.to_string(),
        &sd,
    )?;
    let mut message: ElectoralLogMessage = (&message).try_into()?;
    message.ballot = Some(BallotColumns {
        format: None,
        content: None,
        voter_signature: None,
        voting_channel: None,
        status: next.to_string(),
    });
    Ok(LogEntry {
        delivery_id: format!(
            "ballot-status:{election_event_id}:{}:{}",
            ballot.id,
            uuid::Uuid::new_v4().hyphenated()
        ),
        message,
    })
}

fn stored_ballot(row: &tokio_postgres::Row) -> Result<StoredBallot> {
    let status: String = row.try_get(5)?;
    Ok(StoredBallot {
        id: row.try_get(0)?,
        ballot_id: row.try_get(1)?,
        election_id: row.try_get(2)?,
        area_id: row.try_get(3)?,
        voter_id: row.try_get(4)?,
        status: status
            .parse()
            .map_err(|_| anyhow!("Unknown ballot status {status:?}"))?,
        voting_channel: row.try_get(6)?,
        accepted_at: row.try_get(7)?,
    })
}

impl PostgresStore {
    /// A ballot of the event whose outcome is pending, by its ID; `None` when there
    /// is no such ballot or its outcome is known.
    pub async fn pending_ballot(
        &self,
        election_event_id: &str,
        id: &str,
    ) -> Result<Option<StoredBallot>> {
        let row = self
            .client()
            .await?
            .query_opt(PENDING_BALLOT, &[&election_event_id, &id])
            .await
            .context("Error reading a pending ballot")?;
        row.as_ref().map(stored_ballot).transpose()
    }

    /// Change a ballot's status from `expected` to `next`, appending a record of
    /// the change, signed with `system`, to the voter's ballot board. Returns false,
    /// and changes nothing, when the ballot does not have the expected status, for
    /// example because another run already changed it. A rejected ballot's status
    /// does not change any more, and gives the voter's vote back. Fails with
    /// `BallotBoxSealedError` when the ballot's box is sealed.
    #[allow(clippy::too_many_arguments)]
    pub async fn set_ballot_status(
        &self,
        election_event_id: &str,
        voter_id: &str,
        id: &str,
        expected: BallotStatus,
        next: BallotStatus,
        reason: &str,
        system: &SharedSigner,
    ) -> Result<bool> {
        ensure!(
            expected != BallotStatus::Rejected,
            "A rejected ballot's status does not change"
        );
        let event = canonical_uuid(election_event_id)?;
        let board = self.voter_ballot_board(&event, voter_id).await?;
        const READ: &str = "SELECT id::text, election_id::text, area_id::text, ballot_id, status \
             FROM cast_vote_records \
             WHERE election_event_id = $1::text::uuid AND board_name = $2 \
               AND voter_id = $3 AND id = $4::text::uuid";
        let mut client = self.client().await?;
        let Some(found) = client
            .query_opt(READ, &[&event, &board, &voter_id, &id])
            .await?
        else {
            return Ok(false);
        };
        let ballot = change(&found)?;
        let tx = client.transaction().await?;
        // The seal first, as votes take it, then the board.
        tx.execute(
            "SELECT ballot_box_seal_check($1::text::uuid, $2::text::uuid, $3::text::uuid)",
            &[&event, &ballot.election_id, &ballot.area_id],
        )
        .await
        .map_err(|error| sealed_or(error, "Error changing a ballot's status"))?;
        tx.execute(
            "SELECT 1 FROM electoral_log_boards WHERE board_name = $1 FOR UPDATE",
            &[&board],
        )
        .await?;
        let current: String = tx
            .query_opt(READ, &[&event, &board, &voter_id, &id])
            .await?
            .context("A ballot left its board")?
            .try_get(4)?;
        if current != expected.to_string() {
            return Ok(false);
        }
        let record = status_record(&event, voter_id, &ballot, next, reason, system)?;
        append_in(&tx, &board, &[record]).await?;
        if next == BallotStatus::Rejected {
            tx.execute(
                RELEASE_VOTES,
                &[&event, &ballot.election_id, &voter_id, &1i32],
            )
            .await?;
        }
        tx.commit()
            .await
            .context("Error changing a ballot's status")?;
        Ok(true)
    }

    /// Reject a voter's pending and valid ballots in an event, appending a record
    /// of each rejection, signed with `system`, to the voter's ballot board. Returns
    /// how many it rejected. Fails with `BallotBoxSealedError`, rejecting none, when
    /// one of them is in a sealed box.
    pub async fn reject_voter_ballots(
        &self,
        election_event_id: &str,
        voter_id: &str,
        reason: &str,
        system: &SharedSigner,
    ) -> Result<i64> {
        let event = canonical_uuid(election_event_id)?;
        if !self.has_ballot_box(&event).await? {
            return Ok(0);
        }
        let board = self.voter_ballot_board(&event, voter_id).await?;
        let active = vec![
            BallotStatus::Pending.to_string(),
            BallotStatus::Valid.to_string(),
        ];
        let mut client = self.client().await?;
        let boxes: BTreeSet<(String, String)> = client
            .query(VOTER_BALLOTS, &[&event, &board, &voter_id, &active])
            .await
            .context("Error reading the voter's ballots")?
            .iter()
            .map(change)
            .map(|ballot| ballot.map(|ballot| (ballot.election_id, ballot.area_id)))
            .collect::<Result<_>>()?;
        let tx = client.transaction().await?;
        // The seals first, in key order, as votes take them, then the board.
        for (election, area) in &boxes {
            tx.execute(
                "SELECT ballot_box_seal_check($1::text::uuid, $2::text::uuid, $3::text::uuid)",
                &[&event, election, area],
            )
            .await
            .map_err(|error| sealed_or(error, "Error rejecting the voter's ballots"))?;
        }
        tx.execute(
            "SELECT 1 FROM electoral_log_boards WHERE board_name = $1 FOR UPDATE",
            &[&board],
        )
        .await?;
        let ballots: Vec<Change> = tx
            .query(VOTER_BALLOTS, &[&event, &board, &voter_id, &active])
            .await
            .context("Error reading the voter's ballots")?
            .iter()
            .map(change)
            .collect::<Result<_>>()?;
        ensure!(
            ballots
                .iter()
                .all(|ballot| boxes.contains(&(ballot.election_id.clone(), ballot.area_id.clone()))),
            "The voter's ballots changed while rejecting them"
        );
        let records = ballots
            .iter()
            .map(|ballot| {
                status_record(
                    &event,
                    voter_id,
                    ballot,
                    BallotStatus::Rejected,
                    reason,
                    system,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        append_in(&tx, &board, &records).await?;
        let mut per_election: BTreeMap<&str, i32> = BTreeMap::new();
        for ballot in &ballots {
            *per_election.entry(&ballot.election_id).or_default() += 1;
        }
        for (election, released) in per_election {
            tx.execute(RELEASE_VOTES, &[&event, &election, &voter_id, &released])
                .await?;
        }
        tx.commit()
            .await
            .context("Error rejecting the voter's ballots")?;
        Ok(i64::try_from(ballots.len())?)
    }

    /// Whether a voter has pending or valid ballots in an event.
    pub async fn voter_ballot_state(
        &self,
        election_event_id: &str,
        voter_id: &str,
    ) -> Result<VoterBallotState> {
        let (pending, valid) = (
            BallotStatus::Pending.to_string(),
            BallotStatus::Valid.to_string(),
        );
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT coalesce(bool_or(status = $3), false), coalesce(bool_or(status = $4), false) \
                 FROM cast_vote_records \
                 WHERE election_event_id = $1::text::uuid AND voter_id = $2",
                &[&election_event_id, &voter_id, &pending, &valid],
            )
            .await
            .context("Error reading the voter's ballot state")?;
        Ok(VoterBallotState {
            has_pending: row.try_get(0)?,
            has_valid: row.try_get(1)?,
        })
    }

    /// The state of every voter with a pending or valid ballot in an event.
    pub async fn voter_ballot_states(
        &self,
        election_event_id: &str,
    ) -> Result<Vec<(String, VoterBallotState)>> {
        let (pending, valid) = (
            BallotStatus::Pending.to_string(),
            BallotStatus::Valid.to_string(),
        );
        let rows = self
            .client()
            .await?
            .query(
                "SELECT voter_id, bool_or(status = $2), bool_or(status = $3) \
                 FROM cast_vote_records \
                 WHERE election_event_id = $1::text::uuid AND status IN ($2, $3) \
                 GROUP BY voter_id",
                &[&election_event_id, &pending, &valid],
            )
            .await
            .context("Error reading the voters' ballot states")?;
        rows.iter()
            .map(|row| {
                Ok((
                    row.try_get(0)?,
                    VoterBallotState {
                        has_pending: row.try_get(1)?,
                        has_valid: row.try_get(2)?,
                    },
                ))
            })
            .collect()
    }

    /// Whether the event has a ballot whose outcome is pending.
    pub async fn has_pending_status(&self, election_event_id: &str) -> Result<bool> {
        Ok(self
            .client()
            .await?
            .query_one(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM cast_vote_records \
                     WHERE election_event_id = $1::text::uuid AND cast_status = '{PENDING}' \
                       AND status = '{PENDING}')"
                ),
                &[&election_event_id],
            )
            .await
            .context("Error looking for ballots whose outcome is pending")?
            .try_get(0)?)
    }

    /// Pending ballots of every event in the database accepted at least
    /// `min_age_secs` seconds ago, in `(event, ID)` order, after the given one.
    pub async fn ballots_to_review(
        &self,
        after: Option<&BallotToReview>,
        min_age_secs: f64,
        limit: i64,
    ) -> Result<Vec<BallotToReview>> {
        let (after_event, after_id) = match after {
            Some(ballot) => (
                Some(ballot.election_event_id.as_str()),
                Some(ballot.id.as_str()),
            ),
            None => (None, None),
        };
        let rows = self
            .client()
            .await?
            .query(
                &format!(
                    "SELECT election_event_id::text, id::text FROM cast_vote_records \
                     WHERE cast_status = '{PENDING}' AND status = '{PENDING}' \
                       AND accepted_at < now() - make_interval(secs => $3) \
                       AND ($1::text IS NULL \
                            OR (election_event_id, id) > ($1::text::uuid, $2::text::uuid)) \
                     ORDER BY election_event_id, id \
                     LIMIT $4"
                ),
                &[&after_event, &after_id, &min_age_secs, &limit],
            )
            .await
            .context("Error listing the ballots to review")?;
        rows.iter()
            .map(|row| {
                Ok(BallotToReview {
                    election_event_id: row.try_get(0)?,
                    id: row.try_get(1)?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_name_the_pending_status_as_the_partial_index_does() {
        assert_eq!(PENDING, BallotStatus::Pending.to_string());
        assert!(PENDING_BALLOT.ends_with(&format!(
            "cast_status = '{PENDING}' AND status = '{PENDING}'"
        )));
        assert!(include_str!("../../schema.sql").contains(&format!(
            "WHERE ballot_content IS NOT NULL AND ballot_status = '{PENDING}'"
        )));
    }
}
