// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The ballot box: cast votes stored only in the electoral log.
//!
//! A vote is accepted when its signed cast-vote record, carrying the ballot in its
//! ballot columns ([`crate::domain::BallotColumns`]), commits to one of its event's
//! ballot boards, in the transaction that counts it for its voter. No other table
//! holds a cast ballot: readers read the `cast_vote_records` view of the records.
//!
//! Each event spreads its voters over [`BALLOT_BOARDS`] boards, each voter always on
//! the same one, so that a voter's records keep their order. Appends to one board
//! take turns, so one appender per board and process takes the votes that arrived
//! meanwhile and handles them in one transaction ([`ballot_appender`]).

use super::ballot_box_received::ReceivedStatus;
use super::postgres::{append_in, PostgresStore};
use super::privacy::ForensicNetworkRecord;
use crate::domain::{BallotColumns, ElectoralLogMessage, LogEntry};
use crate::messages::message::{Message, SigningData};
use crate::messages::newtypes::{
    CastVoteHash, ElectionIdString, EventIdString, PseudonymHash, VoterCountryString,
    VoterIpString, VotingChannelString,
};
use crate::messages::statement::StatementBody;
use crate::ports::ElectoralLogStore;
use crate::signer::SharedSigner;
use anyhow::{anyhow, ensure, Context, Result};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use strum_macros::{Display, EnumString};
use tokio::sync::{mpsc, oneshot};
use tokio_postgres::error::SqlState;
use voting_crypto::hash::Hash;
use voting_crypto::RecordDeserialize;

/// Status of a cast ballot: the one its latest record gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
#[strum(serialize_all = "snake_case")]
pub enum BallotStatus {
    /// Counts as cast and goes to the tally.
    Valid,
    /// Counts as cast, waiting for an external confirmation such as Datafix's.
    Pending,
    /// Refused after acceptance; no longer counts as cast.
    Rejected,
}

/// A vote to accept.
#[derive(Debug, Clone)]
pub struct AcceptBallot<'a> {
    pub election_event_id: &'a str,
    pub election_id: &'a str,
    pub area_id: &'a str,
    pub voter_id: &'a str,
    pub ballot_id: &'a str,
    /// Name of the ballot's format, so that formats can coexist.
    pub format: &'a str,
    pub content: &'a str,
    pub voter_signature: Option<&'a [u8]>,
    /// Hash of the voter's ID, as in the cast-vote record.
    pub pseudonym_hash: &'a [u8],
    /// Hash of the ballot, as in the cast-vote record.
    pub ballot_hash: &'a [u8],
    pub voting_channel: &'a str,
    pub status: BallotStatus,
    pub voter_ip: Option<&'a str>,
    pub voter_country: Option<&'a str>,
    pub username: Option<&'a str>,
    /// Votes a voter may cast in the election; 0 means unlimited.
    pub allowed_votes: i32,
}

/// The received ballot a vote casts, with the cast the voter signed and the receipt
/// the ballot box signed for it.
#[derive(Debug, Clone)]
pub struct AcceptReceived<'a> {
    /// The receipt's short Ballot ID.
    pub ballot_id: &'a str,
    /// When the ballot was cast, as the receipt says.
    pub cast_at: DateTime<Utc>,
    pub cast_signature: &'a str,
    pub cast_receipt_signature: &'a str,
}

/// The signed cast-vote record of a vote, without its ballot columns, which the
/// ballot box fills in from the vote.
#[derive(Debug, Clone)]
struct CastRecord(ElectoralLogMessage);

impl CastRecord {
    /// The cast-vote record of a vote, signed with `system`, the signer of the
    /// event's ballot box. It names the voter, the election and the area, in
    /// canonical form, and the Ballot ID, and states the hashes of the voter and of
    /// the ballot; the ballot box adds the ballot itself. Network data is never in
    /// it.
    fn cast_vote(
        ballot: &AcceptBallot<'_>,
        election: &str,
        area: &str,
        system: &SharedSigner,
    ) -> Result<Self> {
        let sd = SigningData::with_signers(system.clone(), ballot.voter_id, system.clone());
        let hash = |bytes: &[u8], what: &str| -> Result<Hash> {
            bytes
                .try_into()
                .with_context(|| format!("The {what} hash of a vote does not have 64 bytes"))
        };
        let mut message = Message::cast_vote_with_channel_message(
            EventIdString(ballot.election_event_id.to_string()),
            ElectionIdString(Some(election.to_string())),
            PseudonymHash::new(hash(ballot.pseudonym_hash, "voter")?),
            CastVoteHash::new(hash(ballot.ballot_hash, "ballot")?),
            &sd,
            VoterIpString("ip: ".to_string()),
            VoterCountryString("country: ".to_string()),
            VotingChannelString(ballot.voting_channel.to_string()),
            Some(ballot.voter_id.to_string()),
            ballot.username.map(str::to_string),
            area.to_string(),
        )?;
        // The ballot's own ID, which readers look it up by: in the record, unsigned
        // like the record's other columns, and committed to by its leaf.
        message.ballot_id = Some(ballot.ballot_id.to_string());
        Ok(Self((&message).try_into()?))
    }
}

/// A cast-vote record its caller signed, for a cast whose record is not the plain
/// one: a pseudonymous cast's evidence. Its `preceding` records go on the same
/// board just before it, such as the binding of the cast to its received ballot.
#[derive(Debug, Clone)]
pub struct SignedCast {
    pub cast: ElectoralLogMessage,
    pub preceding: Vec<LogEntry>,
}

/// Where a vote's records come from.
enum Records<'a> {
    /// The plain cast-vote record, signed with this signer.
    Sign(&'a SharedSigner),
    Signed(Box<SignedCast>),
}

/// What happened to a vote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceptOutcome {
    /// Appended to the log as the record with this ID, the ballot's `seq`, and
    /// the ballot has this UUID.
    Accepted { seq: i64, id: String },
    /// The voter already voted in this election in another area.
    VotedInOtherArea,
    /// The voter has cast all the votes the election allows.
    TooManyVotes,
    /// The ballot ID was already used in this election event. For a received
    /// ballot: it was already cast.
    DuplicateBallotId,
    /// The ballot box of the election's area is sealed and takes no more ballots.
    BallotBoxSealed,
    /// No ballot received for the voter under this Ballot ID and ballot hash waits
    /// to be cast: there is none, or it was audited.
    NotReceivable,
}

/// A voter's state in one election.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoterState {
    pub area_id: String,
    pub votes: i32,
    pub last_ballot_id: String,
}

/// Ballot boards of an event. Fixed for the event's life: a voter's board is
/// chosen from this count.
pub const BALLOT_BOARDS: i32 = 4;
/// Votes an appender takes into one transaction, at most.
const BATCH_VOTES: usize = 2000;
/// How long an appender waits for more votes before it appends those it has.
const BATCH_WAIT: Duration = Duration::from_millis(5);
/// Votes waiting for an appender, at most; a vote beyond that waits to be queued.
const QUEUED_VOTES: usize = 20_000;

/// The partitioned tables that hold a partition per election event.
const VOTERS: &str = "ballot_box_voter";
const RECEIVED: &str = "ballot_box_received";
/// How long dropping a ballot box waits for another event's partition of the same
/// table to finish detaching: PostgreSQL detaches one at a time per table.
const DETACH_WAIT: Duration = Duration::from_secs(120);
const DETACH_RETRY: Duration = Duration::from_millis(200);

const VOTER_STATE: &str = "SELECT area_id::text, votes, last_ballot_id FROM ballot_box_voter \
     WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid AND voter_id = $3";

const RECEIVED_STATUS: &str = "SELECT status FROM ballot_box_received \
     WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid \
       AND voter_id = $3 AND ballot_id = $4 AND ballot_hash = $5";

/// Counts a batch's votes for their voters, unless the election's rules refuse
/// them: returns those counted.
const COUNT_VOTES: &str = r#"
INSERT INTO ballot_box_voter AS v
    (election_event_id, election_id, voter_id, area_id, votes, last_ballot_id, updated_at)
SELECT $1::text::uuid, e::uuid, voter, a::uuid, 1, b, now()
FROM UNNEST($2::text[], $3::text[], $4::text[], $5::text[]) AS u(e, voter, a, b)
ON CONFLICT (election_event_id, election_id, voter_id) DO UPDATE
    SET votes = v.votes + 1,
        area_id = EXCLUDED.area_id,
        last_ballot_id = EXCLUDED.last_ballot_id,
        updated_at = EXCLUDED.updated_at
    WHERE (v.votes = 0 OR v.area_id = EXCLUDED.area_id)
      AND ($6::integer = 0 OR v.votes < $6::integer)
RETURNING election_id::text, voter_id
"#;

/// Waits for the seals in progress of a batch's boxes, in key order, and returns
/// the boxes that are sealed.
const SEALED_BOXES: &str = r#"
WITH boxes AS (
    SELECT DISTINCT hashtextextended(ballot_box_seal_lock_key($1::text::uuid, e::uuid, a::uuid), 0) AS k
    FROM UNNEST($2::text[], $3::text[]) AS u(e, a)
), locked AS (
    SELECT pg_advisory_xact_lock_shared(k) FROM (SELECT * FROM boxes ORDER BY k) ordered
)
SELECT count(*) FROM locked
"#;

/// The sealed boxes of a batch, read once their locks are held: by a statement of
/// its own, whose snapshot, unlike that of the statement that waited, sees a seal
/// committed during the wait.
const SEALED_OF_BOXES: &str = r#"
SELECT DISTINCT s.election_id::text, s.area_id::text
FROM UNNEST($2::text[], $3::text[]) AS u(e, a)
JOIN ballot_box_seal s ON s.election_event_id = $1::text::uuid
    AND s.election_id = u.e::uuid AND s.area_id = u.a::uuid
"#;

/// Waits for the casts in progress of a batch's Ballot IDs, on every board of the
/// event, in key order.
const LOCK_BALLOT_IDS: &str = r#"
WITH ids AS (
    SELECT DISTINCT hashtextextended('ballot-box-id:' || $1 || ':' || b, 0) AS k
    FROM UNNEST($2::text[]) AS b
), locked AS (
    SELECT pg_advisory_xact_lock(k) FROM (SELECT * FROM ids ORDER BY k) ordered
)
SELECT count(*) FROM locked
"#;

/// The batch's Ballot IDs already cast in the event, read once their locks are
/// held, by a statement of its own as [`SEALED_OF_BOXES`] is.
/// One lookup per Ballot ID, which `electoral_log_ballot_id` serves whatever the
/// table's statistics say; as one scan for all of them, the planner can prefer
/// another index and take 10 to 20 times longer.
const CAST_BALLOT_IDS: &str = r#"
WITH boards AS MATERIALIZED (
    SELECT array_agg(board_name) AS names FROM ballot_box_board
    WHERE election_event_id = $1::text::uuid
)
SELECT u.id FROM (SELECT DISTINCT id FROM UNNEST($2::text[]) AS i(id)) u, boards
WHERE EXISTS (
    SELECT 1 FROM electoral_log_messages m
    WHERE m.ballot_id = u.id AND m.ballot_content IS NOT NULL AND m.board_name = ANY(boards.names)
)
"#;

/// Marks the received ballots a batch casts, if they wait to be cast: returns those
/// marked, by ballot hash.
const MARK_RECEIVED: &str = r#"
UPDATE ballot_box_received r
SET status = 'cast', cast_at = u.cast_at, cast_signature = u.cast_signature,
    cast_receipt_signature = u.cast_receipt_signature
FROM UNNEST($2::text[], $3::text[], $4::text[], $5::text[], $6::timestamptz[], $7::text[],
            $8::text[])
    AS u(election_id, voter_id, ballot_id, ballot_hash, cast_at, cast_signature,
         cast_receipt_signature)
WHERE r.election_event_id = $1::text::uuid AND r.election_id = u.election_id::uuid
  AND r.voter_id = u.voter_id AND r.ballot_id = u.ballot_id
  AND r.ballot_hash = u.ballot_hash AND r.status = 'received'
RETURNING r.ballot_hash
"#;

/// Gives back received ballots whose cast the voter's rules refused.
const UNMARK_RECEIVED: &str = r#"
UPDATE ballot_box_received
SET status = 'received', cast_at = NULL, cast_signature = NULL, cast_receipt_signature = NULL
WHERE election_event_id = $1::text::uuid AND ballot_hash = ANY($2::text[]) AND status = 'cast'
"#;

/// What the accepted votes of a batch bring with them, in one statement for every
/// event: a pseudonymous event's participation of their pseudonyms, and the
/// network data of the votes that have it.
const ACCEPTED_WITH: &str = r#"
WITH participation AS (
    INSERT INTO sequent_backend.voter_participation (election_event_id, election_id, pseudonym)
    SELECT $1::text::uuid, e::uuid, p FROM UNNEST($2::text[], $3::text[]) AS u(e, p)
    WHERE EXISTS (SELECT 1 FROM sequent_backend.ballot_identity
                  WHERE election_event_id = $1::text::uuid AND mode = 'pseudonym')
    ON CONFLICT DO NOTHING
), forensic AS (
    INSERT INTO sequent_backend.forensic_network_record
        (election_event_id, election_id, area_id, event_kind, delivery_id, pseudonym,
         ballot_id, ip, country, user_agent, recorded_at)
    SELECT $1::text::uuid, e::uuid, a::uuid, 'cast', d, p, b, ip, c, ua, at
    FROM UNNEST($4::text[], $5::text[], $6::text[], $7::text[], $8::text[], $9::text[],
                $10::text[], $11::text[], $12::timestamptz[])
        AS u(e, a, d, p, b, ip, c, ua, at)
    ON CONFLICT (election_event_id, delivery_id) DO NOTHING RETURNING id
), forensic_queued AS (
    INSERT INTO sequent_backend.forensic_summary_pending (record_id) SELECT id FROM forensic
)
SELECT 1
"#;

/// The name of an event's ballot board.
pub fn ballot_board_name(election_event_id: &str, index: i32) -> Result<String> {
    Ok(format!(
        "ballots{}b{index}",
        partition_suffix(election_event_id)?
    ))
}

/// The board, of `boards`, a voter's records go to: from a hash of the voter ID, so
/// that every process picks the same one.
pub fn ballot_board_index(voter_id: &str, boards: i32) -> i32 {
    let hash = Sha256::digest(voter_id.as_bytes());
    let value = u64::from_be_bytes(hash[..8].try_into().expect("8 bytes"));
    (value % u64::try_from(boards.max(1)).expect("positive")) as i32
}

/// Delivery ID of a cast-vote record: it holds the ballot's UUID.
pub fn ballot_delivery_id(election_event_id: &str, id: &uuid::Uuid) -> String {
    format!("ballot-box:{election_event_id}:{}", id.hyphenated())
}

/// A UUID in its canonical form, lowercase with dashes, for SQL that cannot take it
/// as a parameter.
pub(crate) fn canonical_uuid(id: &str) -> Result<String> {
    let hex = partition_suffix(id)?;
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn partition_suffix(election_event_id: &str) -> Result<String> {
    let suffix: String = election_event_id
        .chars()
        .filter(|c| *c != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    ensure!(
        suffix.len() == 32 && suffix.chars().all(|c| c.is_ascii_hexdigit()),
        "Invalid election event ID {election_event_id:?}"
    );
    Ok(suffix)
}

fn voter_state_from_row(row: tokio_postgres::Row) -> VoterState {
    VoterState {
        area_id: row.get(0),
        votes: row.get(1),
        last_ballot_id: row.get(2),
    }
}

fn check_forensic_scope(
    ballot: &AcceptBallot<'_>,
    record: &ForensicNetworkRecord<'_>,
) -> Result<()> {
    ensure!(
        super::privacy::normalize_privacy_code(record.pseudonym).as_deref()
            == Some(record.pseudonym),
        "A forensic pseudonym must be canonical"
    );
    ensure!(
        record.election_event_id == ballot.election_event_id
            && record.election_id == Some(ballot.election_id)
            && record.area_id == Some(ballot.area_id)
            && record.pseudonym == ballot.voter_id
            && record.event_kind == "cast",
        "Forensic metadata does not match the accepted ballot"
    );
    Ok(())
}

/// The received-ballot gate of a vote, owned.
#[derive(Debug, Clone)]
pub(crate) struct ReceivedGate {
    ballot_id: String,
    cast_at: DateTime<Utc>,
    cast_signature: String,
    cast_receipt_signature: String,
}

/// Network data kept with a pseudonymous cast, owned.
#[derive(Debug, Clone)]
pub(crate) struct Forensic {
    delivery_id: String,
    ballot_id: Option<String>,
    ip: String,
    country: Option<String>,
    user_agent: Option<String>,
    recorded_at: DateTime<Utc>,
}

/// A vote waiting for its board's appender.
pub(crate) struct Vote {
    event: String,
    election: String,
    area: String,
    voter: String,
    ballot_id: String,
    status: BallotStatus,
    allowed_votes: i32,
    received: Option<ReceivedGate>,
    forensic: Option<Forensic>,
    /// The records to append, the cast-vote record last.
    entries: Vec<LogEntry>,
    id: uuid::Uuid,
    reply: oneshot::Sender<Result<Decision>>,
}

/// What an appender decided for a vote. A refusal's reason is read after the
/// batch commits.
#[derive(Debug)]
pub(crate) enum Decision {
    Accepted { seq: i64, id: String },
    Refused,
    ReceivedRefused,
    Outcome(AcceptOutcome),
}

/// The ballot hash a stored cast-vote record's statement signs, when it is an
/// ordinary cast vote; `None` for a pseudonymous cast's evidence, which signs
/// the cast receipt instead.
pub fn signed_ballot_hash(message: &[u8]) -> Result<Option<Vec<u8>>> {
    let message = Message::record_deserialize(message)?;
    Ok(match &message.statement.body {
        StatementBody::CastVote(_, _, hash, ..)
        | StatementBody::CastVoteWithChannel(_, _, hash, ..) => {
            Some(hash.0.clone().to_inner().to_vec())
        }
        _ => None,
    })
}

/// The appenders of the store's process, by board, and the ballot boards of the
/// events it saw, which never change once created.
#[derive(Default)]
pub(crate) struct AppenderState {
    senders: std::sync::Mutex<HashMap<String, mpsc::Sender<Vote>>>,
    boards: std::sync::Mutex<HashMap<String, Vec<String>>>,
}

pub(crate) type Appenders = std::sync::Arc<AppenderState>;

impl PostgresStore {
    /// Create an election event's ballot box: its voters and received-ballots
    /// partitions and its ballot boards. Idempotent.
    ///
    /// Each partition is created as a table of its own and then attached, which takes
    /// a `SHARE UPDATE EXCLUSIVE` lock on the partitioned table, so the votes of the
    /// tenant's other events go on meanwhile.
    pub async fn create_ballot_box(&self, election_event_id: &str) -> Result<()> {
        let suffix = partition_suffix(election_event_id)?;
        let event = canonical_uuid(election_event_id)?;
        for index in 0..BALLOT_BOARDS {
            let board = ballot_board_name(&event, index)?;
            self.create_board(&board).await?;
            self.client()
                .await?
                .execute(
                    "INSERT INTO ballot_box_board (election_event_id, board_index, board_name) \
                     VALUES ($1::text::uuid, $2, $3) ON CONFLICT DO NOTHING",
                    &[&event, &index, &board],
                )
                .await
                .with_context(|| format!("Error listing ballot board {board}"))?;
        }
        let mut client = self.client().await?;
        for parent in [VOTERS, RECEIVED] {
            let partition = format!("{parent}_{suffix}");
            let storage = if parent == VOTERS {
                String::new()
            } else {
                format!("ALTER TABLE {partition} ALTER COLUMN content SET STORAGE EXTERNAL;")
            };
            let transaction = client.transaction().await?;
            // Concurrent creations of one event's ballot box take turns.
            transaction
                .execute(
                    "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                    &[&format!("ballot-box:{event}")],
                )
                .await?;
            transaction
                .batch_execute(&format!(
                    "CREATE TABLE IF NOT EXISTS {partition} \
                         (LIKE {parent} INCLUDING DEFAULTS INCLUDING CONSTRAINTS INCLUDING STORAGE);
                     {storage}"
                ))
                .await?;
            let attached: bool = transaction
                .query_one(
                    "SELECT relispartition FROM pg_class WHERE oid = $1::text::regclass",
                    &[&partition],
                )
                .await?
                .get(0);
            if !attached {
                transaction
                    .batch_execute(&format!(
                        "ALTER TABLE {parent} ATTACH PARTITION {partition} FOR VALUES IN ('{event}')"
                    ))
                    .await?;
            }
            transaction
                .commit()
                .await
                .with_context(|| format!("Error creating the ballot box of event {event}"))?;
        }
        Ok(())
    }

    /// Create what later versions of the schema add to each ballot box of the
    /// database, as applying the schema to an existing database does.
    pub async fn upgrade_ballot_boxes(&self) -> Result<()> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT DISTINCT election_event_id::text FROM ballot_box_board",
                &[],
            )
            .await
            .context("Error listing the ballot boxes")?;
        for row in rows {
            let event: String = row.try_get(0)?;
            self.create_ballot_box(&event).await?;
        }
        Ok(())
    }

    /// Drop an election event's ballot box: its ballot boards, with every cast-vote
    /// record, its voter counts and received ballots, its privacy queue and its
    /// lease. Idempotent. Refuses a sealed ballot box: seals are kept until the
    /// event's database is dropped.
    ///
    /// Each partition is detached with `DETACH PARTITION … CONCURRENTLY`, which waits
    /// for the transactions that may see it but holds back no vote of the tenant's
    /// other events, and then dropped. A detach that was interrupted is finished first.
    /// PostgreSQL detaches one partition of a table at a time, so drops of several
    /// events of a database take turns, for up to two minutes.
    pub async fn drop_ballot_box(&self, election_event_id: &str) -> Result<()> {
        let suffix = partition_suffix(election_event_id)?;
        let event = canonical_uuid(election_event_id)?;
        ensure!(
            !self.has_ballot_box_seals(&event).await?,
            "The ballot box of election event {event} is sealed"
        );
        self.appenders()
            .boards
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&event);
        for board in self.ballot_boards(&event).await? {
            self.delete_board(&board).await?;
        }
        let client = self.client().await?;
        client
            .execute(
                "DELETE FROM ballot_box_board WHERE election_event_id = $1::text::uuid",
                &[&event],
            )
            .await?;
        client
            .execute(
                "DELETE FROM sequent_backend.ballot_evidence_pending \
                 WHERE election_event_id = $1::text::uuid",
                &[&event],
            )
            .await?;
        for parent in [VOTERS, RECEIVED] {
            let partition = format!("{parent}_{suffix}");
            let detach_pending: Option<bool> = client
                .query_opt(
                    "SELECT inhdetachpending FROM pg_inherits WHERE inhrelid = to_regclass($1)",
                    &[&partition],
                )
                .await?
                .map(|row| row.get(0));
            let detach = match detach_pending {
                Some(false) => Some("CONCURRENTLY"),
                Some(true) => Some("FINALIZE"),
                None => None,
            };
            if let Some(mode) = detach {
                let started = Instant::now();
                loop {
                    let detached = client
                        .batch_execute(&format!(
                            "ALTER TABLE {parent} DETACH PARTITION {partition} {mode}"
                        ))
                        .await;
                    match detached {
                        Ok(()) => break,
                        Err(error)
                            if error.code()
                                == Some(&SqlState::OBJECT_NOT_IN_PREREQUISITE_STATE)
                                && started.elapsed() < DETACH_WAIT =>
                        {
                            tokio::time::sleep(DETACH_RETRY).await;
                        }
                        Err(error) => {
                            return Err(error)
                                .with_context(|| format!("Error detaching {partition}"))
                        }
                    }
                }
            }
            client
                .batch_execute(&format!("DROP TABLE IF EXISTS {partition}"))
                .await
                .with_context(|| format!("Error dropping {partition}"))?;
        }
        client
            .execute(
                "DELETE FROM ballot_box_sequencer WHERE election_event_id = $1::text::uuid",
                &[&event],
            )
            .await?;
        Ok(())
    }

    /// Whether an election event has a ballot box.
    pub async fn has_ballot_box(&self, election_event_id: &str) -> Result<bool> {
        let event = canonical_uuid(election_event_id)?;
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM ballot_box_board \
                 WHERE election_event_id = $1::text::uuid)",
                &[&event],
            )
            .await?;
        Ok(row.get(0))
    }

    /// The ballot boards of an event, in board order.
    pub async fn ballot_boards(&self, election_event_id: &str) -> Result<Vec<String>> {
        let event = canonical_uuid(election_event_id)?;
        let rows = self
            .client()
            .await?
            .query(
                "SELECT board_name FROM ballot_box_board \
                 WHERE election_event_id = $1::text::uuid ORDER BY board_index",
                &[&event],
            )
            .await?;
        rows.iter()
            .map(|row| row.try_get(0).map_err(Into::into))
            .collect()
    }

    /// The ballot board of a voter of an event.
    pub async fn voter_ballot_board(
        &self,
        election_event_id: &str,
        voter_id: &str,
    ) -> Result<String> {
        let event = canonical_uuid(election_event_id)?;
        let known = self
            .appenders()
            .boards
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&event)
            .cloned();
        let boards = match known {
            Some(boards) => boards,
            None => {
                let boards = self.ballot_boards(&event).await?;
                if boards.len() == usize::try_from(BALLOT_BOARDS)? {
                    self.appenders()
                        .boards
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .insert(event, boards.clone());
                }
                boards
            }
        };
        ensure!(
            !boards.is_empty(),
            "Election event {election_event_id} has no ballot box"
        );
        let index = ballot_board_index(voter_id, i32::try_from(boards.len())?);
        Ok(boards[usize::try_from(index)?].clone())
    }

    /// Accept a vote: count it for the voter and append its cast-vote record, signed
    /// with `system`, the signer of the event's ballot box, to the voter's ballot
    /// board, in one transaction, unless the election's rules or the box's seal
    /// refuse it. Returns once the record committed, or nothing did.
    pub async fn accept_ballot(
        &self,
        ballot: &AcceptBallot<'_>,
        system: &SharedSigner,
    ) -> Result<AcceptOutcome> {
        self.accept(ballot, Records::Sign(system), None, None).await
    }

    /// Accept a vote that casts a received ballot, as `accept_ballot` does, and mark
    /// the received ballot cast in the same transaction. Refused, leaving it
    /// received, unless the voter's received ballot with this Ballot ID and
    /// `ballot.ballot_id` as its ballot hash waits to be cast. A second cast of it,
    /// also a concurrent one, is `DuplicateBallotId`.
    pub async fn accept_received_ballot(
        &self,
        ballot: &AcceptBallot<'_>,
        received: &AcceptReceived<'_>,
        system: &SharedSigner,
    ) -> Result<AcceptOutcome> {
        self.accept(ballot, Records::Sign(system), Some(received), None)
            .await
    }

    /// Cast and capture permitted network data atomically. A failed cast leaves
    /// neither a forensic record nor a summary-queue entry.
    pub async fn accept_received_ballot_with_forensics(
        &self,
        ballot: &AcceptBallot<'_>,
        received: &AcceptReceived<'_>,
        record: &ForensicNetworkRecord<'_>,
        system: &SharedSigner,
    ) -> Result<AcceptOutcome> {
        check_forensic_scope(ballot, record)?;
        ensure!(
            record.ballot_id == Some(received.ballot_id) && record.recorded_at == received.cast_at,
            "Forensic receipt metadata does not match the cast"
        );
        self.accept(ballot, Records::Sign(system), Some(received), Some(record))
            .await
    }

    pub async fn accept_ballot_with_forensics(
        &self,
        ballot: &AcceptBallot<'_>,
        record: &ForensicNetworkRecord<'_>,
        system: &SharedSigner,
    ) -> Result<AcceptOutcome> {
        check_forensic_scope(ballot, record)?;
        ensure!(
            record.ballot_id == Some(ballot.ballot_id),
            "Forensic ballot metadata does not match the cast"
        );
        self.accept(ballot, Records::Sign(system), None, Some(record))
            .await
    }

    /// Accept a vote that casts a received ballot, as `accept_received_ballot`
    /// does, with a cast-vote record the caller signed, and the records to append
    /// before it, instead of the plain one. With `forensic`, also capture the
    /// cast's permitted network data, as `accept_received_ballot_with_forensics`.
    pub async fn accept_received_ballot_signed(
        &self,
        ballot: &AcceptBallot<'_>,
        received: &AcceptReceived<'_>,
        forensic: Option<&ForensicNetworkRecord<'_>>,
        signed: SignedCast,
    ) -> Result<AcceptOutcome> {
        if let Some(record) = forensic {
            check_forensic_scope(ballot, record)?;
            ensure!(
                record.ballot_id == Some(received.ballot_id)
                    && record.recorded_at == received.cast_at,
                "Forensic receipt metadata does not match the cast"
            );
        }
        self.accept(
            ballot,
            Records::Signed(Box::new(signed)),
            Some(received),
            forensic,
        )
        .await
    }

    async fn accept(
        &self,
        ballot: &AcceptBallot<'_>,
        records: Records<'_>,
        received: Option<&AcceptReceived<'_>>,
        forensic: Option<&ForensicNetworkRecord<'_>>,
    ) -> Result<AcceptOutcome> {
        let event = canonical_uuid(ballot.election_event_id)?;
        let election = canonical_uuid(ballot.election_id)?;
        let area = canonical_uuid(ballot.area_id)?;
        // Signed here, by the caller's task, so that appenders only append.
        let (mut cast, preceding) = match records {
            Records::Sign(system) => {
                let CastRecord(cast) = CastRecord::cast_vote(ballot, &election, &area, system)?;
                (cast, vec![])
            }
            Records::Signed(signed) => {
                let SignedCast { cast, preceding } = *signed;
                (cast, preceding)
            }
        };
        ensure!(
            cast.user_id.as_deref() == Some(ballot.voter_id),
            "A cast-vote record must name its ballot's voter"
        );
        // Columns of the record, unsigned like its other columns and committed to by
        // its leaf: what readers look the ballot up by.
        cast.ballot_id = Some(ballot.ballot_id.to_string());
        cast.election_id = Some(election.clone());
        cast.area_id = Some(area.clone());
        cast.ballot = Some(BallotColumns {
            format: Some(ballot.format.to_string()),
            content: Some(ballot.content.to_string()),
            voter_signature: ballot.voter_signature.map(<[u8]>::to_vec),
            voting_channel: Some(ballot.voting_channel.to_string()),
            status: ballot.status.to_string(),
        });
        // Time-ordered, so that each board's (board, delivery ID) index grows at its
        // end instead of at random pages; the record's acceptance time is in the
        // record already.
        let id = uuid::Uuid::now_v7();
        let mut entries = preceding;
        entries.push(LogEntry {
            delivery_id: ballot_delivery_id(&event, &id),
            message: cast,
        });
        self.client()
            .await?
            .execute(
                "SELECT sequent_backend.check_private_ballot($1::text::uuid, $2, $3, $4)",
                &[
                    &event,
                    &ballot.voter_id,
                    &ballot.username,
                    &(ballot.voter_ip.is_some() || ballot.voter_country.is_some()),
                ],
            )
            .await?;
        let board = self.voter_ballot_board(&event, ballot.voter_id).await?;
        let (reply, decision) = oneshot::channel();
        let vote = Vote {
            event: event.clone(),
            election,
            area,
            voter: ballot.voter_id.to_string(),
            ballot_id: ballot.ballot_id.to_string(),
            status: ballot.status,
            allowed_votes: ballot.allowed_votes,
            received: received.map(|received| ReceivedGate {
                ballot_id: received.ballot_id.to_string(),
                cast_at: received.cast_at,
                cast_signature: received.cast_signature.to_string(),
                cast_receipt_signature: received.cast_receipt_signature.to_string(),
            }),
            forensic: forensic.map(|record| Forensic {
                delivery_id: record.delivery_id.to_string(),
                ballot_id: record.ballot_id.map(str::to_string),
                ip: record.ip.to_string(),
                country: record.country.map(str::to_string),
                user_agent: record.user_agent.map(str::to_string),
                recorded_at: record.recorded_at,
            }),
            entries,
            id,
            reply,
        };
        self.appender(&board)
            .send(vote)
            .await
            .map_err(|_| anyhow!("The appender of ballot board {board} stopped"))?;
        let decision = decision
            .await
            .map_err(|_| anyhow!("The appender of ballot board {board} dropped a vote"))??;
        let client = self.client().await?;
        match decision {
            Decision::Accepted { seq, id } => Ok(AcceptOutcome::Accepted { seq, id }),
            Decision::Outcome(outcome) => Ok(outcome),
            Decision::Refused => refused_outcome(&client, &event, ballot).await,
            Decision::ReceivedRefused => {
                let received = received.context("A direct vote has no received ballot")?;
                received_refused_outcome(&client, &event, ballot, received).await
            }
        }
    }

    /// The appender of a board in this process, started on first use.
    fn appender(&self, board: &str) -> mpsc::Sender<Vote> {
        let mut appenders = self
            .appenders()
            .senders
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(sender) = appenders.get(board) {
            if !sender.is_closed() {
                return sender.clone();
            }
        }
        let (sender, votes) = mpsc::channel(QUEUED_VOTES);
        tokio::spawn(ballot_appender(self.clone_pool(), board.to_string(), votes));
        appenders.insert(board.to_string(), sender.clone());
        sender
    }

    /// A voter's state in one election, if the voter has voted in it.
    pub async fn voter_state(
        &self,
        election_event_id: &str,
        election_id: &str,
        voter_id: &str,
    ) -> Result<Option<VoterState>> {
        let row = self
            .client()
            .await?
            .query_opt(VOTER_STATE, &[&election_event_id, &election_id, &voter_id])
            .await?;
        Ok(row.map(voter_state_from_row))
    }

    /// Take the sequencer lease of an event for `seconds`, unless another holder's
    /// lease is still running. A lease, rather than a lock held on a connection,
    /// leaves the connection pool to the sequencer's work.
    pub async fn take_sequencer_lease(
        &self,
        election_event_id: &str,
        holder: &str,
        seconds: i32,
    ) -> Result<bool> {
        let taken = self
            .client()
            .await?
            .query_opt(
                "INSERT INTO ballot_box_sequencer AS s (election_event_id, holder, lease_until) \
                 VALUES ($1::text::uuid, $2, now() + make_interval(secs => $3)) \
                 ON CONFLICT (election_event_id) DO UPDATE \
                     SET holder = EXCLUDED.holder, lease_until = EXCLUDED.lease_until \
                     WHERE s.lease_until < now() OR s.holder = EXCLUDED.holder \
                 RETURNING holder",
                &[&election_event_id, &holder, &f64::from(seconds)],
            )
            .await
            .context("Error taking the sequencer lease")?;
        Ok(taken.is_some())
    }

    /// End a sequencer lease early.
    pub async fn release_sequencer_lease(
        &self,
        election_event_id: &str,
        holder: &str,
    ) -> Result<()> {
        self.client()
            .await?
            .execute(
                "UPDATE ballot_box_sequencer SET lease_until = now() \
                 WHERE election_event_id = $1::text::uuid AND holder = $2",
                &[&election_event_id, &holder],
            )
            .await
            .context("Error releasing the sequencer lease")?;
        Ok(())
    }

    /// Election events with privacy evidence waiting for the sequencer. Ballots
    /// never wait: they are in the log once accepted.
    pub async fn events_with_pending_ballots(&self) -> Result<Vec<String>> {
        let rows = self
            .client()
            .await?
            .query(
                "SELECT election_event_id::text FROM sequent_backend.ballot_evidence_pending
                 UNION SELECT election_event_id::text FROM sequent_backend.privacy_message_pending",
                &[],
            )
            .await
            .context("Error listing the events with entries waiting for the sequencer")?;
        Ok(rows.into_iter().map(|row| row.get(0)).collect())
    }

    /// Privacy evidence of an event waiting for the sequencer.
    pub async fn pending_count(&self, election_event_id: &str) -> Result<i64> {
        let row = self
            .client()
            .await?
            .query_one(
                "SELECT (SELECT count(*) FROM sequent_backend.ballot_evidence_pending WHERE election_event_id = $1::text::uuid)
                     + (SELECT count(*) FROM sequent_backend.privacy_message_pending WHERE election_event_id = $1::text::uuid)",
                &[&election_event_id],
            )
            .await?;
        Ok(row.get(0))
    }
}

/// Why the voter's rules refused a vote that stored nothing.
async fn refused_outcome(
    client: &deadpool_postgres::Object,
    event: &str,
    ballot: &AcceptBallot<'_>,
) -> Result<AcceptOutcome> {
    let state = client
        .query_opt(
            VOTER_STATE,
            &[&event, &ballot.election_id, &ballot.voter_id],
        )
        .await?
        .map(voter_state_from_row)
        .context("A refused vote left no voter state")?;
    Ok(if state.area_id != ballot.area_id.to_ascii_lowercase() {
        AcceptOutcome::VotedInOtherArea
    } else {
        AcceptOutcome::TooManyVotes
    })
}

async fn received_refused_outcome(
    client: &deadpool_postgres::Object,
    event: &str,
    ballot: &AcceptBallot<'_>,
    received: &AcceptReceived<'_>,
) -> Result<AcceptOutcome> {
    let status = client
        .query_opt(
            RECEIVED_STATUS,
            &[
                &event,
                &ballot.election_id,
                &ballot.voter_id,
                &received.ballot_id,
                &ballot.ballot_id,
            ],
        )
        .await?
        .map(|row| row.try_get::<_, String>(0))
        .transpose()?;
    match status.as_deref().map(str::parse::<ReceivedStatus>) {
        Some(Ok(ReceivedStatus::Received)) => refused_outcome(client, event, ballot).await,
        Some(Ok(ReceivedStatus::Cast)) => Ok(AcceptOutcome::DuplicateBallotId),
        Some(Ok(ReceivedStatus::Audited)) | None => Ok(AcceptOutcome::NotReceivable),
        Some(Err(_)) => Err(anyhow!("Unknown received ballot status {status:?}")),
    }
}

/// Takes the votes waiting for a board, up to [`BATCH_VOTES`] or what arrives
/// within [`BATCH_WAIT`] of the first, holding back a voter's second vote in an
/// election, or a second vote with the same Ballot ID, for the next batch so that
/// they keep their order. `None` once no vote can come.
async fn next_batch(votes: &mut mpsc::Receiver<Vote>, held: &mut Vec<Vote>) -> Option<Vec<Vote>> {
    let mut batch = Vec::new();
    let mut voters = HashSet::new();
    let mut ballots = HashSet::new();
    let mut take = |vote: Vote, batch: &mut Vec<Vote>, held_back: &mut Vec<Vote>| {
        if voters.insert((vote.election.clone(), vote.voter.clone()))
            && ballots.insert(vote.ballot_id.clone())
        {
            batch.push(vote);
        } else {
            held_back.push(vote);
        }
    };
    let mut held_back = Vec::new();
    for vote in std::mem::take(held) {
        take(vote, &mut batch, &mut held_back);
    }
    if batch.is_empty() {
        let vote = votes.recv().await?;
        take(vote, &mut batch, &mut held_back);
    }
    let deadline = tokio::time::Instant::now() + BATCH_WAIT;
    while batch.len() < BATCH_VOTES {
        match tokio::time::timeout_at(deadline, votes.recv()).await {
            Ok(Some(vote)) => take(vote, &mut batch, &mut held_back),
            Ok(None) | Err(_) => break,
        }
    }
    *held = held_back;
    Some(batch)
}

/// Appends a board's votes, batch by batch, until no vote can come: when the store
/// that started it, with its senders, is dropped. A batch that fails is tried again
/// vote by vote, so that a vote that fails, for example on its network data, fails
/// alone and its caller gets its error.
async fn ballot_appender(
    pool: deadpool_postgres::Pool,
    board: String,
    mut votes: mpsc::Receiver<Vote>,
) {
    let mut held = Vec::new();
    while let Some(batch) = next_batch(&mut votes, &mut held).await {
        let mut replies = Vec::with_capacity(batch.len());
        let mut batch_votes = Vec::with_capacity(batch.len());
        for mut vote in batch {
            let (placeholder, _) = oneshot::channel();
            replies.push(std::mem::replace(&mut vote.reply, placeholder));
            batch_votes.push(vote);
        }
        match decide_batch(&pool, &board, &batch_votes).await {
            Ok(decisions) => {
                for (reply, decision) in replies.into_iter().zip(decisions) {
                    let _ = reply.send(Ok(decision));
                }
            }
            Err(error) if batch_votes.len() == 1 => {
                let _ = replies.remove(0).send(Err(error));
            }
            Err(error) => {
                tracing::warn!(
                    board,
                    "Error appending a batch of votes, appending them one by one: {error:#}"
                );
                for (reply, vote) in replies.into_iter().zip(&batch_votes) {
                    let decision = decide_batch(&pool, &board, std::slice::from_ref(vote))
                        .await
                        .and_then(|mut decisions| {
                            decisions.pop().context("A vote was not decided")
                        });
                    let _ = reply.send(decision);
                }
            }
        }
    }
}

/// The transaction of a batch: every vote of it is from one event and board.
async fn decide_batch(
    pool: &deadpool_postgres::Pool,
    board: &str,
    votes: &[Vote],
) -> Result<Vec<Decision>> {
    let mut client = pool.get().await?;
    let tx = client.transaction().await?;
    let mut decisions: Vec<Option<Decision>> = votes.iter().map(|_| None).collect();
    let event = votes
        .first()
        .map(|vote| vote.event.clone())
        .unwrap_or_default();
    ensure!(
        votes.iter().all(|vote| vote.event == event),
        "A ballot board holds one election event's votes"
    );
    // The event's ballot identity does not change while its votes are appended.
    tx.execute(
        "SELECT pg_advisory_xact_lock_shared(hashtextextended('ballot-identity:' || $1, 0))",
        &[&event],
    )
    .await?;
    let column = |field: fn(&Vote) -> &str, wanted: &[usize]| -> Vec<String> {
        wanted
            .iter()
            .map(|&i| field(&votes[i]).to_string())
            .collect()
    };
    let open = |decisions: &Vec<Option<Decision>>| -> Vec<usize> {
        (0..votes.len())
            .filter(|&i| decisions[i].is_none())
            .collect()
    };

    // 1. Seals: wait for a seal in progress, then refuse the votes of sealed boxes.
    let wanted = open(&decisions);
    let (elections, areas) = (
        column(|v| &v.election, &wanted),
        column(|v| &v.area, &wanted),
    );
    tx.query_one(SEALED_BOXES, &[&event, &elections, &areas])
        .await
        .context("Error waiting for the seals of the batch's ballot boxes")?;
    let sealed: HashSet<(String, String)> = tx
        .query(SEALED_OF_BOXES, &[&event, &elections, &areas])
        .await
        .context("Error checking the seals of the batch's ballot boxes")?
        .iter()
        .map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
        .collect::<Result<_>>()?;
    for &i in &wanted {
        if sealed.contains(&(votes[i].election.clone(), votes[i].area.clone())) {
            decisions[i] = Some(Decision::Outcome(AcceptOutcome::BallotBoxSealed));
        }
    }

    // 2. A Ballot ID is cast once per event, on whichever board.
    let wanted = open(&decisions);
    let ballot_ids = column(|v| &v.ballot_id, &wanted);
    tx.query_one(LOCK_BALLOT_IDS, &[&event, &ballot_ids])
        .await
        .context("Error waiting for the batch's Ballot IDs")?;
    let cast: HashSet<String> = tx
        .query(CAST_BALLOT_IDS, &[&event, &ballot_ids])
        .await
        .context("Error checking the batch's Ballot IDs")?
        .iter()
        .map(|row| row.try_get(0))
        .collect::<Result<_, _>>()?;
    for &i in &wanted {
        if cast.contains(&votes[i].ballot_id) {
            decisions[i] = Some(if votes[i].received.is_some() {
                Decision::ReceivedRefused
            } else {
                Decision::Outcome(AcceptOutcome::DuplicateBallotId)
            });
        }
    }

    // 3. A received ballot is cast only if it waits to be cast.
    let wanted: Vec<usize> = open(&decisions)
        .into_iter()
        .filter(|&i| votes[i].received.is_some())
        .collect();
    if !wanted.is_empty() {
        let gate = |field: fn(&ReceivedGate) -> &str| -> Vec<String> {
            wanted
                .iter()
                .map(|&i| field(votes[i].received.as_ref().expect("received")).to_string())
                .collect()
        };
        let cast_at: Vec<DateTime<Utc>> = wanted
            .iter()
            .map(|&i| votes[i].received.as_ref().expect("received").cast_at)
            .collect();
        let rows = tx
            .query(
                MARK_RECEIVED,
                &[
                    &event,
                    &column(|v| &v.election, &wanted),
                    &column(|v| &v.voter, &wanted),
                    &gate(|g| &g.ballot_id),
                    &column(|v| &v.ballot_id, &wanted),
                    &cast_at,
                    &gate(|g| &g.cast_signature),
                    &gate(|g| &g.cast_receipt_signature),
                ],
            )
            .await
            .context("Error marking the batch's received ballots cast")?;
        let gated: HashSet<String> = rows
            .iter()
            .map(|row| row.try_get(0))
            .collect::<Result<_, _>>()?;
        for &i in &wanted {
            if !gated.contains(&votes[i].ballot_id) {
                decisions[i] = Some(Decision::ReceivedRefused);
            }
        }
    }

    // 4. The election's rules: one area per voter, and its revote limit.
    let wanted = open(&decisions);
    let mut counted = HashSet::new();
    for limit in wanted
        .iter()
        .map(|&i| votes[i].allowed_votes)
        .collect::<HashSet<_>>()
    {
        // In key order, so that batches of other processes lock voters in the same order.
        let mut these: Vec<usize> = wanted
            .iter()
            .copied()
            .filter(|&i| votes[i].allowed_votes == limit)
            .collect();
        these.sort_by(|&a, &b| {
            (&votes[a].election, &votes[a].voter).cmp(&(&votes[b].election, &votes[b].voter))
        });
        let rows = tx
            .query(
                COUNT_VOTES,
                &[
                    &event,
                    &column(|v| &v.election, &these),
                    &column(|v| &v.voter, &these),
                    &column(|v| &v.area, &these),
                    &column(|v| &v.ballot_id, &these),
                    &limit,
                ],
            )
            .await
            .context("Error counting the batch's votes")?;
        for row in rows {
            counted.insert((row.try_get::<_, String>(0)?, row.try_get::<_, String>(1)?));
        }
    }
    let mut unmark = Vec::new();
    for &i in &wanted {
        if !counted.contains(&(votes[i].election.clone(), votes[i].voter.clone())) {
            decisions[i] = Some(if votes[i].received.is_some() {
                unmark.push(votes[i].ballot_id.clone());
                Decision::ReceivedRefused
            } else {
                Decision::Refused
            });
        }
    }
    if !unmark.is_empty() {
        tx.execute(UNMARK_RECEIVED, &[&event, &unmark]).await?;
    }

    // 5. What an accepted vote brings with it: its pseudonym's participation, in
    //    a pseudonymous event, and its network data.
    let accepted = open(&decisions);
    if !accepted.is_empty() {
        let participating: Vec<usize> = accepted
            .iter()
            .copied()
            .filter(|&i| votes[i].status != BallotStatus::Rejected)
            .collect();
        let with_forensics: Vec<usize> = accepted
            .iter()
            .copied()
            .filter(|&i| votes[i].forensic.is_some())
            .collect();
        let forensic = |field: fn(&Forensic) -> Option<&str>| -> Vec<Option<String>> {
            with_forensics
                .iter()
                .map(|&i| field(votes[i].forensic.as_ref().expect("forensic")).map(str::to_string))
                .collect()
        };
        let recorded_at: Vec<DateTime<Utc>> = with_forensics
            .iter()
            .map(|&i| votes[i].forensic.as_ref().expect("forensic").recorded_at)
            .collect();
        tx.execute(
            ACCEPTED_WITH,
            &[
                &event,
                &column(|v| &v.election, &participating),
                &column(|v| &v.voter, &participating),
                &column(|v| &v.election, &with_forensics),
                &column(|v| &v.area, &with_forensics),
                &forensic(|f| Some(&f.delivery_id)),
                &column(|v| &v.voter, &with_forensics),
                &forensic(|f| f.ballot_id.as_deref()),
                &forensic(|f| Some(&f.ip)),
                &forensic(|f| f.country.as_deref()),
                &forensic(|f| f.user_agent.as_deref()),
                &recorded_at,
            ],
        )
        .await
        .context("Error recording the batch's participation and network data")?;
    }

    // 6. The accepted votes' records, in arrival order.
    let entries: Vec<LogEntry> = accepted
        .iter()
        .flat_map(|&i| votes[i].entries.iter().cloned())
        .collect();
    let stored: HashMap<String, i64> = append_in(&tx, board, &entries)
        .await?
        .into_iter()
        .map(|record| (record.delivery_id, record.id))
        .collect();
    for &i in &accepted {
        let cast = votes[i]
            .entries
            .last()
            .context("A vote has no cast-vote record")?;
        let seq = *stored
            .get(&cast.delivery_id)
            .context("A cast-vote record was not appended")?;
        decisions[i] = Some(Decision::Accepted {
            seq,
            id: votes[i].id.hyphenated().to_string(),
        });
    }
    tx.commit()
        .await
        .context("Error committing a batch of votes")?;
    decisions
        .into_iter()
        .map(|decision| decision.context("A vote of the batch was not decided"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partitions_are_named_after_the_event() {
        assert_eq!(
            partition_suffix("FDD21DB2-dd68-4974-90eb-7f2750b2b5df").unwrap(),
            "fdd21db2dd68497490eb7f2750b2b5df"
        );
        assert!(partition_suffix("fdd21db2").is_err());
        assert!(partition_suffix("fdd21db2-dd68-4974-90eb-7f2750b2b5dz").is_err());
        assert!(partition_suffix("x'); DROP TABLE ballot_box_voter; --").is_err());
    }

    #[test]
    fn uuids_are_written_in_canonical_form() {
        assert_eq!(
            canonical_uuid("FDD21DB2DD68497490EB7F2750B2B5DF").unwrap(),
            "fdd21db2-dd68-4974-90eb-7f2750b2b5df"
        );
        assert!(canonical_uuid("fdd21db2-dd68-4974-90eb-7f2750b2b5d'").is_err());
    }

    #[test]
    fn statuses_have_stable_names() {
        for (status, name) in [
            (BallotStatus::Valid, "valid"),
            (BallotStatus::Pending, "pending"),
            (BallotStatus::Rejected, "rejected"),
        ] {
            assert_eq!(status.to_string(), name);
            assert_eq!(name.parse::<BallotStatus>().unwrap(), status);
        }
    }

    #[test]
    fn a_voter_always_goes_to_the_same_board_and_voters_spread_over_all() {
        assert_eq!(
            ballot_board_index("voter-1", 4),
            ballot_board_index("voter-1", 4)
        );
        let used: HashSet<i32> = (0..200)
            .map(|n| ballot_board_index(&format!("voter-{n}"), 4))
            .collect();
        assert_eq!(used, (0..4).collect());
        assert_eq!(ballot_board_index("voter-1", 1), 0);
    }

    #[test]
    fn ballot_boards_and_deliveries_name_their_event() {
        let event = "FDD21DB2-dd68-4974-90eb-7f2750b2b5df";
        assert_eq!(
            ballot_board_name(event, 3).unwrap(),
            "ballotsfdd21db2dd68497490eb7f2750b2b5dfb3"
        );
        let id = uuid::Uuid::from_u128(5);
        assert_eq!(
            ballot_delivery_id("fdd21db2-dd68-4974-90eb-7f2750b2b5df", &id),
            "ballot-box:fdd21db2-dd68-4974-90eb-7f2750b2b5df:00000000-0000-0000-0000-000000000005"
        );
    }
}
