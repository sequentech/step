// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Ballots the ballot box received at review, under the signed-by-ballot-box receipts
//! policy. The ballot box signs a receipt with a short Ballot ID for each; the voter
//! casts one by that Ballot ID, with `accept_received_ballot`.

use super::ballot_box::{election_entry, queue_entry, QueueState, VitrineEntry, VitrineQueue};
use super::ballot_box_reads::{BallotContent, BallotIdMatch, StoredBallot};
use super::postgres::PostgresStore;
use super::privacy::BallotIdentity;
use anyhow::{anyhow, ensure, Context, Result};
use chrono::{DateTime, Duration, Utc};
use strum_macros::{Display, EnumString};
use tokio_postgres::Row;
use tracing::warn;

use crate::vitrine::{leaf_hash, Hash, HeadZero, ReceivedProof, Stage};
use std::collections::HashMap;

/// Receipt times a received ballot is signed for, one millisecond apart, before
/// giving up on finding a free Ballot ID. A taken Ballot ID is about one in a million
/// at 1.7 million ballots.
pub const RECEIVE_ATTEMPTS: i64 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
#[strum(serialize_all = "snake_case")]
pub enum ReceivedStatus {
    /// Waiting to be cast.
    Received,
    Cast,
    /// Audited by the voter: it is never cast.
    Audited,
}

/// Network evidence retained only for the first successful receipt.
#[derive(Debug, Clone, Copy)]
pub struct ReceivedNetwork<'a> {
    pub ip: &'a str,
    pub country: Option<&'a str>,
    pub user_agent: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditOutcome {
    Audited,
    AlreadyCast,
    NotFound,
}

/// A ballot the ballot box received.
#[derive(Debug, Clone)]
pub struct ReceiveBallot<'a> {
    pub election_event_id: &'a str,
    pub election_id: &'a str,
    pub area_id: &'a str,
    pub voter_id: &'a str,
    /// The ballot's hash as the voter sent it.
    pub ballot_hash: &'a str,
    pub content: &'a str,
    pub voter_signing_pk: &'a str,
    pub voter_ballot_signature: &'a str,
    /// The event's Vitrine `ballots` log, when the event has transparency on:
    /// the `received` entry is queued in the transaction that stores the ballot.
    pub vitrine: Option<VitrineQueue>,
    /// The ballot's Tracking ID v3 and its proof, stored with the ballot. A
    /// ballot sent again answers with the stored one.
    pub tracking: Option<StoredTracking>,
    /// How many ballots the voter may have received and not cast in the
    /// election within a rolling window (status `received` or `audited`,
    /// received in the window); the ballot that would pass it is refused.
    /// Cast ballots never count, and a ballot sent again always answers.
    /// `None`: no limit.
    pub max_received: Option<ReceivedLimit>,
    /// Whether every ballot must have its Tracking ID v3: the event logs
    /// `received` entries. Without `tracking`, a new ballot is then not stored
    /// and a stored one without its ID is not answered (`TrackingUnavailable`);
    /// with it, a stored one without its ID gets it now, and its entry.
    pub tracking_required: bool,
}

/// The per-voter limit on ballots received and not cast: at most `max` in
/// any `window_seconds` before the new ballot's receipt time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReceivedLimit {
    pub max: u32,
    pub window_seconds: i64,
}

/// A ballot's Tracking ID v3 and what proves it: the device's commitment,
/// head0 and the ballot box's VRF proof, as stored and logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredTracking {
    pub tracking_id: Hash,
    pub proof: ReceivedProof,
}

/// What an audited ballot shows anyone, by its Tracking ID: never the voter's
/// signature, a plaintext or randomness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditedPublic {
    pub ballot_hash: String,
    /// The stored ballot as the voter signed it (the signature is removed by
    /// the caller before showing it).
    pub content: String,
    pub voter_signing_pk: String,
    pub area_id: String,
    pub audited_at: DateTime<Utc>,
    pub tracking: StoredTracking,
}

/// Which audited ballots a tokenless lookup asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditedMatch<'a> {
    /// Tracking IDs from `first` to `last`, both included: the IDs that start
    /// with what the voter typed.
    Tracking { first: Hash, last: Hash },
    /// The hexadecimal hash of the ballot.
    BallotHash(&'a str),
}

/// The receipt the ballot box signed for a received ballot at one receipt time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedSignature {
    /// The short Ballot ID.
    pub ballot_id: String,
    pub key_id: String,
    pub received_signature: String,
}

/// A stored received ballot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedBallot {
    pub id: String,
    pub election_event_id: String,
    pub election_id: String,
    pub area_id: String,
    pub voter_id: String,
    /// The short Ballot ID.
    pub ballot_id: String,
    pub ballot_hash: String,
    pub content: String,
    pub voter_signing_pk: String,
    pub voter_ballot_signature: String,
    pub received_at: DateTime<Utc>,
    pub key_id: String,
    pub received_signature: String,
    pub status: ReceivedStatus,
    pub cast_at: Option<DateTime<Utc>>,
    pub cast_signature: Option<String>,
    pub cast_receipt_signature: Option<String>,
    /// The stored Tracking ID v3; `None` on rows from before v3.
    pub tracking: Option<StoredTracking>,
    /// When a row stored without its Tracking ID got it (POSIX seconds): its
    /// `received` entry's `accepted_at`. `None`: `received_at`.
    pub tracked_at: Option<i64>,
    /// The `received` entry that went into the Vitrine log with the ballot, or,
    /// for a ballot sent again, the same entry rebuilt from the stored one. It
    /// is not a column: a ballot read from the store has none.
    pub vitrine: Option<VitrineEntry>,
}

/// What receiving a ballot did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiveOutcome {
    /// Stored now.
    Received(ReceivedBallot),
    /// The voter had sent this ballot before: the one stored then.
    AlreadyReceived(ReceivedBallot),
    /// Every attempt's Ballot ID was taken in the election event.
    NoFreeBallotId,
    /// The voter has `max_received.max` ballots received and not cast in the
    /// election within the limit's window already.
    TooManyReceived,
    /// The event logs `received` entries and the ballot box had no Tracking
    /// ID v3 for the ballot: nothing was stored, and the voter may retry.
    TrackingUnavailable,
}

/// A cast received ballot, with the short Ballot ID of its receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedCastBallot {
    pub received_ballot_id: String,
    pub ballot: BallotContent,
}

pub(crate) const RECEIVED_COLUMNS: &str = "id::text, election_event_id::text, election_id::text, \
     area_id::text, voter_id, ballot_id, ballot_hash, content, voter_signing_pk, \
     voter_ballot_signature, received_at, key_id, received_signature, status, cast_at, \
     cast_signature, cast_receipt_signature, suite, tracking_id, vrf_commit, head_size, \
     head_root, head_time, head_sig, vrf_proof, head_log_sig, tracked_at";

/// How many columns `RECEIVED_COLUMNS` has: the columns a caller selects after
/// them start at this index.
pub(crate) const RECEIVED_COLUMN_COUNT: usize = 27;

fn fixed<const N: usize>(row: &Row, index: usize) -> Result<Option<[u8; N]>> {
    row.try_get::<_, Option<Vec<u8>>>(index)?
        .map(|bytes| {
            <[u8; N]>::try_from(bytes.as_slice())
                .map_err(|_| anyhow!("column {index} has {} bytes, not {N}", bytes.len()))
        })
        .transpose()
}

/// The Tracking ID v3 columns of a row, from `first` on: suite, tracking_id,
/// vrf_commit, head_size, head_root, head_time, head_sig, vrf_proof,
/// head_log_sig.
pub(crate) fn stored_tracking(row: &Row, first: usize) -> Result<Option<StoredTracking>> {
    let suite: Option<i16> = row.try_get(first)?;
    let Some(suite) = suite else {
        return Ok(None);
    };
    let column = |offset: usize| first + offset;
    let missing = || anyhow!("a v3 row lacks a Tracking ID column");
    let head_size: i64 = row.try_get::<_, Option<i64>>(column(3))?.ok_or_else(missing)?;
    let head_time: i64 = row.try_get::<_, Option<i64>>(column(5))?.ok_or_else(missing)?;
    Ok(Some(StoredTracking {
        tracking_id: fixed(row, column(1))?.ok_or_else(missing)?,
        proof: ReceivedProof {
            suite: u64::try_from(suite)?,
            commit: fixed(row, column(2))?.ok_or_else(missing)?,
            head: HeadZero {
                size: u64::try_from(head_size)?,
                root: fixed(row, column(4))?.ok_or_else(missing)?,
                time: u64::try_from(head_time)?,
                sig: fixed(row, column(6))?.ok_or_else(missing)?,
                log_sig: fixed(row, column(8))?.ok_or_else(missing)?,
            },
            vrf_proof: fixed(row, column(7))?.ok_or_else(missing)?,
        },
    }))
}

const BY_HASH: &str = "election_event_id = $1::text::uuid AND election_id = $2::text::uuid \
     AND voter_id = $3 AND ballot_hash = $4";

pub(crate) fn received_ballot(row: &Row) -> Result<ReceivedBallot> {
    let status: String = row.try_get(13)?;
    Ok(ReceivedBallot {
        id: row.try_get(0)?,
        election_event_id: row.try_get(1)?,
        election_id: row.try_get(2)?,
        area_id: row.try_get(3)?,
        voter_id: row.try_get(4)?,
        ballot_id: row.try_get(5)?,
        ballot_hash: row.try_get(6)?,
        content: row.try_get(7)?,
        voter_signing_pk: row.try_get(8)?,
        voter_ballot_signature: row.try_get(9)?,
        received_at: row.try_get(10)?,
        key_id: row.try_get(11)?,
        received_signature: row.try_get(12)?,
        status: status
            .parse()
            .map_err(|_| anyhow!("Unknown received ballot status {status:?}"))?,
        cast_at: row.try_get(14)?,
        cast_signature: row.try_get(15)?,
        cast_receipt_signature: row.try_get(16)?,
        tracking: stored_tracking(row, 17)?,
        tracked_at: row.try_get(26)?,
        vitrine: None,
    })
}

/// When a stored ballot's `received` entry was accepted: when it got its
/// Tracking ID, if after its receipt, else its receipt time.
fn received_entry_at(stored: &ReceivedBallot) -> i64 {
    stored
        .tracked_at
        .unwrap_or_else(|| stored.received_at.timestamp())
}

/// The `received` entry of a stored ballot, as the first receipt queued it:
/// with the stored Tracking ID and proof, not the ones of this request.
fn received_entry(ballot: &ReceiveBallot<'_>, stored: &ReceivedBallot) -> Option<VitrineEntry> {
    let mut queue = ballot.vitrine?;
    let Some(tracking) = stored.tracking else {
        warn!(
            "Received ballot {} has no Tracking ID v3: no Vitrine entry",
            stored.ballot_id
        );
        return None;
    };
    queue.tracking_id = tracking.tracking_id;
    queue.received = Some(tracking.proof);
    election_entry(
        ballot.election_event_id,
        ballot.election_id,
        Stage::Received,
        &queue,
        received_entry_at(stored),
    )
    .map_err(|error| warn!("No Vitrine entry for received ballot {}: {error:#}", stored.ballot_id))
    .ok()
    .map(|entry| VitrineEntry {
        leaf_hash: leaf_hash(&entry),
        entry,
        queue: QueueState::Queued,
    })
}

/// A ballot the voter sent before, with its `received` entry.
fn already_received(ballot: &ReceiveBallot<'_>, row: &Row) -> Result<ReceiveOutcome> {
    let mut stored = received_ballot(row)?;
    stored.vitrine = received_entry(ballot, &stored);
    Ok(ReceiveOutcome::AlreadyReceived(stored))
}

/// What a ballot sent again needs: the stored answer, or, for a row stored
/// without its Tracking ID v3 on an event that logs `received` entries, the ID
/// first (`repair_tracking`).
enum Replay {
    Answer,
    Repair,
    Unavailable,
}

/// Only a ballot still waiting to be cast or audited gets its ID late: a cast
/// or audited one stays as it is.
fn replay_of(ballot: &ReceiveBallot<'_>, row: &Row) -> Result<Replay> {
    let untracked = row.try_get::<_, Option<Vec<u8>>>("tracking_id")?.is_none();
    let waiting = row.try_get::<_, String>("status")? == ReceivedStatus::Received.to_string();
    Ok(
        match (untracked && waiting && ballot.tracking_required, ballot.tracking, ballot.vitrine) {
            (false, _, _) => Replay::Answer,
            (true, Some(_), Some(_)) => Replay::Repair,
            (true, _, _) => Replay::Unavailable,
        },
    )
}

/// Answers a ballot the voter sent before: see `Replay`.
async fn answer_replay(
    client: &mut deadpool_postgres::Object,
    ballot: &ReceiveBallot<'_>,
    row: &Row,
    by_hash: &tokio_postgres::Statement,
) -> Result<ReceiveOutcome> {
    match replay_of(ballot, row)? {
        Replay::Answer => already_received(ballot, row),
        Replay::Unavailable => Ok(ReceiveOutcome::TrackingUnavailable),
        Replay::Repair => repair_tracking(client, ballot, row, by_hash).await,
    }
}

/// Gives a stored ballot that has no Tracking ID v3 the one of this request,
/// and queues its `received` entry, accepted now, in the same transaction.
/// Of two retries at once, one gives it and the other answers with it.
async fn repair_tracking(
    client: &mut deadpool_postgres::Object,
    ballot: &ReceiveBallot<'_>,
    row: &Row,
    by_hash: &tokio_postgres::Statement,
) -> Result<ReceiveOutcome> {
    let (Some(tracking), Some(mut queue)) = (ballot.tracking, ballot.vitrine) else {
        return Ok(ReceiveOutcome::TrackingUnavailable);
    };
    // This request's ID commits to its voter key; the stored receipt signs
    // the stored one. They must be the same key, or the ID would not be the
    // stored ballot's.
    let stored_key: String = row.try_get("voter_signing_pk")?;
    if stored_key != ballot.voter_signing_pk {
        warn!(
            "A retry of a received ballot without its Tracking ID came with another voter key: \
             no ID for it"
        );
        return Ok(ReceiveOutcome::TrackingUnavailable);
    }
    let id: String = row.try_get(0)?;
    let suite = i16::try_from(tracking.proof.suite)?;
    let head_size = i64::try_from(tracking.proof.head.size)?;
    let head_time = i64::try_from(tracking.proof.head.time)?;
    let mut transaction = client.transaction().await?;
    let updated = transaction
        .query_opt(
            &format!(
                "UPDATE ballot_box_received SET suite = $3, tracking_id = $4, vrf_commit = $5, \
                     head_size = $6, head_root = $7, head_time = $8, head_sig = $9, \
                     vrf_proof = $10, head_log_sig = $11, tracked_at = $12 \
                 WHERE election_event_id = $1::text::uuid AND id = $2::text::uuid \
                   AND tracking_id IS NULL AND status = 'received' AND voter_signing_pk = $13 \
                 RETURNING {RECEIVED_COLUMNS}"
            ),
            &[
                &ballot.election_event_id,
                &id,
                &suite,
                &tracking.tracking_id.as_slice(),
                &tracking.proof.commit.as_slice(),
                &head_size,
                &tracking.proof.head.root.as_slice(),
                &head_time,
                &tracking.proof.head.sig.as_slice(),
                &tracking.proof.vrf_proof.as_slice(),
                &tracking.proof.head.log_sig.as_slice(),
                &queue.accepted_at,
                &ballot.voter_signing_pk,
            ],
        )
        .await
        .context("Error giving the received ballot its Tracking ID")?;
    let Some(updated) = updated else {
        transaction.rollback().await?;
        // Another retry gave it first, or the ballot was cast or audited.
        let hash_parameters: [&(dyn tokio_postgres::types::ToSql + Sync); 4] = [
            &ballot.election_event_id,
            &ballot.election_id,
            &ballot.voter_id,
            &ballot.ballot_hash,
        ];
        return match client.query_opt(by_hash, &hash_parameters).await? {
            Some(row) if !matches!(replay_of(ballot, &row)?, Replay::Repair) => {
                answer_replay_now(ballot, &row)
            }
            _ => Ok(ReceiveOutcome::TrackingUnavailable),
        };
    };
    let mut stored = received_ballot(&updated)?;
    queue.tracking_id = tracking.tracking_id;
    queue.received = Some(tracking.proof);
    // The ID is stored only with its `received` entry: if the queue refuses
    // it, nothing changes and the voter retries.
    let queued = match election_entry(
        ballot.election_event_id,
        ballot.election_id,
        Stage::Received,
        &queue,
        queue.accepted_at,
    ) {
        Ok(entry) => Some(
            queue_entry(
                &mut transaction,
                &queue,
                entry,
                &format!("received ballot {} (given its Tracking ID)", stored.ballot_id),
            )
            .await,
        )
        .filter(|queued| queued.queue == QueueState::Queued),
        Err(error) => {
            warn!(
                "No Vitrine entry for received ballot {}: {error:#}",
                stored.ballot_id
            );
            None
        }
    };
    let Some(queued) = queued else {
        transaction.rollback().await?;
        return Ok(ReceiveOutcome::TrackingUnavailable);
    };
    stored.vitrine = Some(queued);
    transaction.commit().await?;
    Ok(ReceiveOutcome::AlreadyReceived(stored))
}

/// `answer_replay` for a row that needs no repair.
fn answer_replay_now(ballot: &ReceiveBallot<'_>, row: &Row) -> Result<ReceiveOutcome> {
    match replay_of(ballot, row)? {
        Replay::Answer => already_received(ballot, row),
        Replay::Repair | Replay::Unavailable => Ok(ReceiveOutcome::TrackingUnavailable),
    }
}

impl PostgresStore {
    /// Store a received ballot with the receipt `sign` signs for its receipt time,
    /// `first_received_at` first. While the receipt's Ballot ID is taken in the event,
    /// each further attempt signs one millisecond later, up to `RECEIVE_ATTEMPTS`. A
    /// ballot the voter already sent is not stored again.
    pub async fn receive_ballot<F>(
        &self,
        ballot: &ReceiveBallot<'_>,
        first_received_at: DateTime<Utc>,
        sign: F,
    ) -> Result<ReceiveOutcome>
    where
        F: FnMut(DateTime<Utc>) -> Result<ReceivedSignature> + Send,
    {
        self.receive_ballot_with_network(ballot, first_received_at, None, sign)
            .await
    }

    /// Receipt, shared code reservation, evidence outbox and permitted network
    /// attribution commit together. A replay never changes the original network.
    pub async fn receive_ballot_with_network<F>(
        &self,
        ballot: &ReceiveBallot<'_>,
        first_received_at: DateTime<Utc>,
        network: Option<&ReceivedNetwork<'_>>,
        mut sign: F,
    ) -> Result<ReceiveOutcome>
    where
        F: FnMut(DateTime<Utc>) -> Result<ReceivedSignature> + Send,
    {
        let privacy =
            self.ballot_identity(ballot.election_event_id).await? == BallotIdentity::Pseudonym;
        ensure!(
            network.is_none() || privacy,
            "Forensic attribution requires pseudonyms"
        );
        let ip = network.map(|value| value.ip);
        let country = network.and_then(|value| value.country);
        let user_agent = network.and_then(|value| value.user_agent);
        let mut client = self.client().await?;
        let by_hash = client
            .prepare_cached(&format!(
                "SELECT {RECEIVED_COLUMNS} FROM ballot_box_received WHERE {BY_HASH}"
            ))
            .await
            .context("Error preparing the statement that reads received ballots")?;
        let hash_parameters: [&(dyn tokio_postgres::types::ToSql + Sync); 4] = [
            &ballot.election_event_id,
            &ballot.election_id,
            &ballot.voter_id,
            &ballot.ballot_hash,
        ];
        // On the same connection: taking a second one while holding this one could
        // exhaust the pool under load.
        if let Some(row) = client.query_opt(&by_hash, &hash_parameters).await? {
            return answer_replay(&mut client, ballot, &row, &by_hash).await;
        }
        // A new ballot on an event that logs `received` entries is stored only
        // with its Tracking ID v3: the voter retries for one.
        if ballot.tracking_required && (ballot.tracking.is_none() || ballot.vitrine.is_none()) {
            return Ok(ReceiveOutcome::TrackingUnavailable);
        }
        let insert = client
            .prepare_cached(&format!(
                "WITH received AS (
                 INSERT INTO ballot_box_received (election_event_id, election_id, area_id,
                 voter_id, ballot_id, ballot_hash, content, voter_signing_pk,
                 voter_ballot_signature, received_at, key_id, received_signature, suite,
                 tracking_id, vrf_commit, head_size, head_root, head_time, head_sig, vrf_proof,
                 head_log_sig)
                 VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4, $5, $6, $7, $8,
                 $9, $10, $11, $12, $16, $17, $18, $19, $20, $21, $22, $23, $24)
                 ON CONFLICT DO NOTHING RETURNING *
                 ), forensic AS (
                    INSERT INTO sequent_backend.forensic_network_record
                        (election_event_id,election_id,area_id,event_kind,delivery_id,pseudonym,
                         ballot_id,ip,country,user_agent,recorded_at)
                    SELECT election_event_id,election_id,area_id,'receive',
                        'receive:' || election_event_id::text || ':' || ballot_id,voter_id,
                        ballot_id,$13,$14,$15,received_at FROM received WHERE $13::text IS NOT NULL
                    ON CONFLICT (election_event_id,delivery_id) DO NOTHING RETURNING id
                 ), forensic_queued AS (
                    INSERT INTO sequent_backend.forensic_summary_pending(record_id) SELECT id FROM forensic
                 ) SELECT {RECEIVED_COLUMNS} FROM received"
            ))
            .await
            .context("Error preparing the statement that stores received ballots")?;
        let tracking = ballot.tracking;
        let suite = tracking.map(|t| i16::try_from(t.proof.suite)).transpose()?;
        let tracking_id = tracking.map(|t| t.tracking_id.to_vec());
        let commit = tracking.map(|t| t.proof.commit.to_vec());
        let head_size = tracking.map(|t| i64::try_from(t.proof.head.size)).transpose()?;
        let head_root = tracking.map(|t| t.proof.head.root.to_vec());
        let head_time = tracking.map(|t| i64::try_from(t.proof.head.time)).transpose()?;
        let head_sig = tracking.map(|t| t.proof.head.sig.to_vec());
        let vrf_proof = tracking.map(|t| t.proof.vrf_proof.to_vec());
        let head_log_sig = tracking.map(|t| t.proof.head.log_sig.to_vec());
        for attempt in 0..RECEIVE_ATTEMPTS {
            let received_at = first_received_at + Duration::milliseconds(attempt);
            let signature = sign(received_at)?;
            let mut transaction = client.transaction().await?;
            if let Some(limit) = ballot.max_received {
                // One voter's receipts take turns, so two at once can't both pass
                // the limit. A ballot sent again was answered above, uncounted.
                transaction
                    .execute(
                        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                        &[&format!(
                            "ballot-box-received:{}|{}|{}",
                            ballot.election_event_id, ballot.election_id, ballot.voter_id
                        )],
                    )
                    .await?;
                if let Some(row) = transaction.query_opt(&by_hash, &hash_parameters).await? {
                    transaction.rollback().await?;
                    return answer_replay(&mut client, ballot, &row, &by_hash).await;
                }
                // Only ballots not cast count, and only those received in the
                // window: revoting is never blocked, and a voter who audited
                // many ballots can send again later.
                let since = received_at - Duration::seconds(limit.window_seconds.max(0));
                let received: i64 = transaction
                    .query_one(
                        "SELECT count(*) FROM ballot_box_received \
                         WHERE election_event_id = $1::text::uuid \
                           AND election_id = $2::text::uuid AND voter_id = $3 \
                           AND status IN ('received', 'audited') AND received_at > $4",
                        &[
                            &ballot.election_event_id,
                            &ballot.election_id,
                            &ballot.voter_id,
                            &since,
                        ],
                    )
                    .await?
                    .get(0);
                if received >= i64::from(limit.max) {
                    transaction.rollback().await?;
                    return Ok(ReceiveOutcome::TooManyReceived);
                }
            }
            if privacy {
                let reserved = transaction
                    .query_opt(
                        "INSERT INTO sequent_backend.ballot_code (election_event_id, code, kind)
                     VALUES ($1::text::uuid, $2, 'ballot') ON CONFLICT DO NOTHING RETURNING code",
                        &[&ballot.election_event_id, &signature.ballot_id],
                    )
                    .await?;
                if reserved.is_none() {
                    transaction.rollback().await?;
                    // A simultaneous retry may have reserved this same receipt.
                    if let Some(row) = client.query_opt(&by_hash, &hash_parameters).await? {
                        return answer_replay(&mut client, ballot, &row, &by_hash).await;
                    }
                    continue;
                }
            }
            let inserted = transaction
                .query_opt(
                    &insert,
                    &[
                        &ballot.election_event_id,
                        &ballot.election_id,
                        &ballot.area_id,
                        &ballot.voter_id,
                        &signature.ballot_id,
                        &ballot.ballot_hash,
                        &ballot.content,
                        &ballot.voter_signing_pk,
                        &ballot.voter_ballot_signature,
                        &received_at,
                        &signature.key_id,
                        &signature.received_signature,
                        &ip,
                        &country,
                        &user_agent,
                        &suite,
                        &tracking_id,
                        &commit,
                        &head_size,
                        &head_root,
                        &head_time,
                        &head_sig,
                        &vrf_proof,
                        &head_log_sig,
                    ],
                )
                .await
                .context("Error storing the received ballot")?;
            if let Some(row) = inserted {
                let mut stored = received_ballot(&row)?;
                // The entry and the ballot commit together or not at all. When
                // the event logs `received` entries, a ballot whose entry the
                // queue refuses is not stored (the voter retries); otherwise
                // the queue never refuses the ballot (its insert is under a
                // savepoint).
                if let Some(mut queue) = ballot.vitrine {
                    if let Some(tracking) = tracking {
                        queue.tracking_id = tracking.tracking_id;
                        queue.received = Some(tracking.proof);
                    }
                    stored.vitrine = match election_entry(
                        ballot.election_event_id,
                        ballot.election_id,
                        Stage::Received,
                        &queue,
                        received_at.timestamp(),
                    ) {
                        Ok(entry) => Some(
                            queue_entry(
                                &mut transaction,
                                &queue,
                                entry,
                                &format!("received ballot {}", signature.ballot_id),
                            )
                            .await,
                        ),
                        Err(error) => {
                            warn!(
                                "No Vitrine entry for received ballot {}: {error:#}",
                                signature.ballot_id
                            );
                            None
                        }
                    };
                    let logged = stored
                        .vitrine
                        .as_ref()
                        .is_some_and(|entry| entry.queue == QueueState::Queued);
                    if ballot.tracking_required && !logged {
                        transaction.rollback().await?;
                        return Ok(ReceiveOutcome::TrackingUnavailable);
                    }
                }
                transaction.commit().await?;
                return Ok(ReceiveOutcome::Received(stored));
            }
            // Roll back an unused reservation as well as the unsuccessful insert.
            transaction.rollback().await?;
            // Either the voter's same ballot arrived on another request, or the
            // Ballot ID is taken in the election event.
            if let Some(row) = client.query_opt(&by_hash, &hash_parameters).await? {
                return answer_replay(&mut client, ballot, &row, &by_hash).await;
            }
        }
        Ok(ReceiveOutcome::NoFreeBallotId)
    }

    /// Atomically closes the audit/cast choice for the authenticated owner.
    /// The same row lock used by cast makes the two outcomes mutually exclusive.
    /// Updating to audited also queues privacy evidence through the schema trigger.
    pub async fn audit_received_ballot(
        &self,
        event: &str,
        election: &str,
        area: &str,
        voter: &str,
        ballot_id: &str,
    ) -> Result<AuditOutcome> {
        Ok(self
            .audit_received_ballot_with_vitrine(event, election, area, voter, ballot_id, None)
            .await?
            .0)
    }

    /// As `audit_received_ballot`, and queues the ballot's `audited` entry, in
    /// the transaction that closes the choice, when the event has a Vitrine
    /// `ballots` log. Auditing a ballot again returns the entry rebuilt from the
    /// stored audit time.
    pub async fn audit_received_ballot_with_vitrine(
        &self,
        event: &str,
        election: &str,
        area: &str,
        voter: &str,
        ballot_id: &str,
        vitrine: Option<VitrineQueue>,
    ) -> Result<(AuditOutcome, Option<VitrineEntry>)> {
        let audited_at = Utc::now();
        let mut client = self.client().await?;
        let mut transaction = client.transaction().await?;
        let row = transaction
            .query_opt(
                "WITH selected AS (
                SELECT id,status,audited_at FROM ballot_box_received
                WHERE election_event_id=$1::text::uuid AND election_id=$2::text::uuid
                    AND area_id=$3::text::uuid AND voter_id=$4 AND ballot_id=$5 FOR UPDATE
             ), audited AS (
                UPDATE ballot_box_received r SET status='audited', audited_at=$6
                FROM selected s WHERE r.election_event_id=$1::text::uuid AND r.id=s.id
                    AND s.status='received'
                RETURNING true AS just_audited
             ) SELECT s.status, s.audited_at, COALESCE((SELECT just_audited FROM audited), false)
             FROM selected s",
                &[&event, &election, &area, &voter, &ballot_id, &audited_at],
            )
            .await?;
        let Some(row) = row else {
            transaction.rollback().await?;
            return Ok((AuditOutcome::NotFound, None));
        };
        let status: String = row.get(0);
        let stored_audit: Option<DateTime<Utc>> = row.get(1);
        let just_audited: bool = row.get(2);
        let outcome = match status.as_str() {
            "received" | "audited" => AuditOutcome::Audited,
            "cast" => AuditOutcome::AlreadyCast,
            _ => AuditOutcome::NotFound,
        };
        let entry = match (outcome, vitrine) {
            (AuditOutcome::Audited, Some(queue)) => {
                let at = if just_audited {
                    Some(audited_at)
                } else {
                    stored_audit
                };
                match at.map(|at| {
                    election_entry(event, election, Stage::Audited, &queue, at.timestamp())
                }) {
                    Some(Ok(entry)) if just_audited => Some(
                        queue_entry(
                            &mut transaction,
                            &queue,
                            entry,
                            &format!("audited ballot {ballot_id}"),
                        )
                        .await,
                    ),
                    Some(Ok(entry)) => Some(VitrineEntry {
                        leaf_hash: leaf_hash(&entry),
                        entry,
                        queue: QueueState::Queued,
                    }),
                    Some(Err(error)) => {
                        warn!("No Vitrine entry for audited ballot {ballot_id}: {error:#}");
                        None
                    }
                    None => None,
                }
            }
            _ => None,
        };
        transaction.commit().await?;
        Ok((outcome, entry))
    }

    /// The audited ballots of an election that a tokenless lookup names, at
    /// most `limit`, by Tracking ID: what anyone may see of them. Never a cast
    /// or received ballot, and only ballots with a Tracking ID v3.
    pub async fn audited_public_parts(
        &self,
        election_event_id: &str,
        election_id: &str,
        lookup: AuditedMatch<'_>,
        limit: i64,
    ) -> Result<Vec<AuditedPublic>> {
        let select = format!(
            "SELECT ballot_hash, content, voter_signing_pk, area_id::text, \
                    COALESCE(audited_at, received_at), suite, tracking_id, vrf_commit, \
                    head_size, head_root, head_time, head_sig, vrf_proof, head_log_sig \
             FROM ballot_box_received \
             WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid \
               AND status = 'audited' AND tracking_id IS NOT NULL AND {} \
             ORDER BY tracking_id LIMIT {}",
            match lookup {
                AuditedMatch::Tracking { .. } => "tracking_id BETWEEN $3 AND $4",
                AuditedMatch::BallotHash(_) => "ballot_hash = $3",
            },
            "$5"
        );
        let client = self.client().await?;
        let rows = match lookup {
            AuditedMatch::Tracking { first, last } => {
                client
                    .query(
                        &select,
                        &[&election_event_id, &election_id, &first.as_slice(), &last.as_slice(), &limit],
                    )
                    .await
            }
            AuditedMatch::BallotHash(hash) => {
                client
                    .query(
                        &select.replace("$5", "$4"),
                        &[&election_event_id, &election_id, &hash, &limit],
                    )
                    .await
            }
        }
        .context("Error looking up audited ballots")?;
        rows.iter()
            .map(|row| {
                Ok(AuditedPublic {
                    ballot_hash: row.try_get(0)?,
                    content: row.try_get(1)?,
                    voter_signing_pk: row.try_get(2)?,
                    area_id: row.try_get(3)?,
                    audited_at: row.try_get(4)?,
                    tracking: stored_tracking(row, 5)?
                        .context("An audited ballot has no Tracking ID")?,
                })
            })
            .collect()
    }

    /// The stored Tracking IDs v3 of an event's cast ballots, by ballot hash
    /// (the `ballot_id` of a stored ballot): the received ballot's, or the
    /// ballot's own when it was cast with no receipt. Ballots from before v3
    /// have none.
    pub async fn stored_tracking_ids(
        &self,
        election_event_id: &str,
        ballot_hashes: &[String],
    ) -> Result<HashMap<String, Hash>> {
        if ballot_hashes.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = self
            .client()
            .await?
            .query(
                "SELECT b.ballot_id, COALESCE( \
                    (SELECT r.tracking_id FROM ballot_box_received r \
                     WHERE r.election_event_id = b.election_event_id \
                       AND r.election_id = b.election_id AND r.ballot_hash = b.ballot_id \
                       AND r.status = 'cast' AND r.tracking_id IS NOT NULL LIMIT 1), \
                    b.tracking_id) \
                 FROM ballot_box_ballot b \
                 WHERE b.election_event_id = $1::text::uuid AND b.ballot_id = ANY($2)",
                &[&election_event_id, &ballot_hashes],
            )
            .await
            .context("Error reading the ballots' Tracking IDs")?;
        let mut ids = HashMap::new();
        for row in &rows {
            if let Some(id) = fixed::<32>(row, 1)? {
                ids.insert(row.try_get(0)?, id);
            }
        }
        Ok(ids)
    }

    /// The voter's received ballot with this ballot hash in an election.
    pub async fn received_ballot(
        &self,
        election_event_id: &str,
        election_id: &str,
        voter_id: &str,
        ballot_hash: &str,
    ) -> Result<Option<ReceivedBallot>> {
        self.client()
            .await?
            .query_opt(
                &format!("SELECT {RECEIVED_COLUMNS} FROM ballot_box_received WHERE {BY_HASH}"),
                &[&election_event_id, &election_id, &voter_id, &ballot_hash],
            )
            .await
            .context("Error reading the received ballot")?
            .as_ref()
            .map(received_ballot)
            .transpose()
    }

    /// The voter's received ballot with this short Ballot ID in an election, whoever
    /// else's ballot has it.
    /// Resolve authenticated ownership in the receipt read itself. The private
    /// identity is a query parameter only; returned ballot rows keep the pseudonym.
    pub async fn received_ballot_for_owner(
        &self,
        event: &str,
        election: &str,
        area: &str,
        authenticated_voter: &str,
        ballot_id: &str,
        mode: BallotIdentity,
    ) -> Result<Option<ReceivedBallot>> {
        let owner = match mode {
            BallotIdentity::VoterId => "$3",
            BallotIdentity::Pseudonym => {
                "(SELECT p.pseudonym FROM sequent_backend.voter_pseudonym p
                JOIN sequent_backend.ballot_identity i USING(election_event_id)
                WHERE p.election_event_id=$1::text::uuid AND p.voter_id=$3
                    AND i.mode='pseudonym' AND i.mapping_purged_at IS NULL)"
            }
        };
        self.client()
            .await?
            .query_opt(
                &format!(
                    "SELECT {RECEIVED_COLUMNS} FROM ballot_box_received
                WHERE election_event_id=$1::text::uuid AND election_id=$2::text::uuid
                    AND voter_id={owner} AND ballot_id=$4 AND area_id=$5::text::uuid"
                ),
                &[&event, &election, &authenticated_voter, &ballot_id, &area],
            )
            .await
            .context("Error reading the authenticated owner's receipt")?
            .as_ref()
            .map(received_ballot)
            .transpose()
    }

    pub async fn received_ballot_by_id(
        &self,
        election_event_id: &str,
        election_id: &str,
        voter_id: &str,
        ballot_id: &str,
    ) -> Result<Option<ReceivedBallot>> {
        self.client()
            .await?
            .query_opt(
                &format!(
                    "SELECT {RECEIVED_COLUMNS} FROM ballot_box_received \
                     WHERE election_event_id = $1::text::uuid AND ballot_id = $4 \
                       AND election_id = $2::text::uuid AND voter_id = $3"
                ),
                &[&election_event_id, &election_id, &voter_id, &ballot_id],
            )
            .await
            .context("Error reading the received ballot")?
            .as_ref()
            .map(received_ballot)
            .transpose()
    }

    /// The voter's cast received ballots in an election whose short Ballot ID
    /// matches, with their stored ballots, in acceptance order.
    pub async fn received_cast_ballots(
        &self,
        election_event_id: &str,
        voter_id: &str,
        election_id: &str,
        ballot_id: BallotIdMatch<'_>,
    ) -> Result<Vec<ReceivedCastBallot>> {
        let (condition, value) = match ballot_id {
            BallotIdMatch::Exact(value) => ("r.ballot_id = $4", value),
            BallotIdMatch::Prefix(value) => ("starts_with(r.ballot_id, $4)", value),
            BallotIdMatch::Any => ("length($4::text) >= 0", ""),
        };
        let rows = self
            .client()
            .await?
            .query(
                &format!(
                    "SELECT r.ballot_id, b.id::text, b.ballot_id, b.election_id::text, \
                            b.area_id::text, b.voter_id, b.status, b.voting_channel, \
                            (extract(epoch FROM b.accepted_at) * 1000000)::bigint, b.content \
                     FROM ballot_box_received r \
                     JOIN ballot_box_ballot b \
                       ON b.election_event_id = r.election_event_id AND b.ballot_id = r.ballot_hash \
                     WHERE r.election_event_id = $1::text::uuid AND r.voter_id = $2 \
                       AND r.election_id = $3::text::uuid AND r.status = $5 AND {condition} \
                     ORDER BY b.seq"
                ),
                &[
                    &election_event_id,
                    &voter_id,
                    &election_id,
                    &value,
                    &ReceivedStatus::Cast.to_string(),
                ],
            )
            .await
            .context("Error looking up the voter's cast received ballots")?;
        rows.iter()
            .map(|row| {
                let status: String = row.try_get(6)?;
                Ok(ReceivedCastBallot {
                    received_ballot_id: row.try_get(0)?,
                    ballot: BallotContent {
                        ballot: StoredBallot {
                            id: row.try_get(1)?,
                            ballot_id: row.try_get(2)?,
                            election_id: row.try_get(3)?,
                            area_id: row.try_get(4)?,
                            voter_id: row.try_get(5)?,
                            status: status
                                .parse()
                                .map_err(|_| anyhow!("Unknown ballot status {status:?}"))?,
                            voting_channel: row.try_get(7)?,
                            accepted_at: row.try_get(8)?,
                        },
                        content: row.try_get(9)?,
                    },
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_have_the_names_the_schema_checks() {
        let schema = include_str!("../../schema.sql");
        for (status, name) in [
            (ReceivedStatus::Received, "received"),
            (ReceivedStatus::Cast, "cast"),
            (ReceivedStatus::Audited, "audited"),
        ] {
            assert_eq!(status.to_string(), name);
            assert_eq!(name.parse::<ReceivedStatus>().unwrap(), status);
        }
        assert!(schema.contains("CHECK (status IN ('received', 'cast', 'audited'))"));
        assert!(schema.contains("AND (cast_signature IS NULL OR status = 'cast')"));
    }
}
