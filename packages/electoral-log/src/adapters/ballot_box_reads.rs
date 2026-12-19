// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Reads of the ballot box for voters, administrators and reports. Counts and
//! statistics cover valid ballots.

use super::ballot_box::{canonical_uuid, BallotStatus};
use super::postgres::PostgresStore;
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use tokio_postgres::Row;
use uuid::Uuid;

/// A stored ballot, without its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBallot {
    pub id: String,
    pub ballot_id: String,
    pub election_id: String,
    pub area_id: String,
    pub voter_id: String,
    pub status: BallotStatus,
    pub voting_channel: String,
    /// Microseconds since the epoch.
    pub accepted_at: i64,
}

/// A stored ballot with its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BallotContent {
    pub ballot: StoredBallot,
    pub content: String,
}

/// Which ballot IDs a lookup matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BallotIdMatch<'a> {
    /// This ballot ID.
    Exact(&'a str),
    /// Ballot IDs that start with these characters.
    Prefix(&'a str),
}

/// Valid ballots in one time bucket and voting channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BucketCount {
    /// Start of the bucket, as `YYYY-MM-DDTHH:MM:SS` in the requested time zone.
    pub bucket: String,
    /// Day of the bucket, as `YYYY-MM-DD`.
    pub day: String,
    pub channel: String,
    pub count: i64,
}

/// Time buckets to count ballots in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BucketRange<'a> {
    /// `minute`, `hour` or `day`.
    pub resolution: &'a str,
    /// Time zone the buckets are in, as PostgreSQL names it.
    pub time_zone: &'a str,
    /// First and last time, as `YYYY-MM-DD HH:MM:SS[.ffffff]` in that time zone.
    /// Ignored when `last_buckets` is set.
    pub start: &'a str,
    pub end: &'a str,
    /// The latest this many buckets, up to now.
    pub last_buckets: Option<i32>,
}

/// Valid ballots cast from one IP address and country in one election.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpBallots {
    pub ip: String,
    pub country: String,
    pub election_id: String,
    /// The voter of each ballot.
    pub voter_ids: Vec<String>,
    pub count: i64,
}

/// Filters of `ballots_by_ip`; patterns are SQL `ILIKE` patterns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IpBallotsFilter<'a> {
    pub ip_pattern: Option<&'a str>,
    pub country_pattern: Option<&'a str>,
    /// Only these elections' ballots; `None`, every election's.
    pub elections: Option<&'a [String]>,
    pub limit: i64,
    pub offset: i64,
}

/// A voter's ballots in one election that were not rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoterVotes {
    pub voter_id: String,
    pub election_id: String,
    pub votes: i64,
    /// Microseconds since the epoch.
    pub last_voted_at: i64,
}

/// A counted ballot as its receipt shows it, and the area it was cast in:
/// nothing about its voter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountedReceipt {
    pub ballot_id: String,
    pub area_id: String,
}

/// Valid ballots and the voters who cast them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Participation {
    pub ballots: i64,
    pub voters: i64,
}

/// When a voter's earliest valid ballot in an election, among those read, was cast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstValidVote {
    pub election_id: String,
    pub voter_id: String,
    /// Microseconds since the epoch.
    pub accepted_at: i64,
}

/// The voters' earliest valid ballots after a sequence number, and where the next
/// read starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstValidVotes {
    pub votes: Vec<FirstValidVote>,
    /// The `after_seq` of the next read.
    pub next_seq: i64,
}

/// An election (or one of its ballot areas) belonging to an aggregate scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FirstVoteScope {
    pub scope: i32,
    pub election_id: Uuid,
    pub area_id: Option<Uuid>,
}

/// The only outputs of the private timeline query; no voter, pseudonym or exact cast time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstVoteHour {
    pub scope: i32,
    pub start: DateTime<Utc>,
    pub voters: i64,
}

// Subtract the elapsed wall time within the local hour from the original instant.
// Unlike converting a truncated wall time back to UTC, this preserves both hours
// when clocks repeat a local hour.
const PRIVATE_FIRST_VOTE_HOURS: &str = "
    WITH scopes(scope, election_id, area_id) AS (
        SELECT * FROM unnest($2::int[], $3::uuid[], $4::uuid[])
    ), watermark AS (
        SELECT min(seq) AS pending_seq FROM ballot_box_pending WHERE election_event_id = $1
    ), first_votes AS (
        SELECT s.scope, min(b.accepted_at) AS at
        FROM ballot_box_ballot b
        JOIN sequent_backend.ballot_identity i USING (election_event_id)
        JOIN scopes s ON b.election_id = s.election_id
                     AND (s.area_id IS NULL OR b.area_id = s.area_id)
        CROSS JOIN watermark
        WHERE b.election_event_id = $1 AND i.mode = 'pseudonym' AND b.status = 'valid'
          AND (watermark.pending_seq IS NULL OR b.seq < watermark.pending_seq)
        GROUP BY s.scope, b.voter_id
    )
    SELECT scope, at - (local_at - date_trunc('hour', local_at)) AS bucket, count(*)
    FROM (SELECT scope, at, at AT TIME ZONE $5 AS local_at FROM first_votes) h
    GROUP BY scope, bucket ORDER BY scope, bucket";

/// What a check of a ballot's inclusion in a tally reads of a ballot cast
/// directly, without a receipt the ballot box signed: where it was cast, its
/// Ballot ID (the full ballot hash), its stored form and its status. Never
/// the voter, the row, its sequence, channel, time or network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectCastEvidence {
    pub election_id: String,
    pub area_id: String,
    /// The full ballot hash the ballot was cast under.
    pub ballot_id: String,
    pub format: String,
    pub content: String,
    pub status: BallotStatus,
}

/// The columns of [`DirectCastEvidence`], in its order: no `voter_id`.
pub(crate) const DIRECT_CAST_EVIDENCE_COLUMNS: &str =
    "b.election_id::text, b.area_id::text, b.ballot_id, b.format, b.content, b.status";

fn direct_cast_evidence(row: &Row) -> Result<DirectCastEvidence> {
    let status: String = row.try_get(5)?;
    Ok(DirectCastEvidence {
        election_id: row.try_get(0)?,
        area_id: row.try_get(1)?,
        ballot_id: row.try_get(2)?,
        format: row.try_get(3)?,
        content: row.try_get(4)?,
        status: status
            .parse()
            .map_err(|_| anyhow!("Unknown ballot status {status:?}"))?,
    })
}

const STORED_BALLOT: &str = "id::text, ballot_id, election_id::text, area_id::text, voter_id, \
     status, voting_channel, (extract(epoch FROM accepted_at) * 1000000)::bigint";

const VALID: &str = "valid";

/// The statement kind of every cast-vote record, voter-ID or pseudonymous:
/// `StatementType::CastVote`.
const CAST_VOTE: &str = "CastVote";

/// [`PostgresStore::unrecorded_count`]: `$1` board, `$2` event, `$3` election, `$4`
/// area, `$5` the cast-vote statement kind. Each ballot is looked up by its delivery
/// ID, as the sequencer wrote it, through the board's unique index.
const UNRECORDED: &str = "SELECT count(*) FROM ballot_box_ballot b \
     LEFT JOIN ballot_box_received r \
       ON r.election_event_id = b.election_event_id AND r.election_id = b.election_id \
      AND r.voter_id = b.voter_id AND r.ballot_hash = b.ballot_id AND r.status = 'cast' \
     WHERE b.election_event_id = $2::text::uuid AND b.election_id = $3::text::uuid \
       AND b.area_id = $4::text::uuid \
       AND NOT EXISTS (SELECT 1 FROM ballot_box_pending p \
                       WHERE p.election_event_id = b.election_event_id AND p.seq = b.seq) \
       AND NOT EXISTS (SELECT 1 FROM electoral_log_messages m \
                       WHERE m.board_name = $1 \
                         AND m.delivery_id = 'ballot-box:' || b.election_event_id::text \
                                             || ':' || b.seq::text \
                         AND m.statement_kind = $5 \
                         AND m.election_id = b.election_id::text \
                         AND ((m.area_id = b.area_id::text AND m.ballot_id = b.ballot_id) \
                              OR (m.area_id IS NULL AND m.ballot_id = r.ballot_id)))";

/// [`PostgresStore::orphaned_records_count`]: `$1` board, `$2` event, `$3` the cast-vote
/// statement kind. One pass over the board's cast-vote records, by the index of cast
/// votes, each looked up by its sequence number in the ballot box.
const ORPHANED: &str = "SELECT count(*) FROM electoral_log_messages m \
     WHERE m.board_name = $1 AND m.statement_kind = $3 \
       AND m.delivery_id LIKE 'ballot-box:%' \
       AND split_part(m.delivery_id, ':', 2) = $2 \
       AND NOT EXISTS (SELECT 1 FROM ballot_box_ballot b \
                       WHERE b.election_event_id = $2::text::uuid \
                         AND b.seq = CASE WHEN split_part(m.delivery_id, ':', 3) ~ '^[0-9]{1,18}$' \
                                          THEN split_part(m.delivery_id, ':', 3)::bigint END)";
const PENDING: &str = "pending";
const REJECTED: &str = "rejected";

/// Seconds after a ballot's `accepted_at` by which every vote that took a lower
/// sequence number has committed or failed. A vote is one statement, which takes
/// its number after `accepted_at` and ends well within half of this; a vote that
/// took a lower number started before this ballot's vote ended, so it has ended
/// too.
pub const SEQUENCE_SETTLED_SECS: f64 = 60.0;

/// Query of the tally input of an election's area, as rows `(voter_id, content,
/// voting_channel)`: each voter's latest valid ballot among those the sequencer has
/// appended to the board, ordered by voter ID. The IDs are checked and written as
/// literals, so that the query can be streamed with `COPY`, which takes no
/// parameters.
pub fn tally_ballots_query(
    election_event_id: &str,
    election_id: &str,
    area_id: &str,
) -> Result<String> {
    let event = canonical_uuid(election_event_id)?;
    let election = canonical_uuid(election_id)?;
    let area = canonical_uuid(area_id)?;
    Ok(format!(
        "SELECT DISTINCT ON (b.voter_id) b.voter_id, b.content, b.voting_channel \
         FROM ballot_box_ballot b \
         WHERE b.election_event_id = '{event}' AND b.election_id = '{election}' \
           AND b.area_id = '{area}' AND b.status = '{VALID}' \
           AND NOT EXISTS (SELECT 1 FROM ballot_box_pending p \
                           WHERE p.election_event_id = b.election_event_id AND p.seq = b.seq) \
         ORDER BY b.voter_id, b.seq DESC"
    ))
}

/// [`tally_ballots_query`] with each ballot's Ballot ID and format, as rows
/// `(voter_id, content, voting_channel, ballot_id, format)`: what opening a
/// ballot sealed to its event's key needs to rebuild its associated data.
pub fn tally_ballots_with_ids_query(
    election_event_id: &str,
    election_id: &str,
    area_id: &str,
) -> Result<String> {
    let event = canonical_uuid(election_event_id)?;
    let election = canonical_uuid(election_id)?;
    let area = canonical_uuid(area_id)?;
    Ok(format!(
        "SELECT DISTINCT ON (b.voter_id) b.voter_id, b.content, b.voting_channel, b.ballot_id, \
                b.format \
         FROM ballot_box_ballot b \
         WHERE b.election_event_id = '{event}' AND b.election_id = '{election}' \
           AND b.area_id = '{area}' AND b.status = '{VALID}' \
           AND NOT EXISTS (SELECT 1 FROM ballot_box_pending p \
                           WHERE p.election_event_id = b.election_event_id AND p.seq = b.seq) \
         ORDER BY b.voter_id, b.seq DESC"
    ))
}

fn stored_ballot(row: &Row) -> Result<StoredBallot> {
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
    /// A voter's ballots in an election event, in acceptance order.
    pub async fn voter_ballots(
        &self,
        election_event_id: &str,
        voter_id: &str,
    ) -> Result<Vec<StoredBallot>> {
        let rows = self
            .client()
            .await?
            .query(
                &format!(
                    "SELECT {STORED_BALLOT} FROM ballot_box_ballot \
                     WHERE election_event_id = $1::text::uuid AND voter_id = $2 \
                     ORDER BY seq"
                ),
                &[&election_event_id, &voter_id],
            )
            .await
            .context("Error reading the voter's ballots")?;
        rows.iter().map(stored_ballot).collect()
    }

    /// A voter's ballots in an election whose ID matches, with their content.
    pub async fn voter_ballot_contents(
        &self,
        election_event_id: &str,
        voter_id: &str,
        election_id: &str,
        ballot_id: BallotIdMatch<'_>,
    ) -> Result<Vec<BallotContent>> {
        let (condition, value) = match ballot_id {
            BallotIdMatch::Exact(value) => ("ballot_id = $4", value),
            BallotIdMatch::Prefix(value) => ("starts_with(ballot_id, $4)", value),
        };
        let rows = self
            .client()
            .await?
            .query(
                &format!(
                    "SELECT {STORED_BALLOT}, content FROM ballot_box_ballot \
                     WHERE election_event_id = $1::text::uuid AND voter_id = $2 \
                       AND election_id = $3::text::uuid AND {condition} \
                     ORDER BY seq"
                ),
                &[&election_event_id, &voter_id, &election_id, &value],
            )
            .await
            .context("Error looking up the voter's ballots")?;
        rows.iter()
            .map(|row| {
                Ok(BallotContent {
                    ballot: stored_ballot(row)?,
                    content: row.try_get(8)?,
                })
            })
            .collect()
    }

    /// Voters with a valid ballot, by the voting channel of their latest one,
    /// among the ballots of `elections` (`None`: every election).
    pub async fn voters_by_channel(
        &self,
        election_event_id: &str,
        elections: Option<&[String]>,
    ) -> Result<Vec<(String, i64)>> {
        let rows = self
            .client()
            .await?
            .query(
                "WITH latest AS ( \
                     SELECT DISTINCT ON (voter_id) voting_channel \
                     FROM ballot_box_ballot \
                     WHERE election_event_id = $1::text::uuid AND status = $3 \
                       AND ($2::text[] IS NULL OR election_id = ANY($2::text[]::uuid[])) \
                     ORDER BY voter_id, seq DESC \
                 ) \
                 SELECT voting_channel, count(*) FROM latest GROUP BY 1 ORDER BY 1",
                &[&election_event_id, &elections, &VALID],
            )
            .await
            .context("Error counting voters by channel")?;
        rows.iter()
            .map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
            .collect()
    }

    /// Valid ballots of `elections` (`None`: every election) per time bucket and
    /// voting channel. Every bucket of the range is listed; one without ballots has
    /// `default_channel` and a count of 0.
    pub async fn ballots_per_bucket(
        &self,
        election_event_id: &str,
        elections: Option<&[String]>,
        range: &BucketRange<'_>,
        default_channel: &str,
    ) -> Result<Vec<BucketCount>> {
        let rows = self
            .client()
            .await?
            .query(
                r#"
                WITH resolution AS (
                    SELECT CASE $6::text
                        WHEN 'minute' THEN interval '1 minute'
                        WHEN 'hour' THEN interval '1 hour'
                        ELSE interval '1 day'
                    END AS bucket_interval
                ),
                range_bounds AS (
                    SELECT
                        CASE
                            WHEN $7::integer IS NULL THEN date_trunc($6::text, $3::text::timestamp)
                            ELSE date_trunc($6::text, CURRENT_TIMESTAMP AT TIME ZONE $5::text)
                                - bucket_interval * ($7::integer - 1)
                        END AS start_bucket,
                        CASE
                            WHEN $7::integer IS NULL THEN date_trunc($6::text, $4::text::timestamp)
                            ELSE date_trunc($6::text, CURRENT_TIMESTAMP AT TIME ZONE $5::text)
                        END AS end_bucket,
                        bucket_interval
                    FROM resolution
                )
                SELECT
                    to_char(series.bucket, 'YYYY-MM-DD"T"HH24:MI:SS'),
                    to_char(series.bucket, 'YYYY-MM-DD'),
                    COALESCE(b.voting_channel, $8::text) AS channel,
                    count(b.seq)
                FROM range_bounds bounds
                CROSS JOIN LATERAL generate_series(
                    bounds.start_bucket, bounds.end_bucket, bounds.bucket_interval
                ) AS series(bucket)
                LEFT JOIN ballot_box_ballot b
                    ON b.election_event_id = $1::text::uuid
                    AND ($2::text[] IS NULL OR b.election_id = ANY($2::text[]::uuid[]))
                    AND b.status = $9
                    AND date_trunc($6::text, b.accepted_at AT TIME ZONE $5::text) = series.bucket
                    AND (b.accepted_at AT TIME ZONE $5::text) >= bounds.start_bucket
                    AND (b.accepted_at AT TIME ZONE $5::text)
                        < bounds.end_bucket + bounds.bucket_interval
                GROUP BY series.bucket, COALESCE(b.voting_channel, $8::text)
                ORDER BY series.bucket, channel
                "#,
                &[
                    &election_event_id,
                    &elections,
                    &range.start,
                    &range.end,
                    &range.time_zone,
                    &range.resolution,
                    &range.last_buckets,
                    &default_channel,
                    &VALID,
                ],
            )
            .await
            .context("Error counting ballots per time bucket")?;
        rows.iter()
            .map(|row| {
                Ok(BucketCount {
                    bucket: row.try_get(0)?,
                    day: row.try_get(1)?,
                    channel: row.try_get(2)?,
                    count: row.try_get(3)?,
                })
            })
            .collect()
    }

    /// Valid ballots grouped by IP address, country and election, most first.
    /// Ballots without an IP address or country are left out.
    pub async fn ballots_by_ip(
        &self,
        election_event_id: &str,
        filter: &IpBallotsFilter<'_>,
    ) -> Result<Vec<IpBallots>> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT voter_ip, voter_country, election_id::text, array_agg(voter_id ORDER BY seq), \
                        count(*) AS ballots \
                 FROM ballot_box_ballot \
                 WHERE election_event_id = $1::text::uuid AND status = $7 \
                   AND voter_ip IS NOT NULL AND voter_country IS NOT NULL \
                   AND ($2::text IS NULL OR voter_ip ILIKE $2) \
                   AND ($3::text IS NULL OR voter_country ILIKE $3) \
                   AND ($4::text[] IS NULL OR election_id = ANY($4::text[]::uuid[])) \
                 GROUP BY voter_ip, voter_country, election_id \
                 ORDER BY ballots DESC, voter_ip, voter_country, election_id \
                 LIMIT $5 OFFSET $6",
                &[
                    &election_event_id,
                    &filter.ip_pattern,
                    &filter.country_pattern,
                    &filter.elections,
                    &filter.limit,
                    &filter.offset,
                    &VALID,
                ],
            )
            .await
            .context("Error counting ballots by IP address")?;
        rows.iter()
            .map(|row| {
                Ok(IpBallots {
                    ip: row.try_get(0)?,
                    country: row.try_get(1)?,
                    election_id: row.try_get(2)?,
                    voter_ids: row.try_get(3)?,
                    count: row.try_get(4)?,
                })
            })
            .collect()
    }

    /// For each of these voters and each election they voted in, their ballots that
    /// were not rejected and when they cast the latest.
    pub async fn votes_of_voters(
        &self,
        election_event_id: &str,
        voter_ids: &[String],
        election_id: Option<&str>,
    ) -> Result<Vec<VoterVotes>> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT voter_id, election_id::text, count(*), \
                        (extract(epoch FROM max(accepted_at)) * 1000000)::bigint \
                 FROM ballot_box_ballot \
                 WHERE election_event_id = $1::text::uuid AND voter_id = ANY($2) \
                   AND ($3::text IS NULL OR election_id = $3::text::uuid) AND status <> $4 \
                 GROUP BY voter_id, election_id",
                &[&election_event_id, &voter_ids, &election_id, &REJECTED],
            )
            .await
            .context("Error counting the voters' ballots")?;
        rows.iter()
            .map(|row| {
                Ok(VoterVotes {
                    voter_id: row.try_get(0)?,
                    election_id: row.try_get(1)?,
                    votes: row.try_get(2)?,
                    last_voted_at: row.try_get(3)?,
                })
            })
            .collect()
    }

    /// The voters with at least one valid ballot in an election, each once,
    /// in voter order: the population `participation` counts. It reads no
    /// ballot content, time or channel, so a list of voters built from it
    /// cannot place a voter's ballot in time.
    pub async fn accepted_voters(
        &self,
        election_event_id: &str,
        election_id: &str,
    ) -> Result<Vec<String>> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT DISTINCT voter_id FROM ballot_box_ballot \
                 WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid \
                   AND status = $3 \
                 ORDER BY voter_id",
                &[&election_event_id, &election_id, &VALID],
            )
            .await
            .context("Error reading the voters with a valid ballot")?;
        rows.iter().map(|row| Ok(row.try_get(0)?)).collect()
    }

    /// The ballots an election's tally counts (each voter's latest valid
    /// ballot the sequencer has appended), as their receipts show them: the
    /// receipt's Ballot ID when the ballot was cast with a signed receipt,
    /// else the stored one, with the area it was cast in. Ordered by Ballot
    /// ID, which follows from a hash: never by voter, time or channel, and
    /// no voter is read out.
    pub async fn counted_receipts(
        &self,
        election_event_id: &str,
        election_id: &str,
    ) -> Result<Vec<CountedReceipt>> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT COALESCE(r.ballot_id, counted.ballot_id) AS receipt_id, \
                        counted.area_id::text \
                 FROM (SELECT DISTINCT ON (b.voter_id) b.election_event_id, b.ballot_id, \
                              b.area_id \
                       FROM ballot_box_ballot b \
                       WHERE b.election_event_id = $1::text::uuid \
                         AND b.election_id = $2::text::uuid AND b.status = $3 \
                         AND NOT EXISTS (SELECT 1 FROM ballot_box_pending p \
                                         WHERE p.election_event_id = b.election_event_id \
                                           AND p.seq = b.seq) \
                       ORDER BY b.voter_id, b.seq DESC) counted \
                 LEFT JOIN ballot_box_received r \
                   ON r.election_event_id = counted.election_event_id \
                  AND r.ballot_hash = counted.ballot_id AND r.status = 'cast' \
                 ORDER BY receipt_id",
                &[&election_event_id, &election_id, &VALID],
            )
            .await
            .context("Error reading the Ballot IDs of the counted ballots")?;
        rows.iter()
            .map(|row| {
                Ok(CountedReceipt {
                    ballot_id: row.try_get(0)?,
                    area_id: row.try_get(1)?,
                })
            })
            .collect()
    }

    /// The ballot of an election event, in one of `election_ids`, stored
    /// under Ballot ID `ballot_id` (a full ballot hash) and cast directly:
    /// no received ballot of the event has that ballot hash, so no receipt
    /// the ballot box signed names it. A Ballot ID is unique in its event, so
    /// there is at most one. Never reads who cast it.
    pub async fn direct_cast_evidence_in_event(
        &self,
        election_event_id: &str,
        election_ids: &[String],
        ballot_id: &str,
    ) -> Result<Option<DirectCastEvidence>> {
        self.client()
            .await?
            .query_opt(
                &format!(
                    "SELECT {DIRECT_CAST_EVIDENCE_COLUMNS} FROM ballot_box_ballot b \
                     WHERE b.election_event_id = $1::text::uuid AND b.ballot_id = $2 \
                       AND b.election_id::text = ANY($3) \
                       AND NOT EXISTS (SELECT 1 FROM ballot_box_received r \
                                       WHERE r.election_event_id = b.election_event_id \
                                         AND r.ballot_hash = b.ballot_id)"
                ),
                &[&election_event_id, &ballot_id, &election_ids],
            )
            .await
            .context("Error reading the direct cast evidence")?
            .as_ref()
            .map(direct_cast_evidence)
            .transpose()
    }

    /// Valid ballots of an event, or of one of its elections, and their voters;
    /// those cast in one area when `area_id` names it.
    pub async fn participation(
        &self,
        election_event_id: &str,
        election_id: Option<&str>,
        area_id: Option<&str>,
    ) -> Result<Participation> {
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT count(*), count(DISTINCT voter_id) FROM ballot_box_ballot \
                 WHERE election_event_id = $1::text::uuid AND status = $3 \
                   AND ($2::text IS NULL OR election_id = $2::text::uuid) \
                   AND ($4::text IS NULL OR area_id = $4::text::uuid)",
                &[&election_event_id, &election_id, &VALID, &area_id],
            )
            .await
            .context("Error counting participation")?;
        Ok(Participation {
            ballots: row.try_get(0)?,
            voters: row.try_get(1)?,
        })
    }
}

impl PostgresStore {
    /// Distinct pseudonymous voters by the hour of their first valid cast in
    /// each scope, independent of revotes, contests and the display date range.
    /// A cast becomes visible once the sequencer reaches it, as for the
    /// existing first-vote projection; its bucket remains its acceptance hour.
    /// All minima and grouping by pseudonym stay in this event's ballot DB.
    pub async fn private_first_vote_hours(
        &self,
        event: Uuid,
        time_zone: &str,
        scopes: &[FirstVoteScope],
    ) -> Result<Vec<FirstVoteHour>> {
        if scopes.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = scopes.iter().map(|scope| scope.scope).collect();
        let elections: Vec<_> = scopes.iter().map(|scope| scope.election_id).collect();
        let areas: Vec<_> = scopes.iter().map(|scope| scope.area_id).collect();
        let rows = self
            .client()
            .await?
            .query(
                PRIVATE_FIRST_VOTE_HOURS,
                &[&event, &ids, &elections, &areas, &time_zone],
            )
            .await
            .context("Could not count private first votes by hour")?;
        rows.iter()
            .map(|row| {
                Ok(FirstVoteHour {
                    scope: row.try_get(0)?,
                    start: row.try_get(1)?,
                    voters: row.try_get(2)?,
                })
            })
            .collect()
    }

    /// Each voter's earliest valid ballot per election among an event's ballots with
    /// a sequence number above `after_seq`, 0 to read them all, for monitoring. The
    /// read stops below the first ballot still waiting for the sequencer. The next
    /// one starts there, or lower: never above a ballot accepted less than
    /// [`SEQUENCE_SETTLED_SECS`] ago, since a vote still running may hold a lower
    /// sequence number, which a later read finds once that vote commits. A ballot
    /// whose status became valid later may be left out: a read from 0 counts it.
    pub async fn first_valid_votes(
        &self,
        election_event_id: &str,
        after_seq: i64,
    ) -> Result<FirstValidVotes> {
        let client = self.client().await?;
        let bounds = client
            .query_one(
                "SELECT GREATEST($2, read_to), GREATEST($2, LEAST(read_to, settled)) \
                 FROM (SELECT coalesce( \
                           (SELECT min(seq) - 1 FROM ballot_box_pending \
                            WHERE election_event_id = $1::text::uuid), \
                           (SELECT max(seq) FROM ballot_box_ballot \
                            WHERE election_event_id = $1::text::uuid), \
                           $2) AS read_to, \
                         coalesce( \
                           (SELECT max(seq) FROM ballot_box_ballot \
                            WHERE election_event_id = $1::text::uuid \
                              AND accepted_at <= now() - make_interval(secs => $3)), \
                           $2) AS settled) AS bounds",
                &[&election_event_id, &after_seq, &SEQUENCE_SETTLED_SECS],
            )
            .await
            .context("Error reading the ballot box's sequence")?;
        let (read_to, next_seq): (i64, i64) = (bounds.try_get(0)?, bounds.try_get(1)?);
        let rows = client
            .query(
                "SELECT election_id::text, voter_id, \
                        (extract(epoch FROM min(accepted_at)) * 1000000)::bigint \
                 FROM ballot_box_ballot \
                 WHERE election_event_id = $1::text::uuid AND seq > $2 AND seq <= $3 \
                   AND status = $4 \
                 GROUP BY election_id, voter_id",
                &[&election_event_id, &after_seq, &read_to, &VALID],
            )
            .await
            .context("Error reading the voters' first valid ballots")?;
        Ok(FirstValidVotes {
            votes: rows
                .iter()
                .map(|row| {
                    Ok(FirstValidVote {
                        election_id: row.try_get(0)?,
                        voter_id: row.try_get(1)?,
                        accepted_at: row.try_get(2)?,
                    })
                })
                .collect::<Result<_>>()?,
            next_seq,
        })
    }
}

/// Checks before an election's area is tallied.
impl PostgresStore {
    /// Accepted ballots of an election's area that the sequencer has not appended
    /// to the board yet.
    pub async fn unsequenced_count(
        &self,
        election_event_id: &str,
        election_id: &str,
        area_id: &str,
    ) -> Result<i64> {
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT (SELECT count(*) FROM ballot_box_pending p
                 JOIN ballot_box_ballot b
                   ON b.election_event_id = p.election_event_id AND b.seq = p.seq
                 WHERE p.election_event_id = $1::text::uuid
                   AND b.election_id = $2::text::uuid AND b.area_id = $3::text::uuid)
                 + (SELECT count(*) FROM sequent_backend.ballot_evidence_pending p
                    JOIN ballot_box_received r ON r.election_event_id = p.election_event_id AND r.id = p.received_id
                    WHERE p.election_event_id = $1::text::uuid
                      AND r.election_id = $2::text::uuid AND r.area_id = $3::text::uuid)",
                &[&election_event_id, &election_id, &area_id],
            )
            .await
            .context("Error counting the ballots waiting for the sequencer")?;
        Ok(row.try_get(0)?)
    }

    /// Ballots of an election's area whose outcome is still pending.
    pub async fn pending_status_count(
        &self,
        election_event_id: &str,
        election_id: &str,
        area_id: &str,
    ) -> Result<i64> {
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT count(*) FROM ballot_box_ballot \
                 WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid \
                   AND area_id = $3::text::uuid AND status = $4",
                &[&election_event_id, &election_id, &area_id, &PENDING],
            )
            .await
            .context("Error counting the ballots with a pending outcome")?;
        Ok(row.try_get(0)?)
    }

    /// Ballots of an election's area, in any status, that the sequencer appended, by
    /// its queue, but that don't match a cast-vote record on the board: none is stored
    /// under the ballot's delivery ID, or it names another election, area or Ballot ID.
    /// A ballot deleted from the board, never written to it, or changed, moved or
    /// replaced in the ballot box since is one.
    ///
    /// The record's election, area and Ballot ID are fields of its leaf commitment, so
    /// changing them breaks the board's Merkle root. A voter-ID record names the
    /// ballot's area and its Ballot ID. A pseudonymous record names no area, and its
    /// Ballot ID is the short one of the receipt of the received ballot the vote cast.
    pub async fn unrecorded_count(
        &self,
        board: &str,
        election_event_id: &str,
        election_id: &str,
        area_id: &str,
    ) -> Result<i64> {
        let row = self
            .client()
            .await?
            .query_one(
                UNRECORDED,
                &[
                    &board,
                    &election_event_id,
                    &election_id,
                    &area_id,
                    &CAST_VOTE,
                ],
            )
            .await
            .context("Error checking the ballots' cast-vote records")?;
        Ok(row.try_get(0)?)
    }

    /// Cast-vote records of an election event's ballots on its board whose ballot is
    /// not in the event's ballot box: deleted from it, or never stored. With
    /// [`Self::unrecorded_count`] of every box, the board's cast-vote records and the
    /// stored ballots are then the same ballots.
    pub async fn orphaned_records_count(
        &self,
        board: &str,
        election_event_id: &str,
    ) -> Result<i64> {
        let event = canonical_uuid(election_event_id)?;
        let row = self
            .client()
            .await?
            .query_one(ORPHANED, &[&board, &event, &CAST_VOTE])
            .await
            .context("Error checking the cast-vote records' ballots")?;
        Ok(row.try_get(0)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cast_vote_kind_is_the_statement_type_s() {
        assert_eq!(
            CAST_VOTE,
            crate::messages::statement::StatementType::CastVote.to_string()
        );
    }

    #[test]
    fn direct_cast_evidence_never_reads_the_voter_or_where_they_voted_from() {
        let columns: Vec<&str> = DIRECT_CAST_EVIDENCE_COLUMNS
            .split(',')
            .map(|column| {
                column
                    .trim()
                    .trim_start_matches("b.")
                    .trim_end_matches("::text")
            })
            .collect();
        assert_eq!(
            columns,
            [
                "election_id",
                "area_id",
                "ballot_id",
                "format",
                "content",
                "status",
            ]
        );
    }

    #[test]
    fn the_sealed_tally_query_adds_ids_and_formats_to_the_same_selection() {
        let event = "0E4A8A3B-2F37-4B4F-A6D3-5D2C9F1E7B40";
        let election = "a3d9b7f2-1c64-4e0a-8b5e-9f7c2d1a6e83";
        let area = "c8e1f4a7-6b2d-4f93-a0c5-3e9d8b7a1f62";
        let plain = tally_ballots_query(event, election, area).unwrap();
        let sealed = tally_ballots_with_ids_query(event, election, area).unwrap();
        assert!(sealed.starts_with(
            "SELECT DISTINCT ON (b.voter_id) b.voter_id, b.content, b.voting_channel, b.ballot_id, b.format FROM"
        ));
        // The same rows: everything after the selected columns is the plain query's.
        let tail = |query: &str| query[query.find("FROM").unwrap()..].to_string();
        assert_eq!(tail(&sealed), tail(&plain));
        assert!(sealed.contains("'0e4a8a3b-2f37-4b4f-a6d3-5d2c9f1e7b40'"));
        for bad in ["x' OR '1'='1", "", "not-a-uuid"] {
            assert!(tally_ballots_with_ids_query(bad, election, area).is_err());
            assert!(tally_ballots_with_ids_query(event, bad, area).is_err());
            assert!(tally_ballots_with_ids_query(event, election, bad).is_err());
        }
    }
}
