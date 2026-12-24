// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::tasks::electoral_log::LogEventInput;
use anyhow::{anyhow, bail, ensure, Context, Result};
use async_trait::async_trait;
use electoral_log::client::board_client::DeliveryReceipt;
use futures::StreamExt;
use lapin::{
    message::Delivery,
    options::{
        BasicAckOptions, BasicCancelOptions, BasicConsumeOptions, BasicPublishOptions,
        BasicQosOptions, ConfirmSelectOptions, QueueDeclareOptions,
    },
    publisher_confirm::Confirmation,
    types::{AMQPValue, FieldTable},
    BasicProperties, Channel, Consumer,
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt::Display;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::time::Instant;
use tracing::{error, info, warn};

/// The AMQP default exchange routes a message to the queue named by its
/// routing key.
const DEFAULT_EXCHANGE: &str = "";
/// AMQP delivery mode that makes RabbitMQ store a message on disk.
const PERSISTENT_DELIVERY_MODE: u8 = 2;
/// Header of a dead-lettered delivery that says why it could never be written,
/// so an operator can tell, say, an entry whose signature does not verify
/// (never to be queued again) from one refused for a fixable reason.
pub const REJECTION_REASON_HEADER: &str = "x-electoral-log-rejection-reason";
/// The longest reason a dead letter carries; the error log has it whole.
const MAX_REJECTION_REASON_CHARS: usize = 4_000;
/// Most entries immudb accepts in one transaction (its `max_tx_entries`
/// default). Each audit row and each receipt is one entry.
pub const IMMUDB_MAX_TX_ENTRIES: usize = 1024;
/// Fewest entries a board transaction must allow: those of the largest
/// delivery, a communications event's two audit rows and its receipt, which
/// a transaction never splits.
pub const MIN_TX_ENTRIES: usize = 3;
/// Longest one batch may take to be prepared and written. A batch that takes
/// longer is abandoned as retained, so its deliveries are still republished
/// before their limit, and the run ends: a store that does not answer would
/// hold every later batch too.
pub const BATCH_STORE_LIMIT: Duration = Duration::from_secs(30);
/// Longest one step of a board's write may take: connecting and opening its
/// session, one immudb transaction, or closing the session. It is far above
/// the ~1.4 s that 1,000 events take. A board that does not answer a step in
/// time keeps only its own events retained, and the other boards of the batch
/// are written. A write of several transactions is not limited as a whole,
/// so a slow board that answers every step still gets its events written.
pub const BOARD_STORE_LIMIT: Duration = Duration::from_secs(10);
/// How long a board that did not answer a step within `BOARD_STORE_LIMIT` is
/// skipped, its events retained at once, before a write tries it again. Runs
/// follow each other within seconds, so a board that hangs would otherwise
/// cost each of them the board limit and leave an immudb session behind.
pub const STALLED_BOARD_COOLDOWN: Duration = Duration::from_secs(60);
// A batch with a board that does not answer still has time for the others.
const _: () = assert!(BOARD_STORE_LIMIT.as_secs() * 2 <= BATCH_STORE_LIMIT.as_secs());
/// A retained delivery handed back this many times is replaced by a fresh
/// copy instead. RabbitMQ 4 drops a quorum queue message handed back more
/// often than its `delivery-limit` (20 by default) when the queue has no
/// dead-letter exchange, and every channel close that returns a delivery
/// counts, so a board that stays unavailable for long would lose its events.
pub const REPUBLISH_AT_DELIVERY_COUNT: u64 = 10;
/// Longest run budget allowed, well below RabbitMQ's `consumer_timeout`
/// (30 minutes by default), past which the broker closes a channel that
/// holds a delivery unacknowledged.
pub const MAX_RUN_BUDGET: Duration = Duration::from_secs(600);

pub const RUN_BUDGET_ENV_VAR: &str = "WINDMILL_ELECTORAL_LOG_RUN_BUDGET_SECS";
pub const TX_MAX_ENTRIES_ENV_VAR: &str = "WINDMILL_ELECTORAL_LOG_TX_MAX_ENTRIES";

/// A variable's value, or `None` when it is unset. A value that is not valid
/// Unicode is an error rather than unset, so it never falls back to a default.
fn env_value(name: &str, value: Result<String, std::env::VarError>) -> Result<Option<String>> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(anyhow!("{name} is not valid Unicode")),
    }
}

/// Reads a positive setting, or its default when the variable is unset.
fn positive<T>(lookup: &impl Fn(&str) -> Option<String>, name: &str, default: T) -> Result<T>
where
    T: FromStr + PartialOrd + Default,
    T::Err: Display,
{
    let value = match lookup(name) {
        None => return Ok(default),
        Some(raw) => raw
            .trim()
            .parse::<T>()
            .map_err(|err| anyhow!("{name} must be a positive integer, got {raw:?}: {err}"))?,
    };
    ensure!(value > T::default(), "{name} must be a positive integer");
    Ok(value)
}

/// How the electoral log dispatcher runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatcherSettings {
    /// A run takes no new batch once this long has passed since it started.
    pub run_budget: Duration,
    /// Most entries, audit rows and receipts, one board transaction writes.
    pub tx_max_entries: usize,
}

impl Default for DispatcherSettings {
    fn default() -> Self {
        DispatcherSettings {
            run_budget: Duration::from_secs(120),
            tx_max_entries: 1000,
        }
    }
}

impl DispatcherSettings {
    pub fn from_env() -> Result<Self> {
        let run_budget = env_value(RUN_BUDGET_ENV_VAR, std::env::var(RUN_BUDGET_ENV_VAR))?;
        let tx_max_entries = env_value(
            TX_MAX_ENTRIES_ENV_VAR,
            std::env::var(TX_MAX_ENTRIES_ENV_VAR),
        )?;
        Self::from_lookup(|name| match name {
            RUN_BUDGET_ENV_VAR => run_budget.clone(),
            TX_MAX_ENTRIES_ENV_VAR => tx_max_entries.clone(),
            _ => None,
        })
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let defaults = Self::default();
        let settings = DispatcherSettings {
            run_budget: Duration::from_secs(positive(
                &lookup,
                RUN_BUDGET_ENV_VAR,
                defaults.run_budget.as_secs(),
            )?),
            tx_max_entries: positive(&lookup, TX_MAX_ENTRIES_ENV_VAR, defaults.tx_max_entries)?,
        };
        ensure!(
            settings.run_budget <= MAX_RUN_BUDGET,
            "{RUN_BUDGET_ENV_VAR} must not exceed {} seconds",
            MAX_RUN_BUDGET.as_secs()
        );
        ensure!(
            settings.tx_max_entries <= IMMUDB_MAX_TX_ENTRIES,
            "{TX_MAX_ENTRIES_ENV_VAR} must not exceed immudb's {IMMUDB_MAX_TX_ENTRIES} entries per transaction"
        );
        ensure!(
            settings.tx_max_entries >= MIN_TX_ENTRIES,
            "{TX_MAX_ENTRIES_ENV_VAR} must be at least {MIN_TX_ENTRIES}, the entries of the largest delivery"
        );
        Ok(settings)
    }
}

/// What a dispatcher run did with the deliveries it read.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DrainReport {
    pub read: usize,
    pub acked: usize,
    pub dead_lettered: usize,
    /// Deliveries that could not be written now, left in the queue.
    pub retained: usize,
    /// Of the retained, those put back as fresh copies.
    pub republished: usize,
    /// The run stopped taking batches because its budget was spent.
    pub budget_spent: bool,
}

/// What became of one queued event before it is written to its board.
pub enum LogEventPreparation<M> {
    /// The event resolved to these entries on this board.
    Ready { board: String, messages: Vec<M> },
    /// The event can never be written, for example because its election
    /// event no longer exists.
    Rejected(anyhow::Error),
    /// The event could not be prepared now, for example because a database
    /// was unavailable, and must be retried.
    Retained(anyhow::Error),
}

/// An event with the identity that makes writing it again harmless.
#[derive(Debug, Clone)]
pub struct IdentifiedLogEvent {
    pub delivery_id: String,
    pub payload_hash: String,
    pub input: LogEventInput,
}

/// The entries of one event, bound for one board under its identity.
pub struct BoardDelivery<M> {
    pub delivery_id: String,
    pub payload_hash: String,
    pub messages: Vec<M>,
}

/// What became of one event after a write attempt.
#[derive(Debug)]
pub enum EventOutcome {
    /// Its entries are on the board, now or from an earlier delivery.
    Stored,
    /// It can never be written.
    Rejected(anyhow::Error),
    /// It could not be written now and must be retried.
    Retained,
}

/// The queue the electoral log events are read from.
#[async_trait]
pub trait LogEventQueue {
    type Delivery: Send + Sync;

    fn payload(delivery: &Self::Delivery) -> &[u8];

    /// The ID the publisher gave the message, kept across redeliveries.
    fn correlation_id(delivery: &Self::Delivery) -> Option<&str>;

    /// Takes the next delivery without acknowledging it.
    async fn next(&mut self) -> Result<Option<Self::Delivery>>;

    async fn ack(&mut self, delivery: &Self::Delivery) -> Result<()>;

    /// Stores a copy of a delivery that can never be written, with the reason.
    async fn dead_letter(&mut self, delivery: &Self::Delivery, reason: &str) -> Result<()>;

    /// How many times RabbitMQ has handed the message back before this
    /// delivery, if the queue counts it.
    fn delivery_count(delivery: &Self::Delivery) -> Option<u64>;

    /// Puts a fresh copy of a delivery, with the same body and properties,
    /// back in its queue, once RabbitMQ has stored it.
    async fn republish(&mut self, delivery: &Self::Delivery) -> Result<()>;

    /// How many messages are ready in the queue now.
    async fn ready_count(&mut self) -> Result<u32>;
}

/// Where the electoral log events are written.
#[async_trait]
pub trait LogEventStore {
    type Message: Send;

    /// Returns one preparation per event, in order. An error means none of
    /// the events could be judged now and all must be retried later.
    async fn prepare(
        &mut self,
        events: &[LogEventInput],
    ) -> Result<Vec<LogEventPreparation<Self::Message>>>;

    /// Writes the deliveries of one board with their receipts and returns,
    /// once they are committed, one receipt per delivery in order. Receipts
    /// are kept by each board: they make a message delivered again harmless,
    /// and a redelivered message always resolves to the board it was first
    /// written to. They do not bind a correlation ID across boards.
    async fn persist(
        &mut self,
        board: &str,
        deliveries: Vec<BoardDelivery<Self::Message>>,
    ) -> Result<Vec<DeliveryReceipt>>;
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Gives each event of a message a stable identity. Events of a batch queued
/// by an earlier version are numbered within it, in a namespace of their own,
/// and their payload hash covers the whole batch, so a batch delivered again
/// with other contents or another number of events is not taken as stored.
pub fn identify_log_events(
    correlation_id: &str,
    legacy_batch: bool,
    events: Vec<LogEventInput>,
) -> Result<Vec<IdentifiedLogEvent>> {
    ensure!(
        !correlation_id.is_empty(),
        "electoral log delivery has no stable correlation ID"
    );
    let batch_hash = if legacy_batch {
        Some(sha256_hex(&serde_json::to_vec(&events)?))
    } else {
        None
    };
    events
        .into_iter()
        .enumerate()
        .map(|(index, input)| {
            let identity = match batch_hash {
                Some(_) => format!("batch:{correlation_id}:{index}"),
                None => format!("event:{correlation_id}"),
            };
            let input_hash = sha256_hex(&serde_json::to_vec(&input)?);
            let payload_hash = match &batch_hash {
                Some(batch_hash) => sha256_hex(format!("{batch_hash}:{input_hash}").as_bytes()),
                None => input_hash,
            };
            Ok(IdentifiedLogEvent {
                delivery_id: sha256_hex(identity.as_bytes()),
                payload_hash,
                input,
            })
        })
        .collect()
}

/// Reads the events of an `enqueue_electoral_log_event` message, or of a
/// `process_electoral_log_events_batch` message queued by an earlier version.
pub fn decode_log_events(
    payload: &[u8],
    correlation_id: Option<&str>,
) -> Result<Vec<IdentifiedLogEvent>> {
    let message: serde_json::Value =
        serde_json::from_slice(payload).context("Error parsing Celery message as JSON")?;
    let arguments = message
        .as_array()
        .and_then(|arguments| arguments.get(1))
        .ok_or_else(|| anyhow!("Invalid message format: expected a Celery arguments array"))?;
    let (legacy_batch, events) = if let Some(input) = arguments.get("input") {
        let input: LogEventInput = serde_json::from_value(input.clone())
            .context("Error deserializing LogEventInput from input field")?;
        (false, vec![input])
    } else if let Some(events) = arguments.get("events") {
        let events: Vec<LogEventInput> = serde_json::from_value(events.clone())
            .context("Error deserializing LogEventInput list from events field")?;
        (true, events)
    } else {
        return Err(anyhow!(
            "Invalid message format: expected an 'input' or 'events' field"
        ));
    };
    let correlation_id = correlation_id
        .ok_or_else(|| anyhow!("electoral log delivery has no stable correlation ID"))?;
    identify_log_events(correlation_id, legacy_batch, events)
}

/// Writes the events to their boards and returns one outcome per event, in
/// order. A board whose write fails leaves all of its events retained.
pub async fn store_log_events<S>(
    store: &mut S,
    events: Vec<IdentifiedLogEvent>,
) -> Result<Vec<EventOutcome>>
where
    S: LogEventStore + Send,
{
    Ok(store_log_events_until(store, events, None).await?.outcomes)
}

/// The outcome of each event of a batch, in order, and whether the batch
/// reached its deadline before all of its boards were written.
pub struct StoredBatch {
    pub outcomes: Vec<EventOutcome>,
    pub deadline_reached: bool,
}

/// Runs `step` until `deadline`, if there is one: `None` once it is reached.
async fn until_deadline<F>(deadline: Option<Instant>, step: F) -> Option<F::Output>
where
    F: std::future::Future,
{
    match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline, step).await.ok(),
        None => Some(step.await),
    }
}

/// Writes the events to their boards like `store_log_events`, by `deadline`.
/// A batch that reaches it keeps the events of the boards already written,
/// and the events of the board being written and of the boards after it are
/// retained. On reaching it the write is dropped with its connections; a
/// write that still commits is found by its receipts when it is read again.
pub async fn store_log_events_until<S>(
    store: &mut S,
    events: Vec<IdentifiedLogEvent>,
    deadline: Option<Instant>,
) -> Result<StoredBatch>
where
    S: LogEventStore + Send,
{
    let inputs: Vec<LogEventInput> = events.iter().map(|event| event.input.clone()).collect();
    let Some(prepared) = until_deadline(deadline, store.prepare(&inputs)).await else {
        return Ok(StoredBatch {
            outcomes: events.iter().map(|_| EventOutcome::Retained).collect(),
            deadline_reached: true,
        });
    };
    let preparations = match prepared {
        Ok(preparations) => {
            ensure!(
                preparations.len() == events.len(),
                "Expected {} electoral log preparations, got {}",
                events.len(),
                preparations.len()
            );
            preparations
        }
        Err(err) => {
            error!(error = ?err, "Error preparing electoral log events");
            return Ok(StoredBatch {
                outcomes: events.iter().map(|_| EventOutcome::Retained).collect(),
                deadline_reached: false,
            });
        }
    };

    let mut outcomes: Vec<Option<EventOutcome>> = Vec::with_capacity(events.len());
    let mut by_board: HashMap<String, (Vec<usize>, Vec<BoardDelivery<S::Message>>)> =
        HashMap::new();
    // Copies of one message read in the same batch share its write, so a
    // board transaction never holds one receipt twice. Like receipts, copies
    // are matched within a board.
    let mut first_copies: HashMap<(String, String), (usize, String)> = HashMap::new();
    let mut copies: Vec<(usize, usize)> = Vec::new();
    for (index, (event, preparation)) in events.into_iter().zip(preparations).enumerate() {
        match preparation {
            LogEventPreparation::Ready { board, messages } => {
                let key = (board.clone(), event.delivery_id.clone());
                if let Some((first, payload_hash)) = first_copies.get(&key) {
                    outcomes.push(Some(if *payload_hash == event.payload_hash {
                        copies.push((index, *first));
                        EventOutcome::Retained
                    } else {
                        EventOutcome::Rejected(anyhow!(
                            "Electoral log delivery {} was read twice with different inputs",
                            event.delivery_id
                        ))
                    }));
                    continue;
                }
                first_copies.insert(key, (index, event.payload_hash.clone()));
                let (indexes, deliveries) = by_board.entry(board).or_default();
                indexes.push(index);
                deliveries.push(BoardDelivery {
                    delivery_id: event.delivery_id,
                    payload_hash: event.payload_hash,
                    messages,
                });
                outcomes.push(None);
            }
            LogEventPreparation::Rejected(err) => outcomes.push(Some(EventOutcome::Rejected(err))),
            LogEventPreparation::Retained(err) => {
                error!(error = ?err, "Error preparing an electoral log event");
                outcomes.push(Some(EventOutcome::Retained));
            }
        }
    }

    let mut deadline_reached = false;
    for (board, (indexes, deliveries)) in by_board {
        let delivery_ids: Vec<String> = deliveries
            .iter()
            .map(|delivery| delivery.delivery_id.clone())
            .collect();
        let persisted = if deadline_reached {
            None
        } else {
            until_deadline(deadline, store.persist(&board, deliveries)).await
        };
        let Some(persisted) = persisted else {
            deadline_reached = true;
            for index in indexes {
                outcomes[index] = Some(EventOutcome::Retained);
            }
            continue;
        };
        let receipts = match persisted {
            Ok(receipts) if receipts.len() == indexes.len() => receipts,
            Ok(receipts) => {
                error!(
                    %board,
                    "Expected {} electoral log receipts, got {}",
                    indexes.len(),
                    receipts.len()
                );
                vec![]
            }
            Err(err) => {
                error!(%board, error = ?err, "Error writing electoral log entries");
                vec![]
            }
        };
        if receipts.is_empty() {
            for index in indexes {
                outcomes[index] = Some(EventOutcome::Retained);
            }
            continue;
        }
        for ((index, receipt), delivery_id) in indexes.into_iter().zip(receipts).zip(delivery_ids) {
            outcomes[index] = Some(match receipt {
                DeliveryReceipt::Stored | DeliveryReceipt::AlreadyStored => EventOutcome::Stored,
                DeliveryReceipt::Conflicting => EventOutcome::Rejected(anyhow!(
                    "Electoral log delivery {delivery_id} was already stored with a different input"
                )),
            });
        }
    }

    for (copy, first) in copies {
        outcomes[copy] = Some(match &outcomes[first] {
            Some(EventOutcome::Stored) => EventOutcome::Stored,
            Some(EventOutcome::Rejected(err)) => EventOutcome::Rejected(anyhow!("{err:#}")),
            _ => EventOutcome::Retained,
        });
    }

    let outcomes = outcomes
        .into_iter()
        .map(|outcome| outcome.ok_or_else(|| anyhow!("Electoral log event has no outcome")))
        .collect::<Result<_>>()?;
    Ok(StoredBatch {
        outcomes,
        deadline_reached,
    })
}

/// A step of a board's write did not answer within `BOARD_STORE_LIMIT`.
#[derive(Debug, thiserror::Error)]
#[error("Board {board} did not answer within {BOARD_STORE_LIMIT:?}")]
pub struct BoardDidNotAnswer {
    pub board: String,
}

/// Whether `err` comes from a step of a board's write that did not answer.
pub fn did_not_answer(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| cause.is::<BoardDidNotAnswer>())
}

/// Runs one step of a write to `board` within `BOARD_STORE_LIMIT`. On timeout
/// the step is dropped with its connections; a transaction that still
/// commits is found by its receipts when its deliveries are read again.
pub async fn board_step<T, F>(board: &str, step: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    match tokio::time::timeout(BOARD_STORE_LIMIT, step).await {
        Ok(result) => result,
        Err(_) => Err(BoardDidNotAnswer {
            board: board.to_string(),
        }
        .into()),
    }
}

/// Boards that did not answer a step within `BOARD_STORE_LIMIT`, with when a
/// write may try each of them again. Runs share it, so a board that hangs is
/// not tried by every run.
#[derive(Debug, Default)]
pub struct StalledBoards(Mutex<HashMap<String, Instant>>);

impl StalledBoards {
    /// Until when `board` is skipped, if it is.
    fn skipped_until(&self, board: &str) -> Option<Instant> {
        let now = Instant::now();
        let mut stalled = self.lock();
        stalled.retain(|_, until| *until > now);
        stalled.get(board).copied()
    }

    fn skip(&self, board: &str, until: Instant) {
        self.lock().insert(board.to_string(), until);
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Instant>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A store that skips, for `STALLED_BOARD_COOLDOWN`, a board whose write
/// failed with `BoardDidNotAnswer`: its events are retained at once instead
/// of waiting for the board again.
pub struct SkipStalledBoards<'a, S> {
    pub store: S,
    stalled: &'a StalledBoards,
}

impl<'a, S> SkipStalledBoards<'a, S> {
    pub fn new(store: S, stalled: &'a StalledBoards) -> Self {
        SkipStalledBoards { store, stalled }
    }
}

#[async_trait]
impl<S> LogEventStore for SkipStalledBoards<'_, S>
where
    S: LogEventStore + Send,
{
    type Message = S::Message;

    async fn prepare(
        &mut self,
        events: &[LogEventInput],
    ) -> Result<Vec<LogEventPreparation<Self::Message>>> {
        self.store.prepare(events).await
    }

    async fn persist(
        &mut self,
        board: &str,
        deliveries: Vec<BoardDelivery<Self::Message>>,
    ) -> Result<Vec<DeliveryReceipt>> {
        if let Some(until) = self.stalled.skipped_until(board) {
            bail!(
                "Board {board} did not answer within {BOARD_STORE_LIMIT:?}; skipped for another {:?}",
                until.saturating_duration_since(Instant::now())
            );
        }
        let receipts = self.store.persist(board, deliveries).await;
        if let Err(err) = &receipts {
            if did_not_answer(err) {
                self.stalled
                    .skip(board, Instant::now() + STALLED_BOARD_COOLDOWN);
                warn!(%board, "Skipping board for {STALLED_BOARD_COOLDOWN:?}: {err:#}");
            }
        }
        receipts
    }
}

/// A batch's events were not prepared and written within the store limit.
/// The run stopped: the deliveries of the batch not written by then go back
/// to the queue, and the queues the run had not read yet are left to the
/// next run.
#[derive(Debug, thiserror::Error)]
#[error("Electoral log events were not written within {0:?}")]
pub struct BatchStoreStalled(pub Duration);

/// Drains the queue with no time budget; see `drain_log_event_queue_until`.
pub async fn drain_log_event_queue<Q, S>(
    queue: &mut Q,
    store: &mut S,
    batch_size: usize,
) -> Result<()>
where
    Q: LogEventQueue + Send,
    S: LogEventStore + Send,
{
    drain_log_event_queue_until(queue, store, batch_size, None, BATCH_STORE_LIMIT)
        .await
        .map(|_| ())
}

/// Writes the events queued when the run starts, in batches. A delivery is
/// acknowledged only once all of its events are committed or a copy of it is
/// in the dead-letter queue. A delivery with an event that must be retried is
/// left unacknowledged while the run goes on to the deliveries behind it, and
/// RabbitMQ returns it to the queue when the channel closes; receipts make
/// writing its other events again harmless. The run examines at most as many
/// deliveries as were ready when it started, so new arrivals cannot prolong it,
/// takes no new batch after `deadline`, so a delivery is never held for
/// much longer than the run's budget, and fails if it left any delivery
/// unacknowledged. A batch not written within `store_limit` ends the run with
/// `BatchStoreStalled`: the deliveries of the boards written by then are
/// acknowledged, and the others retained.
pub async fn drain_log_event_queue_until<Q, S>(
    queue: &mut Q,
    store: &mut S,
    batch_size: usize,
    deadline: Option<Instant>,
    store_limit: Duration,
) -> Result<DrainReport>
where
    Q: LogEventQueue + Send,
    S: LogEventStore + Send,
{
    let started = Instant::now();
    let mut report = DrainReport::default();
    let mut stalled = false;
    let mut remaining = queue.ready_count().await?;
    while remaining > 0 && !stalled {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            report.budget_spent = true;
            break;
        }
        let mut deliveries = Vec::with_capacity(batch_size);
        while deliveries.len() < batch_size && remaining > 0 {
            match queue.next().await? {
                Some(delivery) => {
                    remaining -= 1;
                    deliveries.push(delivery);
                }
                None => remaining = 0,
            }
        }
        if deliveries.is_empty() {
            break;
        }
        report.read += deliveries.len();

        let mut decoded = Vec::with_capacity(deliveries.len());
        let mut events = Vec::new();
        let mut owners = Vec::new();
        for delivery in deliveries {
            match decode_log_events(Q::payload(&delivery), Q::correlation_id(&delivery)) {
                Ok(delivery_events) => {
                    owners.extend(std::iter::repeat(decoded.len()).take(delivery_events.len()));
                    events.extend(delivery_events);
                    decoded.push(delivery);
                }
                Err(err) => {
                    dead_letter(queue, &delivery, err).await?;
                    report.dead_lettered += 1;
                }
            }
        }

        let event_count = events.len();
        let batch =
            store_log_events_until(store, events, Some(Instant::now() + store_limit)).await?;
        if batch.deadline_reached {
            error!(
                events = event_count,
                "Electoral log events not written within {store_limit:?}; ending the run"
            );
            stalled = true;
        }
        let outcomes = batch.outcomes;
        let mut retained = vec![false; decoded.len()];
        let mut rejections: Vec<Vec<anyhow::Error>> = decoded.iter().map(|_| Vec::new()).collect();
        for (owner, outcome) in owners.into_iter().zip(outcomes) {
            match outcome {
                EventOutcome::Stored => {}
                EventOutcome::Retained => retained[owner] = true,
                EventOutcome::Rejected(err) => rejections[owner].push(err),
            }
        }

        for ((delivery, retained), rejections) in decoded.iter().zip(retained).zip(rejections) {
            if retained {
                report.retained += 1;
                if Q::delivery_count(delivery)
                    .is_some_and(|count| count >= REPUBLISH_AT_DELIVERY_COUNT)
                {
                    queue.republish(delivery).await?;
                    queue.ack(delivery).await?;
                    report.republished += 1;
                }
            } else if rejections.is_empty() {
                queue.ack(delivery).await?;
                report.acked += 1;
            } else {
                let reasons = rejections
                    .iter()
                    .map(|err| format!("{err:#}"))
                    .collect::<Vec<_>>()
                    .join("; ");
                dead_letter(queue, delivery, anyhow!(reasons)).await?;
                report.dead_lettered += 1;
            }
        }
    }
    if report.read > 0 {
        let elapsed = started.elapsed();
        info!(
            read = report.read,
            acked = report.acked,
            dead_lettered = report.dead_lettered,
            retained = report.retained,
            republished = report.republished,
            budget_spent = report.budget_spent,
            elapsed_ms = elapsed.as_millis() as u64,
            deliveries_per_sec = (report.acked as f64 / elapsed.as_secs_f64().max(0.001)) as u64,
            "Electoral log dispatcher run"
        );
    }
    if stalled {
        return Err(
            anyhow::Error::new(BatchStoreStalled(store_limit)).context(format!(
                "{} electoral log deliveries were left in the queue",
                report.retained
            )),
        );
    }
    ensure!(
        report.retained == 0,
        "{} electoral log deliveries were left in the queue",
        report.retained
    );
    Ok(report)
}

async fn dead_letter<Q>(queue: &mut Q, delivery: &Q::Delivery, reason: anyhow::Error) -> Result<()>
where
    Q: LogEventQueue + Send,
{
    error!(error = ?reason, "Moving electoral log event to the dead-letter queue");
    queue.dead_letter(delivery, &format!("{reason:#}")).await?;
    queue.ack(delivery).await
}

/// The properties of a delivery with `reason` added to its headers, which are
/// otherwise kept (Celery's task headers among them).
fn with_rejection_reason(properties: BasicProperties, reason: &str) -> BasicProperties {
    let mut headers = properties.headers().clone().unwrap_or_default();
    headers.insert(
        REJECTION_REASON_HEADER.into(),
        AMQPValue::LongString(
            reason
                .chars()
                .take(MAX_REJECTION_REASON_CHARS)
                .collect::<String>()
                .into(),
        ),
    );
    properties.with_headers(headers)
}

/// Whether RabbitMQ stored a published message. Only the reply of a returned
/// message is reported: the message holds the event.
fn stored_or_reason(confirmation: Confirmation, queue: &str) -> Result<()> {
    match confirmation {
        Confirmation::Ack(None) => Ok(()),
        Confirmation::Ack(Some(returned)) | Confirmation::Nack(Some(returned)) => Err(anyhow!(
            "RabbitMQ returned the message for {queue}: {} {}",
            returned.reply_code,
            returned.reply_text.as_str()
        )),
        Confirmation::Nack(None) => Err(anyhow!("RabbitMQ rejected the message for {queue}")),
        Confirmation::NotRequested => {
            Err(anyhow!("The channel to {queue} does not confirm publishes"))
        }
    }
}

/// Header in which a quorum queue says how many times a message was handed
/// back before.
const DELIVERY_COUNT_HEADER: &str = "x-delivery-count";
/// Most deliveries RabbitMQ sends a dispatcher's channel ahead of its
/// acknowledgements, and the default batch size.
pub const DEFAULT_PREFETCH: u16 = 1000;
/// How long the queue waits for a delivery before taking the queue as empty.
const CONSUME_IDLE_TIMEOUT: Duration = Duration::from_secs(1);

/// Reads electoral log events from RabbitMQ and keeps a copy of the ones that
/// can never be written in a separate durable queue.
///
/// It consumes with a prefetch window rather than polling with `basic.get`:
/// on a quorum queue each `basic.get` is a consensus round, which made reading
/// the slowest part of a dispatcher run. Deliveries RabbitMQ sent ahead and
/// that the run did not take go back to the queue when the channel closes.
///
/// Retained deliveries stay unacknowledged until the channel closes and so
/// keep their place in the window. Once they fill it, the queue subscribes
/// again, with a window of its own, to read the events behind them.
pub struct AmqpLogEventQueue {
    channel: Channel,
    queue_name: String,
    dead_letter_queue_name: String,
    prefetch: u16,
    consumer: Option<Consumer>,
    /// Delivery tags the current consumer handed out and that are not yet
    /// acknowledged.
    unsettled: HashSet<u64>,
}

impl AmqpLogEventQueue {
    pub async fn new(
        channel: Channel,
        queue_name: String,
        dead_letter_queue_name: String,
    ) -> Result<Self> {
        for name in [&queue_name, &dead_letter_queue_name] {
            channel
                .queue_declare(
                    name,
                    QueueDeclareOptions {
                        durable: true,
                        ..Default::default()
                    },
                    FieldTable::default(),
                )
                .await
                .with_context(|| format!("Error declaring queue {name}"))?;
        }
        channel
            .confirm_select(ConfirmSelectOptions::default())
            .await
            .context("Error enabling publisher confirms")?;
        Ok(Self {
            channel,
            queue_name,
            dead_letter_queue_name,
            prefetch: DEFAULT_PREFETCH,
            consumer: None,
            unsettled: HashSet::new(),
        })
    }

    /// Sets the prefetch window, which should match the batch size.
    pub fn with_prefetch(mut self, prefetch: u16) -> Self {
        self.prefetch = prefetch.max(1);
        self
    }

    async fn consumer(&mut self) -> Result<&mut Consumer> {
        if self.unsettled.len() >= usize::from(self.prefetch) {
            if let Some(full) = self.consumer.take() {
                self.channel
                    .basic_cancel(full.tag().as_str(), BasicCancelOptions::default())
                    .await
                    .context("Error cancelling a full electoral log consumer")?;
            }
            self.unsettled.clear();
        }
        if self.consumer.is_none() {
            self.channel
                .basic_qos(self.prefetch, BasicQosOptions { global: false })
                .await
                .context("Error setting the electoral log prefetch")?;
            let consumer = self
                .channel
                .basic_consume(
                    &self.queue_name,
                    "",
                    BasicConsumeOptions::default(),
                    FieldTable::default(),
                )
                .await
                .with_context(|| format!("Error consuming from {}", self.queue_name))?;
            self.consumer = Some(consumer);
        }
        self.consumer
            .as_mut()
            .ok_or_else(|| anyhow!("Electoral log consumer not started"))
    }
}

#[async_trait]
impl LogEventQueue for AmqpLogEventQueue {
    type Delivery = Delivery;

    fn payload(delivery: &Delivery) -> &[u8] {
        &delivery.data
    }

    fn correlation_id(delivery: &Delivery) -> Option<&str> {
        delivery
            .properties
            .correlation_id()
            .as_ref()
            .map(|id| id.as_str())
    }

    async fn next(&mut self) -> Result<Option<Delivery>> {
        let consumer = self.consumer().await?;
        match tokio::time::timeout(CONSUME_IDLE_TIMEOUT, consumer.next()).await {
            Ok(Some(delivery)) => {
                let delivery = delivery.context("Error reading from the electoral log queue")?;
                self.unsettled.insert(delivery.delivery_tag);
                Ok(Some(delivery))
            }
            // Only an idle wait means the queue is empty. A consumer whose
            // stream ended was cancelled by the broker, or lost its channel,
            // with deliveries possibly still ready.
            Ok(None) => Err(anyhow!(
                "The consumer of {} was cancelled before the queue was drained",
                self.queue_name
            )),
            Err(_) => Ok(None),
        }
    }

    async fn ack(&mut self, delivery: &Delivery) -> Result<()> {
        self.channel
            .basic_ack(delivery.delivery_tag, BasicAckOptions::default())
            .await
            .context("Error acknowledging message")?;
        self.unsettled.remove(&delivery.delivery_tag);
        Ok(())
    }

    async fn dead_letter(&mut self, delivery: &Delivery, reason: &str) -> Result<()> {
        let confirmation = self
            .channel
            .basic_publish(
                DEFAULT_EXCHANGE,
                &self.dead_letter_queue_name,
                BasicPublishOptions {
                    mandatory: true,
                    ..Default::default()
                },
                &delivery.data,
                with_rejection_reason(delivery.properties.clone(), reason)
                    .with_delivery_mode(PERSISTENT_DELIVERY_MODE),
            )
            .await
            .context("Error publishing to the electoral log dead-letter queue")?
            .await
            .context("Error confirming the electoral log dead-letter publish")?;
        stored_or_reason(confirmation, &self.dead_letter_queue_name)
    }

    fn delivery_count(delivery: &Delivery) -> Option<u64> {
        let count = delivery
            .properties
            .headers()
            .as_ref()?
            .inner()
            .get(DELIVERY_COUNT_HEADER)?
            .clone();
        match count {
            AMQPValue::LongLongInt(count) => u64::try_from(count).ok(),
            AMQPValue::LongInt(count) => u64::try_from(count).ok(),
            AMQPValue::LongUInt(count) => Some(u64::from(count)),
            AMQPValue::ShortInt(count) => u64::try_from(count).ok(),
            AMQPValue::ShortUInt(count) => Some(u64::from(count)),
            _ => None,
        }
    }

    async fn republish(&mut self, delivery: &Delivery) -> Result<()> {
        let mut properties = delivery.properties.clone();
        if let Some(headers) = properties.headers().clone() {
            let mut kept = FieldTable::default();
            for (name, value) in headers.inner() {
                if name.as_str() != DELIVERY_COUNT_HEADER {
                    kept.insert(name.clone(), value.clone());
                }
            }
            properties = properties.with_headers(kept);
        }
        let confirmation = self
            .channel
            .basic_publish(
                DEFAULT_EXCHANGE,
                &self.queue_name,
                BasicPublishOptions {
                    mandatory: true,
                    ..Default::default()
                },
                &delivery.data,
                properties.with_delivery_mode(PERSISTENT_DELIVERY_MODE),
            )
            .await
            .context("Error republishing an electoral log event")?
            .await
            .context("Error confirming an electoral log event republish")?;
        stored_or_reason(confirmation, &self.queue_name)
    }

    async fn ready_count(&mut self) -> Result<u32> {
        Ok(self
            .channel
            .queue_declare(
                &self.queue_name,
                QueueDeclareOptions {
                    passive: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .with_context(|| format!("Error reading the depth of {}", self.queue_name))?
            .message_count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::celery_app::Queue;
    use crate::tasks::electoral_log::{LogEventBody, LogMessageType};
    use std::collections::{HashSet, VecDeque};

    const GONE_ELECTION_EVENT: &str = "gone";

    /// Tag, correlation ID, payload and times handed back before.
    type FakeDelivery = (u64, Option<String>, Vec<u8>, u64);

    #[derive(Default)]
    struct FakeQueue {
        ready: VecDeque<FakeDelivery>,
        unacked: Vec<FakeDelivery>,
        acked: Vec<u64>,
        dead_lettered: Vec<Vec<u8>>,
        dead_letter_reasons: Vec<String>,
        fail_acks: bool,
        republished: Vec<u64>,
        /// Published while a run reads the queue, one per read.
        arrivals: VecDeque<FakeDelivery>,
    }

    impl FakeQueue {
        fn with(payloads: Vec<Vec<u8>>) -> Self {
            Self {
                ready: payloads
                    .into_iter()
                    .enumerate()
                    .map(|(index, payload)| {
                        let tag = index as u64 + 1;
                        (tag, Some(format!("task-{tag}")), payload, 0)
                    })
                    .collect(),
                ..Default::default()
            }
        }

        /// What RabbitMQ does when the channel closes: unacknowledged
        /// deliveries go back to the queue with their properties.
        fn requeue_unacked(&mut self) {
            for mut delivery in self.unacked.drain(..).rev() {
                delivery.3 += 1;
                self.ready.push_front(delivery);
            }
        }

        fn unacked_tags(&self) -> Vec<u64> {
            self.unacked.iter().map(|delivery| delivery.0).collect()
        }
    }

    #[async_trait]
    impl LogEventQueue for FakeQueue {
        type Delivery = FakeDelivery;

        fn payload(delivery: &FakeDelivery) -> &[u8] {
            &delivery.2
        }

        fn correlation_id(delivery: &FakeDelivery) -> Option<&str> {
            delivery.1.as_deref()
        }

        async fn next(&mut self) -> Result<Option<FakeDelivery>> {
            if let Some(arrival) = self.arrivals.pop_front() {
                self.ready.push_back(arrival);
            }
            let delivery = self.ready.pop_front();
            if let Some(delivery) = &delivery {
                self.unacked.push(delivery.clone());
            }
            Ok(delivery)
        }

        async fn ack(&mut self, delivery: &FakeDelivery) -> Result<()> {
            ensure!(!self.fail_acks, "channel closed");
            self.unacked.retain(|unacked| unacked.0 != delivery.0);
            self.acked.push(delivery.0);
            Ok(())
        }

        async fn dead_letter(&mut self, delivery: &FakeDelivery, reason: &str) -> Result<()> {
            self.dead_lettered.push(delivery.2.clone());
            self.dead_letter_reasons.push(reason.to_string());
            Ok(())
        }

        fn delivery_count(delivery: &FakeDelivery) -> Option<u64> {
            Some(delivery.3)
        }

        async fn republish(&mut self, delivery: &FakeDelivery) -> Result<()> {
            self.republished.push(delivery.0);
            self.ready
                .push_back((delivery.0, delivery.1.clone(), delivery.2.clone(), 0));
            Ok(())
        }

        async fn ready_count(&mut self) -> Result<u32> {
            Ok(self.ready.len() as u32)
        }
    }

    /// Commits a board's deliveries with receipts, as a board transaction does.
    #[derive(Default)]
    struct FakeStore {
        unavailable: bool,
        unavailable_boards: HashSet<String>,
        /// Election events whose details cannot be read for now.
        unreadable_events: HashSet<String>,
        prepared: usize,
        receipts: HashMap<(String, String), String>,
        persisted: Vec<String>,
        /// How long preparing a batch takes.
        prepare_delay: Duration,
        /// How much longer preparing a batch takes for each of its events.
        prepare_delay_per_event: Duration,
        /// Writes never answer, as with an immudb that accepts connections
        /// but is frozen.
        stalled: bool,
        /// Boards whose writes never answer.
        stalled_boards: HashSet<String>,
        /// Steps each write to a board takes before it writes, such as
        /// opening its session or committing an earlier transaction.
        slow_steps: HashMap<String, Vec<Duration>>,
        /// The board of each write tried.
        attempts: Vec<String>,
    }

    fn board_of(election_event_id: &str) -> String {
        format!("board-{election_event_id}")
    }

    #[async_trait]
    impl LogEventStore for FakeStore {
        type Message = String;

        async fn prepare(
            &mut self,
            events: &[LogEventInput],
        ) -> Result<Vec<LogEventPreparation<String>>> {
            let per_event = self.prepare_delay_per_event * u32::try_from(events.len())?;
            tokio::time::sleep(self.prepare_delay + per_event).await;
            self.prepared += events.len();
            ensure!(!self.unavailable, "database unavailable");
            Ok(events
                .iter()
                .map(|event| {
                    if event.election_event_id == GONE_ELECTION_EVENT {
                        LogEventPreparation::Rejected(anyhow!("election event not found"))
                    } else if self.unreadable_events.contains(&event.election_event_id) {
                        LogEventPreparation::Retained(anyhow!("user area unavailable"))
                    } else {
                        LogEventPreparation::Ready {
                            board: board_of(&event.election_event_id),
                            messages: vec![event.body.as_raw()],
                        }
                    }
                })
                .collect())
        }

        async fn persist(
            &mut self,
            board: &str,
            deliveries: Vec<BoardDelivery<String>>,
        ) -> Result<Vec<DeliveryReceipt>> {
            self.attempts.push(board.to_string());
            for step in self.slow_steps.get(board).cloned().unwrap_or_default() {
                board_step(board, async {
                    tokio::time::sleep(step).await;
                    Ok(())
                })
                .await?;
            }
            if self.stalled {
                futures::future::pending::<()>().await;
            }
            if self.stalled_boards.contains(board) {
                board_step(board, futures::future::pending::<Result<()>>()).await?;
            }
            ensure!(
                !self.unavailable_boards.contains(board),
                "board {board} unavailable"
            );
            Ok(deliveries
                .into_iter()
                .map(|delivery| {
                    let key = (board.to_string(), delivery.delivery_id.clone());
                    match self.receipts.get(&key) {
                        Some(hash) if *hash == delivery.payload_hash => {
                            DeliveryReceipt::AlreadyStored
                        }
                        Some(_) => DeliveryReceipt::Conflicting,
                        None => {
                            self.receipts.insert(key, delivery.payload_hash);
                            self.persisted.extend(delivery.messages);
                            DeliveryReceipt::Stored
                        }
                    }
                })
                .collect())
        }
    }

    fn input(election_event_id: &str, body: &str) -> LogEventInput {
        LogEventInput {
            election_event_id: election_event_id.to_string(),
            message_type: LogMessageType::KeycloakEvent("LOGIN".to_string()),
            user_id: None,
            username: None,
            tenant_id: "tenant".to_string(),
            body: LogEventBody::Plain(body.to_string()),
        }
    }

    fn event(election_event_id: &str, body: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!([
            [],
            { "input": input(election_event_id, body) },
            {}
        ]))
        .expect("serializable test event")
    }

    fn legacy_batch(events: &[(&str, &str)]) -> Vec<u8> {
        let events: Vec<LogEventInput> = events
            .iter()
            .map(|(election_event_id, body)| input(election_event_id, body))
            .collect();
        serde_json::to_vec(&serde_json::json!([[], { "events": events }, {}]))
            .expect("serializable test batch")
    }

    #[tokio::test]
    async fn undecodable_deliveries_are_dead_lettered_and_rest_persisted() {
        let mut queue = FakeQueue::with(vec![
            event("ee1", "a"),
            b"not json".to_vec(),
            b"[[], {}]".to_vec(),
            event("ee1", "b"),
        ]);
        let mut store = FakeStore::default();

        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");

        assert_eq!(store.persisted, vec!["a", "b"]);
        assert_eq!(
            queue.dead_lettered,
            vec![b"not json".to_vec(), b"[[], {}]".to_vec()]
        );
        assert!(queue.ready.is_empty());
        assert!(queue.unacked.is_empty());
        assert_eq!(queue.acked.len(), 4);
    }

    #[tokio::test]
    async fn rejected_event_is_dead_lettered_and_rest_persisted() {
        let rejected = event(GONE_ELECTION_EVENT, "b");
        let mut queue =
            FakeQueue::with(vec![event("ee1", "a"), rejected.clone(), event("ee2", "c")]);
        let mut store = FakeStore::default();

        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");

        store.persisted.sort();
        assert_eq!(store.persisted, vec!["a", "c"]);
        assert_eq!(queue.dead_lettered, vec![rejected]);
        assert_eq!(queue.dead_letter_reasons, vec!["election event not found"]);
        assert!(queue.unacked.is_empty());
        assert_eq!(queue.acked.len(), 3);
    }

    #[test]
    fn a_dead_letter_keeps_the_delivery_headers_and_adds_the_reason() {
        use lapin::types::ShortString;
        let mut headers = FieldTable::default();
        headers.insert("task".into(), AMQPValue::LongString("task-name".into()));
        let properties = BasicProperties::default().with_headers(headers);

        let headers = with_rejection_reason(properties, &"x".repeat(5_000))
            .headers()
            .clone()
            .expect("headers");

        assert_eq!(
            headers.inner().get(&ShortString::from("task")),
            Some(&AMQPValue::LongString("task-name".into()))
        );
        assert_eq!(
            headers
                .inner()
                .get(&ShortString::from(REJECTION_REASON_HEADER)),
            Some(&AMQPValue::LongString(
                "x".repeat(MAX_REJECTION_REASON_CHARS).into()
            ))
        );
    }

    #[tokio::test]
    async fn unavailable_store_leaves_batch_unacknowledged() {
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee2", "b")]);
        let mut store = FakeStore {
            unavailable: true,
            ..Default::default()
        };

        assert!(drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .is_err());

        assert!(store.persisted.is_empty());
        assert!(queue.acked.is_empty());
        assert!(queue.dead_lettered.is_empty());
        assert_eq!(queue.unacked_tags(), vec![1, 2]);
    }

    #[tokio::test]
    async fn failed_board_write_leaves_only_its_events_unacknowledged() {
        let mut queue = FakeQueue::with(vec![
            event("ee1", "a"),
            event("ee2", "b"),
            event("ee1", "c"),
        ]);
        let mut store = FakeStore {
            unavailable_boards: HashSet::from([board_of("ee1")]),
            ..Default::default()
        };

        assert!(drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .is_err());

        assert_eq!(store.persisted, vec!["b"]);
        assert_eq!(queue.acked, vec![2]);
        assert_eq!(queue.unacked_tags(), vec![1, 3]);
        assert!(queue.dead_lettered.is_empty());
    }

    #[tokio::test]
    async fn queue_is_drained_in_batches() {
        let mut queue = FakeQueue::with(vec![
            event("ee1", "a"),
            event("ee1", "b"),
            event("ee1", "c"),
        ]);
        let mut store = FakeStore::default();

        drain_log_event_queue(&mut queue, &mut store, 2)
            .await
            .expect("drained");

        assert_eq!(store.persisted, vec!["a", "b", "c"]);
        assert_eq!(queue.acked, vec![1, 2, 3]);
        assert!(queue.ready.is_empty());
    }

    #[tokio::test]
    async fn redelivery_after_commit_does_not_write_again() {
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee2", "b")]);
        let mut store = FakeStore::default();

        // The board commits, then the channel closes before the ack.
        queue.fail_acks = true;
        assert!(drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .is_err());
        queue.requeue_unacked();
        queue.fail_acks = false;

        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");

        store.persisted.sort();
        assert_eq!(store.persisted, vec!["a", "b"]);
        queue.acked.sort();
        assert_eq!(queue.acked, vec![1, 2]);
        assert!(queue.dead_lettered.is_empty());
    }

    #[tokio::test]
    async fn legacy_batch_is_acknowledged_only_once_every_board_is_stored() {
        let mut queue = FakeQueue::with(vec![legacy_batch(&[
            ("ee1", "a"),
            ("ee2", "b"),
            ("ee1", "c"),
        ])]);
        let mut store = FakeStore {
            unavailable_boards: HashSet::from([board_of("ee2")]),
            ..Default::default()
        };

        assert!(drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .is_err());
        assert!(queue.acked.is_empty());
        assert_eq!(queue.unacked_tags(), vec![1]);

        queue.requeue_unacked();
        store.unavailable_boards.clear();
        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");

        store.persisted.sort();
        assert_eq!(store.persisted, vec!["a", "b", "c"]);
        assert_eq!(queue.acked, vec![1]);
        assert!(queue.dead_lettered.is_empty());
    }

    #[tokio::test]
    async fn legacy_batch_with_a_rejected_event_stores_the_rest_and_keeps_a_copy() {
        let batch = legacy_batch(&[("ee1", "a"), (GONE_ELECTION_EVENT, "b")]);
        let mut queue = FakeQueue::with(vec![batch.clone()]);
        let mut store = FakeStore::default();

        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");

        assert_eq!(store.persisted, vec!["a"]);
        assert_eq!(queue.dead_lettered, vec![batch]);
        assert_eq!(queue.acked, vec![1]);
    }

    #[tokio::test]
    async fn delivery_without_correlation_id_is_dead_lettered() {
        let payload = event("ee1", "a");
        let mut queue = FakeQueue::default();
        queue.ready.push_back((1, None, payload.clone(), 0));
        let mut store = FakeStore::default();

        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");

        assert!(store.persisted.is_empty());
        assert_eq!(queue.dead_lettered, vec![payload]);
        assert_eq!(queue.acked, vec![1]);
    }

    #[tokio::test]
    async fn reused_delivery_id_with_other_input_is_dead_lettered() {
        let mut queue = FakeQueue::default();
        queue
            .ready
            .push_back((1, Some("same".into()), event("ee1", "a"), 0));
        let changed = event("ee1", "changed");
        queue
            .ready
            .push_back((2, Some("same".into()), changed.clone(), 0));
        let mut store = FakeStore::default();

        drain_log_event_queue(&mut queue, &mut store, 1)
            .await
            .expect("drained");

        assert_eq!(store.persisted, vec!["a"]);
        assert_eq!(queue.dead_lettered, vec![changed]);
        assert_eq!(queue.acked, vec![1, 2]);
    }

    fn deliveries(payloads: Vec<(&str, Vec<u8>)>) -> FakeQueue {
        let mut queue = FakeQueue::default();
        for (index, (correlation_id, payload)) in payloads.into_iter().enumerate() {
            queue
                .ready
                .push_back((index as u64 + 1, Some(correlation_id.into()), payload, 0));
        }
        queue
    }

    #[tokio::test]
    async fn receipts_are_scoped_per_board_in_any_batching() {
        let one_drain = {
            let mut queue = deliveries(vec![("x", event("ee1", "a")), ("x", event("ee2", "b"))]);
            let mut store = FakeStore::default();
            drain_log_event_queue(&mut queue, &mut store, 10)
                .await
                .expect("drained");
            // Boards are written in no set order; sorting keeps duplicates.
            store.persisted.sort();
            (store.persisted, queue.dead_lettered.len())
        };
        let two_drains = {
            let mut queue = deliveries(vec![("x", event("ee1", "a")), ("x", event("ee2", "b"))]);
            let mut store = FakeStore::default();
            drain_log_event_queue(&mut queue, &mut store, 1)
                .await
                .expect("drained");
            store.persisted.sort();
            (store.persisted, queue.dead_lettered.len())
        };

        assert_eq!(one_drain, (vec!["a".to_string(), "b".to_string()], 0));
        assert_eq!(one_drain, two_drains);
    }

    async fn redeliver_legacy_batch(first: &[(&str, &str)], again: &[(&str, &str)]) -> FakeStore {
        let mut store = FakeStore::default();
        let mut queue = deliveries(vec![("x", legacy_batch(first))]);
        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");
        assert!(queue.dead_lettered.is_empty());

        let changed = legacy_batch(again);
        let mut queue = deliveries(vec![("x", changed.clone())]);
        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");
        assert_eq!(queue.dead_lettered, vec![changed]);
        assert_eq!(queue.acked, vec![1]);
        store
    }

    #[tokio::test]
    async fn legacy_batch_delivered_again_with_other_contents_is_dead_lettered() {
        let grown = redeliver_legacy_batch(&[("ee1", "a")], &[("ee1", "a"), ("ee1", "b")]).await;
        // "b" was never stored under its own ID: it is written, "a" is not
        // written twice, and the changed batch is kept for review.
        assert_eq!(grown.persisted, vec!["a", "b"]);

        let shrunk = redeliver_legacy_batch(&[("ee1", "a"), ("ee1", "b")], &[("ee1", "a")]).await;
        assert_eq!(shrunk.persisted, vec!["a", "b"]);

        let changed = redeliver_legacy_batch(&[("ee1", "a")], &[("ee1", "c")]).await;
        assert_eq!(changed.persisted, vec!["a"]);
    }

    #[tokio::test]
    async fn legacy_batch_delivered_again_unchanged_is_not_written_twice() {
        let mut store = FakeStore::default();
        for _ in 0..2 {
            let mut queue = deliveries(vec![("x", legacy_batch(&[("ee1", "a"), ("ee2", "b")]))]);
            drain_log_event_queue(&mut queue, &mut store, 10)
                .await
                .expect("drained");
            assert!(queue.dead_lettered.is_empty());
            assert_eq!(queue.acked, vec![1]);
        }
        store.persisted.sort();
        assert_eq!(store.persisted, vec!["a", "b"]);
    }

    #[tokio::test]
    async fn a_failing_first_batch_does_not_hold_back_the_events_behind_it() {
        let mut queue = FakeQueue::with(vec![
            event("ee1", "a"),
            event("ee1", "b"),
            event("ee2", "healthy"),
        ]);
        let mut store = FakeStore {
            unavailable_boards: HashSet::from([board_of("ee1")]),
            ..Default::default()
        };

        assert!(drain_log_event_queue(&mut queue, &mut store, 2)
            .await
            .is_err());

        assert_eq!(store.persisted, vec!["healthy"]);
        assert_eq!(queue.acked, vec![3]);
        assert_eq!(queue.unacked_tags(), vec![1, 2]);
        assert!(queue.dead_lettered.is_empty());
    }

    #[tokio::test]
    async fn an_event_that_cannot_be_prepared_now_holds_back_only_itself() {
        for (first, second) in [("unreadable", "ee1"), ("ee1", "unreadable")] {
            let mut queue = FakeQueue::with(vec![event(first, "x"), event(second, "y")]);
            let mut store = FakeStore {
                unreadable_events: HashSet::from(["unreadable".to_string()]),
                ..Default::default()
            };

            assert!(drain_log_event_queue(&mut queue, &mut store, 10)
                .await
                .is_err());

            let (healthy, waiting) = if first == "ee1" { (1, 2) } else { (2, 1) };
            assert_eq!(store.persisted.len(), 1);
            assert_eq!(queue.acked, vec![healthy]);
            assert_eq!(queue.unacked_tags(), vec![waiting]);
            assert!(queue.dead_lettered.is_empty());
        }
    }

    #[tokio::test]
    async fn a_waiting_legacy_batch_does_not_hold_back_the_events_behind_it() {
        let mut queue = FakeQueue::with(vec![
            legacy_batch(&[("ee1", "a"), ("ee2", "b")]),
            event("ee2", "c"),
        ]);
        let mut store = FakeStore {
            unavailable_boards: HashSet::from([board_of("ee1")]),
            ..Default::default()
        };

        assert!(drain_log_event_queue(&mut queue, &mut store, 1)
            .await
            .is_err());

        assert_eq!(store.persisted, vec!["b", "c"]);
        assert_eq!(queue.acked, vec![2]);
        assert_eq!(queue.unacked_tags(), vec![1]);
        assert!(queue.dead_lettered.is_empty());
    }

    #[tokio::test]
    async fn a_waiting_event_is_written_once_when_its_board_is_back() {
        let mut queue = FakeQueue::with(vec![
            event("ee1", "a"),
            event("ee1", "b"),
            event("ee2", "healthy"),
        ]);
        let mut store = FakeStore {
            unavailable_boards: HashSet::from([board_of("ee1")]),
            ..Default::default()
        };
        assert!(drain_log_event_queue(&mut queue, &mut store, 2)
            .await
            .is_err());

        queue.requeue_unacked();
        store.unavailable_boards.clear();
        drain_log_event_queue(&mut queue, &mut store, 2)
            .await
            .expect("drained");

        store.persisted.sort();
        assert_eq!(store.persisted, vec!["a", "b", "healthy"]);
        assert!(queue.ready.is_empty());
        assert!(queue.unacked.is_empty());
    }

    #[tokio::test]
    async fn an_outage_is_retried_run_after_run_without_dead_letters() {
        let mut queue = FakeQueue::with(vec![
            event("ee1", "a"),
            event("ee2", "b"),
            event("ee1", "c"),
        ]);
        let mut store = FakeStore {
            unavailable: true,
            ..Default::default()
        };

        for run in 1..=3 {
            assert!(drain_log_event_queue(&mut queue, &mut store, 1)
                .await
                .is_err());
            // Each run examines each delivery once and keeps them all.
            assert_eq!(store.prepared, 3 * run);
            assert_eq!(queue.unacked.len(), 3);
            assert!(queue.dead_lettered.is_empty());
            queue.requeue_unacked();
        }

        store.unavailable = false;
        drain_log_event_queue(&mut queue, &mut store, 1)
            .await
            .expect("drained");
        store.persisted.sort();
        assert_eq!(store.persisted, vec!["a", "b", "c"]);
        assert!(queue.ready.is_empty());
    }

    #[tokio::test]
    async fn events_arriving_during_a_run_wait_for_the_next() {
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee1", "b")]);
        queue.arrivals = (10..20)
            .map(|tag| (tag, Some(format!("task-{tag}")), event("ee1", "late"), 0))
            .collect();
        let mut store = FakeStore::default();

        drain_log_event_queue(&mut queue, &mut store, 1)
            .await
            .expect("drained");

        assert_eq!(store.persisted, vec!["a", "b"]);
        assert_eq!(queue.acked, vec![1, 2]);
        assert_eq!(queue.ready.len() + queue.arrivals.len(), 10);
    }

    #[tokio::test]
    async fn copies_of_one_message_in_a_batch_are_written_once() {
        let payload = event("ee1", "a");
        let mut queue = FakeQueue::default();
        queue
            .ready
            .push_back((1, Some("same".into()), payload.clone(), 0));
        queue.ready.push_back((2, Some("same".into()), payload, 0));
        let mut store = FakeStore::default();

        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");

        assert_eq!(store.persisted, vec!["a"]);
        assert_eq!(queue.acked, vec![1, 2]);
        assert!(queue.dead_lettered.is_empty());
    }

    #[test]
    fn delivery_ids_are_stable_and_namespaced() {
        let events = vec![input("ee1", "a"), input("ee1", "a")];
        let first = identify_log_events("id", true, events.clone()).expect("identified");
        let again = identify_log_events("id", true, events.clone()).expect("identified");
        let single = identify_log_events("id", false, vec![events[0].clone()]).expect("identified");

        assert_eq!(first[0].delivery_id, again[0].delivery_id);
        assert_ne!(first[0].delivery_id, first[1].delivery_id);
        assert_eq!(first[0].payload_hash, first[1].payload_hash);
        assert_ne!(first[0].delivery_id, single[0].delivery_id);
        assert!(identify_log_events("", false, events).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_takes_no_batch_after_its_budget() {
        let mut queue = FakeQueue::with(
            (0..10)
                .map(|index| event("ee1", &format!("e{index}")))
                .collect(),
        );
        let mut store = FakeStore {
            prepare_delay: Duration::from_millis(50),
            ..Default::default()
        };

        // The clock is paused and only moves with the batches' preparation:
        // they start at 0, 50 and 100 ms, and the fourth would start at 150.
        let deadline = Instant::now() + Duration::from_millis(120);
        let report = drain_log_event_queue_until(
            &mut queue,
            &mut store,
            1,
            Some(deadline),
            BATCH_STORE_LIMIT,
        )
        .await
        .expect("drained");

        // Three batches start before the deadline; the rest stay ready, and
        // nothing is held unacknowledged.
        assert!(report.budget_spent);
        assert_eq!(report.read, 3);
        assert_eq!(report.acked, 3);
        assert_eq!(queue.acked, vec![1, 2, 3]);
        assert_eq!(queue.ready.len(), 7);
        assert!(queue.unacked.is_empty());
    }

    #[tokio::test]
    async fn a_run_whose_budget_is_spent_reads_nothing() {
        let mut queue = FakeQueue::with(vec![event("ee1", "a")]);
        let mut store = FakeStore::default();

        let report = drain_log_event_queue_until(
            &mut queue,
            &mut store,
            10,
            Some(Instant::now()),
            BATCH_STORE_LIMIT,
        )
        .await
        .expect("drained");

        assert_eq!(
            report,
            DrainReport {
                budget_spent: true,
                ..Default::default()
            }
        );
        assert_eq!(queue.ready.len(), 1);
    }

    #[tokio::test]
    async fn the_report_counts_each_outcome() {
        let mut queue = FakeQueue::with(vec![
            event("ee1", "a"),
            event(GONE_ELECTION_EVENT, "b"),
            b"not json".to_vec(),
            event("ee2", "c"),
        ]);
        let mut store = FakeStore::default();
        store.unreadable_events.insert("ee2".to_string());

        let result =
            drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT).await;

        // A retained delivery fails the run once the others are handled.
        assert!(result.is_err());
        assert_eq!(queue.acked.len(), 3);
        assert_eq!(queue.dead_lettered.len(), 2);
        assert_eq!(queue.unacked_tags(), vec![4]);
    }

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: HashMap<String, String> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        move |name| pairs.get(name).cloned()
    }

    #[test]
    fn dispatcher_settings_default_and_override() {
        assert_eq!(
            DispatcherSettings::from_lookup(lookup(&[])).unwrap(),
            DispatcherSettings::default()
        );
        assert_eq!(
            DispatcherSettings::from_lookup(lookup(&[
                (RUN_BUDGET_ENV_VAR, "30"),
                (TX_MAX_ENTRIES_ENV_VAR, "500"),
            ]))
            .unwrap(),
            DispatcherSettings {
                run_budget: Duration::from_secs(30),
                tx_max_entries: 500,
            }
        );
    }

    #[test]
    fn invalid_dispatcher_settings_name_their_variable() {
        for (name, value) in [
            (RUN_BUDGET_ENV_VAR, "0"),
            (RUN_BUDGET_ENV_VAR, "abc"),
            (RUN_BUDGET_ENV_VAR, "601"),
            (TX_MAX_ENTRIES_ENV_VAR, "0"),
            (TX_MAX_ENTRIES_ENV_VAR, "-5"),
            (TX_MAX_ENTRIES_ENV_VAR, "1"),
            (TX_MAX_ENTRIES_ENV_VAR, "2"),
            (TX_MAX_ENTRIES_ENV_VAR, "1025"),
        ] {
            let err = DispatcherSettings::from_lookup(lookup(&[(name, value)]))
                .unwrap_err()
                .to_string();
            assert!(err.contains(name), "{name}={value}: {err}");
        }
        for value in ["3", "1024"] {
            assert!(
                DispatcherSettings::from_lookup(lookup(&[(TX_MAX_ENTRIES_ENV_VAR, value)])).is_ok()
            );
        }
    }

    #[test]
    fn a_setting_that_is_not_unicode_is_refused_rather_than_unset() {
        use std::os::unix::ffi::OsStringExt;
        let not_unicode = std::env::VarError::NotUnicode(std::ffi::OsString::from_vec(vec![0xff]));

        let err = env_value(RUN_BUDGET_ENV_VAR, Err(not_unicode))
            .unwrap_err()
            .to_string();

        assert!(err.contains(RUN_BUDGET_ENV_VAR), "{err}");
        assert_eq!(
            env_value(RUN_BUDGET_ENV_VAR, Err(std::env::VarError::NotPresent)).unwrap(),
            None
        );
        assert_eq!(
            env_value(RUN_BUDGET_ENV_VAR, Ok("60".to_string())).unwrap(),
            Some("60".to_string())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn legacy_batches_too_large_to_write_together_are_written_one_by_one() {
        let bodies: Vec<Vec<(String, String)>> = (0..5)
            .map(|batch| {
                (0..100)
                    .map(|index| ("ee1".to_string(), format!("b{batch}-e{index}")))
                    .collect()
            })
            .collect();
        let mut queue = FakeQueue::with(
            bodies
                .iter()
                .map(|events| {
                    let events: Vec<(&str, &str)> = events
                        .iter()
                        .map(|(election_event_id, body)| {
                            (election_event_id.as_str(), body.as_str())
                        })
                        .collect();
                    legacy_batch(&events)
                })
                .collect(),
        );
        // One legacy delivery takes 1 s to prepare; all five together, 5 s.
        let mut store = FakeStore {
            prepare_delay_per_event: Duration::from_millis(10),
            ..Default::default()
        };
        let (batch_size, _) =
            crate::tasks::electoral_log::queue_batching(&Queue::ElectoralLogBatch, 1000);

        let report = drain_log_event_queue_until(
            &mut queue,
            &mut store,
            batch_size,
            None,
            Duration::from_secs(3),
        )
        .await
        .expect("every legacy batch written within the store limit");

        assert_eq!(report.acked, 5);
        assert_eq!(store.persisted.len(), 500);
        assert!(queue.ready.is_empty());
        assert!(queue.unacked.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_store_that_never_answers_ends_each_run_and_loses_no_event() {
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee1", "b")]);
        let mut store = FakeStore {
            stalled: true,
            ..Default::default()
        };

        // Each run abandons its first batch at the store limit and stops,
        // before the dispatcher's hard timeout would return its deliveries
        // without republishing them.
        let hard_timeout = DispatcherSettings::default().run_budget
            + crate::tasks::electoral_log::DISPATCHER_RUN_GRACE;
        for run in 0..30 {
            let err = tokio::time::timeout(
                hard_timeout,
                drain_log_event_queue_until(&mut queue, &mut store, 1, None, BATCH_STORE_LIMIT),
            )
            .await
            .expect("the run ended before the hard timeout")
            .expect_err("a stalled store fails the run");
            assert!(
                err.downcast_ref::<BatchStoreStalled>().is_some(),
                "run {run}: {err:#}"
            );
            assert!(queue.unacked.len() <= 1, "run {run} read past its batch");
            // The channel closes at the end of the run.
            queue.requeue_unacked();
            assert_eq!(queue.ready.len(), 2, "run {run}");
            let handed_back = queue
                .ready
                .iter()
                .map(|delivery| delivery.3)
                .max()
                .unwrap_or(0);
            assert!(
                handed_back < 20,
                "handed back {handed_back} times by run {run}"
            );
        }
        let republished = queue.republished.len();

        // Once the store answers again, both events are written once.
        store.stalled = false;
        drain_log_event_queue(&mut queue, &mut store, 10)
            .await
            .expect("drained");

        assert!(republished >= 2);
        let mut persisted = store.persisted.clone();
        persisted.sort();
        assert_eq!(persisted, vec!["a", "b"]);
        assert!(queue.ready.is_empty());
        assert!(queue.unacked.is_empty());
    }

    #[tokio::test]
    async fn a_delivery_retained_run_after_run_is_republished_before_its_limit() {
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee2", "b")]);
        let mut store = FakeStore::default();
        store.unavailable_boards.insert(board_of("ee1"));

        let mut republished_at = None;
        for run in 0..25 {
            let _ = drain_log_event_queue(&mut queue, &mut store, 10).await;
            if republished_at.is_none() && !queue.republished.is_empty() {
                republished_at = Some(run);
            }
            // The channel closes at the end of the run.
            queue.requeue_unacked();
            let handed_back = queue
                .ready
                .iter()
                .map(|delivery| delivery.3)
                .max()
                .unwrap_or(0);
            assert!(
                handed_back < 20,
                "handed back {handed_back} times by run {run}"
            );
        }

        // The healthy event is stored once; the waiting one is still queued,
        // a fresh copy every ten returns, under its correlation ID.
        assert_eq!(store.persisted, vec!["b"]);
        assert_eq!(republished_at, Some(REPUBLISH_AT_DELIVERY_COUNT as usize));
        assert_eq!(queue.republished, vec![1, 1]);
        assert_eq!(queue.ready.len(), 1);
        assert_eq!(queue.ready[0].1.as_deref(), Some("task-1"));
    }

    fn with_stalled_boards(election_event_ids: &[&str]) -> FakeStore {
        FakeStore {
            stalled_boards: election_event_ids.iter().map(|id| board_of(id)).collect(),
            ..Default::default()
        }
    }

    fn attempts_on(store: &FakeStore, election_event_id: &str) -> usize {
        let board = board_of(election_event_id);
        store
            .attempts
            .iter()
            .filter(|attempt| **attempt == board)
            .count()
    }

    #[tokio::test(start_paused = true)]
    async fn a_board_that_never_answers_holds_back_only_its_events() {
        // Whichever board of the batch is written first.
        for (hanging, held, written, persisted) in [
            ("ee1", vec![1, 3], vec![2, 4], vec!["b", "d"]),
            ("ee2", vec![2, 4], vec![1, 3], vec!["a", "c"]),
        ] {
            let mut queue = FakeQueue::with(vec![
                event("ee1", "a"),
                event("ee2", "b"),
                event("ee1", "c"),
                event("ee2", "d"),
            ]);
            let stalled = StalledBoards::default();
            let mut store = SkipStalledBoards::new(with_stalled_boards(&[hanging]), &stalled);
            let started = Instant::now();

            let err =
                drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT)
                    .await
                    .expect_err("the hanging board's events are left in the queue");

            assert!(
                err.downcast_ref::<BatchStoreStalled>().is_none(),
                "{hanging}: {err:#}"
            );
            assert_eq!(started.elapsed(), BOARD_STORE_LIMIT, "{hanging}");
            let mut acked = queue.acked.clone();
            acked.sort();
            assert_eq!(acked, written, "{hanging}");
            assert_eq!(queue.unacked_tags(), held, "{hanging}");
            assert_eq!(store.store.persisted, persisted, "{hanging}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_board_whose_every_step_answers_in_time_is_written_however_long_its_write() {
        let stalled = StalledBoards::default();
        let step = BOARD_STORE_LIMIT - Duration::from_secs(4);
        let mut slow = FakeStore::default();
        slow.slow_steps.insert(board_of("ee1"), vec![step; 3]);
        let mut store = SkipStalledBoards::new(slow, &stalled);
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee2", "b")]);
        let started = Instant::now();

        drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT)
            .await
            .expect("drained");

        assert_eq!(started.elapsed(), step * 3);
        let mut persisted = store.store.persisted.clone();
        persisted.sort();
        assert_eq!(persisted, vec!["a", "b"]);
        assert!(queue.unacked.is_empty());
        assert_eq!(stalled.skipped_until(&board_of("ee1")), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_board_that_stops_answering_during_its_write_is_skipped() {
        let stalled = StalledBoards::default();
        let step = BOARD_STORE_LIMIT - Duration::from_secs(4);
        let mut hanging = with_stalled_boards(&["ee1"]);
        hanging.slow_steps.insert(board_of("ee1"), vec![step]);
        let mut store = SkipStalledBoards::new(hanging, &stalled);
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee2", "b")]);
        let started = Instant::now();

        let _ =
            drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT).await;

        // The step that answered does not count towards the one that hangs.
        assert_eq!(started.elapsed(), step + BOARD_STORE_LIMIT);
        assert_eq!(store.store.persisted, vec!["b"]);
        assert_eq!(queue.unacked_tags(), vec![1]);
        assert!(stalled.skipped_until(&board_of("ee1")).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_board_that_did_not_answer_is_skipped_until_its_cooldown_ends() {
        let stalled = StalledBoards::default();
        let mut store = SkipStalledBoards::new(with_stalled_boards(&["ee1"]), &stalled);
        let mut legacy = FakeQueue::with(vec![
            event("ee1", "a"),
            event("ee2", "b"),
            event("ee1", "c"),
        ]);
        let mut live = FakeQueue::with(vec![event("ee1", "d"), event("ee2", "e")]);
        for delivery in live.ready.iter_mut() {
            delivery.1 = Some(format!("live-{}", delivery.0));
        }
        let started = Instant::now();

        // A run reads both queues, one delivery per batch, with one store.
        for queue in [&mut legacy, &mut live] {
            let _ =
                drain_log_event_queue_until(queue, &mut store, 1, None, BATCH_STORE_LIMIT).await;
        }

        // Only the first write to the board waited for it.
        assert_eq!(started.elapsed(), BOARD_STORE_LIMIT);
        assert_eq!(attempts_on(&store.store, "ee1"), 1);
        assert_eq!(store.store.persisted, vec!["b", "e"]);
        assert_eq!(legacy.unacked_tags(), vec![1, 3]);
        assert_eq!(live.unacked_tags(), vec![1]);

        // The next runs skip it until its cooldown ends.
        tokio::time::advance(STALLED_BOARD_COOLDOWN - Duration::from_secs(1)).await;
        for queue in [&mut legacy, &mut live] {
            queue.requeue_unacked();
            let _ =
                drain_log_event_queue_until(queue, &mut store, 1, None, BATCH_STORE_LIMIT).await;
        }
        assert_eq!(attempts_on(&store.store, "ee1"), 1);

        // Then a write tries it again, and it answers.
        tokio::time::advance(Duration::from_secs(1)).await;
        store.store.stalled_boards.clear();
        for queue in [&mut legacy, &mut live] {
            queue.requeue_unacked();
            drain_log_event_queue_until(queue, &mut store, 1, None, BATCH_STORE_LIMIT)
                .await
                .expect("drained");
            assert!(queue.ready.is_empty());
            assert!(queue.unacked.is_empty());
        }
        let mut persisted = store.store.persisted.clone();
        persisted.sort();
        assert_eq!(persisted, vec!["a", "b", "c", "d", "e"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_board_still_hanging_after_its_cooldown_is_skipped_again() {
        let stalled = StalledBoards::default();
        let mut store = SkipStalledBoards::new(with_stalled_boards(&["ee1"]), &stalled);
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee1", "b")]);

        let _ =
            drain_log_event_queue_until(&mut queue, &mut store, 1, None, BATCH_STORE_LIMIT).await;
        tokio::time::advance(STALLED_BOARD_COOLDOWN).await;
        queue.requeue_unacked();
        let started = Instant::now();
        let _ =
            drain_log_event_queue_until(&mut queue, &mut store, 1, None, BATCH_STORE_LIMIT).await;

        // One write tries it and waits the board limit; the next is skipped.
        assert_eq!(started.elapsed(), BOARD_STORE_LIMIT);
        assert_eq!(attempts_on(&store.store, "ee1"), 2);
        assert_eq!(queue.unacked_tags(), vec![1, 2]);
    }

    #[tokio::test(start_paused = true)]
    async fn boards_hanging_past_the_batch_limit_are_skipped_by_the_next_run() {
        let hanging = ["ee1", "ee2", "ee3", "ee4"];
        let mut payloads: Vec<Vec<u8>> = hanging.iter().map(|id| event(id, "held")).collect();
        payloads.push(event("ee5", "written"));
        let mut queue = FakeQueue::with(payloads);
        let stalled = StalledBoards::default();
        let mut store = SkipStalledBoards::new(with_stalled_boards(&hanging), &stalled);

        // More boards hang than the batch limit allows for: the first run
        // ends at the batch limit with the boards it waited for skipped.
        let err = drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT)
            .await
            .expect_err("the batch is not written within its limit");
        assert!(err.downcast_ref::<BatchStoreStalled>().is_some(), "{err:#}");
        queue.requeue_unacked();

        // The next run waits only for the boards it has not tried yet.
        let err = drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT)
            .await
            .expect_err("the hanging boards' events are left in the queue");
        assert!(err.downcast_ref::<BatchStoreStalled>().is_none(), "{err:#}");
        assert_eq!(store.store.persisted, vec!["written"]);
        assert_eq!(queue.acked, vec![5]);
        assert_eq!(queue.unacked_tags(), vec![1, 2, 3, 4]);
    }

    #[tokio::test(start_paused = true)]
    async fn boards_written_before_the_batch_limit_keep_their_events_written() {
        let step = BOARD_STORE_LIMIT - Duration::from_secs(1);
        let boards = ["ee1", "ee2", "ee3", "ee4"];
        let mut slow = FakeStore::default();
        for id in boards {
            slow.slow_steps.insert(board_of(id), vec![step]);
        }
        let stalled = StalledBoards::default();
        let mut store = SkipStalledBoards::new(slow, &stalled);
        let mut queue = FakeQueue::with(boards.iter().map(|id| event(id, id)).collect());
        let started = Instant::now();

        // Three boards answer within the batch limit, and the fourth is still
        // writing when it is reached.
        let err = drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT)
            .await
            .expect_err("the batch is not written within its limit");
        assert!(err.downcast_ref::<BatchStoreStalled>().is_some(), "{err:#}");
        assert_eq!(started.elapsed(), BATCH_STORE_LIMIT);
        assert_eq!(queue.acked.len(), 3);
        assert_eq!(queue.unacked_tags().len(), 1);
        assert_eq!(store.store.persisted.len(), 3);
        // Each of them answered, so none is skipped.
        for id in boards {
            assert_eq!(stalled.skipped_until(&board_of(id)), None, "{id}");
        }

        queue.requeue_unacked();
        drain_log_event_queue_until(&mut queue, &mut store, 10, None, BATCH_STORE_LIMIT)
            .await
            .expect("drained");
        let mut persisted = store.store.persisted.clone();
        persisted.sort();
        assert_eq!(persisted, boards.to_vec());
    }

    #[tokio::test(start_paused = true)]
    async fn a_board_that_hangs_for_long_loses_no_event() {
        let stalled = StalledBoards::default();
        let mut store = SkipStalledBoards::new(with_stalled_boards(&["ee1"]), &stalled);
        let mut queue = FakeQueue::with(vec![event("ee1", "a"), event("ee1", "b")]);

        // Runs follow each other every few seconds while the board hangs.
        for run in 0..60 {
            let _ = drain_log_event_queue_until(&mut queue, &mut store, 1, None, BATCH_STORE_LIMIT)
                .await;
            // The channel closes at the end of the run.
            queue.requeue_unacked();
            let handed_back = queue
                .ready
                .iter()
                .map(|delivery| delivery.3)
                .max()
                .unwrap_or(0);
            assert!(
                handed_back < 20,
                "handed back {handed_back} times by run {run}"
            );
            assert_eq!(queue.ready.len(), 2, "run {run}");
            tokio::time::advance(Duration::from_secs(5)).await;
        }
        assert!(queue.republished.len() >= 2);

        // Once the board answers again, both events are written once.
        store.store.stalled_boards.clear();
        tokio::time::advance(STALLED_BOARD_COOLDOWN).await;
        drain_log_event_queue_until(&mut queue, &mut store, 1, None, BATCH_STORE_LIMIT)
            .await
            .expect("drained");
        let mut persisted = store.store.persisted.clone();
        persisted.sort();
        assert_eq!(persisted, vec!["a", "b"]);
        assert!(queue.ready.is_empty());
        assert!(queue.unacked.is_empty());
    }
}
