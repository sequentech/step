// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Electoral log delivery against real RabbitMQ and immudb services, with
//! synthetic boards and events only. The dispatcher's queue, drain and board
//! writes are the production ones; only the Hasura lookup that resolves an
//! event's board is replaced by a fixed board.
//!
//! Run with:
//! `ELECTORAL_LOG_TEST_AMQP_URL=amqp://… ELECTORAL_LOG_TEST_IMMUDB_URL=http://…
//! cargo test -p windmill --test electoral_log_delivery -- --include-ignored`

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use electoral_log::client::board_client::{BoardClient, DeliveryReceipt, ElectoralLogMessage};
use immudb_rs::TxMode;
use lapin::{
    message::Delivery,
    options::{BasicPublishOptions, ConfirmSelectOptions, QueueDeclareOptions},
    types::FieldTable,
    BasicProperties, Channel, Connection, ConnectionProperties,
};
use windmill::services::electoral_log_queue::{
    drain_log_event_queue, drain_log_event_queue_until, identify_log_events, AmqpLogEventQueue,
    BoardDelivery, LogEventPreparation, LogEventQueue, LogEventStore, BATCH_STORE_LIMIT,
};
use windmill::tasks::electoral_log::{
    persist_board_deliveries, persist_board_deliveries_within, LogEventBody, LogEventInput,
    LogMessageType,
};

const IMMUDB_USER: &str = "immudb";
const IMMUDB_PASSWORD: &str = "immudb";
/// How long RabbitMQ may take to requeue the deliveries of a closed channel.
const REQUEUE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const REQUEUE_POLL: std::time::Duration = std::time::Duration::from_millis(50);
/// Length of the board's `user_id` column.
const USER_ID_COLUMN_LENGTH: usize = 40;
/// A board transaction of 16 deliveries of one audit row and a receipt.
const ENTRIES_OF_16_DELIVERIES: usize = 32;

fn amqp_url() -> String {
    std::env::var("ELECTORAL_LOG_TEST_AMQP_URL").expect("ELECTORAL_LOG_TEST_AMQP_URL")
}

fn immudb_url() -> String {
    std::env::var("ELECTORAL_LOG_TEST_IMMUDB_URL").expect("ELECTORAL_LOG_TEST_IMMUDB_URL")
}

async fn board_client() -> Result<BoardClient> {
    BoardClient::new(&immudb_url(), IMMUDB_USER, IMMUDB_PASSWORD).await
}

/// A fresh synthetic board, its queues and an AMQP connection.
struct Fixture {
    board: String,
    queue: String,
    dead_letter_queue: String,
    connection: Connection,
}

impl Fixture {
    async fn new() -> Result<Self> {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let board = format!("synthetic{suffix}");
        board_client()
            .await?
            .upsert_electoral_log_db(&board)
            .await?;
        let connection = Connection::connect(&amqp_url(), ConnectionProperties::default()).await?;
        Ok(Self {
            board,
            queue: format!("synthetic-{suffix}_electoral_log_event_queue"),
            dead_letter_queue: format!("synthetic-{suffix}_electoral_log_dead_letter_queue"),
            connection,
        })
    }

    async fn queue_on(&self, name: &str) -> Result<AmqpLogEventQueue> {
        AmqpLogEventQueue::new(
            self.connection.create_channel().await?,
            name.to_string(),
            self.dead_letter_queue.clone(),
        )
        .await
    }

    async fn publish(&self, queue: &str, correlation_id: &str, payload: &[u8]) -> Result<()> {
        let channel = self.connection.create_channel().await?;
        declare(&channel, queue).await?;
        channel
            .confirm_select(ConfirmSelectOptions::default())
            .await?;
        channel
            .basic_publish(
                "",
                queue,
                BasicPublishOptions::default(),
                payload,
                BasicProperties::default()
                    .with_correlation_id(correlation_id.into())
                    .with_delivery_mode(2),
            )
            .await?
            .await?;
        Ok(())
    }

    async fn ready(&self, queue: &str) -> Result<u32> {
        let channel = self.connection.create_channel().await?;
        Ok(declare(&channel, queue).await?.message_count())
    }

    /// Waits, for a bounded time, until RabbitMQ holds `expected` ready
    /// messages in the queue, as after a closed channel returns its
    /// unacknowledged deliveries.
    async fn wait_until_ready(&self, queue: &str, expected: u32) -> Result<()> {
        let deadline = tokio::time::Instant::now() + REQUEUE_TIMEOUT;
        loop {
            let ready = self.ready(queue).await?;
            if ready == expected {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(anyhow!(
                    "{queue} holds {ready} ready messages after {REQUEUE_TIMEOUT:?}, expected {expected}"
                ));
            }
            tokio::time::sleep(REQUEUE_POLL).await;
        }
    }

    /// Waits, for a bounded time, until no channel consumes from the queue,
    /// so that every delivery a closed channel held is ready again.
    async fn wait_until_unconsumed(&self, queue: &str) -> Result<()> {
        let deadline = tokio::time::Instant::now() + REQUEUE_TIMEOUT;
        let channel = self.connection.create_channel().await?;
        loop {
            let consumers = declare(&channel, queue).await?.consumer_count();
            if consumers == 0 {
                return Ok(());
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(anyhow!(
                    "{queue} has {consumers} consumers after {REQUEUE_TIMEOUT:?}"
                ));
            }
            tokio::time::sleep(REQUEUE_POLL).await;
        }
    }

    async fn rows(&self) -> Result<Vec<ElectoralLogMessage>> {
        board_client()
            .await?
            .get_electoral_log_messages(&self.board)
            .await
    }

    async fn drain(&self, queue: &str) -> Result<()> {
        let mut queue = self.queue_on(queue).await?;
        drain_log_event_queue(&mut queue, &mut SyntheticBoards(self.board.clone()), 10).await
    }

    async fn tear_down(self) -> Result<()> {
        board_client().await?.delete_database(&self.board).await?;
        let channel = self.connection.create_channel().await?;
        for queue in [&self.queue, &self.dead_letter_queue] {
            channel
                .queue_delete(queue, Default::default())
                .await
                .with_context(|| format!("Error deleting {queue}"))?;
        }
        Ok(())
    }
}

async fn declare(channel: &Channel, queue: &str) -> Result<lapin::Queue> {
    Ok(channel
        .queue_declare(
            queue,
            QueueDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await?)
}

/// Resolves every event to one synthetic board; the board writes are the
/// production ones.
struct SyntheticBoards(String);

#[async_trait]
impl LogEventStore for SyntheticBoards {
    type Message = ElectoralLogMessage;

    async fn prepare(
        &mut self,
        events: &[LogEventInput],
    ) -> Result<Vec<LogEventPreparation<ElectoralLogMessage>>> {
        Ok(events
            .iter()
            .map(|event| {
                let message = serde_json::from_str::<ElectoralLogMessage>(&event.body.as_raw())
                    .map_err(anyhow::Error::from)
                    .and_then(|message| {
                        message.check_column_limits()?;
                        Ok(message)
                    });
                match message {
                    Ok(message) => LogEventPreparation::Ready {
                        board: self.0.clone(),
                        key_announcement: None,
                        messages: vec![message],
                    },
                    Err(err) => LogEventPreparation::Rejected(err),
                }
            })
            .collect())
    }

    async fn persist(
        &mut self,
        board: &str,
        deliveries: Vec<BoardDelivery<ElectoralLogMessage>>,
    ) -> Result<Vec<DeliveryReceipt>> {
        persist_board_deliveries(&mut board_client().await?, board, &deliveries).await
    }
}

/// Resolves the events of one synthetic voter to a board that does not exist
/// yet, so that writing them fails, and the others to a healthy board.
struct PartlyUnavailableBoards {
    healthy: String,
    unavailable: String,
}

const UNAVAILABLE_VOTER: &str = "synthetic-voter-of-an-unavailable-board";

#[async_trait]
impl LogEventStore for PartlyUnavailableBoards {
    type Message = ElectoralLogMessage;

    async fn prepare(
        &mut self,
        events: &[LogEventInput],
    ) -> Result<Vec<LogEventPreparation<ElectoralLogMessage>>> {
        Ok(events
            .iter()
            .map(|event| {
                let message: ElectoralLogMessage =
                    serde_json::from_str(&event.body.as_raw()).expect("synthetic event");
                let board = if message.user_id.as_deref() == Some(UNAVAILABLE_VOTER) {
                    self.unavailable.clone()
                } else {
                    self.healthy.clone()
                };
                LogEventPreparation::Ready {
                    board,
                    key_announcement: None,
                    messages: vec![message],
                }
            })
            .collect())
    }

    async fn persist(
        &mut self,
        board: &str,
        deliveries: Vec<BoardDelivery<ElectoralLogMessage>>,
    ) -> Result<Vec<DeliveryReceipt>> {
        persist_board_deliveries(&mut board_client().await?, board, &deliveries).await
    }
}

/// Fails each acknowledgement, as when the worker stops or its connection
/// drops right after the board transaction is committed.
struct AcknowledgementLost(AmqpLogEventQueue);

#[async_trait]
impl LogEventQueue for AcknowledgementLost {
    type Delivery = Delivery;

    fn payload(delivery: &Delivery) -> &[u8] {
        AmqpLogEventQueue::payload(delivery)
    }

    fn correlation_id(delivery: &Delivery) -> Option<&str> {
        AmqpLogEventQueue::correlation_id(delivery)
    }

    async fn next(&mut self) -> Result<Option<Delivery>> {
        self.0.next().await
    }

    async fn ack(&mut self, _delivery: &Delivery) -> Result<()> {
        Err(anyhow!("connection lost before the acknowledgement"))
    }

    async fn dead_letter(&mut self, delivery: &Delivery, reason: &str) -> Result<()> {
        self.0.dead_letter(delivery, reason).await
    }

    fn delivery_count(delivery: &Delivery) -> Option<u64> {
        AmqpLogEventQueue::delivery_count(delivery)
    }

    async fn republish(&mut self, delivery: &Delivery) -> Result<()> {
        self.0.republish(delivery).await
    }

    async fn ready_count(&mut self) -> Result<u32> {
        self.0.ready_count().await
    }
}

fn cast_vote(created: i64, user_id: &str) -> ElectoralLogMessage {
    ElectoralLogMessage {
        id: 0,
        created,
        sender_pk: "synthetic-sender".to_string(),
        statement_timestamp: created,
        statement_kind: "CastVote".to_string(),
        message: format!("synthetic-signed-statement-{created}").into_bytes(),
        version: "synthetic".to_string(),
        user_id: Some(user_id.to_string()),
        username: None,
        election_id: None,
        area_id: None,
        ballot_id: None,
    }
}

fn input_for(message: &ElectoralLogMessage) -> LogEventInput {
    LogEventInput {
        election_event_id: "00000000-0000-4000-8000-000000000001".to_string(),
        message_type: LogMessageType::Internal,
        user_id: message.user_id.clone(),
        username: None,
        tenant_id: "00000000-0000-4000-8000-000000000002".to_string(),
        body: LogEventBody::Plain(serde_json::to_string(message).expect("serializable")),
        admin_signer: None,
    }
}

/// An `enqueue_electoral_log_event` Celery message, as Windmill publishes it.
fn event_message(message: &ElectoralLogMessage) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!([[], { "input": input_for(message) }, {}]))
        .expect("serializable")
}

/// A `process_electoral_log_events_batch` message queued by an earlier version.
fn legacy_batch_message(messages: &[ElectoralLogMessage]) -> Vec<u8> {
    let events: Vec<LogEventInput> = messages.iter().map(input_for).collect();
    serde_json::to_vec(&serde_json::json!([[], { "events": events }, {}])).expect("serializable")
}

fn created_of(rows: &[ElectoralLogMessage]) -> Vec<i64> {
    let mut created: Vec<i64> = rows.iter().map(|row| row.created).collect();
    created.sort();
    created
}

#[tokio::test]
#[ignore]
async fn cast_votes_committed_before_a_lost_acknowledgement_are_written_once() -> Result<()> {
    let fixture = Fixture::new().await?;
    for created in 1..=3 {
        let message = cast_vote(created, "synthetic-voter");
        fixture
            .publish(
                &fixture.queue,
                &format!("task-{created}"),
                &event_message(&message),
            )
            .await?;
    }

    let mut queue = AcknowledgementLost(fixture.queue_on(&fixture.queue).await?);
    let first =
        drain_log_event_queue(&mut queue, &mut SyntheticBoards(fixture.board.clone()), 10).await;
    println!("first drain (acknowledgement lost): {first:?}");
    assert!(first.is_err());
    // Closing the channel returns the unacknowledged deliveries to the queue.
    drop(queue);
    fixture.wait_until_ready(&fixture.queue, 3).await?;
    println!(
        "after first drain: board rows {:?}, queued {}",
        created_of(&fixture.rows().await?),
        fixture.ready(&fixture.queue).await?
    );
    assert_eq!(created_of(&fixture.rows().await?), vec![1, 2, 3]);
    assert_eq!(fixture.ready(&fixture.queue).await?, 3);

    fixture.drain(&fixture.queue).await?;
    let rows = fixture.rows().await?;
    println!(
        "after redelivery: board rows {:?}, queued {}, dead-lettered {}",
        created_of(&rows),
        fixture.ready(&fixture.queue).await?,
        fixture.ready(&fixture.dead_letter_queue).await?
    );
    assert_eq!(created_of(&rows), vec![1, 2, 3]);
    assert_eq!(fixture.ready(&fixture.queue).await?, 0);
    assert_eq!(fixture.ready(&fixture.dead_letter_queue).await?, 0);
    fixture.tear_down().await
}

#[tokio::test]
#[ignore]
async fn legacy_batch_is_stored_once_and_acknowledged() -> Result<()> {
    let fixture = Fixture::new().await?;
    let batch_queue = fixture.queue.replace("event_queue", "batch_queue");
    let batch = legacy_batch_message(&[
        cast_vote(1, "synthetic-voter-1"),
        cast_vote(2, "synthetic-voter-2"),
    ]);
    // The same batch delivered twice, as after a lost acknowledgement.
    fixture.publish(&batch_queue, "legacy-task", &batch).await?;
    fixture.publish(&batch_queue, "legacy-task", &batch).await?;

    fixture.drain(&batch_queue).await?;
    let rows = fixture.rows().await?;
    println!(
        "legacy batch: board rows {:?}, queued {}",
        created_of(&rows),
        fixture.ready(&batch_queue).await?
    );
    assert_eq!(created_of(&rows), vec![1, 2]);
    assert_eq!(fixture.ready(&batch_queue).await?, 0);
    fixture
        .connection
        .create_channel()
        .await?
        .queue_delete(&batch_queue, Default::default())
        .await?;
    fixture.tear_down().await
}

#[tokio::test]
#[ignore]
async fn over_limit_event_is_dead_lettered_without_blocking_its_board() -> Result<()> {
    let fixture = Fixture::new().await?;
    let over_limit = cast_vote(2, &"u".repeat(USER_ID_COLUMN_LENGTH + 1));
    for (id, message) in [
        ("task-1", cast_vote(1, &"u".repeat(USER_ID_COLUMN_LENGTH))),
        ("task-2", over_limit.clone()),
        ("task-3", cast_vote(3, "synthetic-voter")),
    ] {
        fixture
            .publish(&fixture.queue, id, &event_message(&message))
            .await?;
    }

    fixture.drain(&fixture.queue).await?;
    let rows = fixture.rows().await?;
    println!(
        "over-limit: board rows {:?}, queued {}, dead-lettered {}",
        created_of(&rows),
        fixture.ready(&fixture.queue).await?,
        fixture.ready(&fixture.dead_letter_queue).await?
    );
    assert_eq!(created_of(&rows), vec![1, 3]);
    assert_eq!(fixture.ready(&fixture.queue).await?, 0);
    assert_eq!(fixture.ready(&fixture.dead_letter_queue).await?, 1);

    // The board itself refuses the row the check rejected.
    let mut client = board_client().await?;
    client.open_session(&fixture.board).await?;
    let tx = client.new_tx(TxMode::ReadWrite).await?;
    let written = match client
        .insert_electoral_log_messages_batch(&tx, &[over_limit])
        .await
    {
        Ok(()) => client.commit(&tx).await.map(|_| ()),
        Err(err) => Err(err),
    };
    println!("direct write of the over-limit row: {written:?}");
    assert!(written.is_err());
    client.close_session().await.ok();
    assert_eq!(created_of(&fixture.rows().await?), vec![1, 3]);
    fixture.tear_down().await
}

#[tokio::test]
#[ignore]
async fn concurrent_writes_of_one_delivery_commit_once() -> Result<()> {
    let fixture = Fixture::new().await?;
    let message = cast_vote(1, "synthetic-voter");
    let identified = identify_log_events("task-1", false, vec![input_for(&message)])?;
    let (delivery_id, payload_hash) = (
        identified[0].delivery_id.clone(),
        identified[0].payload_hash.clone(),
    );

    let mut first = board_client().await?;
    let mut second = board_client().await?;
    for client in [&mut first, &mut second] {
        client.open_session(&fixture.board).await?;
        client.ensure_electoral_log_delivery_receipts().await?;
    }
    let tx1 = first.new_tx(TxMode::ReadWrite).await?;
    let tx2 = second.new_tx(TxMode::ReadWrite).await?;
    let receipt1 = first
        .insert_electoral_log_delivery(&tx1, &delivery_id, &payload_hash, &[message.clone()])
        .await?;
    let receipt2 = second
        .insert_electoral_log_delivery(
            &tx2,
            &delivery_id,
            &payload_hash,
            &[cast_vote(2, "synthetic-voter")],
        )
        .await?;
    let commit1 = first.commit(&tx1).await.map(|_| ());
    let commit2 = second.commit(&tx2).await.map(|_| ());
    println!("receipts {receipt1:?} {receipt2:?}; commits {commit1:?} {commit2:?}");
    assert_eq!(
        (receipt1, receipt2),
        (DeliveryReceipt::Stored, DeliveryReceipt::Stored)
    );
    assert!(commit1.is_ok());
    assert!(commit2.is_err());
    first.close_session().await.ok();
    second.close_session().await.ok();

    // The losing delivery stays queued; its retry finds the receipt.
    let retry = persist_board_deliveries(
        &mut board_client().await?,
        &fixture.board,
        &[BoardDelivery {
            delivery_id,
            payload_hash,
            messages: vec![cast_vote(3, "synthetic-voter")],
        }],
    )
    .await?;
    let rows = fixture.rows().await?;
    println!(
        "retry receipts {retry:?}; board rows {:?}",
        created_of(&rows)
    );
    assert_eq!(retry, vec![DeliveryReceipt::AlreadyStored]);
    assert_eq!(created_of(&rows), vec![1]);
    fixture.tear_down().await
}

/// Writes through the production board writes and counts what each delivery's
/// receipt reported.
struct CountingBoards {
    board: String,
    stored: usize,
    already_stored: usize,
    conflicting: usize,
    failed_writes: usize,
}

#[async_trait]
impl LogEventStore for CountingBoards {
    type Message = ElectoralLogMessage;

    async fn prepare(
        &mut self,
        events: &[LogEventInput],
    ) -> Result<Vec<LogEventPreparation<ElectoralLogMessage>>> {
        SyntheticBoards(self.board.clone()).prepare(events).await
    }

    async fn persist(
        &mut self,
        board: &str,
        deliveries: Vec<BoardDelivery<ElectoralLogMessage>>,
    ) -> Result<Vec<DeliveryReceipt>> {
        let receipts = persist_board_deliveries(&mut board_client().await?, board, &deliveries)
            .await
            .inspect_err(|_| self.failed_writes += 1)?;
        for receipt in &receipts {
            match receipt {
                DeliveryReceipt::Stored => self.stored += 1,
                DeliveryReceipt::AlreadyStored => self.already_stored += 1,
                DeliveryReceipt::Conflicting => self.conflicting += 1,
            }
        }
        Ok(receipts)
    }
}

/// Two dispatchers writing one board at once, as when a run keeps writing
/// after its lock session ended and a second run took the lock. Every event
/// is queued twice, as after a republish, so copies of one delivery reach
/// both dispatchers. Each event is still written once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn two_dispatchers_on_one_board_write_each_event_once() -> Result<()> {
    const EVENTS: i64 = 300;
    const ROUNDS: usize = 20;
    let fixture = Fixture::new().await?;
    for copy in 0..2 {
        for created in 1..=EVENTS {
            let message = cast_vote(created, &format!("synthetic-voter-{created}"));
            fixture
                .publish(
                    &fixture.queue,
                    &format!("task-{created}"),
                    &event_message(&message),
                )
                .await
                .with_context(|| format!("Error publishing copy {copy} of {created}"))?;
        }
    }

    let dispatcher = || async {
        let mut store = CountingBoards {
            board: fixture.board.clone(),
            stored: 0,
            already_stored: 0,
            conflicting: 0,
            failed_writes: 0,
        };
        for _ in 0..ROUNDS {
            let mut queue = fixture.queue_on(&fixture.queue).await?.with_prefetch(16);
            let _ = drain_log_event_queue(&mut queue, &mut store, 16).await;
            drop(queue);
            if fixture.ready(&fixture.queue).await? == 0 {
                break;
            }
        }
        anyhow::Ok(store)
    };
    let (first, second) = tokio::join!(dispatcher(), dispatcher());
    let (first, second) = (first?, second?);
    fixture.wait_until_unconsumed(&fixture.queue).await?;
    fixture.drain(&fixture.queue).await?;

    let rows = fixture.rows().await?;
    println!(
        "first: stored {}, already stored {}, failed writes {}; \
         second: stored {}, already stored {}, failed writes {}; board rows {}",
        first.stored,
        first.already_stored,
        first.failed_writes,
        second.stored,
        second.already_stored,
        second.failed_writes,
        rows.len()
    );
    // Both dispatchers wrote to the board: each stored deliveries or lost a
    // commit to the other.
    for dispatcher in [&first, &second] {
        assert!(dispatcher.stored + dispatcher.failed_writes > 0);
    }
    assert_eq!(first.conflicting + second.conflicting, 0);
    assert_eq!(created_of(&rows), (1..=EVENTS).collect::<Vec<_>>());
    assert_eq!(fixture.ready(&fixture.queue).await?, 0);
    assert_eq!(fixture.ready(&fixture.dead_letter_queue).await?, 0);
    fixture.tear_down().await
}

#[test]
fn column_limits_are_checked_in_bytes() {
    let at_limit = cast_vote(1, &"u".repeat(USER_ID_COLUMN_LENGTH));
    assert!(at_limit.check_column_limits().is_ok());
    let over_limit = cast_vote(1, &"u".repeat(USER_ID_COLUMN_LENGTH + 1));
    assert!(over_limit.check_column_limits().is_err());
    // 21 two-byte characters: 21 characters, 42 bytes.
    let multibyte = cast_vote(1, &"é".repeat(USER_ID_COLUMN_LENGTH / 2 + 1));
    assert!(multibyte.check_column_limits().is_err());
    let mut ballot = cast_vote(1, "synthetic-voter");
    ballot.ballot_id = Some("b".repeat(71));
    assert!(ballot.check_column_limits().is_err());
    let mut kind = cast_vote(1, "synthetic-voter");
    kind.statement_kind = "k".repeat(41);
    assert!(kind.check_column_limits().is_err());
}

/// Commits like the production store, then reports a failure, as when the
/// commit's response is lost.
struct CommitResponseLost(String);

#[async_trait]
impl LogEventStore for CommitResponseLost {
    type Message = ElectoralLogMessage;

    async fn prepare(
        &mut self,
        events: &[LogEventInput],
    ) -> Result<Vec<LogEventPreparation<ElectoralLogMessage>>> {
        SyntheticBoards(self.0.clone()).prepare(events).await
    }

    async fn persist(
        &mut self,
        board: &str,
        deliveries: Vec<BoardDelivery<ElectoralLogMessage>>,
    ) -> Result<Vec<DeliveryReceipt>> {
        persist_board_deliveries(&mut board_client().await?, board, &deliveries).await?;
        Err(anyhow!("commit response lost"))
    }
}

#[tokio::test]
#[ignore]
async fn cast_votes_whose_commit_response_was_lost_are_written_once() -> Result<()> {
    let fixture = Fixture::new().await?;
    for created in 1..=2 {
        let message = cast_vote(created, "synthetic-voter");
        fixture
            .publish(
                &fixture.queue,
                &format!("task-{created}"),
                &event_message(&message),
            )
            .await?;
    }

    let mut queue = fixture.queue_on(&fixture.queue).await?;
    let first = drain_log_event_queue(
        &mut queue,
        &mut CommitResponseLost(fixture.board.clone()),
        10,
    )
    .await;
    drop(queue);
    fixture.wait_until_ready(&fixture.queue, 2).await?;
    println!(
        "first drain (commit response lost): {:?}; board rows {:?}, queued {}",
        first.as_ref().map_err(|err| err.to_string()),
        created_of(&fixture.rows().await?),
        fixture.ready(&fixture.queue).await?
    );
    assert!(first.is_err());
    assert_eq!(fixture.ready(&fixture.queue).await?, 2);

    fixture.drain(&fixture.queue).await?;
    let rows = fixture.rows().await?;
    println!(
        "after redelivery: board rows {:?}, queued {}",
        created_of(&rows),
        fixture.ready(&fixture.queue).await?
    );
    assert_eq!(created_of(&rows), vec![1, 2]);
    assert_eq!(fixture.ready(&fixture.queue).await?, 0);
    fixture.tear_down().await
}

fn deliveries_of(
    messages: &[ElectoralLogMessage],
) -> Result<Vec<BoardDelivery<ElectoralLogMessage>>> {
    messages
        .iter()
        .enumerate()
        .map(|(index, message)| {
            let event =
                identify_log_events(&format!("task-{index}"), false, vec![input_for(message)])?
                    .remove(0);
            Ok(BoardDelivery {
                delivery_id: event.delivery_id,
                payload_hash: event.payload_hash,
                messages: vec![message.clone()],
            })
        })
        .collect()
}

#[tokio::test]
#[ignore]
async fn replay_of_only_stored_deliveries_writes_nothing() -> Result<()> {
    let fixture = Fixture::new().await?;
    let deliveries = deliveries_of(&[
        cast_vote(1, "synthetic-voter"),
        cast_vote(2, "synthetic-voter"),
    ])?;

    let first =
        persist_board_deliveries(&mut board_client().await?, &fixture.board, &deliveries).await?;
    let replay =
        persist_board_deliveries(&mut board_client().await?, &fixture.board, &deliveries).await?;
    let rows = fixture.rows().await?;
    println!(
        "first {first:?}; replay {replay:?}; board rows {:?}",
        created_of(&rows)
    );
    assert_eq!(first, vec![DeliveryReceipt::Stored; 2]);
    assert_eq!(replay, vec![DeliveryReceipt::AlreadyStored; 2]);
    assert_eq!(created_of(&rows), vec![1, 2]);
    fixture.tear_down().await
}

/// More receipts than immudb's default MVCC read-set limit of 100,000 rows
/// allows a transaction to scan 16 times.
const RECEIPTS_OF_A_BUSY_BOARD: i64 = 10_000;

#[tokio::test]
#[ignore]
async fn receipt_lookups_on_a_busy_board_read_only_their_own_receipts() -> Result<()> {
    let fixture = Fixture::new().await?;
    let messages: Vec<ElectoralLogMessage> = (1..=RECEIPTS_OF_A_BUSY_BOARD + 16)
        .map(|created| cast_vote(created, "synthetic-voter"))
        .collect();
    let deliveries = deliveries_of(&messages)?;
    let (stored, later) = deliveries.split_at(deliveries.len() - 16);
    persist_board_deliveries(&mut board_client().await?, &fixture.board, stored).await?;

    let mut client = board_client().await?;
    client.open_session(&fixture.board).await?;
    let transaction = client.new_tx(TxMode::ReadWrite).await?;
    let mut receipts = Vec::with_capacity(later.len());
    for delivery in later {
        receipts.push(
            client
                .insert_electoral_log_delivery(
                    &transaction,
                    &delivery.delivery_id,
                    &delivery.payload_hash,
                    &delivery.messages,
                )
                .await?,
        );
    }
    client.commit(&transaction).await?;
    client.close_session().await?;

    assert_eq!(receipts, vec![DeliveryReceipt::Stored; 16]);
    assert_eq!(
        fixture.rows().await?.len(),
        usize::try_from(RECEIPTS_OF_A_BUSY_BOARD)? + 16
    );
    fixture.tear_down().await
}

#[tokio::test]
#[ignore]
async fn deliveries_after_a_committed_chunk_are_recovered_on_retry() -> Result<()> {
    let fixture = Fixture::new().await?;
    // 16 deliveries of an audit row and a receipt fill a transaction of 32
    // entries; the 17th, in the second, is refused by the board until it is
    // fixed.
    let mut messages: Vec<ElectoralLogMessage> = (1..=17)
        .map(|created| cast_vote(created, "synthetic-voter"))
        .collect();
    let fixed = messages[16].clone();
    messages[16].user_id = Some("u".repeat(USER_ID_COLUMN_LENGTH + 1));
    let mut deliveries = deliveries_of(&messages)?;

    let first = persist_board_deliveries_within(
        &mut board_client().await?,
        &fixture.board,
        &deliveries,
        ENTRIES_OF_16_DELIVERIES,
    )
    .await;
    let after_first = created_of(&fixture.rows().await?);
    println!(
        "first attempt: {:?}; board rows {after_first:?}",
        first.as_ref().map_err(|err| err.to_string())
    );
    assert!(first.is_err());
    assert_eq!(after_first, (1..=16).collect::<Vec<i64>>());

    deliveries[16].messages = vec![fixed];
    let retry = persist_board_deliveries_within(
        &mut board_client().await?,
        &fixture.board,
        &deliveries,
        ENTRIES_OF_16_DELIVERIES,
    )
    .await?;
    let rows = created_of(&fixture.rows().await?);
    println!("retry receipts {retry:?}; board rows {rows:?}");
    let mut expected = vec![DeliveryReceipt::AlreadyStored; 16];
    expected.push(DeliveryReceipt::Stored);
    assert_eq!(retry, expected);
    assert_eq!(rows, (1..=17).collect::<Vec<i64>>());
    fixture.tear_down().await
}

#[tokio::test]
#[ignore]
async fn events_behind_an_unavailable_board_are_written_in_the_same_run() -> Result<()> {
    let fixture = Fixture::new().await?;
    let unavailable = format!("{}down", fixture.board);
    for created in 1..=3 {
        let message = cast_vote(created, UNAVAILABLE_VOTER);
        fixture
            .publish(
                &fixture.queue,
                &format!("down-{created}"),
                &event_message(&message),
            )
            .await?;
    }
    for created in 4..=6 {
        let message = cast_vote(created, "synthetic-voter");
        fixture
            .publish(
                &fixture.queue,
                &format!("healthy-{created}"),
                &event_message(&message),
            )
            .await?;
    }
    let mut store = PartlyUnavailableBoards {
        healthy: fixture.board.clone(),
        unavailable: unavailable.clone(),
    };

    let mut queue = fixture.queue_on(&fixture.queue).await?;
    let first = drain_log_event_queue(&mut queue, &mut store, 2).await;
    drop(queue);
    fixture.wait_until_ready(&fixture.queue, 3).await?;
    println!(
        "board unavailable: run {:?}; healthy board rows {:?}; queued {}, dead-lettered {}",
        first.as_ref().map_err(|err| err.to_string()),
        created_of(&fixture.rows().await?),
        fixture.ready(&fixture.queue).await?,
        fixture.ready(&fixture.dead_letter_queue).await?
    );
    assert!(first.is_err());
    assert_eq!(created_of(&fixture.rows().await?), vec![4, 5, 6]);
    assert_eq!(fixture.ready(&fixture.dead_letter_queue).await?, 0);

    // The board is back.
    board_client()
        .await?
        .upsert_electoral_log_db(&unavailable)
        .await?;
    let mut queue = fixture.queue_on(&fixture.queue).await?;
    drain_log_event_queue(&mut queue, &mut store, 2).await?;
    drop(queue);
    let recovered = created_of(
        &board_client()
            .await?
            .get_electoral_log_messages(&unavailable)
            .await?,
    );
    println!(
        "board back: its rows {recovered:?}; healthy board rows {:?}; queued {}",
        created_of(&fixture.rows().await?),
        fixture.ready(&fixture.queue).await?
    );
    assert_eq!(recovered, vec![1, 2, 3]);
    assert_eq!(created_of(&fixture.rows().await?), vec![4, 5, 6]);
    assert_eq!(fixture.ready(&fixture.queue).await?, 0);
    board_client().await?.delete_database(&unavailable).await?;
    fixture.tear_down().await
}

#[tokio::test]
#[ignore]
async fn events_behind_a_full_window_of_an_unavailable_board_are_written_in_the_same_run(
) -> Result<()> {
    let fixture = Fixture::new().await?;
    let unavailable = format!("{}down", fixture.board);
    // The prefetch window matches the batch, as in a dispatcher run, and the
    // first two batches hold only events of the unavailable board.
    for created in 1..=4 {
        let message = cast_vote(created, UNAVAILABLE_VOTER);
        fixture
            .publish(
                &fixture.queue,
                &format!("down-{created}"),
                &event_message(&message),
            )
            .await?;
    }
    for created in 5..=7 {
        let message = cast_vote(created, "synthetic-voter");
        fixture
            .publish(
                &fixture.queue,
                &format!("healthy-{created}"),
                &event_message(&message),
            )
            .await?;
    }
    let mut store = PartlyUnavailableBoards {
        healthy: fixture.board.clone(),
        unavailable: unavailable.clone(),
    };

    let mut queue = fixture.queue_on(&fixture.queue).await?.with_prefetch(2);
    let run = drain_log_event_queue(&mut queue, &mut store, 2).await;
    drop(queue);
    fixture.wait_until_ready(&fixture.queue, 4).await?;
    println!(
        "run {:?}; healthy board rows {:?}; queued {}",
        run.as_ref().map_err(|err| err.to_string()),
        created_of(&fixture.rows().await?),
        fixture.ready(&fixture.queue).await?
    );
    assert!(run.is_err());
    assert_eq!(created_of(&fixture.rows().await?), vec![5, 6, 7]);
    assert_eq!(fixture.ready(&fixture.dead_letter_queue).await?, 0);
    fixture.tear_down().await
}

/// Reads one message `rounds` times from a queue of the broker's default
/// type, closing the channel that holds it unacknowledged each time, and
/// reports how many times it was read before it was gone, if it was, and the
/// delivery count it carried at the last read.
async fn return_repeatedly(rounds: usize) -> Result<(usize, Option<i64>)> {
    use lapin::options::BasicGetOptions;
    let connection = Connection::connect(&amqp_url(), ConnectionProperties::default()).await?;
    let queue = format!("synthetic-{}_delivery_limit", uuid::Uuid::new_v4().simple());
    let publisher = connection.create_channel().await?;
    declare(&publisher, &queue).await?;
    publisher
        .confirm_select(ConfirmSelectOptions::default())
        .await?;
    publisher
        .basic_publish(
            "",
            &queue,
            BasicPublishOptions::default(),
            b"returned",
            BasicProperties::default().with_delivery_mode(2),
        )
        .await?
        .await?;
    let mut count = None;
    for round in 0..rounds {
        let channel = connection.create_channel().await?;
        let started = std::time::Instant::now();
        let message = loop {
            if let Some(message) = channel
                .basic_get(&queue, BasicGetOptions { no_ack: false })
                .await?
            {
                break Some(message);
            }
            if started.elapsed() > REQUEUE_TIMEOUT {
                break None;
            }
            tokio::time::sleep(REQUEUE_POLL).await;
        };
        let Some(message) = message else {
            publisher.queue_delete(&queue, Default::default()).await?;
            return Ok((round, count));
        };
        count = delivery_count(&message.delivery);
        channel.close(200, "OK").await?;
    }
    publisher.queue_delete(&queue, Default::default()).await?;
    Ok((rounds, count))
}

fn delivery_count(delivery: &Delivery) -> Option<i64> {
    delivery
        .properties
        .headers()
        .as_ref()
        .and_then(|headers| headers.inner().get("x-delivery-count").cloned())
        .and_then(|value| match value {
            lapin::types::AMQPValue::LongLongInt(count) => Some(count),
            lapin::types::AMQPValue::LongInt(count) => Some(count as i64),
            lapin::types::AMQPValue::ShortInt(count) => Some(count as i64),
            lapin::types::AMQPValue::LongUInt(count) => Some(count as i64),
            _ => None,
        })
}

/// What the broker does with quorum queues by default, as in production: a
/// message handed back more often than the delivery limit (20 by default) is
/// dropped when the queue has no dead-letter exchange. The dispatcher returns
/// retained deliveries by closing their channel, so its republishing relies
/// on this count. Recorded on RabbitMQ 4.1.3, production's version, and
/// 4.3.8; on another version, measure again before relying on it.
#[tokio::test]
#[ignore = "requires RabbitMQ 4 with quorum queues by default"]
async fn a_channel_close_counts_towards_the_delivery_limit() -> Result<()> {
    let rounds = 25;
    let (reads, count) = return_repeatedly(rounds).await?;
    println!("channel close: {reads} of {rounds} reads, last x-delivery-count {count:?}");
    assert_eq!((reads, count), (21, Some(20)));
    Ok(())
}

/// A consumer the broker cancels, here because its queue was deleted, fails
/// the read instead of passing for an empty queue.
#[tokio::test]
#[ignore = "requires RabbitMQ"]
async fn a_consumer_cancelled_by_the_broker_fails_the_read() -> Result<()> {
    let fixture = Fixture::new().await?;
    for created in 1..=3 {
        fixture
            .publish(
                &fixture.queue,
                &format!("cancelled-{created}"),
                &event_message(&cast_vote(created, "synthetic-voter")),
            )
            .await?;
    }
    let mut queue = fixture.queue_on(&fixture.queue).await?;
    let first = queue.next().await?;
    fixture
        .connection
        .create_channel()
        .await?
        .queue_delete(&fixture.queue, Default::default())
        .await?;
    let mut read = usize::from(first.is_some());
    let end = loop {
        match queue.next().await {
            Ok(Some(_)) => read += 1,
            end => break end,
        }
    };
    println!(
        "read {read}, then {:?}",
        end.as_ref()
            .map(|delivery| delivery.is_some())
            .map_err(|err| err.to_string())
    );
    drop(queue);
    fixture.tear_down().await?;

    assert!(first.is_some());
    assert!(end.is_err());
    Ok(())
}

/// A board that stays unavailable for many runs keeps its event in the queue:
/// before the delivery limit is reached, the dispatcher replaces the delivery
/// with a fresh copy under the same correlation ID.
#[tokio::test]
#[ignore = "requires RabbitMQ with quorum queues by default, and immudb"]
async fn an_event_retained_for_many_runs_is_never_dropped() -> Result<()> {
    let fixture = Fixture::new().await?;
    let unavailable = format!("{}down", fixture.board);
    let message = cast_vote(1, UNAVAILABLE_VOTER);
    fixture
        .publish(&fixture.queue, "kept-1", &event_message(&message))
        .await?;
    let mut store = PartlyUnavailableBoards {
        healthy: fixture.board.clone(),
        unavailable: unavailable.clone(),
    };

    let runs = 30;
    for _ in 0..runs {
        let mut queue = fixture.queue_on(&fixture.queue).await?;
        let report =
            drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT).await;
        assert!(report.is_err());
        drop(queue);
        fixture.wait_until_ready(&fixture.queue, 1).await?;
    }
    // The board is back: the event is written once, under its ID.
    board_client()
        .await?
        .upsert_electoral_log_db(&unavailable)
        .await?;
    let mut queue = fixture.queue_on(&fixture.queue).await?;
    drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT).await?;
    drop(queue);
    let rows = board_client()
        .await?
        .get_electoral_log_messages(&unavailable)
        .await?;
    println!(
        "after {runs} runs with the board down: written {:?}; queued {}",
        created_of(&rows),
        fixture.ready(&fixture.queue).await?
    );
    assert_eq!(created_of(&rows), vec![1]);
    assert_eq!(fixture.ready(&fixture.queue).await?, 0);
    board_client().await?.delete_database(&unavailable).await?;
    fixture.tear_down().await
}

/// Accepts connections and never answers, as an immudb that is frozen but
/// still listening. Returns its URL; the listener stops with the test.
async fn frozen_immudb() -> Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            held.push(socket);
        }
    });
    Ok(format!("http://{address}"))
}

/// Writes every event to one board through `url`, with the production board
/// writes.
struct BoardAt {
    url: String,
    board: String,
}

#[async_trait]
impl LogEventStore for BoardAt {
    type Message = ElectoralLogMessage;

    async fn prepare(
        &mut self,
        events: &[LogEventInput],
    ) -> Result<Vec<LogEventPreparation<ElectoralLogMessage>>> {
        SyntheticBoards(self.board.clone()).prepare(events).await
    }

    async fn persist(
        &mut self,
        board: &str,
        deliveries: Vec<BoardDelivery<ElectoralLogMessage>>,
    ) -> Result<Vec<DeliveryReceipt>> {
        let mut client = BoardClient::new(&self.url, IMMUDB_USER, IMMUDB_PASSWORD).await?;
        persist_board_deliveries(&mut client, board, &deliveries).await
    }
}

/// While immudb accepts connections but never answers, each run abandons its
/// batch at the store limit instead of hanging until its hard timeout, and
/// republishes the event before the delivery limit. Once immudb answers, the
/// event is written once.
#[tokio::test]
#[ignore = "requires RabbitMQ 4.1 with quorum queues by default, and immudb"]
async fn an_event_held_by_a_frozen_immudb_is_never_dropped() -> Result<()> {
    use windmill::services::electoral_log_queue::BatchStoreStalled;
    let fixture = Fixture::new().await?;
    fixture
        .publish(
            &fixture.queue,
            "frozen-1",
            &event_message(&cast_vote(1, "synthetic-voter")),
        )
        .await?;
    let mut frozen = BoardAt {
        url: frozen_immudb().await?,
        board: fixture.board.clone(),
    };
    let store_limit = std::time::Duration::from_secs(1);

    let runs = 25;
    for run in 0..runs {
        let mut queue = fixture.queue_on(&fixture.queue).await?;
        let started = std::time::Instant::now();
        let err = drain_log_event_queue_until(&mut queue, &mut frozen, 10, None, store_limit)
            .await
            .expect_err("a frozen immudb fails the run");
        let elapsed = started.elapsed();
        assert!(
            err.downcast_ref::<BatchStoreStalled>().is_some(),
            "run {run}: {err:#}"
        );
        assert!(elapsed < store_limit * 3, "run {run} took {elapsed:?}");
        drop(queue);
        fixture.wait_until_ready(&fixture.queue, 1).await?;
    }
    let mut healthy = BoardAt {
        url: immudb_url(),
        board: fixture.board.clone(),
    };
    let mut queue = fixture.queue_on(&fixture.queue).await?;
    drain_log_event_queue_until(&mut queue, &mut healthy, 10, None, store_limit).await?;
    drop(queue);
    let rows = fixture.rows().await?;
    println!(
        "after {runs} runs against a frozen immudb: written {:?}; queued {}",
        created_of(&rows),
        fixture.ready(&fixture.queue).await?
    );

    assert_eq!(created_of(&rows), vec![1]);
    assert_eq!(fixture.ready(&fixture.queue).await?, 0);
    fixture.tear_down().await
}
