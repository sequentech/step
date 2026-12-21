// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The ballot box against a real server, in the database of
//! `ELECTORAL_LOG_TEST_DATABASE_URL`. Each test uses events of its own and drops
//! their ballot boxes at the end. A cast vote is a record on one of its event's
//! ballot boards, and nothing else.

use anyhow::Result;
use chrono::{DateTime, Utc};
use electoral_log::adapters::ballot_box::{
    ballot_board_index, ballot_delivery_id, signed_ballot_hash, AcceptBallot, AcceptOutcome,
    AcceptReceived, BallotStatus, BALLOT_BOARDS,
};
use electoral_log::adapters::ballot_box_locator::{
    LocatedCastVote, LocatorDirection, LocatorOrder,
};
use electoral_log::adapters::ballot_box_reads::{
    tally_ballots_query, BallotIdMatch, BucketRange, DirectCastEvidence, FirstValidVote,
    FirstValidVotes, FirstVoteScope, IpBallotsFilter, Participation, SEQUENCE_SETTLED_SECS,
};
use electoral_log::adapters::ballot_box_received::{
    ReceiptEvidence, ReceiveBallot, ReceiveOutcome, ReceivedSignature, ReceivedStatus,
};
use electoral_log::adapters::ballot_box_seal::{
    box_ballots, insert_seal, is_sealed_refusal, try_lock_ballot_box, BallotBoxId, BoxBallot,
    NewSeal, SealOutcome,
};
use electoral_log::adapters::ballot_box_status::{BallotToReview, VoterBallotState};
use electoral_log::adapters::postgres::{append_in, PostgresStore};
use electoral_log::adapters::privacy::BallotIdentity;
use electoral_log::domain::BallotColumns;
use electoral_log::ports::ElectoralLogStore;
use electoral_log::{ElectoralLogMessage, LogEntry, StoredRecord};
use std::collections::HashSet;
use std::time::Duration;
use uuid::Uuid;

/// A signer for the ballot box's records.
fn test_signer() -> electoral_log::signer::SharedSigner {
    electoral_log::signer::software(
        voting_crypto::signing::SigningKey::generate().expect("a signing key"),
    )
}

/// Applying the schema takes locks that deadlock with the appends of tests running
/// at the same time, so each test binary applies it once.
static SCHEMA: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

async fn initialized(store: &PostgresStore) -> Result<()> {
    SCHEMA.get_or_try_init(|| store.initialize()).await?;
    Ok(())
}

async fn store() -> Result<PostgresStore> {
    let config = std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?;
    let store = PostgresStore::new(config)?;
    initialized(&store).await?;
    Ok(store)
}

/// Delete the ballot boards of an event whose sealed ballot box is kept, so that
/// its records do not stay in the database that the tests share. The seal guard
/// refuses deleting a sealed box's records, so they go with triggers off, as only
/// a superuser can.
async fn discard_sealed_ballot_boards(store: &PostgresStore, event: &str) -> Result<()> {
    let boards = store.ballot_boards(event).await?;
    let mut client = store.client().await?;
    let tx = client.transaction().await?;
    tx.batch_execute("SET LOCAL session_replication_role = replica")
        .await?;
    tx.execute(
        "DELETE FROM electoral_log_messages WHERE board_name = ANY($1)",
        &[&boards],
    )
    .await?;
    tx.commit().await?;
    for board in boards {
        store.delete_board(&board).await?;
    }
    Ok(())
}

async fn drop_ballot_box(store: &PostgresStore, event: &str) -> Result<()> {
    store.drop_ballot_box(event).await?;
    assert!(!store.has_ballot_box(event).await?);
    Ok(())
}

struct Vote {
    event: String,
    election: String,
    area: String,
    voter: String,
    ballot: String,
    allowed: i32,
    channel: &'static str,
    ip: Option<&'static str>,
    country: Option<&'static str>,
    status: BallotStatus,
    content: &'static str,
}

impl Vote {
    fn new(event: &str, election: &str, area: &str, voter: &str, allowed: i32) -> Self {
        Self {
            event: event.into(),
            election: election.into(),
            area: area.into(),
            voter: voter.into(),
            ballot: Uuid::new_v4().simple().to_string(),
            allowed,
            channel: "ONLINE",
            ip: Some("192.0.2.1"),
            country: Some("ES"),
            status: BallotStatus::Valid,
            content: "ciphertext",
        }
    }

    fn with_content(mut self, content: &'static str) -> Self {
        self.content = content;
        self
    }

    fn sent_from(
        mut self,
        channel: &'static str,
        ip: Option<&'static str>,
        country: Option<&'static str>,
    ) -> Self {
        self.channel = channel;
        self.ip = ip;
        self.country = country;
        self
    }

    fn with_status(mut self, status: BallotStatus) -> Self {
        self.status = status;
        self
    }

    async fn accept(&self, store: &PostgresStore) -> Result<i64> {
        Ok(self.accept_with_id(store).await?.0)
    }

    async fn accept_with_id(&self, store: &PostgresStore) -> Result<(i64, String)> {
        match store.accept_ballot(&self.request(), &test_signer()).await? {
            AcceptOutcome::Accepted { seq, id } => Ok((seq, id)),
            other => anyhow::bail!("unexpected {other:?}"),
        }
    }

    fn request(&self) -> AcceptBallot<'_> {
        AcceptBallot {
            election_event_id: &self.event,
            election_id: &self.election,
            area_id: &self.area,
            voter_id: &self.voter,
            ballot_id: &self.ballot,
            format: "test",
            content: self.content,
            voter_signature: None,
            pseudonym_hash: &[1; 64],
            ballot_hash: &[2; 64],
            voting_channel: self.channel,
            status: self.status,
            voter_ip: self.ip,
            voter_country: self.country,
            username: Some("voter"),
            allowed_votes: self.allowed,
        }
    }
}

fn ids() -> (String, String, String, String) {
    (
        Uuid::new_v4().to_string(),
        Uuid::new_v4().to_string(),
        Uuid::new_v4().to_string(),
        Uuid::new_v4().to_string(),
    )
}

/// A cast-vote record of `voter`'s ballot as the ballot box appends one, accepted
/// at `created` (Unix seconds) with `status`, with the ballot's UUID. Its message is
/// not a signed statement: the reads do not look at it.
fn ballot_record(
    event: &str,
    election: &str,
    area: &str,
    voter: &str,
    created: i64,
    status: &str,
) -> (String, LogEntry) {
    let id = Uuid::new_v4();
    let entry = LogEntry {
        delivery_id: ballot_delivery_id(event, &id),
        message: ElectoralLogMessage {
            id: 0,
            created,
            sender_pk: "sender".into(),
            statement_timestamp: created,
            statement_kind: "CastVoteWithChannel".into(),
            message: id.as_bytes().to_vec(),
            version: "3".into(),
            user_id: Some(voter.into()),
            username: None,
            election_id: Some(election.into()),
            area_id: Some(area.into()),
            ballot_id: Some(Uuid::new_v4().simple().to_string()),
            ballot: Some(BallotColumns {
                format: Some("test".into()),
                content: Some("synthetic".into()),
                voter_signature: None,
                voting_channel: Some("ONLINE".into()),
                status: status.into(),
            }),
        },
    };
    (id.to_string(), entry)
}

/// Append [`ballot_record`] to the voter's ballot board; returns the ballot's UUID
/// and `seq`.
async fn append_ballot(
    store: &PostgresStore,
    event: &str,
    election: &str,
    area: &str,
    voter: &str,
    created: i64,
    status: &str,
) -> Result<(String, i64)> {
    let board = store.voter_ballot_board(event, voter).await?;
    let (id, entry) = ballot_record(event, election, area, voter, created, status);
    let mut client = store.client().await?;
    let tx = client.transaction().await?;
    let stored = append_in(&tx, &board, &[entry]).await?;
    tx.commit().await?;
    Ok((id, stored[0].id))
}

/// Voters, from `prefix`, whose records go to different ballot boards.
fn voters_on_different_boards(prefix: &str) -> (String, String) {
    let first = format!("{prefix}-0");
    let board = ballot_board_index(&first, BALLOT_BOARDS);
    let second = (1..)
        .map(|n| format!("{prefix}-{n}"))
        .find(|voter| ballot_board_index(voter, BALLOT_BOARDS) != board)
        .unwrap();
    (first, second)
}

fn now_secs() -> i64 {
    Utc::now().timestamp()
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn votes_follow_the_revote_and_area_rules() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_area) = ids();
    store.create_ballot_box(&event).await?;
    store.create_ballot_box(&event).await?;
    assert!(store.has_ballot_box(&event).await?);

    let first = Vote::new(&event, &election, &area, "voter-a", 2);
    assert!(matches!(
        store
            .accept_ballot(&first.request(), &test_signer())
            .await?,
        AcceptOutcome::Accepted { .. }
    ));
    let again = Vote::new(&event, &election, &area, "voter-a", 2);
    assert!(matches!(
        store
            .accept_ballot(&again.request(), &test_signer())
            .await?,
        AcceptOutcome::Accepted { .. }
    ));
    let third = Vote::new(&event, &election, &area, "voter-a", 2);
    assert_eq!(
        store
            .accept_ballot(&third.request(), &test_signer())
            .await?,
        AcceptOutcome::TooManyVotes
    );
    let elsewhere = Vote::new(&event, &election, &other_area, "voter-a", 0);
    assert_eq!(
        store
            .accept_ballot(&elsewhere.request(), &test_signer())
            .await?,
        AcceptOutcome::VotedInOtherArea
    );

    let state = store
        .voter_state(&event, &election, "voter-a")
        .await?
        .unwrap();
    assert_eq!(state.votes, 2);
    assert_eq!(state.last_ballot_id, again.ballot);

    // A reused ballot ID changes nothing, not even the voter's count.
    let mut reused = Vote::new(&event, &election, &area, "voter-b", 0);
    reused.ballot = first.ballot.clone();
    assert_eq!(
        store
            .accept_ballot(&reused.request(), &test_signer())
            .await?,
        AcceptOutcome::DuplicateBallotId
    );
    assert!(store
        .voter_state(&event, &election, "voter-b")
        .await?
        .is_none());

    // 0 allows any number of votes.
    for _ in 0..5 {
        let vote = Vote::new(&event, &election, &area, "voter-c", 0);
        assert!(matches!(
            store.accept_ballot(&vote.request(), &test_signer()).await?,
            AcceptOutcome::Accepted { .. }
        ));
    }
    assert_eq!(
        store
            .voter_state(&event, &election, "voter-c")
            .await?
            .unwrap()
            .votes,
        5
    );

    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn concurrent_votes_of_one_voter_respect_the_limit() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let mut tasks = Vec::new();
    for _ in 0..24 {
        let store = store.clone();
        let vote = Vote::new(&event, &election, &area, "voter", 3);
        tasks.push(tokio::spawn(async move {
            store.accept_ballot(&vote.request(), &test_signer()).await
        }));
    }
    let mut accepted = 0;
    for task in tasks {
        if matches!(task.await??, AcceptOutcome::Accepted { .. }) {
            accepted += 1;
        }
    }
    assert_eq!(accepted, 3);
    assert_eq!(
        store
            .voter_state(&event, &election, "voter")
            .await?
            .unwrap()
            .votes,
        3
    );
    assert_eq!(store.voter_ballots(&event, "voter").await?.len(), 3);
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn pending_ballots_become_valid_or_rejected_and_rejections_give_votes_back() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_area) = ids();
    store.create_ballot_box(&event).await?;

    let pending =
        Vote::new(&event, &election, &area, "voter-a", 1).with_status(BallotStatus::Pending);
    let (_, pending_id) = pending.accept_with_id(&store).await?;
    let found = store.pending_ballot(&event, &pending_id).await?.unwrap();
    assert_eq!(found.voter_id, "voter-a");
    assert_eq!(found.status, BallotStatus::Pending);
    assert_eq!(
        store.voter_ballot_state(&event, "voter-a").await?,
        VoterBallotState {
            has_pending: true,
            has_valid: false
        }
    );
    // A pending ballot counts toward the limit.
    let again = Vote::new(&event, &election, &area, "voter-a", 1);
    assert_eq!(
        store
            .accept_ballot(&again.request(), &test_signer())
            .await?,
        AcceptOutcome::TooManyVotes
    );

    // Only the expected status changes, and only once.
    assert!(
        !store
            .set_ballot_status(
                &event,
                "voter-a",
                &pending_id,
                BallotStatus::Valid,
                BallotStatus::Rejected,
                "test",
                &test_signer()
            )
            .await?
    );
    assert!(
        store
            .set_ballot_status(
                &event,
                "voter-a",
                &pending_id,
                BallotStatus::Pending,
                BallotStatus::Valid,
                "test",
                &test_signer()
            )
            .await?
    );
    assert!(
        !store
            .set_ballot_status(
                &event,
                "voter-a",
                &pending_id,
                BallotStatus::Pending,
                BallotStatus::Rejected,
                "test",
                &test_signer()
            )
            .await?
    );
    assert!(store.pending_ballot(&event, &pending_id).await?.is_none());
    assert_eq!(
        store.voter_ballot_state(&event, "voter-a").await?,
        VoterBallotState {
            has_pending: false,
            has_valid: true
        }
    );
    assert!(store
        .set_ballot_status(
            &event,
            "voter-a",
            &pending_id,
            BallotStatus::Rejected,
            BallotStatus::Valid,
            "test",
            &test_signer()
        )
        .await
        .is_err());

    // A rejected ballot no longer counts: the voter votes again, even in another area.
    let rejected =
        Vote::new(&event, &election, &area, "voter-b", 1).with_status(BallotStatus::Pending);
    let (_, rejected_id) = rejected.accept_with_id(&store).await?;
    assert!(
        store
            .set_ballot_status(
                &event,
                "voter-b",
                &rejected_id,
                BallotStatus::Pending,
                BallotStatus::Rejected,
                "test",
                &test_signer()
            )
            .await?
    );
    assert_eq!(
        store
            .voter_state(&event, &election, "voter-b")
            .await?
            .unwrap()
            .votes,
        0
    );
    assert_eq!(
        store.voter_ballot_state(&event, "voter-b").await?,
        VoterBallotState::default()
    );
    let elsewhere = Vote::new(&event, &election, &other_area, "voter-b", 1);
    elsewhere.accept(&store).await?;
    let state = store
        .voter_state(&event, &election, "voter-b")
        .await?
        .unwrap();
    assert_eq!((state.votes, state.area_id), (1, other_area.clone()));

    // Rejecting a voter's ballots covers pending and valid ones, in every election.
    let other_election = Uuid::new_v4().to_string();
    Vote::new(&event, &election, &area, "voter-c", 0)
        .accept(&store)
        .await?;
    Vote::new(&event, &election, &area, "voter-c", 0)
        .with_status(BallotStatus::Pending)
        .accept(&store)
        .await?;
    Vote::new(&event, &other_election, &area, "voter-c", 0)
        .accept(&store)
        .await?;
    assert_eq!(
        store
            .reject_voter_ballots(&event, "voter-c", "test", &test_signer())
            .await?,
        3
    );
    assert_eq!(
        store
            .reject_voter_ballots(&event, "voter-c", "test", &test_signer())
            .await?,
        0
    );
    for election in [&election, &other_election] {
        assert_eq!(
            store
                .voter_state(&event, election, "voter-c")
                .await?
                .unwrap()
                .votes,
            0
        );
    }

    let mut states = store.voter_ballot_states(&event).await?;
    states.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        states,
        vec![
            (
                "voter-a".to_string(),
                VoterBallotState {
                    has_pending: false,
                    has_valid: true
                }
            ),
            (
                "voter-b".to_string(),
                VoterBallotState {
                    has_pending: false,
                    has_valid: true
                }
            ),
        ]
    );
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn pending_ballots_are_listed_for_review_in_pages() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let mut ids = Vec::new();
    for voter in ["v1", "v2", "v3"] {
        let vote = Vote::new(&event, &election, &area, voter, 1).with_status(BallotStatus::Pending);
        ids.push(vote.accept_with_id(&store).await?.1);
    }
    Vote::new(&event, &election, &area, "v4", 1)
        .accept(&store)
        .await?;
    ids.sort();

    let mut listed = Vec::new();
    let mut after: Option<BallotToReview> = None;
    loop {
        let page = store.ballots_to_review(after.as_ref(), 0.0, 2).await?;
        let Some(last) = page.last().cloned() else {
            break;
        };
        listed.extend(
            page.into_iter()
                .filter(|ballot| ballot.election_event_id == event)
                .map(|ballot| ballot.id),
        );
        after = Some(last);
    }
    assert_eq!(listed, ids);
    // Ballots younger than the given age wait for the next review.
    let young = store.ballots_to_review(None, 3600.0, 1000).await?;
    assert!(young.iter().all(|ballot| ballot.election_event_id != event));
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn an_accepted_vote_is_only_a_record_on_its_voters_ballot_board() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let boards = store.ballot_boards(&event).await?;
    assert_eq!(boards.len(), usize::try_from(BALLOT_BOARDS)?);
    let client = store.client().await?;
    let tables: Option<String> = client
        .query_one(
            "SELECT coalesce(to_regclass('ballot_box_ballot')::text, \
                             to_regclass('ballot_box_pending')::text)",
            &[],
        )
        .await?
        .get(0);
    assert_eq!(tables, None, "no table holds cast ballots");

    let vote = Vote::new(&event, &election, &area, "voter-a", 0)
        .with_content("the ballot")
        .sent_from("KIOSK", None, None)
        .with_status(BallotStatus::Pending);
    let (seq, id) = vote.accept_with_id(&store).await?;
    let board = store.voter_ballot_board(&event, "voter-a").await?;
    let records = client
        .query(
            "SELECT id, board_name, delivery_id, statement_kind, user_id, election_id, \
                    area_id, ballot_id, ballot_format, ballot_content, voting_channel, \
                    ballot_status \
             FROM electoral_log_messages WHERE board_name = ANY($1) ORDER BY id",
            &[&boards],
        )
        .await?;
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.get::<_, i64>(0), seq);
    assert_eq!(record.get::<_, String>(1), board);
    assert_eq!(
        record.get::<_, String>(2),
        ballot_delivery_id(&event, &id.parse()?)
    );
    assert_eq!(record.get::<_, String>(3), "CastVote");
    assert_eq!(
        record.get::<_, Option<String>>(4).as_deref(),
        Some("voter-a")
    );
    assert_eq!(record.get::<_, Option<String>>(5), Some(election.clone()));
    assert_eq!(record.get::<_, Option<String>>(6), Some(area.clone()));
    assert_eq!(
        record.get::<_, Option<String>>(7),
        Some(vote.ballot.clone())
    );
    assert_eq!(record.get::<_, Option<String>>(8).as_deref(), Some("test"));
    assert_eq!(
        record.get::<_, Option<String>>(9).as_deref(),
        Some("the ballot")
    );
    assert_eq!(
        record.get::<_, Option<String>>(10).as_deref(),
        Some("KIOSK")
    );
    assert_eq!(
        record.get::<_, Option<String>>(11).as_deref(),
        Some("pending")
    );
    let stored = &store.voter_ballots(&event, "voter-a").await?[0];
    assert_eq!(
        (stored.id.as_str(), stored.status),
        (id.as_str(), BallotStatus::Pending)
    );

    // A status change is a record of its own on the same board; the ballot's
    // status is that of its latest record.
    assert!(
        store
            .set_ballot_status(
                &event,
                "voter-a",
                &id,
                BallotStatus::Pending,
                BallotStatus::Valid,
                "confirmed",
                &test_signer(),
            )
            .await?
    );
    let change = client
        .query_one(
            "SELECT board_name, statement_kind, user_id, ballot_id, ballot_content, \
                    ballot_status \
             FROM electoral_log_messages WHERE board_name = ANY($1) AND id > $2",
            &[&boards, &seq],
        )
        .await?;
    assert_eq!(change.get::<_, String>(0), board);
    assert_eq!(change.get::<_, String>(1), "BallotStatusChanged");
    assert_eq!(
        change.get::<_, Option<String>>(2).as_deref(),
        Some("voter-a")
    );
    assert_eq!(
        change.get::<_, Option<String>>(3),
        Some(vote.ballot.clone())
    );
    assert_eq!(change.get::<_, Option<String>>(4), None);
    assert_eq!(change.get::<_, Option<String>>(5).as_deref(), Some("valid"));
    assert_eq!(
        store.voter_ballots(&event, "voter-a").await?[0].status,
        BallotStatus::Valid
    );
    let query = tally_ballots_query(&event, &election, &area)?;
    assert_eq!(client.query(&query, &[]).await?.len(), 1);

    // The board's records are signed and its log is consistent.
    let report = store.audit(&board, &[]).await?;
    assert!(report.is_clean(), "{:?}", report.findings());
    drop_ballot_box(&store, &event).await?;
    let left: i64 = client
        .query_one(
            "SELECT count(*) FROM electoral_log_messages WHERE board_name = ANY($1)",
            &[&boards],
        )
        .await?
        .get(0);
    assert_eq!(left, 0, "dropping the ballot box drops its boards");
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn concurrent_votes_of_many_voters_are_all_accepted_across_boards() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let mut tasks = Vec::new();
    for n in 0..300 {
        let store = store.clone();
        let vote = Vote::new(&event, &election, &area, &format!("voter-{n}"), 1);
        tasks.push(tokio::spawn(async move {
            store.accept_ballot(&vote.request(), &test_signer()).await
        }));
    }
    let mut seqs = HashSet::new();
    let mut ids = HashSet::new();
    for task in tasks {
        match task.await?? {
            AcceptOutcome::Accepted { seq, id } => {
                assert!(seqs.insert(seq));
                assert!(ids.insert(id));
            }
            other => anyhow::bail!("unexpected {other:?}"),
        }
    }
    assert_eq!(seqs.len(), 300);
    let used: i64 = store
        .client()
        .await?
        .query_one(
            "SELECT count(DISTINCT board_name) FROM cast_vote_records \
             WHERE election_event_id = $1::text::uuid",
            &[&event],
        )
        .await?
        .get(0);
    assert_eq!(used, i64::from(BALLOT_BOARDS));
    assert_eq!(
        store
            .participation(&event, Some(election.as_str()), None)
            .await?,
        Participation {
            ballots: 300,
            voters: 300
        }
    );
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn one_sequencer_at_a_time_holds_an_event() -> Result<()> {
    let store = store().await?;
    let event = Uuid::new_v4().to_string();
    assert!(store.take_sequencer_lease(&event, "a", 60).await?);
    assert!(store.take_sequencer_lease(&event, "a", 60).await?);
    assert!(!store.take_sequencer_lease(&event, "b", 60).await?);
    store.release_sequencer_lease(&event, "b").await?;
    assert!(!store.take_sequencer_lease(&event, "b", 60).await?);
    store.release_sequencer_lease(&event, "a").await?;
    assert!(store.take_sequencer_lease(&event, "b", 60).await?);
    store
        .client()
        .await?
        .execute(
            "DELETE FROM ballot_box_sequencer WHERE election_event_id = $1::text::uuid",
            &[&event],
        )
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn events_without_a_ballot_box_refuse_votes() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    assert!(!store.has_ballot_box(&event).await?);
    let vote = Vote::new(&event, &election, &area, "voter", 1);
    assert!(store
        .accept_ballot(&vote.request(), &test_signer())
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn reads_cover_voters_administrators_and_reports() -> Result<()> {
    let store = store().await?;
    let (event, first, second, area) = ids();
    store.create_ballot_box(&event).await?;
    let a1 = Vote::new(&event, &first, &area, "voter-a", 0);
    let a2 = Vote::new(&event, &first, &area, "voter-a", 0).sent_from(
        "KIOSK",
        Some("192.0.2.1"),
        Some("ES"),
    );
    let b = Vote::new(&event, &first, &area, "voter-b", 0).sent_from(
        "TELEPHONE",
        Some("198.51.100.7"),
        Some("FR"),
    );
    let c = Vote::new(&event, &second, &area, "voter-c", 0).sent_from("ONLINE", None, None);
    let d = Vote::new(&event, &first, &area, "voter-d", 0).with_status(BallotStatus::Pending);
    let e = Vote::new(&event, &first, &area, "voter-e", 0).with_status(BallotStatus::Rejected);
    for vote in [&a1, &a2, &b, &c, &d, &e] {
        vote.accept(&store).await?;
    }

    let ballots = store.voter_ballots(&event, "voter-a").await?;
    assert_eq!(
        ballots
            .iter()
            .map(|ballot| ballot.ballot_id.as_str())
            .collect::<Vec<_>>(),
        [a1.ballot.as_str(), a2.ballot.as_str()]
    );
    assert_eq!(ballots[1].voting_channel, "KIOSK");
    assert_eq!(ballots[1].status, BallotStatus::Valid);
    assert_eq!(ballots[1].election_id, first);
    assert!(ballots[0].accepted_at > 0 && ballots[0].accepted_at <= ballots[1].accepted_at);
    assert!(store.voter_ballots(&event, "nobody").await?.is_empty());

    let found = store
        .voter_ballot_contents(&event, "voter-a", &first, BallotIdMatch::Exact(&a1.ballot))
        .await?;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].content, "ciphertext");
    assert_eq!(found[0].ballot.area_id, area);
    assert_eq!(found[0].ballot.ballot_id, a1.ballot);
    let prefixed = store
        .voter_ballot_contents(
            &event,
            "voter-a",
            &first,
            BallotIdMatch::Prefix(&a2.ballot[..4]),
        )
        .await?;
    assert!(prefixed
        .iter()
        .any(|found| found.ballot.ballot_id == a2.ballot));
    for (voter, election, ballot_id) in [
        ("voter-a", &first, BallotIdMatch::Exact(&b.ballot)),
        ("voter-a", &first, BallotIdMatch::Exact(&a1.ballot[..4])),
        ("voter-a", &second, BallotIdMatch::Exact(&a1.ballot)),
        ("voter-b", &first, BallotIdMatch::Prefix(&a1.ballot)),
    ] {
        assert!(store
            .voter_ballot_contents(&event, voter, election, ballot_id)
            .await?
            .is_empty());
    }

    // The latest valid ballot of each voter: pending and rejected ones do not count.
    assert_eq!(
        store.voters_by_channel(&event, None).await?,
        [
            ("KIOSK".to_string(), 1),
            ("ONLINE".to_string(), 1),
            ("TELEPHONE".to_string(), 1)
        ]
    );
    assert_eq!(
        store
            .voters_by_channel(&event, Some(std::slice::from_ref(&second)))
            .await?,
        [("ONLINE".to_string(), 1)]
    );
    assert_eq!(
        store
            .voters_by_channel(&event, Some(&[first.clone(), second.clone()]))
            .await?,
        store.voters_by_channel(&event, None).await?
    );
    assert!(store.voters_by_channel(&event, Some(&[])).await?.is_empty());

    let today: String = store
        .client()
        .await?
        .query_one(
            "SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD')",
            &[],
        )
        .await?
        .get(0);
    let start = format!("{today} 00:00:00");
    let end = format!("{today} 23:59:59.999999");
    let day = BucketRange {
        resolution: "day",
        time_zone: "UTC",
        start: &start,
        end: &end,
        last_buckets: None,
    };
    let buckets = store
        .ballots_per_bucket(&event, None, &day, "ONLINE")
        .await?;
    assert!(buckets
        .iter()
        .all(|bucket| bucket.day == today && bucket.bucket == format!("{today}T00:00:00")));
    assert_eq!(
        buckets
            .iter()
            .map(|bucket| (bucket.channel.as_str(), bucket.count))
            .collect::<Vec<_>>(),
        [("KIOSK", 1), ("ONLINE", 2), ("TELEPHONE", 1)]
    );
    let three_days = BucketRange {
        last_buckets: Some(3),
        ..day.clone()
    };
    let buckets = store
        .ballots_per_bucket(
            &event,
            Some(std::slice::from_ref(&second)),
            &three_days,
            "ONLINE",
        )
        .await?;
    assert_eq!(buckets.len(), 3);
    assert_eq!(
        buckets
            .iter()
            .map(|bucket| bucket.count)
            .collect::<Vec<_>>(),
        [0, 0, 1]
    );

    // Cast-vote records carry no network data.
    assert!(store
        .ballots_by_ip(
            &event,
            &IpBallotsFilter {
                limit: 10,
                ..Default::default()
            },
        )
        .await?
        .is_empty());

    let voters: Vec<String> = ["voter-a", "voter-d", "voter-e", "nobody"]
        .map(String::from)
        .to_vec();
    let mut votes = store.votes_of_voters(&event, &voters, None).await?;
    votes.sort_by(|x, y| x.voter_id.cmp(&y.voter_id));
    assert_eq!(
        votes
            .iter()
            .map(|votes| (
                votes.voter_id.as_str(),
                votes.election_id.as_str(),
                votes.votes
            ))
            .collect::<Vec<_>>(),
        [
            ("voter-a", first.as_str(), 2),
            ("voter-d", first.as_str(), 1)
        ]
    );
    assert!(store
        .votes_of_voters(&event, &voters, Some(second.as_str()))
        .await?
        .is_empty());

    assert_eq!(
        store.participation(&event, None, None).await?,
        Participation {
            ballots: 4,
            voters: 3
        }
    );
    assert_eq!(
        store
            .participation(&event, Some(first.as_str()), None)
            .await?,
        Participation {
            ballots: 3,
            voters: 2
        }
    );
    assert_eq!(
        store
            .participation(&event, Some(first.as_str()), Some(area.as_str()))
            .await?,
        Participation {
            ballots: 3,
            voters: 2
        }
    );
    let (_, _, _, no_ballots_area) = ids();
    assert_eq!(
        store
            .participation(&event, Some(first.as_str()), Some(no_ballots_area.as_str()))
            .await?,
        Participation {
            ballots: 0,
            voters: 0
        }
    );
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn the_ballot_locator_counts_pages_and_finds_cast_votes() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_election) = ids();
    store.create_ballot_box(&event).await?;
    let first = Vote::new(&event, &election, &area, "voter-a", 2);
    let (_, first_id) = first.accept_with_id(&store).await?;
    let revote =
        Vote::new(&event, &election, &area, "voter-a", 2).with_status(BallotStatus::Pending);
    let (_, revote_id) = revote.accept_with_id(&store).await?;
    let other = Vote::new(&event, &election, &area, "voter-b", 1);
    other.accept(&store).await?;
    let elsewhere = Vote::new(&event, &other_election, &area, "voter-c", 1);
    elsewhere.accept(&store).await?;
    assert!(store.has_pending_status(&event).await?);
    // A status change is a record of the ballot board, but not a cast vote.
    assert!(
        store
            .set_ballot_status(
                &event,
                "voter-a",
                &revote_id,
                BallotStatus::Pending,
                BallotStatus::Valid,
                "test",
                &test_signer()
            )
            .await?
    );

    assert!(!store.has_pending_status(&event).await?);
    // A cast vote's statement signs its ballot's hash; a status change signs none.
    let client = store.client().await?;
    let message = |ballot_id: String, cast: bool| {
        let client = &client;
        async move {
            let row = client
                .query_one(
                    "SELECT message FROM electoral_log_messages \
                     WHERE ballot_id = $1 AND (ballot_content IS NOT NULL) = $2",
                    &[&ballot_id, &cast],
                )
                .await?;
            anyhow::Ok(row.get::<_, Vec<u8>>(0))
        }
    };
    assert_eq!(
        signed_ballot_hash(&message(first.ballot.clone(), true).await?)?,
        Some(vec![2; 64])
    );
    assert_eq!(
        signed_ballot_hash(&message(revote.ballot.clone(), false).await?)?,
        None
    );
    assert!(signed_ballot_hash(b"not a record").is_err());

    assert_eq!(store.count_cast_votes(&event, None).await?, 4);
    assert_eq!(store.count_cast_votes(&event, Some("")).await?, 4);
    assert_eq!(store.count_cast_votes(&event, Some(&election)).await?, 3);
    assert_eq!(
        store
            .count_cast_votes(&event, Some(&other_election))
            .await?,
        1
    );
    let (other_event, ..) = ids();
    assert_eq!(store.count_cast_votes(&other_event, None).await?, 0);
    assert!(store.count_cast_votes("not-an-event", None).await.is_err());

    // Pages in each order, then by record ID.
    let ballot_ids = |page: &[LocatedCastVote]| -> Vec<String> {
        page.iter().map(|vote| vote.ballot_id.clone()).collect()
    };
    let by_id = store
        .cast_votes_page(&event, Some(&election), &[], 10, 0)
        .await?;
    assert_eq!(
        ballot_ids(&by_id),
        [
            first.ballot.clone(),
            revote.ballot.clone(),
            other.ballot.clone()
        ]
    );
    assert!(by_id.windows(2).all(|pair| pair[0].id < pair[1].id));
    assert!(by_id.iter().all(|vote| vote.statement_kind == "CastVote"));
    let mut sorted = vec![
        first.ballot.clone(),
        revote.ballot.clone(),
        other.ballot.clone(),
    ];
    sorted.sort();
    for (order, direction, expected) in [
        (
            LocatorOrder::BallotId,
            LocatorDirection::Ascending,
            sorted.clone(),
        ),
        (
            LocatorOrder::BallotId,
            LocatorDirection::Descending,
            sorted.iter().rev().cloned().collect(),
        ),
        (
            LocatorOrder::Id,
            LocatorDirection::Descending,
            vec![
                other.ballot.clone(),
                revote.ballot.clone(),
                first.ballot.clone(),
            ],
        ),
    ] {
        let page = store
            .cast_votes_page(&event, Some(&election), &[(order, direction)], 10, 0)
            .await?;
        assert_eq!(ballot_ids(&page), expected, "{order:?} {direction:?}");
    }
    let by_time = store
        .cast_votes_page(
            &event,
            None,
            &[
                (
                    LocatorOrder::StatementTimestamp,
                    LocatorDirection::Ascending,
                ),
                (LocatorOrder::StatementKind, LocatorDirection::Descending),
            ],
            2,
            1,
        )
        .await?;
    assert_eq!(by_time.len(), 2);
    assert!(by_time[0].statement_timestamp <= by_time[1].statement_timestamp);
    assert!(store
        .cast_votes_page(&event, None, &[], -1, 0)
        .await
        .is_err());
    assert!(store
        .cast_votes_page(&event, None, &[], 1, -1)
        .await
        .is_err());

    // A voter finds their latest cast vote by a prefix of its Ballot ID.
    let found = store
        .voter_cast_vote(&event, Some(&election), "voter-a", "")
        .await?
        .expect("voter-a's latest vote");
    assert_eq!(found.ballot_id, revote.ballot);
    let prefix = first.ballot[..6].to_ascii_uppercase();
    assert_eq!(
        store
            .voter_cast_vote(&event, None, "voter-a", &prefix)
            .await?
            .map(|vote| vote.ballot_id),
        Some(first.ballot.clone())
    );
    assert_eq!(
        store
            .voter_cast_vote(&event, Some(&other_election), "voter-a", "")
            .await?,
        None
    );
    assert_eq!(
        store
            .voter_cast_vote(&event, None, "voter-b", &first.ballot[..8])
            .await?,
        None
    );
    assert!(store
        .voter_cast_vote(&event, None, "voter-a", "x%")
        .await
        .is_err());
    assert_eq!(first_id.len(), 36);
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn the_voters_who_voted_are_those_with_an_accepted_ballot_once_each() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_election) = ids();
    store.create_ballot_box(&event).await?;
    // Two valid ballots (a revote) list the voter once.
    Vote::new(&event, &election, &area, "voter-revote", 2)
        .accept(&store)
        .await?;
    Vote::new(&event, &election, &area, "voter-revote", 2)
        .accept(&store)
        .await?;
    Vote::new(&event, &election, &area, "voter-once", 1)
        .accept(&store)
        .await?;
    // Waiting for an external confirmation or refused: not an accepted vote.
    Vote::new(&event, &election, &area, "voter-pending", 1)
        .with_status(BallotStatus::Pending)
        .accept(&store)
        .await?;
    Vote::new(&event, &election, &area, "voter-rejected", 1)
        .with_status(BallotStatus::Rejected)
        .accept(&store)
        .await?;
    // Another Post's voter is not this Post's.
    Vote::new(&event, &other_election, &area, "voter-elsewhere", 1)
        .accept(&store)
        .await?;

    assert_eq!(
        store.accepted_voters(&event, &election).await?,
        ["voter-once", "voter-revote"]
    );
    assert_eq!(
        store.accepted_voters(&event, &other_election).await?,
        ["voter-elsewhere"]
    );
    // The same population participation counts.
    assert_eq!(
        store
            .participation(&event, Some(election.as_str()), None)
            .await?
            .voters,
        2
    );
    let (_, empty_post, _, _) = ids();
    assert!(store.accepted_voters(&event, &empty_post).await?.is_empty());
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn the_tally_reads_each_voters_latest_valid_ballot() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_area) = ids();
    store.create_ballot_box(&event).await?;
    let mut ids = Vec::new();
    for vote in [
        Vote::new(&event, &election, &area, "v1", 0).with_content("first"),
        Vote::new(&event, &election, &area, "v1", 0)
            .with_content("second")
            .sent_from("KIOSK", None, None),
        Vote::new(&event, &election, &area, "v1", 0).with_content("third"),
        Vote::new(&event, &election, &area, "v2", 0).with_content("valid"),
        Vote::new(&event, &election, &area, "v2", 0)
            .with_content("rejected")
            .with_status(BallotStatus::Rejected),
        Vote::new(&event, &election, &area, "v3", 0).with_status(BallotStatus::Pending),
        Vote::new(&event, &election, &other_area, "v4", 0),
    ] {
        ids.push(vote.accept_with_id(&store).await?.1);
    }
    // A ballot rejected later no longer counts: the voter's previous one does.
    assert!(
        store
            .set_ballot_status(
                &event,
                "v1",
                &ids[2],
                BallotStatus::Valid,
                BallotStatus::Rejected,
                "test",
                &test_signer(),
            )
            .await?
    );

    // Ballots never wait for a sequencer, and each is its own record.
    assert_eq!(store.unsequenced_count(&event, &election, &area).await?, 0);
    assert_eq!(
        store.pending_status_count(&event, &election, &area).await?,
        1
    );
    let board = store.voter_ballot_board(&event, "v1").await?;
    assert_eq!(
        store
            .unrecorded_count(&board, &event, &election, &area)
            .await?,
        0
    );

    let query = tally_ballots_query(&event, &election, &area)?;
    let rows: Vec<(String, String, String)> = store
        .client()
        .await?
        .query(&query, &[])
        .await?
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect();
    assert_eq!(
        rows,
        [
            ("v1".to_string(), "second".to_string(), "KIOSK".to_string()),
            ("v2".to_string(), "valid".to_string(), "ONLINE".to_string()),
        ]
    );
    assert!(tally_ballots_query(&event, &election, "x' OR '1'='1").is_err());
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn ballot_boxes_come_and_go_without_holding_back_other_events_votes() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    // A vote of the event in progress: its open transaction holds a lock on the
    // partitioned tables until it ends.
    let in_progress = store.client().await?;
    in_progress
        .batch_execute(&format!(
            "BEGIN;
             INSERT INTO ballot_box_voter (election_event_id, election_id, voter_id, area_id,
                 votes, last_ballot_id, updated_at)
             VALUES ('{event}', '{election}', 'in-progress', '{area}', 1, 'ballot', now());"
        ))
        .await?;

    let other = Uuid::new_v4().to_string();
    tokio::time::timeout(Duration::from_secs(5), store.create_ballot_box(&other)).await??;
    assert!(store.has_ballot_box(&other).await?);
    store.create_ballot_box(&other).await?;

    // Dropping waits for the transaction in progress, and votes go on meanwhile.
    let dropping = tokio::spawn({
        let store = store.clone();
        let other = other.clone();
        async move { store.drop_ballot_box(&other).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!dropping.is_finished());
    let vote = Vote::new(&event, &election, &area, "voter", 0);
    let accepted = tokio::time::timeout(
        Duration::from_secs(5),
        store.accept_ballot(&vote.request(), &test_signer()),
    )
    .await??;
    assert!(matches!(accepted, AcceptOutcome::Accepted { .. }));
    in_progress.batch_execute("ROLLBACK").await?;
    tokio::time::timeout(Duration::from_secs(10), dropping).await???;
    assert!(!store.has_ballot_box(&other).await?);
    store.drop_ballot_box(&other).await?;

    let ballots = store.voter_ballots(&event, "voter").await?;
    assert_eq!(ballots.len(), 1);
    drop_ballot_box(&store, &event).await
}

fn ballot_box<'a>(event: &'a str, election: &'a str, area: &'a str) -> BallotBoxId<'a> {
    BallotBoxId {
        election_event_id: event,
        election_id: election,
        area_id: area,
    }
}

fn seal_record(ballot_box: BallotBoxId<'_>, kind: &str) -> LogEntry {
    LogEntry {
        delivery_id: format!(
            "{kind}:{}:{}:{}",
            ballot_box.election_event_id, ballot_box.election_id, ballot_box.area_id
        ),
        message: ElectoralLogMessage {
            id: 0,
            created: 1,
            sender_pk: "sender".into(),
            statement_timestamp: 1,
            statement_kind: kind.into(),
            message: kind.as_bytes().to_vec(),
            version: "1".into(),
            user_id: None,
            username: None,
            election_id: Some(ballot_box.election_id.into()),
            area_id: Some(ballot_box.area_id.into()),
            ballot_id: None,
            ballot: None,
        },
    }
}

fn sealed(ballots: &[BoxBallot]) -> SealOutcome {
    SealOutcome::Sealed {
        seal_hash: vec![7; 64],
        manifest: vec![1, 2, 3],
        ballots_in_box: i64::try_from(ballots.len()).unwrap(),
        ballots_counted: i64::try_from(
            ballots
                .iter()
                .filter(|ballot| ballot.status == BallotStatus::Valid)
                .count(),
        )
        .unwrap(),
    }
}

/// Seal a box as the sealer does, in one transaction: lock it, read it, append the
/// seal's record and store the seal. `failed` stores a failed seal instead.
async fn seal_box(
    store: &PostgresStore,
    board: &str,
    ballot_box: BallotBoxId<'_>,
    failed: bool,
) -> Result<(StoredRecord, Vec<BoxBallot>)> {
    let mut client = store.client().await?;
    let tx = client.transaction().await?;
    assert!(try_lock_ballot_box(&tx, ballot_box).await?);
    let mut ballots = Vec::new();
    box_ballots(&tx, ballot_box, |ballot| {
        ballots.push(ballot);
        Ok(())
    })
    .await?;
    let (kind, outcome) = if failed {
        (
            "BallotBoxSealFailed",
            SealOutcome::Failed {
                reason: "unreadable ballot".into(),
            },
        )
    } else {
        ("BallotBoxSealed", sealed(&ballots))
    };
    let record = seal_record(ballot_box, kind);
    let mut stored = append_in(&tx, board, std::slice::from_ref(&record)).await?;
    assert_eq!(stored.len(), 1);
    assert!(
        insert_seal(
            &tx,
            &NewSeal {
                ballot_box,
                outcome: &outcome,
                signed_message: &record.message.message,
                record: &stored[0],
            },
        )
        .await?
    );
    tx.commit().await?;
    Ok((stored.remove(0), ballots))
}

fn sealed_error_message(error: &tokio_postgres::Error) -> Option<&str> {
    error.as_db_error().map(|error| error.message())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn a_sealed_box_refuses_every_write_and_other_boxes_take_them() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_area) = ids();
    store.create_ballot_box(&event).await?;
    let board = format!("sealtest{}", Uuid::new_v4().simple());
    store.create_board(&board).await?;
    let (_, sealed_id) = Vote::new(&event, &election, &area, "voter-a", 0)
        .with_content("sealed")
        .accept_with_id(&store)
        .await?;
    let (_, open_id) = Vote::new(&event, &election, &other_area, "voter-b", 0)
        .accept_with_id(&store)
        .await?;
    let sealed_box = ballot_box(&event, &election, &area);
    let (record, read) = seal_box(&store, &board, sealed_box, false).await?;
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].voter_id, "voter-a");
    assert_eq!(read[0].content, "sealed");

    // New ballots: only the sealed box refuses them, and the refusal stores nothing.
    let refused = Vote::new(&event, &election, &area, "voter-c", 0);
    assert_eq!(
        store
            .accept_ballot(&refused.request(), &test_signer())
            .await?,
        AcceptOutcome::BallotBoxSealed
    );
    assert!(store
        .voter_state(&event, &election, "voter-c")
        .await?
        .is_none());
    let open = Vote::new(&event, &election, &other_area, "voter-d", 0);
    assert!(matches!(
        store.accept_ballot(&open.request(), &test_signer()).await?,
        AcceptOutcome::Accepted { .. }
    ));

    // Status changes.
    let error = store
        .set_ballot_status(
            &event,
            "voter-a",
            &sealed_id,
            BallotStatus::Valid,
            BallotStatus::Rejected,
            "test",
            &test_signer(),
        )
        .await
        .unwrap_err();
    assert!(is_sealed_refusal(&error), "{error:#}");
    let error = store
        .reject_voter_ballots(&event, "voter-a", "test", &test_signer())
        .await
        .unwrap_err();
    assert!(is_sealed_refusal(&error), "{error:#}");
    assert_eq!(
        store.voter_ballots(&event, "voter-a").await?[0].status,
        BallotStatus::Valid
    );
    assert!(
        store
            .set_ballot_status(
                &event,
                "voter-b",
                &open_id,
                BallotStatus::Valid,
                BallotStatus::Rejected,
                "test",
                &test_signer()
            )
            .await?
    );

    let client = store.client().await?;

    // Its records can't be written directly either: not changed, deleted or
    // copied. (The tests share their database, so truncating is not tried.)
    let sealed_record: i64 = client
        .query_one(
            "SELECT seq FROM cast_vote_records WHERE id = $1::text::uuid",
            &[&sealed_id],
        )
        .await?
        .get(0);
    for statement in [
        format!("UPDATE electoral_log_messages SET ballot_status = 'rejected' WHERE id = {sealed_record}"),
        format!("DELETE FROM electoral_log_messages WHERE id = {sealed_record}"),
        format!(
            "CREATE TEMP TABLE copied ON COMMIT DROP AS \
                 SELECT * FROM electoral_log_messages WHERE id = {sealed_record}; \
             UPDATE copied SET id = nextval(pg_get_serial_sequence('electoral_log_messages', 'id')), \
                 delivery_id = delivery_id || ':copy'; \
             INSERT INTO electoral_log_messages SELECT * FROM copied"
        ),
    ] {
        let error = client
            .batch_execute(&format!("BEGIN; {statement}; ROLLBACK"))
            .await
            .unwrap_err();
        client.batch_execute("ROLLBACK").await?;
        assert_eq!(
            sealed_error_message(&error),
            Some("ballot_box_sealed"),
            "{statement}"
        );
    }
    // An older release's schema, applied to the same database, redefines its own
    // row-level `ballot_box_seal_guard()`; the records' guard doesn't use it.
    let error = client
        .batch_execute(&format!(
            "BEGIN; \
             CREATE OR REPLACE FUNCTION ballot_box_seal_guard() RETURNS trigger \
                 LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$; \
             CREATE OR REPLACE FUNCTION ballot_box_seal_guard_truncate() RETURNS trigger \
                 LANGUAGE plpgsql AS $$ BEGIN RETURN NULL; END $$; \
             DELETE FROM electoral_log_messages WHERE id = {sealed_record}; ROLLBACK"
        ))
        .await
        .unwrap_err();
    client.batch_execute("ROLLBACK").await?;
    assert_eq!(sealed_error_message(&error), Some("ballot_box_sealed"));
    let mut repeatable = store.client().await?;
    let tx = repeatable
        .build_transaction()
        .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
        .start()
        .await?;
    let error = tx
        .batch_execute(&format!(
            "DELETE FROM electoral_log_messages WHERE id = {sealed_record}"
        ))
        .await
        .unwrap_err();
    assert_eq!(
        sealed_error_message(&error),
        Some("ballot_box_seal_requires_read_committed")
    );
    drop(tx);
    assert_eq!(
        store.voter_ballots(&event, "voter-a").await?[0].status,
        BallotStatus::Valid
    );

    // Seals are permanent.
    for statement in [
        format!(
            "UPDATE ballot_box_seal SET failure_reason = 'x' WHERE election_event_id = '{event}'"
        ),
        format!("DELETE FROM ballot_box_seal WHERE election_event_id = '{event}'"),
    ] {
        let error = client.batch_execute(&statement).await.unwrap_err();
        assert_eq!(
            sealed_error_message(&error),
            Some("ballot_box_seal_permanent"),
            "{statement}"
        );
    }
    // The truncate waits for every transaction that read the seals, those of other
    // tests' votes included, and queued it would hold back their seal checks: it
    // gives up its place in the queue each time instead, until it gets the lock.
    let started = std::time::Instant::now();
    loop {
        let error = client
            .batch_execute(
                "BEGIN; SET LOCAL lock_timeout = '100ms'; TRUNCATE ballot_box_seal; ROLLBACK",
            )
            .await
            .unwrap_err();
        client.batch_execute("ROLLBACK").await?;
        if error.code() == Some(&tokio_postgres::error::SqlState::LOCK_NOT_AVAILABLE)
            && started.elapsed() < std::time::Duration::from_secs(60)
        {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            continue;
        }
        assert_eq!(
            sealed_error_message(&error),
            Some("ballot_box_seal_permanent")
        );
        break;
    }

    // Reads of the seals.
    let seal = store.ballot_box_seal(sealed_box).await?.unwrap();
    assert_eq!(seal.election_id, election);
    assert_eq!(seal.area_id, area);
    assert_eq!(seal.outcome, sealed(&read));
    assert_eq!(seal.signed_message, b"BallotBoxSealed".to_vec());
    assert_eq!(seal.log_delivery_id, record.delivery_id);
    assert_eq!(seal.log_uid, record.log_uid);
    assert_eq!(seal.log_leaf_index, record.leaf_index);
    assert!(store.has_ballot_box_seals(&event).await?);
    assert!(!store.has_ballot_box_seals(&election).await?);
    assert_eq!(store.ballot_box_seals(&event).await?, vec![seal.clone()]);
    assert_eq!(
        store.voter_sealed_boxes(&event, "voter-a").await?,
        vec![(election.clone(), area.clone())]
    );
    assert!(store
        .voter_sealed_boxes(&event, "voter-b")
        .await?
        .is_empty());
    let mut areas = vec![area.clone(), other_area.clone()];
    areas.sort();
    assert_eq!(store.ballot_box_areas(&event, &election).await?, areas);

    // The tally reads the seal, its record and the box's ballots in one snapshot.
    let mut ballots = Vec::new();
    let read_box = store
        .read_sealed_box(&board, sealed_box, |ballot| {
            ballots.push(ballot);
            Ok(())
        })
        .await?;
    assert_eq!(read_box.seal, Some(seal));
    assert_eq!(read_box.seal_records.len(), 1);
    assert_eq!(read_box.seal_records[0].id, record.id);
    assert_eq!(ballots, read);
    let mut unsealed = 0;
    let open_box = store
        .read_sealed_box(&board, ballot_box(&event, &election, &other_area), |_| {
            unsealed += 1;
            Ok(())
        })
        .await?;
    assert!(open_box.seal.is_none() && open_box.seal_records.is_empty());
    assert_eq!(unsealed, 0);

    // A failed seal locks its box too.
    seal_box(
        &store,
        &board,
        ballot_box(&event, &election, &other_area),
        true,
    )
    .await?;
    let late = Vote::new(&event, &election, &other_area, "voter-e", 0);
    assert_eq!(
        store.accept_ballot(&late.request(), &test_signer()).await?,
        AcceptOutcome::BallotBoxSealed
    );
    let failed = store
        .ballot_box_seal(ballot_box(&event, &election, &other_area))
        .await?
        .unwrap();
    assert_eq!(
        failed.outcome,
        SealOutcome::Failed {
            reason: "unreadable ballot".into()
        }
    );

    // A sealed ballot box is kept until its event's database is dropped.
    assert!(store.drop_ballot_box(&event).await.is_err());
    assert!(store.has_ballot_box(&event).await?);
    discard_sealed_ballot_boards(&store, &event).await?;
    store.delete_board(&board).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn writes_wait_for_a_seal_in_progress_and_a_seal_waits_for_no_write() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_area) = ids();
    store.create_ballot_box(&event).await?;
    let board = format!("sealtest{}", Uuid::new_v4().simple());
    store.create_board(&board).await?;
    let (_, ballot) = Vote::new(&event, &election, &area, "voter-a", 0)
        .accept_with_id(&store)
        .await?;
    let sealed_box = ballot_box(&event, &election, &area);
    let accept_later = |voter: &'static str| {
        let store = store.clone();
        let vote = Vote::new(&event, &election, &area, voter, 0);
        tokio::spawn(async move { store.accept_ballot(&vote.request(), &test_signer()).await })
    };

    // A write in progress, which checks the box's seal first, keeps the sealer
    // out, without making it wait.
    let _ = ballot;
    let writer = store.client().await?;
    writer
        .batch_execute(&format!(
            "BEGIN; SELECT ballot_box_seal_check('{event}', '{election}', '{area}')"
        ))
        .await?;
    let mut sealer = store.client().await?;
    let tx = sealer.transaction().await?;
    assert!(!try_lock_ballot_box(&tx, sealed_box).await?);
    tx.rollback().await?;
    writer.batch_execute("COMMIT").await?;

    // While the sealer holds the box, its writes wait and other boxes' do not.
    let tx = sealer.transaction().await?;
    assert!(try_lock_ballot_box(&tx, sealed_box).await?);
    let waiting = accept_later("voter-b");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!waiting.is_finished());
    let other = Vote::new(&event, &election, &other_area, "voter-c", 0);
    assert!(matches!(
        tokio::time::timeout(
            Duration::from_secs(5),
            store.accept_ballot(&other.request(), &test_signer())
        )
        .await??,
        AcceptOutcome::Accepted { .. }
    ));
    // A seal given up lets the write through.
    tx.rollback().await?;
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(5), waiting).await???,
        AcceptOutcome::Accepted { .. }
    ));

    // A write that waited for a seal that commits is refused.
    let tx = sealer.transaction().await?;
    assert!(try_lock_ballot_box(&tx, sealed_box).await?);
    let waiting = accept_later("voter-d");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!waiting.is_finished());
    let record = seal_record(sealed_box, "BallotBoxSealed");
    let stored = append_in(&tx, &board, std::slice::from_ref(&record)).await?;
    let outcome = SealOutcome::Failed {
        reason: "reason".into(),
    };
    assert!(
        insert_seal(
            &tx,
            &NewSeal {
                ballot_box: sealed_box,
                outcome: &outcome,
                signed_message: &record.message.message,
                record: &stored[0],
            },
        )
        .await?
    );
    tx.commit().await?;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), waiting).await???,
        AcceptOutcome::BallotBoxSealed
    );
    assert!(store
        .voter_state(&event, &election, "voter-d")
        .await?
        .is_none());

    // A box is sealed once: a second seal stores nothing.
    let tx = sealer.transaction().await?;
    assert!(try_lock_ballot_box(&tx, sealed_box).await?);
    let again = LogEntry {
        delivery_id: format!("{}-again", record.delivery_id),
        ..record.clone()
    };
    let stored = append_in(&tx, &board, std::slice::from_ref(&again)).await?;
    assert!(
        !insert_seal(
            &tx,
            &NewSeal {
                ballot_box: sealed_box,
                outcome: &outcome,
                signed_message: &again.message.message,
                record: &stored[0],
            },
        )
        .await?
    );
    tx.rollback().await?;
    assert_eq!(
        store
            .ballot_box_seal(sealed_box)
            .await?
            .unwrap()
            .log_delivery_id,
        record.delivery_id
    );
    discard_sealed_ballot_boards(&store, &event).await?;
    store.delete_board(&board).await
}

fn receipt(ballot_id: &str) -> ReceivedSignature {
    ReceivedSignature {
        ballot_id: ballot_id.into(),
        key_id: "key".into(),
        received_signature: format!("signed {ballot_id}"),
    }
}

/// A short Ballot ID of its own.
fn short_ballot_id() -> String {
    let hex = Uuid::new_v4().simple().to_string().to_uppercase();
    format!("{}-{}", &hex[..4], &hex[4..8])
}

fn received_at() -> DateTime<Utc> {
    DateTime::from_timestamp_millis(1_841_396_472_123).unwrap()
}

struct Received {
    event: String,
    election: String,
    area: String,
    voter: &'static str,
    hash: String,
}

impl Received {
    fn new(event: &str, election: &str, area: &str, voter: &'static str) -> Self {
        Self {
            event: event.into(),
            election: election.into(),
            area: area.into(),
            voter,
            hash: Uuid::new_v4().simple().to_string(),
        }
    }

    fn request(&self) -> ReceiveBallot<'_> {
        ReceiveBallot {
            election_event_id: &self.event,
            election_id: &self.election,
            area_id: &self.area,
            voter_id: self.voter,
            ballot_hash: &self.hash,
            content: "received ciphertext",
            voter_signing_pk: "voter key",
            voter_ballot_signature: "voter signature",
        }
    }

    async fn receive(&self, store: &PostgresStore, ballot_id: &str) -> Result<String> {
        match store
            .receive_ballot(&self.request(), received_at(), |_| Ok(receipt(ballot_id)))
            .await?
        {
            ReceiveOutcome::Received(received) => Ok(received.ballot_id),
            other => anyhow::bail!("unexpected {other:?}"),
        }
    }

    /// The vote that casts it, allowing `allowed` votes.
    fn vote(&self, allowed: i32) -> Vote {
        let mut vote = Vote::new(&self.event, &self.election, &self.area, self.voter, allowed)
            .with_content("received ciphertext");
        vote.ballot = self.hash.clone();
        vote
    }
}

fn cast(ballot_id: &str) -> AcceptReceived<'_> {
    AcceptReceived {
        ballot_id,
        cast_at: received_at() + chrono::Duration::seconds(30),
        cast_signature: "cast signature",
        cast_receipt_signature: "receipt signature",
    }
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn received_ballots_are_stored_once_under_a_free_ballot_id() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let first = Received::new(&event, &election, &area, "voter-a");
    let taken = short_ballot_id();
    let ReceiveOutcome::Received(received) = store
        .receive_ballot(&first.request(), received_at(), |_| Ok(receipt(&taken)))
        .await?
    else {
        anyhow::bail!("not received");
    };
    assert_eq!(received.ballot_id, taken);
    assert_eq!(received.status, ReceivedStatus::Received);
    assert_eq!(received.received_at, received_at());
    assert_eq!(received.received_signature, format!("signed {taken}"));
    assert_eq!(received.cast_at, None);

    // The same ballot again: the receipt stored then, without signing another.
    assert_eq!(
        store
            .receive_ballot(&first.request(), received_at(), |_| {
                anyhow::bail!("signed again")
            })
            .await?,
        ReceiveOutcome::AlreadyReceived(received.clone())
    );

    // A taken Ballot ID is signed again a millisecond later.
    let second = Received::new(&event, &election, &area, "voter-b");
    let free = short_ballot_id();
    let mut signed = Vec::new();
    let ReceiveOutcome::Received(other) = store
        .receive_ballot(&second.request(), received_at(), |time| {
            signed.push(time);
            Ok(receipt(if signed.len() == 1 { &taken } else { &free }))
        })
        .await?
    else {
        anyhow::bail!("not received");
    };
    assert_eq!(other.ballot_id, free);
    assert_eq!(
        signed,
        [
            received_at(),
            received_at() + chrono::Duration::milliseconds(1)
        ]
    );
    assert_eq!(other.received_at, signed[1]);

    // Nothing is stored when every attempt's Ballot ID is taken.
    let third = Received::new(&event, &election, &area, "voter-c");
    let mut attempts = 0;
    assert_eq!(
        store
            .receive_ballot(&third.request(), received_at(), |_| {
                attempts += 1;
                Ok(receipt(&taken))
            })
            .await?,
        ReceiveOutcome::NoFreeBallotId
    );
    assert_eq!(attempts, 8);
    assert!(store
        .received_ballot(&event, &election, "voter-c", &third.hash)
        .await?
        .is_none());

    // Reads by ballot hash and by Ballot ID, of the voter's own ballots only.
    assert_eq!(
        store
            .received_ballot(&event, &election, "voter-a", &first.hash)
            .await?,
        Some(received.clone())
    );
    assert_eq!(
        store
            .received_ballot_by_id(&event, &election, "voter-a", &taken)
            .await?,
        Some(received)
    );
    assert!(store
        .received_ballot_by_id(&event, &election, "voter-b", &taken)
        .await?
        .is_none());
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn received_ballots_are_cast_once_and_refusals_keep_them_received() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_area) = ids();
    store.create_ballot_box(&event).await?;

    let ballot = Received::new(&event, &election, &area, "voter-a");
    let ballot_id = ballot.receive(&store, &short_ballot_id()).await?;
    let vote = ballot.vote(1);
    // Only the voter's received ballot with that Ballot ID and hash is cast.
    assert_eq!(
        store
            .accept_received_ballot(&vote.request(), &cast("NONE-NONE"), &test_signer())
            .await?,
        AcceptOutcome::NotReceivable
    );
    let mut other_hash = ballot.vote(1);
    other_hash.ballot = Uuid::new_v4().simple().to_string();
    assert_eq!(
        store
            .accept_received_ballot(&other_hash.request(), &cast(&ballot_id), &test_signer())
            .await?,
        AcceptOutcome::NotReceivable
    );
    let id = match store
        .accept_received_ballot(&vote.request(), &cast(&ballot_id), &test_signer())
        .await?
    {
        AcceptOutcome::Accepted { id, .. } => id,
        other => anyhow::bail!("unexpected {other:?}"),
    };
    let stored = store
        .received_ballot_by_id(&event, &election, "voter-a", &ballot_id)
        .await?
        .unwrap();
    assert_eq!(stored.status, ReceivedStatus::Cast);
    assert_eq!(stored.cast_at, Some(cast(&ballot_id).cast_at));
    assert_eq!(stored.cast_signature.as_deref(), Some("cast signature"));
    assert_eq!(
        stored.cast_receipt_signature.as_deref(),
        Some("receipt signature")
    );
    let ballots = store.voter_ballots(&event, "voter-a").await?;
    assert_eq!(ballots.len(), 1);
    assert_eq!(ballots[0].id, id);
    assert_eq!(ballots[0].ballot_id, ballot.hash);
    // Accepted when its record was signed, at the cast.
    assert!(ballots[0].accepted_at > 0);

    // A second cast stores nothing.
    assert_eq!(
        store
            .accept_received_ballot(&vote.request(), &cast(&ballot_id), &test_signer())
            .await?,
        AcceptOutcome::DuplicateBallotId
    );
    assert_eq!(store.voter_ballots(&event, "voter-a").await?.len(), 1);

    // The locator finds a cast ballot by its receipt's Ballot ID.
    for matching in [
        BallotIdMatch::Exact(&ballot_id),
        BallotIdMatch::Prefix(&ballot_id[..4]),
    ] {
        let found = store
            .received_cast_ballots(&event, "voter-a", &election, matching)
            .await?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].received_ballot_id, ballot_id);
        assert_eq!(found[0].ballot.ballot.id, id);
        assert_eq!(found[0].ballot.content, "received ciphertext");
    }

    // The voter's rules refuse a cast and leave the ballot received.
    let too_many = Received::new(&event, &election, &area, "voter-b");
    Vote::new(&event, &election, &area, "voter-b", 1)
        .accept(&store)
        .await?;
    let elsewhere = Received::new(&event, &election, &area, "voter-c");
    Vote::new(&event, &election, &other_area, "voter-c", 0)
        .accept(&store)
        .await?;
    for (received, expected) in [
        (&too_many, AcceptOutcome::TooManyVotes),
        (&elsewhere, AcceptOutcome::VotedInOtherArea),
    ] {
        let ballot_id = received.receive(&store, &short_ballot_id()).await?;
        assert_eq!(
            store
                .accept_received_ballot(
                    &received.vote(1).request(),
                    &cast(&ballot_id),
                    &test_signer()
                )
                .await?,
            expected
        );
        let kept = store
            .received_ballot_by_id(&event, &election, received.voter, &ballot_id)
            .await?
            .unwrap();
        assert_eq!(kept.status, ReceivedStatus::Received);
        assert_eq!(kept.cast_at, None);
        assert!(store
            .received_cast_ballots(
                &event,
                received.voter,
                &election,
                BallotIdMatch::Exact(&ballot_id)
            )
            .await?
            .is_empty());
    }
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn concurrent_casts_of_a_received_ballot_store_one() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let ballot = Received::new(&event, &election, &area, "voter-a");
    let ballot_id = ballot.receive(&store, &short_ballot_id()).await?;

    // Both casts wait for the received ballot, then run one after the other.
    let holder = store.client().await?;
    holder
        .batch_execute(&format!(
            "BEGIN; SELECT 1 FROM ballot_box_received \
             WHERE election_event_id = '{event}' AND ballot_id = '{ballot_id}' FOR UPDATE"
        ))
        .await?;
    let casts: Vec<_> = (0..2)
        .map(|_| {
            let store = store.clone();
            let vote = ballot.vote(0);
            let ballot_id = ballot_id.clone();
            tokio::spawn(async move {
                store
                    .accept_received_ballot(&vote.request(), &cast(&ballot_id), &test_signer())
                    .await
            })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(casts.iter().all(|cast| !cast.is_finished()));
    holder.batch_execute("COMMIT").await?;
    let mut outcomes = Vec::new();
    for cast in casts {
        outcomes.push(tokio::time::timeout(Duration::from_secs(5), cast).await???);
    }
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, AcceptOutcome::Accepted { .. }))
            .count(),
        1,
        "{outcomes:?}"
    );
    assert!(
        outcomes.contains(&AcceptOutcome::DuplicateBallotId),
        "{outcomes:?}"
    );
    assert_eq!(store.voter_ballots(&event, "voter-a").await?.len(), 1);
    assert_eq!(
        store
            .voter_state(&event, &election, "voter-a")
            .await?
            .unwrap()
            .votes,
        1
    );
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn a_received_ballot_of_a_sealed_box_stays_received() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let board = format!("sealtest{}", Uuid::new_v4().simple());
    store.create_board(&board).await?;
    let ballot = Received::new(&event, &election, &area, "voter-a");
    let ballot_id = ballot.receive(&store, &short_ballot_id()).await?;
    seal_box(&store, &board, ballot_box(&event, &election, &area), false).await?;
    assert_eq!(
        store
            .accept_received_ballot(&ballot.vote(0).request(), &cast(&ballot_id), &test_signer())
            .await?,
        AcceptOutcome::BallotBoxSealed
    );
    let kept = store
        .received_ballot_by_id(&event, &election, "voter-a", &ballot_id)
        .await?
        .unwrap();
    assert_eq!(kept.status, ReceivedStatus::Received);
    assert!(store.voter_ballots(&event, "voter-a").await?.is_empty());
    discard_sealed_ballot_boards(&store, &event).await?;
    store.delete_board(&board).await
}

/// A scope of no elections, which no evidence is in.
const NO_ELECTIONS: [String; 0] = [];

/// A synthetic printed Ballot ID; Ballot IDs are unique per event, and each
/// test's events are its own.
const RECEIPT_BALLOT_ID: &str = "FTBE-MHRX";
/// A valid Ballot ID that no ballot of the test was given.
const UNKNOWN_BALLOT_ID: &str = "2BCD-3EFG";

/// A full ballot hash of its own: 64 lowercase hex digits.
fn full_ballot_hash() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// The receipt evidence an inclusion check reads of a received ballot.
fn receipt_evidence(
    received: &Received,
    ballot_id: &str,
    status: ReceivedStatus,
) -> ReceiptEvidence {
    ReceiptEvidence {
        election_event_id: received.event.clone(),
        election_id: received.election.clone(),
        area_id: received.area.clone(),
        ballot_id: ballot_id.into(),
        ballot_hash: received.hash.clone(),
        content: "received ciphertext".into(),
        voter_signing_pk: "voter key".into(),
        voter_ballot_signature: "voter signature".into(),
        received_at: received_at(),
        key_id: "key".into(),
        received_signature: format!("signed {ballot_id}"),
        status,
    }
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn inclusion_reads_a_receipt_by_its_exact_ballot_id_in_its_event() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_event) = ids();
    store.create_ballot_box(&event).await?;
    store.create_ballot_box(&other_event).await?;
    let mut ballot = Received::new(&event, &election, &area, "voter-a");
    ballot.hash = full_ballot_hash();
    // Fixed Ballot IDs, with letters, so another case is always another text.
    let ballot_id = ballot.receive(&store, RECEIPT_BALLOT_ID).await?;
    assert_eq!(ballot_id, RECEIPT_BALLOT_ID);

    // The signed receipt, its ballot and status: never who received it.
    assert_eq!(
        store.receipt_evidence_in_event(&event, &ballot_id).await?,
        Some(receipt_evidence(
            &ballot,
            &ballot_id,
            ReceivedStatus::Received
        ))
    );
    assert!(matches!(
        store
            .accept_received_ballot(&ballot.vote(1).request(), &cast(&ballot_id), &test_signer())
            .await?,
        AcceptOutcome::Accepted { .. }
    ));
    assert_eq!(
        store.receipt_evidence_in_event(&event, &ballot_id).await?,
        Some(receipt_evidence(&ballot, &ballot_id, ReceivedStatus::Cast))
    );

    // Only the exact Ballot ID of this event: the caller normalizes it, and a
    // prefix, another case or another event's receipt is no match.
    for (scope, reference) in [
        (&event, ballot_id[..4].to_string()),
        (&event, ballot_id.to_lowercase()),
        (&event, UNKNOWN_BALLOT_ID.to_string()),
        (&event, ballot.hash.clone()),
        (&other_event, ballot_id.clone()),
    ] {
        assert_eq!(
            store.receipt_evidence_in_event(scope, &reference).await?,
            None,
            "{reference}"
        );
    }

    // An event that is no UUID is an error, never an empty answer.
    let error = store
        .receipt_evidence_in_event("not-an-event", &ballot_id)
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("Error reading the receipt evidence"),
        "{error:#}"
    );
    drop_ballot_box(&store, &other_event).await?;
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn inclusion_reads_receipts_by_their_full_ballot_hash_in_its_elections() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_election) = ids();
    store.create_ballot_box(&event).await?;
    let hash = full_ballot_hash();
    let mut first = Received::new(&event, &election, &area, "voter-a");
    first.hash = hash.clone();
    let first_id = first.receive(&store, &short_ballot_id()).await?;
    let elections = [election.clone()];

    let found = store
        .receipt_evidence_by_hash_in_event(&event, &elections, &hash, 2)
        .await?;
    assert_eq!(
        found,
        [receipt_evidence(
            &first,
            &first_id,
            ReceivedStatus::Received
        )]
    );

    // Only the whole hash, in lowercase as stored, of the asked elections.
    for (scope, reference) in [
        (&elections[..], hash[..12].to_string()),
        (&elections[..], hash[1..].to_string()),
        (&elections[..], hash.to_uppercase()),
        (&elections[..], full_ballot_hash()),
        (&[other_election.clone()][..], hash.clone()),
        (&NO_ELECTIONS[..], hash.clone()),
    ] {
        assert!(
            store
                .receipt_evidence_by_hash_in_event(&event, scope, &reference, 2)
                .await?
                .is_empty(),
            "{reference} in {scope:?}"
        );
    }
    let other_event = Uuid::new_v4().to_string();
    assert!(store
        .receipt_evidence_by_hash_in_event(&other_event, &elections, &hash, 2)
        .await?
        .is_empty());

    // A ballot hash is unique only per voter and election: another voter's
    // receipt of the same hash is read too, in Ballot ID order and up to the
    // limit, so a caller asking for two sees that it names no single ballot.
    let mut twin = Received::new(&event, &election, &area, "voter-b");
    twin.hash = hash.clone();
    let twin_id = twin.receive(&store, &short_ballot_id()).await?;
    let mut both = vec![
        receipt_evidence(&first, &first_id, ReceivedStatus::Received),
        receipt_evidence(&twin, &twin_id, ReceivedStatus::Received),
    ];
    both.sort_by(|a, b| a.ballot_id.cmp(&b.ballot_id));
    assert_eq!(
        store
            .receipt_evidence_by_hash_in_event(&event, &elections, &hash, 2)
            .await?,
        both
    );
    assert_eq!(
        store
            .receipt_evidence_by_hash_in_event(&event, &elections, &hash, 1)
            .await?,
        both[..1].to_vec()
    );
    let all_elections = [other_election, election.clone()];
    assert_eq!(
        store
            .receipt_evidence_by_hash_in_event(&event, &all_elections, &hash, 3)
            .await?
            .len(),
        2
    );

    let error = store
        .receipt_evidence_by_hash_in_event("not-an-event", &elections, &hash, 2)
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("Error reading the receipt evidence"),
        "{error:#}"
    );
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn inclusion_reads_a_direct_cast_by_its_full_digest_apart_from_receipts() -> Result<()> {
    let store = store().await?;
    let (event, election, area, other_event) = ids();
    let other_election = Uuid::new_v4().to_string();
    store.create_ballot_box(&event).await?;
    store.create_ballot_box(&other_event).await?;
    let elections = [election.clone()];

    // A ballot cast directly under its full hash, with no receipt.
    let mut direct =
        Vote::new(&event, &election, &area, "voter-d", 0).with_content("direct ciphertext");
    direct.ballot = full_ballot_hash();
    direct.accept(&store).await?;
    let evidence = DirectCastEvidence {
        election_id: election.clone(),
        area_id: area.clone(),
        ballot_id: direct.ballot.clone(),
        format: "test".into(),
        content: "direct ciphertext".into(),
        status: BallotStatus::Valid,
    };
    assert_eq!(
        store
            .direct_cast_evidence_in_event(&event, &elections, &direct.ballot)
            .await?,
        Some(evidence.clone())
    );
    // A receipt of another event with the same hash does not hide it, and it
    // is never read as a receipt.
    let mut elsewhere = Received::new(&other_event, &election, &area, "voter-d");
    elsewhere.hash = direct.ballot.clone();
    elsewhere.receive(&store, &short_ballot_id()).await?;
    assert_eq!(
        store
            .direct_cast_evidence_in_event(&event, &elections, &direct.ballot)
            .await?,
        Some(evidence)
    );
    assert!(store
        .receipt_evidence_by_hash_in_event(&event, &elections, &direct.ballot, 2)
        .await?
        .is_empty());

    // Its status is read as stored; the caller decides what counts.
    let mut pending =
        Vote::new(&event, &election, &area, "voter-e", 0).with_status(BallotStatus::Pending);
    pending.ballot = full_ballot_hash();
    pending.accept(&store).await?;
    assert_eq!(
        store
            .direct_cast_evidence_in_event(&event, &elections, &pending.ballot)
            .await?
            .map(|cast| cast.status),
        Some(BallotStatus::Pending)
    );

    // A ballot cast from a received ballot of this event is its receipt's,
    // never a direct cast.
    let mut signed = Received::new(&event, &election, &area, "voter-a");
    signed.hash = full_ballot_hash();
    let signed_id = signed.receive(&store, &short_ballot_id()).await?;
    assert!(matches!(
        store
            .accept_received_ballot(&signed.vote(1).request(), &cast(&signed_id), &test_signer())
            .await?,
        AcceptOutcome::Accepted { .. }
    ));
    assert_eq!(
        store
            .direct_cast_evidence_in_event(&event, &elections, &signed.hash)
            .await?,
        None
    );
    assert_eq!(
        store
            .receipt_evidence_by_hash_in_event(&event, &elections, &signed.hash, 2)
            .await?,
        [receipt_evidence(&signed, &signed_id, ReceivedStatus::Cast)]
    );

    // Only the whole digest, of the asked elections, in its event.
    for (scope, asked, reference) in [
        (&event, &elections[..], direct.ballot[..12].to_string()),
        (&event, &elections[..], direct.ballot.to_uppercase()),
        (&event, &elections[..], full_ballot_hash()),
        (&event, &[other_election.clone()][..], direct.ballot.clone()),
        (&event, &NO_ELECTIONS[..], direct.ballot.clone()),
        (&other_event, &elections[..], direct.ballot.clone()),
    ] {
        assert_eq!(
            store
                .direct_cast_evidence_in_event(scope, asked, &reference)
                .await?,
            None,
            "{reference} in {scope} {asked:?}"
        );
    }

    let error = store
        .direct_cast_evidence_in_event("not-an-event", &elections, &direct.ballot)
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("Error reading the direct cast evidence"),
        "{error:#}"
    );
    drop_ballot_box(&store, &other_event).await?;
    drop_ballot_box(&store, &event).await
}

/// A store whose connections see the tables of `schema` alone.
fn store_seeing(schema: &str) -> Result<PostgresStore> {
    let mut config: tokio_postgres::Config =
        std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?;
    config.options(format!("-c search_path={schema}"));
    PostgresStore::new(config)
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn inclusion_refuses_evidence_whose_status_it_does_not_know() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    let (hash, direct) = (full_ballot_hash(), full_ballot_hash());
    // Rows as a newer release might write them, with a status this one does
    // not know. They sit in copies of the ballot box's tables and records in a
    // schema of their own, without the status checks; the tables themselves and
    // their checks are untouched.
    let schema = format!("inclusion_drift_{}", Uuid::new_v4().simple());
    store
        .client()
        .await?
        .batch_execute(&format!(
            "CREATE SCHEMA {schema};
             CREATE TABLE {schema}.ballot_box_received (LIKE ballot_box_received);
             CREATE TABLE {schema}.cast_vote_records (LIKE cast_vote_records);
             INSERT INTO {schema}.ballot_box_received (election_event_id, id, ballot_id,
                 election_id, area_id, voter_id, ballot_hash, content, voter_signing_pk,
                 voter_ballot_signature, received_at, key_id, received_signature, status)
             VALUES ('{event}', gen_random_uuid(), '{RECEIPT_BALLOT_ID}', '{election}',
                 '{area}', 'voter-a', '{hash}', 'received ciphertext', 'voter key',
                 'voter signature', now(), 'key', 'signed', 'superseded');
             INSERT INTO {schema}.cast_vote_records (election_event_id, seq, id, ballot_id,
                 election_id, area_id, voter_id, format, content, voting_channel, status,
                 cast_status, accepted_at, board_name)
             VALUES ('{event}', 1, gen_random_uuid(), '{direct}', '{election}', '{area}',
                 'voter-d', 'test', 'direct ciphertext', 'ONLINE', 'superseded',
                 'superseded', now(), 'board');"
        ))
        .await?;
    let drifted = store_seeing(&schema)?;
    let elections = [election];

    // Such a row is an error, never evidence of a status it does not have nor
    // an answer that there is none.
    let unknown = |error: anyhow::Error, kind: &str| {
        let message = format!("{error:#}");
        assert!(
            message.contains(&format!("Unknown {kind} status \"superseded\"")),
            "{message}"
        );
    };
    unknown(
        drifted
            .receipt_evidence_in_event(&event, RECEIPT_BALLOT_ID)
            .await
            .unwrap_err(),
        "received ballot",
    );
    unknown(
        drifted
            .receipt_evidence_by_hash_in_event(&event, &elections, &hash, 2)
            .await
            .unwrap_err(),
        "received ballot",
    );
    unknown(
        drifted
            .direct_cast_evidence_in_event(&event, &elections, &direct)
            .await
            .unwrap_err(),
        "ballot",
    );
    drifted.close();
    store
        .client()
        .await?
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await?;
    Ok(())
}

/// Without its database, an inclusion check reads no evidence: each read
/// fails rather than answer that there is none.
#[tokio::test]
async fn inclusion_reads_fail_without_a_database() -> Result<()> {
    let store = PostgresStore::new("postgresql://test@127.0.0.1/test".parse()?)?;
    store.close();
    let event = Uuid::new_v4().to_string();
    let elections = [Uuid::new_v4().to_string()];
    let hash = full_ballot_hash();
    assert!(store
        .receipt_evidence_in_event(&event, RECEIPT_BALLOT_ID)
        .await
        .is_err());
    assert!(store
        .receipt_evidence_by_hash_in_event(&event, &elections, &hash, 2)
        .await
        .is_err());
    assert!(store
        .direct_cast_evidence_in_event(&event, &elections, &hash)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn first_valid_votes_are_read_up_to_the_settled_ballots() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let mut seqs = Vec::new();
    for vote in [
        Vote::new(&event, &election, &area, "v1", 0),
        Vote::new(&event, &election, &area, "v2", 0),
        Vote::new(&event, &election, &area, "v1", 0),
        Vote::new(&event, &election, &area, "v3", 0).with_status(BallotStatus::Rejected),
    ] {
        seqs.push(vote.accept(&store).await?);
    }
    settle(&store, &event).await?;
    let accepted = store.voter_ballots(&event, "v1").await?[0].accepted_at;

    let read = store.first_valid_votes(&event, 0).await?;
    assert_eq!(read.next_seq, *seqs.iter().max().unwrap());
    let mut votes = read.votes;
    votes.sort_by(|a, b| a.voter_id.cmp(&b.voter_id));
    assert_eq!(votes.len(), 2);
    assert_eq!(
        votes[0],
        FirstValidVote {
            election_id: election.clone(),
            voter_id: "v1".into(),
            accepted_at: accepted,
        }
    );
    assert_eq!(votes[1].voter_id, "v2");

    // The next read starts where this one stopped.
    let again = store.first_valid_votes(&event, read.next_seq).await?;
    assert!(again.votes.is_empty());
    assert_eq!(again.next_seq, read.next_seq);
    // A new ballot is read at once, and passed once settled.
    let new = Vote::new(&event, &election, &area, "v4", 0)
        .accept(&store)
        .await?;
    let next = store.first_valid_votes(&event, read.next_seq).await?;
    assert_eq!(next.next_seq, read.next_seq);
    assert_eq!(
        next.votes
            .iter()
            .map(|vote| vote.voter_id.as_str())
            .collect::<Vec<_>>(),
        ["v4"]
    );
    settle(&store, &event).await?;
    assert_eq!(
        store
            .first_valid_votes(&event, read.next_seq)
            .await?
            .next_seq,
        new
    );
    drop_ballot_box(&store, &event).await
}

/// Moves the event's ballots back in time, as if they had been accepted
/// [`SEQUENCE_SETTLED_SECS`] ago and more.
async fn settle(store: &PostgresStore, event: &str) -> Result<()> {
    store
        .client()
        .await?
        .execute(
            "UPDATE electoral_log_messages SET created = created - $2 \
             WHERE board_name IN (SELECT board_name FROM ballot_box_board \
                                  WHERE election_event_id = $1::text::uuid)",
            &[&event, &(SEQUENCE_SETTLED_SECS as i64 + 1)],
        )
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn first_valid_votes_are_read_again_while_a_vote_may_be_in_progress() -> Result<()> {
    let store = store().await?;
    let (event, election, area, _) = ids();
    store.create_ballot_box(&event).await?;
    let first = Vote::new(&event, &election, &area, "v1", 0)
        .accept(&store)
        .await?;
    settle(&store, &event).await?;

    // A vote in progress on one board: it took its record's ID, but its record is
    // not visible until it commits.
    let (held_voter, later_voter) = voters_on_different_boards("v2");
    let board = store.voter_ballot_board(&event, &held_voter).await?;
    let (_, entry) = ballot_record(&event, &election, &area, &held_voter, now_secs(), "valid");
    let mut in_progress = store.client().await?;
    let tx = in_progress.transaction().await?;
    let held = append_in(&tx, &board, &[entry]).await?[0].id;
    // A later vote on another board commits first.
    let later = Vote::new(&event, &election, &area, &later_voter, 0)
        .accept(&store)
        .await?;
    assert!(later > held);

    let voters = |read: &FirstValidVotes| {
        let mut voters: Vec<String> = read
            .votes
            .iter()
            .map(|vote| vote.voter_id.clone())
            .collect();
        voters.sort();
        voters
    };
    // The later vote is read, but the next read starts below the vote in progress.
    let read = store.first_valid_votes(&event, 0).await?;
    assert_eq!(voters(&read), ["v1".to_string(), later_voter.clone()]);
    assert_eq!(read.next_seq, first);

    tx.commit().await?;
    let mut both = vec![held_voter.clone(), later_voter.clone()];
    both.sort();
    let again = store.first_valid_votes(&event, read.next_seq).await?;
    assert_eq!(voters(&again), both);
    assert_eq!(again.next_seq, first);

    // Once no vote that started before them can still be running, the cursor
    // passes them.
    settle(&store, &event).await?;
    let settled = store.first_valid_votes(&event, again.next_seq).await?;
    assert_eq!(voters(&settled), both);
    assert_eq!(settled.next_seq, later);
    let after = store.first_valid_votes(&event, settled.next_seq).await?;
    assert!(after.votes.is_empty());
    assert_eq!(after.next_seq, later);
    drop_ballot_box(&store, &event).await
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn private_first_vote_hours_are_deduplicated_after_scope_before_bucketing() -> Result<()> {
    let store = store().await?;
    let event = Uuid::new_v4();
    let event_text = event.to_string();
    let (a, b, area_a, area_b, other_area) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    store.create_ballot_box(&event_text).await?;
    store
        .set_ballot_identity(&event_text, BallotIdentity::Pseudonym)
        .await?;
    let voters = ["synthetic-a".to_string(), "synthetic-b".to_string()];
    store
        .allocate_voter_pseudonyms(&event_text, &voters)
        .await?;
    let p1 = store
        .voter_pseudonym(&event_text, &voters[0])
        .await?
        .unwrap();
    let p2 = store
        .voter_pseudonym(&event_text, &voters[1])
        .await?
        .unwrap();
    let mut pending = None;
    for (election, area, voter, hour, status) in [
        (a, area_a, &p1, "2026-12-01T15:30:00Z", "valid"),
        (a, area_a, &p1, "2026-12-01T16:30:00Z", "valid"),
        (b, area_b, &p1, "2026-12-01T17:30:00Z", "valid"),
        (b, area_b, &p2, "2026-12-01T17:40:00Z", "valid"),
        (a, area_a, &p2, "2026-12-01T14:30:00Z", "pending"),
        (a, other_area, &p1, "2026-12-01T13:30:00Z", "rejected"),
        (b, other_area, &p2, "2026-12-01T16:45:00Z", "valid"),
    ] {
        let (id, _) = append_ballot(
            &store,
            &event_text,
            &election.to_string(),
            &area.to_string(),
            voter,
            hour.parse::<DateTime<Utc>>()?.timestamp(),
            status,
        )
        .await?;
        if status == "pending" {
            pending = Some(id);
        }
    }
    let scopes = [
        FirstVoteScope {
            scope: 0,
            election_id: a,
            area_id: None,
        },
        FirstVoteScope {
            scope: 0,
            election_id: b,
            area_id: None,
        },
        FirstVoteScope {
            scope: 1,
            election_id: b,
            area_id: None,
        },
        FirstVoteScope {
            scope: 2,
            election_id: b,
            area_id: Some(area_b),
        },
    ];
    let results = |rows: Vec<electoral_log::adapters::ballot_box_reads::FirstVoteHour>| -> Vec<_> {
        rows.into_iter()
            .map(|row| (row.scope, row.start.to_rfc3339(), row.voters))
            .collect()
    };
    let expected = |scope, hour, voters| (scope, format!("2026-12-01T{hour}:00:00+00:00"), voters);
    assert_eq!(
        results(
            store
                .private_first_vote_hours(event, "Asia/Manila", &scopes)
                .await?
        ),
        [
            expected(0, "15", 1),
            expected(0, "16", 1),
            expected(1, "16", 1),
            expected(1, "17", 1),
            expected(2, "17", 2),
        ]
    );
    assert!(
        store
            .set_ballot_status(
                &event_text,
                &p2,
                &pending.unwrap(),
                BallotStatus::Pending,
                BallotStatus::Valid,
                "test",
                &test_signer(),
            )
            .await?
    );
    assert_eq!(
        results(
            store
                .private_first_vote_hours(event, "Asia/Manila", &scopes)
                .await?
        )[..2],
        [expected(0, "14", 1), expected(0, "15", 1),]
    );
    assert_eq!(
        store
            .private_first_vote_hours(event, "Asia/Kathmandu", &scopes)
            .await?[0]
            .start
            .to_rfc3339(),
        "2026-12-01T14:15:00+00:00"
    );
    // A ballot keeps the hour it was accepted at.
    append_ballot(
        &store,
        &event_text,
        &b.to_string(),
        &area_b.to_string(),
        &p2,
        "2026-12-01T12:30:00Z".parse::<DateTime<Utc>>()?.timestamp(),
        "valid",
    )
    .await?;
    assert_eq!(
        results(
            store
                .private_first_vote_hours(event, "Asia/Manila", &scopes)
                .await?
        )[..2],
        [expected(0, "12", 1), expected(0, "15", 1),]
    );
    assert!(store
        .private_first_vote_hours(Uuid::new_v4(), "Asia/Manila", &scopes)
        .await?
        .is_empty());
    drop_ballot_box(&store, &event_text).await
}
