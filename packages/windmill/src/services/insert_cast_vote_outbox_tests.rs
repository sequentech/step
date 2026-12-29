// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Delivery of an accepted vote's signed CastVote against real PostgreSQL,
//! RabbitMQ and immudb services, with synthetic data only. Kept apart from
//! `tests`, whose ignored tests need only PostgreSQL. Run with
//! `CAST_VOTE_TEST_DATABASE_URL=… ELECTORAL_LOG_TEST_AMQP_URL=…
//! ELECTORAL_LOG_TEST_IMMUDB_URL=… cargo test -p windmill --lib
//! services::insert_cast_vote::outbox_tests -- --include-ignored
//! --test-threads=1`.

use super::tests::database::electoral_log_outbox::{cast, count, open_election, remove};
use super::tests::database::test_client;
use crate::services::electoral_log_outbox::{
    celery_body, relay_log_events, remove_published, store_log_event, AmqpPublisher, Confirm,
    Connect, DeliverySettings, Dispatch, LogEventPublisher, OutboxDeleter, OutboxDelivery,
    OutboxRows, OutboxStats, PendingLogEvent, RelaySettings, OUTBOX_RELAY_STEP_TIMEOUT,
};
use crate::services::electoral_log_queue::{
    drain_log_event_queue, AmqpLogEventQueue, BoardDelivery, LogEventPreparation, LogEventStore,
};
use crate::tasks::electoral_log::{persist_board_deliveries, LogEventInput};
use anyhow::anyhow;
use async_trait::async_trait;
use deadpool_postgres::Client as DbClient;
use electoral_log::client::board_client::{BoardClient, DeliveryReceipt, ElectoralLogMessage};
use lapin::{
    options::{BasicGetOptions, QueueDeclareOptions},
    types::FieldTable,
    uri::AMQPUri,
    Connection, ConnectionProperties,
};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use strand::signature::StrandSignatureSk;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

struct SyntheticBoard(String);

#[async_trait]
impl LogEventStore for SyntheticBoard {
    type Message = ElectoralLogMessage;

    async fn prepare(
        &mut self,
        events: &[LogEventInput],
    ) -> anyhow::Result<Vec<LogEventPreparation<ElectoralLogMessage>>> {
        events
            .iter()
            .map(|event| {
                Ok(LogEventPreparation::Ready {
                    board: self.0.clone(),
                    key_announcement: None,
                    messages: vec![serde_json::from_str(&event.body.as_raw())?],
                })
            })
            .collect()
    }

    async fn persist(
        &mut self,
        board: &str,
        deliveries: Vec<BoardDelivery<ElectoralLogMessage>>,
    ) -> anyhow::Result<Vec<DeliveryReceipt>> {
        persist_board_deliveries(&mut immudb().await, board, &deliveries).await
    }
}

async fn immudb() -> BoardClient {
    let url =
        std::env::var("ELECTORAL_LOG_TEST_IMMUDB_URL").expect("ELECTORAL_LOG_TEST_IMMUDB_URL");
    BoardClient::new(&url, "immudb", "immudb").await.unwrap()
}

async fn queue_ready(connection: &Connection, queue: &str) -> u32 {
    connection
        .create_channel()
        .await
        .unwrap()
        .queue_declare(
            queue,
            QueueDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await
        .unwrap()
        .message_count()
}

async fn rabbitmq() -> Connection {
    let url = std::env::var("ELECTORAL_LOG_TEST_AMQP_URL").expect("ELECTORAL_LOG_TEST_AMQP_URL");
    Connection::connect(&url, ConnectionProperties::default())
        .await
        .unwrap()
}
/// What the proxy does with the broker's publisher confirms.
#[derive(Clone, Copy)]
enum Confirms {
    Forward,
    Withhold,
}

/// A local proxy to RabbitMQ that forwards every frame both ways, except the
/// broker's publisher confirms (`basic.ack`), which it handles as `confirms`
/// says.
struct ConfirmProxy {
    url: String,
    confirms: Arc<Mutex<Confirms>>,
    withheld: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl ConfirmProxy {
    fn set(&self, confirms: Confirms) {
        *self.confirms.lock().unwrap() = confirms;
    }

    fn withheld(&self) -> usize {
        self.withheld.load(Ordering::SeqCst)
    }
}

impl Drop for ConfirmProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Forwards AMQP frames from the broker. From the broker, `basic.ack` (class
/// 60, method 80) is only sent to confirm a publish.
async fn forward_frames(
    mut broker: tokio::net::tcp::OwnedReadHalf,
    mut client: tokio::net::tcp::OwnedWriteHalf,
    confirms: Arc<Mutex<Confirms>>,
    withheld: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    loop {
        let mut header = [0; 7];
        broker.read_exact(&mut header).await?;
        let size = u32::from_be_bytes([header[3], header[4], header[5], header[6]]) as usize;
        // The payload and the frame-end octet.
        let mut rest = vec![0; size + 1];
        broker.read_exact(&mut rest).await?;
        if header[0] == 1 && size >= 4 && rest[..4] == [0, 60, 0, 80] {
            let confirms = *confirms.lock().unwrap();
            match confirms {
                Confirms::Forward => {}
                Confirms::Withhold => {
                    withheld.fetch_add(1, Ordering::SeqCst);
                    continue;
                }
            }
        }
        client.write_all(&header).await?;
        client.write_all(&rest).await?;
    }
}

async fn confirm_proxy(confirms: Confirms) -> ConfirmProxy {
    let url = std::env::var("ELECTORAL_LOG_TEST_AMQP_URL").expect("ELECTORAL_LOG_TEST_AMQP_URL");
    let uri: AMQPUri = url.parse().unwrap();
    let broker = format!("{}:{}", uri.authority.host, uri.authority.port);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let proxied = url.replacen(&format!("@{broker}"), &format!("@{address}"), 1);
    let confirms = Arc::new(Mutex::new(confirms));
    let withheld = Arc::new(AtomicUsize::new(0));
    let task = tokio::spawn({
        let (confirms, withheld) = (confirms.clone(), withheld.clone());
        async move {
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((client, _)) = listener.accept().await {
                let upstream = tokio::net::TcpStream::connect(&broker).await.unwrap();
                let (mut from_client, to_client) = client.into_split();
                let (from_broker, mut to_broker) = upstream.into_split();
                connections.spawn(async move {
                    tokio::io::copy(&mut from_client, &mut to_broker)
                        .await
                        .map(|_| ())
                });
                connections.spawn(forward_frames(
                    from_broker,
                    to_client,
                    confirms.clone(),
                    withheld.clone(),
                ));
            }
        }
    });
    ConfirmProxy {
        url: proxied,
        confirms,
        withheld,
        task,
    }
}

/// Whether another connection can lock the outbox row within a second.
async fn lockable(client: &mut DbClient, id: &Uuid) -> bool {
    let transaction = client.transaction().await.unwrap();
    transaction
        .batch_execute("SET LOCAL lock_timeout = '1s'")
        .await
        .unwrap();
    let locked = transaction
        .query(
            "SELECT id FROM sequent_backend.electoral_log_outbox WHERE id = $1 FOR UPDATE",
            &[id],
        )
        .await
        .map(|rows| rows.len() == 1);
    transaction.rollback().await.unwrap();
    locked.unwrap_or(false)
}

/// Starts a relay test from an empty outbox. A relay takes every aged row,
/// so rows left by an earlier test that failed before its cleanup would be
/// relayed and removed by this one.
async fn empty_outbox(client: &DbClient) {
    client
        .execute("DELETE FROM sequent_backend.electoral_log_outbox", &[])
        .await
        .unwrap();
}

/// Makes outbox rows old enough for any relay, the first one oldest.
async fn age(client: &DbClient, ids: &[Uuid]) {
    for (position, id) in ids.iter().enumerate() {
        client
            .execute(
                "UPDATE sequent_backend.electoral_log_outbox \
                 SET created_at = now() - interval '10 years' + make_interval(secs => $2) \
                 WHERE id = $1",
                &[id, &(position as f64)],
            )
            .await
            .unwrap();
    }
}

/// The correlation IDs and bodies of the messages ready in a queue, which are
/// put back once read.
async fn ready_messages(connection: &Connection, queue: &str) -> Vec<(String, Vec<u8>)> {
    let channel = connection.create_channel().await.unwrap();
    let mut messages = Vec::new();
    while let Some(message) = channel
        .basic_get(queue, BasicGetOptions::default())
        .await
        .unwrap()
    {
        let id = message
            .delivery
            .properties
            .correlation_id()
            .as_ref()
            .map(|id| id.to_string())
            .unwrap_or_default();
        messages.push((id, message.delivery.data));
    }
    // Closing the channel puts the unacknowledged messages back.
    channel.close(200, "OK").await.unwrap();
    messages
}

/// Connects a new connection to the URL `url` holds at each call, counting
/// the calls in `opened`.
fn connect_via(url: Arc<Mutex<String>>, opened: Arc<AtomicUsize>) -> Connect {
    Arc::new(move || {
        let url = url.lock().unwrap().clone();
        opened.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            Ok(Arc::new(
                Connection::connect(&url, ConnectionProperties::default()).await?,
            ))
        })
    })
}

fn connect_to(url: &str) -> Connect {
    connect_via(
        Arc::new(Mutex::new(url.to_string())),
        Arc::new(AtomicUsize::new(0)),
    )
}

fn amqp_url() -> String {
    std::env::var("ELECTORAL_LOG_TEST_AMQP_URL").expect("ELECTORAL_LOG_TEST_AMQP_URL")
}

/// The outbox of the test database.
struct TestOutbox;

#[async_trait]
impl OutboxRows for TestOutbox {
    async fn remove(&self, ids: &[Uuid]) -> anyhow::Result<u64> {
        remove_published(&test_client().await, ids).await
    }
}

fn delivery_via(
    publisher: AmqpPublisher,
    settings: &DeliverySettings,
) -> OutboxDelivery<AmqpPublisher> {
    let stats = Arc::new(OutboxStats::default());
    let deleter = OutboxDeleter::start(TestOutbox, settings, stats.clone());
    OutboxDelivery::new(Arc::new(publisher), deleter, settings, stats)
}

/// Relays every row at once.
fn relay_now(batch: i64, budget: Duration) -> RelaySettings {
    RelaySettings {
        delay: Duration::ZERO,
        batch,
        confirm_window: 512,
        budget,
    }
}

/// The production delivery bound with a second's margin.
const DELIVERY_BOUND: Duration = Duration::from_secs(6);
/// How long the test waits for a delivery or relay that is not bounded.
const HARNESS: Duration = Duration::from_secs(50);

/// Waits up to `HARNESS` for `done`, returning how long it took, or `None`
/// if it never was.
async fn wait_for<F, Fut>(mut done: F) -> Option<Duration>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let started = Instant::now();
    while started.elapsed() < HARNESS {
        if done().await {
            return Some(started.elapsed());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    None
}

/// Runs `work` for at most `HARNESS`, returning how long it took, or `None`
/// if it was still waiting.
async fn timed<T>(work: impl std::future::Future<Output = T>) -> (Option<T>, Duration) {
    let started = Instant::now();
    let result = tokio::time::timeout(HARNESS, work).await.ok();
    (result, started.elapsed())
}

/// Consumes the queue with the receipt-backed consumer and returns the
/// board's rows and the messages left in the queue.
async fn drain_to_board(
    connection: &Connection,
    queue_name: &str,
    board: &str,
) -> (Vec<ElectoralLogMessage>, u32) {
    let mut queue = AmqpLogEventQueue::new(
        connection.create_channel().await.unwrap(),
        queue_name.to_string(),
        format!("{queue_name}_dead_letter"),
    )
    .await
    .unwrap();
    drain_log_event_queue(&mut queue, &mut SyntheticBoard(board.to_string()), 10)
        .await
        .unwrap();
    let queued = queue_ready(connection, queue_name).await;
    let rows = immudb()
        .await
        .get_electoral_log_messages(board)
        .await
        .unwrap();
    (rows, queued)
}

async fn delete_board_and_queues(connection: &Connection, board: &str, queue_name: &str) {
    immudb().await.delete_database(board).await.unwrap();
    let channel = connection.create_channel().await.unwrap();
    for queue in [queue_name.to_string(), format!("{queue_name}_dead_letter")] {
        channel
            .queue_delete(&queue, Default::default())
            .await
            .unwrap();
    }
}

fn synthetic_names() -> (String, String) {
    let suffix = Uuid::new_v4().simple().to_string();
    (
        format!("synthetic{suffix}"),
        format!("synthetic-{suffix}_electoral_log_event_queue"),
    )
}

#[tokio::test]
#[ignore = "requires the disposable database fixture, RabbitMQ and immudb"]
async fn vote_accepted_while_rabbitmq_is_down_reaches_its_board_once() {
    let mut client = test_client().await;
    empty_outbox(&client).await;
    let fixture = open_election(&mut client).await;
    let signing_key = StrandSignatureSk::gen().unwrap();
    let (board, queue_name) = synthetic_names();
    immudb()
        .await
        .upsert_electoral_log_db(&board)
        .await
        .unwrap();
    let settings = DeliverySettings::default();

    // RabbitMQ refuses connections when the vote's event is dispatched.
    let (_, _, pending) = cast(&mut client, &fixture, &signing_key).await.unwrap();
    let down = delivery_via(
        AmqpPublisher::with_connection(
            queue_name.clone(),
            settings.timeout,
            connect_to("amqp://guest:guest@127.0.0.1:1/%2f"),
        ),
        &settings,
    );
    let started = Instant::now();
    let dispatched = down.dispatch(pending.clone());
    let dispatch_elapsed = started.elapsed();
    let failed_after =
        wait_for(|| async { down.stats().publish_failed.load(Ordering::SeqCst) == 1 }).await;
    println!(
        "broker down: dispatch {dispatched:?} in {dispatch_elapsed:?}; delivery failed after {failed_after:?}; \
         votes {}, outbox events {}",
        count(&client, "cast_vote", &fixture).await,
        count(&client, "electoral_log_outbox", &fixture).await
    );
    assert_eq!(dispatched, Dispatch::Started);
    assert!(failed_after.is_some_and(|elapsed| elapsed < DELIVERY_BOUND));
    assert_eq!(count(&client, "cast_vote", &fixture).await, 1);
    assert_eq!(count(&client, "electoral_log_outbox", &fixture).await, 1);

    // RabbitMQ is back. A delivery is confirmed by RabbitMQ, but its process
    // stops before removing the row, which stays pending.
    let publisher = AmqpPublisher::with_connection(
        queue_name.clone(),
        settings.timeout,
        connect_to(&amqp_url()),
    );
    publisher.publish(&pending).await.unwrap().await.unwrap();
    let pending_after_publish = count(&client, "electoral_log_outbox", &fixture).await;
    // The relay publishes the pending row again, under the same ID, and
    // removes it.
    let relayed = relay_log_events(
        &mut client,
        &publisher,
        &relay_now(1024, Duration::from_secs(30)),
    )
    .await
    .unwrap();
    println!(
        "publish confirmed, process stopped before removal: outbox events {pending_after_publish}; \
         relayed {relayed:?}; outbox events {}",
        count(&client, "electoral_log_outbox", &fixture).await
    );
    assert_eq!(pending_after_publish, 1);
    assert_eq!(relayed.relayed, 1);
    assert_eq!(count(&client, "electoral_log_outbox", &fixture).await, 0);

    let connection = rabbitmq().await;
    let (rows, queued_after_drain) = drain_to_board(&connection, &queue_name, &board).await;
    let signed: ElectoralLogMessage = serde_json::from_str(&pending.input.body.as_raw()).unwrap();
    println!(
        "board rows {}: kinds {:?}; queued {queued_after_drain}",
        rows.len(),
        rows.iter()
            .map(|row| row.statement_kind.as_str())
            .collect::<Vec<_>>(),
    );
    delete_board_and_queues(&connection, &board, &queue_name).await;
    remove(&client, &fixture).await;

    // Both copies were consumed and only one was written.
    assert_eq!(queued_after_drain, 0);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].statement_kind, "CastVote");
    assert_eq!(rows[0].message, signed.message);
}

/// RabbitMQ stores the vote's event but its confirmations do not arrive.
#[tokio::test]
#[ignore = "requires the disposable database fixture, RabbitMQ and immudb"]
async fn vote_accepted_while_rabbitmq_withholds_confirms_reaches_its_board_once() {
    let mut client = test_client().await;
    empty_outbox(&client).await;
    let fixture = open_election(&mut client).await;
    let signing_key = StrandSignatureSk::gen().unwrap();
    let (board, queue_name) = synthetic_names();
    immudb()
        .await
        .upsert_electoral_log_db(&board)
        .await
        .unwrap();
    let direct = rabbitmq().await;
    let proxy = confirm_proxy(Confirms::Withhold).await;
    let settings = DeliverySettings::default();
    let delivery = delivery_via(
        AmqpPublisher::with_connection(
            queue_name.clone(),
            settings.timeout,
            connect_to(&proxy.url),
        ),
        &settings,
    );

    // The vote does not wait for the confirmation. The delivery gives up in
    // bounded time, returns its permit and leaves the event in the outbox.
    let (_, _, pending) = cast(&mut client, &fixture, &signing_key).await.unwrap();
    let started = Instant::now();
    let dispatched = delivery.dispatch(pending.clone());
    let dispatch_elapsed = started.elapsed();
    let delivery_elapsed =
        wait_for(|| async { delivery.stats().publish_failed.load(Ordering::SeqCst) == 1 }).await;
    let withheld_after_delivery = proxy.withheld();
    let queued_after_delivery = queue_ready(&direct, &queue_name).await;
    let outbox_after_delivery = count(&client, "electoral_log_outbox", &fixture).await;
    println!(
        "confirms withheld: dispatch {dispatched:?} in {dispatch_elapsed:?}; delivery gave up after {delivery_elapsed:?}; \
         confirms withheld {withheld_after_delivery}; queued {queued_after_delivery}; outbox events {outbox_after_delivery}",
    );

    // The relay takes the row under its lock and publishes it again. It
    // returns once its budget is spent, and its lock is released by then.
    age(&client, &[pending.id]).await;
    let relay_publisher = AmqpPublisher::with_connection(
        queue_name.clone(),
        Duration::from_secs(3),
        connect_to(&proxy.url),
    );
    let budget = Duration::from_secs(3);
    let relay_bound = budget + 3 * OUTBOX_RELAY_STEP_TIMEOUT + Duration::from_secs(1);
    let mut relay_client = test_client().await;
    let mut probe_client = test_client().await;
    let relay_done = tokio::sync::Notify::new();
    let ((relayed, relay_elapsed), lockable_after_relay) = tokio::join!(
        async {
            let relayed = timed(relay_log_events(
                &mut relay_client,
                &relay_publisher,
                &relay_now(1024, budget),
            ))
            .await;
            relay_done.notify_one();
            relayed
        },
        async {
            let _ = tokio::time::timeout(relay_bound, relay_done.notified()).await;
            lockable(&mut probe_client, &pending.id).await
        }
    );
    let withheld_after_relay = proxy.withheld();
    let outbox_after_relay = count(&client, "electoral_log_outbox", &fixture).await;
    println!(
        "confirms withheld, relay: returned {:?} after {relay_elapsed:?}; row lockable by another connection {lockable_after_relay}; \
         confirms withheld {withheld_after_relay}; outbox events {outbox_after_relay}",
        relayed.as_ref().map(|relayed| relayed.as_ref().map_err(|err| err.to_string())),
    );

    // Confirmations are back. The vote's event is published again, under
    // the same ID and with the same payload, and removed.
    proxy.set(Confirms::Forward);
    delivery.dispatch(pending.clone());
    let removed_after =
        wait_for(|| async { count(&client, "electoral_log_outbox", &fixture).await == 0 }).await;
    let copies = ready_messages(&direct, &queue_name).await;
    let body = celery_body(&pending.input).unwrap();
    let same_event = copies
        .iter()
        .all(|(id, data)| id == &pending.id.to_string() && data == &body);
    println!(
        "confirms restored: row removed after {removed_after:?}; queued copies {}, all with the outbox ID and payload {same_event}",
        copies.len(),
    );

    let (rows, queued_after_drain) = drain_to_board(&direct, &queue_name, &board).await;
    let signed: ElectoralLogMessage = serde_json::from_str(&pending.input.body.as_raw()).unwrap();
    println!("board rows {}; queued {queued_after_drain}", rows.len());
    delete_board_and_queues(&direct, &board, &queue_name).await;
    let votes = count(&client, "cast_vote", &fixture).await;
    remove(&client, &fixture).await;

    assert_eq!(dispatched, Dispatch::Started);
    assert!(delivery_elapsed.is_some_and(|elapsed| elapsed < DELIVERY_BOUND));
    assert!(withheld_after_delivery >= 1);
    assert_eq!(queued_after_delivery, 1);
    assert_eq!(outbox_after_delivery, 1);
    assert!(matches!(relayed, Some(Err(_))));
    assert!(relay_elapsed < relay_bound);
    assert!(lockable_after_relay);
    assert!(withheld_after_relay > withheld_after_delivery);
    assert_eq!(outbox_after_relay, 1);
    assert!(removed_after.is_some());
    assert_eq!(copies.len(), 3);
    assert!(same_event);
    assert_eq!(queued_after_drain, 0);
    assert_eq!(votes, 1);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].statement_kind, "CastVote");
    assert_eq!(rows[0].message, signed.message);
}

/// Stores `extra` more copies of a vote's event, all aged, and returns their
/// IDs with the vote's own, oldest first.
async fn aged_events(
    client: &mut DbClient,
    fixture: &super::tests::database::ElectionFixture,
    pending: &PendingLogEvent,
    extra: usize,
) -> Vec<Uuid> {
    let mut ids = vec![pending.id];
    let transaction = client.transaction().await.unwrap();
    for _ in 0..extra {
        let stored = store_log_event(
            &transaction,
            &fixture.tenant,
            &fixture.event,
            pending.input.clone(),
        )
        .await
        .unwrap();
        ids.push(stored.id);
    }
    transaction.commit().await.unwrap();
    age(client, &ids).await;
    ids
}

async fn outbox_ids(
    client: &DbClient,
    fixture: &super::tests::database::ElectionFixture,
) -> HashSet<Uuid> {
    client
        .query(
            "SELECT id FROM sequent_backend.electoral_log_outbox WHERE election_event_id = $1",
            &[&fixture.event],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

/// Rows whose publish is not confirmed within the budget stay in the outbox
/// and are free for the next run, which publishes them in batches.
#[tokio::test]
#[ignore = "requires the disposable database fixture and RabbitMQ"]
async fn relay_leaves_unconfirmed_events_for_the_next_run() {
    let mut client = test_client().await;
    empty_outbox(&client).await;
    let fixture = open_election(&mut client).await;
    let signing_key = StrandSignatureSk::gen().unwrap();
    let (_, queue_name) = synthetic_names();
    let (_, _, pending) = cast(&mut client, &fixture, &signing_key).await.unwrap();
    let ids = aged_events(&mut client, &fixture, &pending, 4).await;
    let direct = rabbitmq().await;
    let proxy = confirm_proxy(Confirms::Withhold).await;
    let opened = Arc::new(AtomicUsize::new(0));
    let publisher = AmqpPublisher::with_connection(
        queue_name.clone(),
        Duration::from_secs(5),
        connect_via(Arc::new(Mutex::new(proxy.url.clone())), opened.clone()),
    );

    // The run's budget ends before the publisher's confirmation timeout, so
    // the run is what stops waiting.
    let withheld = relay_log_events(
        &mut client,
        &publisher,
        &relay_now(2, Duration::from_millis(1500)),
    )
    .await;
    let after_withheld = outbox_ids(&client, &fixture).await;
    let lockable_after = lockable(&mut client, &ids[0]).await;
    proxy.set(Confirms::Forward);
    let confirmed = relay_log_events(
        &mut client,
        &publisher,
        &relay_now(2, Duration::from_secs(30)),
    )
    .await;
    let after_confirmed = outbox_ids(&client, &fixture).await;
    let channels_opened = opened.load(Ordering::SeqCst);
    println!(
        "withheld: {:?}, outbox events {}, lockable {lockable_after}; confirmed: {:?}, outbox events {}; \
         channels opened {channels_opened}",
        withheld.as_ref().map_err(|err| err.to_string()),
        after_withheld.len(),
        confirmed.as_ref().map_err(|err| err.to_string()),
        after_confirmed.len()
    );
    let copies = ready_messages(&direct, &queue_name).await;
    let published: HashSet<Uuid> = copies.iter().map(|(id, _)| id.parse().unwrap()).collect();
    direct
        .create_channel()
        .await
        .unwrap()
        .queue_delete(&queue_name, Default::default())
        .await
        .unwrap();
    remove(&client, &fixture).await;

    assert!(withheld.is_err());
    assert_eq!(after_withheld.len(), ids.len());
    assert!(lockable_after);
    // The channel left waiting was replaced for the next run.
    assert_eq!(channels_opened, 2);
    assert_eq!(confirmed.unwrap().relayed, ids.len());
    assert!(after_confirmed.is_empty());
    assert_eq!(published, ids.iter().copied().collect());
}

/// Confirms each publish, except for the events in `rejected`.
struct ScriptedPublisher {
    rejected: HashSet<Uuid>,
}

#[async_trait]
impl LogEventPublisher for ScriptedPublisher {
    async fn publish(&self, event: &PendingLogEvent) -> anyhow::Result<Confirm> {
        let rejected = self.rejected.contains(&event.id);
        Ok(Box::pin(async move {
            if rejected {
                Err(anyhow!("nack"))
            } else {
                Ok(())
            }
        }))
    }
}

/// A rejected event stays in the outbox; the run still removes the others
/// and reports the rejection.
#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn relay_removes_only_the_confirmed_events() {
    let mut client = test_client().await;
    empty_outbox(&client).await;
    let fixture = open_election(&mut client).await;
    let signing_key = StrandSignatureSk::gen().unwrap();
    let (_, _, pending) = cast(&mut client, &fixture, &signing_key).await.unwrap();
    let ids = aged_events(&mut client, &fixture, &pending, 2).await;
    let publisher = ScriptedPublisher {
        rejected: HashSet::from([ids[1]]),
    };

    let relayed = relay_log_events(
        &mut client,
        &publisher,
        &relay_now(1024, Duration::from_secs(30)),
    )
    .await;
    let left = outbox_ids(&client, &fixture).await;
    println!(
        "one of three rejected: {:?}; left {left:?}",
        relayed.as_ref().map_err(|err| err.to_string())
    );
    remove(&client, &fixture).await;

    assert!(relayed.is_err());
    assert_eq!(left, HashSet::from([ids[1]]));
}

/// A full batch of which nothing is sent ends the run instead of being
/// selected again until the budget is spent. The rows behind it wait.
#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_full_batch_that_sends_nothing_ends_the_run() {
    let mut client = test_client().await;
    empty_outbox(&client).await;
    let fixture = open_election(&mut client).await;
    let signing_key = StrandSignatureSk::gen().unwrap();
    let (_, _, pending) = cast(&mut client, &fixture, &signing_key).await.unwrap();
    let ids = aged_events(&mut client, &fixture, &pending, 2).await;
    client
        .execute(
            "UPDATE sequent_backend.electoral_log_outbox SET input = '{}' WHERE id = ANY($1)",
            &[&ids],
        )
        .await
        .unwrap();
    let publisher = ScriptedPublisher {
        rejected: HashSet::new(),
    };

    let budget = Duration::from_secs(10);
    let started = Instant::now();
    let relayed = relay_log_events(&mut client, &publisher, &relay_now(2, budget)).await;
    let elapsed = started.elapsed();
    let left = outbox_ids(&client, &fixture).await;
    println!("unreadable full batch: {relayed:?} after {elapsed:?}; left {left:?}");
    remove(&client, &fixture).await;

    let report = relayed.expect("unreadable rows do not fail the run");
    assert_eq!(report.unreadable, 2);
    assert_eq!(report.relayed, 0);
    assert!(elapsed < budget / 2, "the run took {elapsed:?}");
    assert_eq!(left, ids.into_iter().collect());
}

/// Signals each publish, which the relay makes while it holds its rows, and
/// confirms it once released.
struct GatedPublisher {
    published: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl LogEventPublisher for GatedPublisher {
    async fn publish(&self, _event: &PendingLogEvent) -> anyhow::Result<Confirm> {
        self.published.notify_one();
        let release = self.release.clone();
        Ok(Box::pin(async move {
            release.notified().await;
            Ok(())
        }))
    }
}

/// While a relay holds a row, a delivery's removal skips it instead of
/// waiting, and the relay removes it.
#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_delivery_removal_skips_rows_the_relay_holds() {
    let mut client = test_client().await;
    empty_outbox(&client).await;
    let fixture = open_election(&mut client).await;
    let signing_key = StrandSignatureSk::gen().unwrap();
    let (_, _, pending) = cast(&mut client, &fixture, &signing_key).await.unwrap();
    age(&client, &[pending.id]).await;
    let published = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let publisher = GatedPublisher {
        published: published.clone(),
        release: release.clone(),
    };
    let mut relay_client = test_client().await;
    let deleting_client = test_client().await;

    // The removal runs while the relay holds the row and waits for its
    // confirmation, which is released only once the removal returns. A
    // removal that waited for the lock would wait for ever: the watchdog
    // turns that into a failure.
    let settings = relay_now(1024, Duration::from_secs(30));
    let (relayed, removed) = tokio::join!(
        relay_log_events(&mut relay_client, &publisher, &settings),
        async {
            published.notified().await;
            let removed = tokio::time::timeout(
                Duration::from_secs(5),
                remove_published(&deleting_client, &[pending.id]),
            )
            .await;
            release.notify_one();
            removed
        }
    );
    let left = count(&client, "electoral_log_outbox", &fixture).await;
    println!(
        "removal during the relay: {removed:?}; relay {:?}; outbox events {left}",
        relayed.as_ref().map_err(|err| err.to_string())
    );
    remove(&client, &fixture).await;

    assert_eq!(removed.ok().map(|removed| removed.unwrap()), Some(0));
    assert_eq!(relayed.unwrap().relayed, 1);
    assert_eq!(left, 0);
}

fn synthetic_event() -> PendingLogEvent {
    PendingLogEvent {
        id: Uuid::new_v4(),
        input: LogEventInput {
            election_event_id: Uuid::new_v4().to_string(),
            message_type: crate::tasks::electoral_log::LogMessageType::Internal,
            user_id: None,
            username: None,
            tenant_id: Uuid::new_v4().to_string(),
            body: crate::tasks::electoral_log::LogEventBody::Plain("null".to_string()),
            admin_signer: None,
        },
    }
}

async fn publish_and_confirm(publisher: &AmqpPublisher) -> anyhow::Result<()> {
    publisher.publish(&synthetic_event()).await?.await
}

/// An event returned because its queue was deleted fails, and the next
/// publish opens a new channel that declares the queue again.
#[tokio::test]
#[ignore = "requires RabbitMQ"]
async fn a_returned_event_reopens_the_channel_and_its_queue() {
    let (_, queue_name) = synthetic_names();
    let opened = Arc::new(AtomicUsize::new(0));
    let publisher = AmqpPublisher::with_connection(
        queue_name.clone(),
        Duration::from_secs(5),
        connect_via(Arc::new(Mutex::new(amqp_url())), opened.clone()),
    );
    let direct = rabbitmq().await;

    let first = publish_and_confirm(&publisher).await;
    direct
        .create_channel()
        .await
        .unwrap()
        .queue_delete(&queue_name, Default::default())
        .await
        .unwrap();
    let returned = publish_and_confirm(&publisher).await;
    let after = publish_and_confirm(&publisher).await;
    let queued = queue_ready(&direct, &queue_name).await;
    println!(
        "first {:?}; after the queue was deleted {:?}; then {:?}; queued {queued}; channels opened {}",
        first.as_ref().map_err(|err| err.to_string()),
        returned.as_ref().map_err(|err| err.to_string()),
        after.as_ref().map_err(|err| err.to_string()),
        opened.load(Ordering::SeqCst)
    );
    direct
        .create_channel()
        .await
        .unwrap()
        .queue_delete(&queue_name, Default::default())
        .await
        .unwrap();

    assert!(first.is_ok());
    assert!(returned.is_err());
    assert!(after.is_ok());
    assert_eq!(queued, 1);
    assert_eq!(opened.load(Ordering::SeqCst), 2);
}

/// After the connection is lost, concurrent publishes wait for one new
/// channel instead of each opening its own.
#[tokio::test]
#[ignore = "requires RabbitMQ"]
async fn a_lost_connection_is_replaced_once() {
    let (_, queue_name) = synthetic_names();
    let proxy = confirm_proxy(Confirms::Forward).await;
    let url = Arc::new(Mutex::new(proxy.url.clone()));
    let opened = Arc::new(AtomicUsize::new(0));
    let publisher = Arc::new(AmqpPublisher::with_connection(
        queue_name.clone(),
        Duration::from_secs(5),
        connect_via(url.clone(), opened.clone()),
    ));

    let before = publish_and_confirm(&publisher).await;
    drop(proxy);
    *url.lock().unwrap() = amqp_url();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let publishes: Vec<_> = (0..20)
        .map(|_| {
            let publisher = publisher.clone();
            tokio::spawn(async move { publish_and_confirm(&publisher).await })
        })
        .collect();
    let mut confirmed = 0;
    for publish in publishes {
        if publish.await.unwrap().is_ok() {
            confirmed += 1;
        }
    }
    let direct = rabbitmq().await;
    let queued = queue_ready(&direct, &queue_name).await;
    println!(
        "before the loss {:?}; after: confirmed {confirmed} of 20, queued {queued}, connections opened {}",
        before.as_ref().map_err(|err| err.to_string()),
        opened.load(Ordering::SeqCst)
    );
    direct
        .create_channel()
        .await
        .unwrap()
        .queue_delete(&queue_name, Default::default())
        .await
        .unwrap();

    assert!(before.is_ok());
    assert_eq!(confirmed, 20);
    assert_eq!(opened.load(Ordering::SeqCst), 2);
}

/// An outbox that removes nothing, for deliveries of synthetic events.
struct NoRows;

#[async_trait]
impl OutboxRows for NoRows {
    async fn remove(&self, _ids: &[Uuid]) -> anyhow::Result<u64> {
        Ok(0)
    }
}

/// A delivery that stops waiting for its confirmation on its own deadline
/// replaces the channel, so the next delivery does not wait on a stuck one.
#[tokio::test]
#[ignore = "requires RabbitMQ"]
async fn a_delivery_that_gives_up_replaces_its_channel() {
    let (_, queue_name) = synthetic_names();
    let proxy = confirm_proxy(Confirms::Withhold).await;
    let opened = Arc::new(AtomicUsize::new(0));
    let settings = DeliverySettings {
        timeout: Duration::from_millis(500),
        ..DeliverySettings::default()
    };
    // As in production, the publisher's confirmation timeout is the
    // delivery's, which starts first and so is the one that gives up.
    let publisher = AmqpPublisher::with_connection(
        queue_name.clone(),
        settings.timeout,
        connect_via(Arc::new(Mutex::new(proxy.url.clone())), opened.clone()),
    );
    let stats = Arc::new(OutboxStats::default());
    let deleter = OutboxDeleter::start(NoRows, &settings, stats.clone());
    let delivery = OutboxDelivery::new(Arc::new(publisher), deleter, &settings, stats);

    delivery.dispatch(synthetic_event());
    let gave_up =
        wait_for(|| async { delivery.stats().publish_failed.load(Ordering::SeqCst) == 1 }).await;
    proxy.set(Confirms::Forward);
    delivery.dispatch(synthetic_event());
    let delivered =
        wait_for(|| async { delivery.stats().delivered.load(Ordering::SeqCst) == 1 }).await;
    let channels_opened = opened.load(Ordering::SeqCst);
    println!(
        "gave up after {gave_up:?}; next delivered after {delivered:?}; channels opened {channels_opened}"
    );
    rabbitmq()
        .await
        .create_channel()
        .await
        .unwrap()
        .queue_delete(&queue_name, Default::default())
        .await
        .unwrap();

    assert!(gave_up.is_some());
    assert!(delivered.is_some());
    assert_eq!(channels_opened, 2);
}
