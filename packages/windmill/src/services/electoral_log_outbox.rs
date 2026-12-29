// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Delivery of electoral log events through
//! `sequent_backend.electoral_log_outbox`. An event that records a change in
//! the database is stored in the transaction that makes the change
//! ([`store_event`]), so a committed change always has it and a rolled-back
//! one never does. An event that records something with no transaction to
//! share, such as a refused vote or a change made in Keycloak, is stored in a
//! transaction of its own ([`record_log_event`]). After the commit the event is
//! published in the background, on a channel the process shares, and the
//! confirmed rows are deleted in batches; the caller does not wait for
//! RabbitMQ. Rows left behind, for example because RabbitMQ was unavailable,
//! the process had no free delivery or stopped, are published again by
//! `relay_electoral_log_outbox`. The ID is the message's correlation ID, so
//! the dispatcher's receipts make publishing an event twice harmless.
//!
//! Every wait for RabbitMQ is bounded: a broker that stays connected but does
//! not confirm must neither hold a delivery forever nor keep the relay's rows
//! locked. A publish that times out may still have been stored, and its row
//! stays to be published again.

use crate::services::celery_app::{get_celery_connection, Queue};
use crate::services::database::get_hasura_pool;
use crate::tasks::electoral_log::{enqueue_electoral_log_event, LogEventInput};
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use celery::task::Task;
use deadpool_postgres::{Client as DbClient, Transaction};
use futures::stream::{FuturesUnordered, StreamExt};
use lapin::{
    options::{BasicPublishOptions, ConfirmSelectOptions, QueueDeclareOptions},
    publisher_confirm::Confirmation,
    types::{AMQPValue, FieldTable, ShortString},
    BasicProperties, Channel, Connection,
};
use std::fmt::Display;
use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, Semaphore};
use tracing::{debug, error, info, instrument, warn};
use uuid::Uuid;

/// AMQP delivery mode that makes RabbitMQ store a message on disk.
const PERSISTENT_DELIVERY_MODE: u8 = 2;
/// Longest a relay run waits for its connections, for its rows and for
/// removing the events it published, and the deleter for one batch.
pub const OUTBOX_RELAY_STEP_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest a delivery and its row's removal may take. Rows younger than
/// twice this are left to the process that stored them, so the relay
/// rarely publishes an event that is still being delivered.
pub const OUTBOX_DELIVERY_WINDOW: Duration = Duration::from_millis(7_500);
/// How often a process logs its delivery counters, when they changed.
const OUTBOX_STATS_INTERVAL: Duration = Duration::from_secs(10);
/// Most deliveries a process may hold in flight.
pub const MAX_DELIVERY_PERMITS: usize = 65_536;
/// Most confirmed rows a process may hold waiting for their delete.
pub const MAX_DELETE_QUEUE: usize = 1_048_576;
/// Longest the relay may leave a row to the process that stored it.
pub const MAX_RELAY_DELAY: Duration = Duration::from_secs(3_600);
/// Longest a relay run may publish.
pub const MAX_RELAY_BUDGET: Duration = Duration::from_secs(600);
/// Most publishes a relay run may hold waiting for their confirmation.
pub const MAX_RELAY_CONFIRM_WINDOW: usize = 65_536;

pub const DELIVERY_PERMITS_ENV_VAR: &str = "HARVEST_ELECTORAL_LOG_DELIVERY_PERMITS";
pub const DELIVERY_TIMEOUT_ENV_VAR: &str = "HARVEST_ELECTORAL_LOG_DELIVERY_TIMEOUT_MS";
pub const DELETE_FLUSH_INTERVAL_ENV_VAR: &str = "HARVEST_ELECTORAL_LOG_DELETE_FLUSH_MS";
pub const DELETE_FLUSH_MAX_ENV_VAR: &str = "HARVEST_ELECTORAL_LOG_DELETE_FLUSH_MAX";
pub const DELETE_QUEUE_ENV_VAR: &str = "HARVEST_ELECTORAL_LOG_DELETE_QUEUE";
pub const RELAY_DELAY_ENV_VAR: &str = "WINDMILL_ELECTORAL_LOG_RELAY_DELAY_SECS";
pub const RELAY_BATCH_ENV_VAR: &str = "WINDMILL_ELECTORAL_LOG_RELAY_BATCH";
pub const RELAY_CONFIRM_WINDOW_ENV_VAR: &str = "WINDMILL_ELECTORAL_LOG_RELAY_CONFIRM_WINDOW";
pub const RELAY_BUDGET_ENV_VAR: &str = "WINDMILL_ELECTORAL_LOG_RELAY_BUDGET_SECS";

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
    if value <= T::default() {
        bail!("{name} must be a positive integer");
    }
    Ok(value)
}

/// How a process delivers the events its votes stored: read by the
/// processes that accept votes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliverySettings {
    /// Most deliveries in flight; an event beyond them is left to the relay.
    pub permits: usize,
    /// Longest a delivery waits for RabbitMQ.
    pub timeout: Duration,
    /// Longest a confirmed row waits for its batch delete.
    pub delete_flush_interval: Duration,
    /// Most rows one delete removes.
    pub delete_flush_max: usize,
    /// Most confirmed rows waiting to be deleted; beyond them a row is left
    /// to the relay.
    pub delete_queue: usize,
}

impl Default for DeliverySettings {
    fn default() -> Self {
        DeliverySettings {
            permits: 512,
            timeout: Duration::from_secs(5),
            delete_flush_interval: Duration::from_millis(100),
            delete_flush_max: 512,
            delete_queue: 4096,
        }
    }
}

impl DeliverySettings {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let defaults = Self::default();
        let settings = DeliverySettings {
            permits: positive(&lookup, DELIVERY_PERMITS_ENV_VAR, defaults.permits)?,
            timeout: Duration::from_millis(positive(
                &lookup,
                DELIVERY_TIMEOUT_ENV_VAR,
                defaults.timeout.as_millis() as u64,
            )?),
            delete_flush_interval: Duration::from_millis(positive(
                &lookup,
                DELETE_FLUSH_INTERVAL_ENV_VAR,
                defaults.delete_flush_interval.as_millis() as u64,
            )?),
            delete_flush_max: positive(
                &lookup,
                DELETE_FLUSH_MAX_ENV_VAR,
                defaults.delete_flush_max,
            )?,
            delete_queue: positive(&lookup, DELETE_QUEUE_ENV_VAR, defaults.delete_queue)?,
        };
        if settings.timeout + settings.delete_flush_interval > OUTBOX_DELIVERY_WINDOW {
            bail!(
                "{DELIVERY_TIMEOUT_ENV_VAR} plus {DELETE_FLUSH_INTERVAL_ENV_VAR} must not exceed \
                 {OUTBOX_DELIVERY_WINDOW:?}, or the relay publishes events still being delivered"
            );
        }
        if settings.delete_flush_max > settings.delete_queue {
            bail!("{DELETE_FLUSH_MAX_ENV_VAR} must not exceed {DELETE_QUEUE_ENV_VAR}");
        }
        if settings.permits > MAX_DELIVERY_PERMITS {
            bail!("{DELIVERY_PERMITS_ENV_VAR} must not exceed {MAX_DELIVERY_PERMITS}");
        }
        if settings.delete_queue > MAX_DELETE_QUEUE {
            bail!("{DELETE_QUEUE_ENV_VAR} must not exceed {MAX_DELETE_QUEUE}");
        }
        Ok(settings)
    }
}

/// How the relay publishes the events left in the outbox: read by the
/// workers that run `relay_electoral_log_outbox`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelaySettings {
    /// Events younger than this are left to the process that stored them.
    pub delay: Duration,
    /// Most rows one relay transaction locks and publishes.
    pub batch: i64,
    /// Most publishes waiting for their confirmation.
    pub confirm_window: usize,
    /// Longest a relay run publishes. The events confirmed by then are
    /// removed and the others are left to the next run.
    pub budget: Duration,
}

impl Default for RelaySettings {
    fn default() -> Self {
        RelaySettings {
            delay: Duration::from_secs(15),
            batch: 1024,
            confirm_window: 512,
            budget: Duration::from_secs(30),
        }
    }
}

impl RelaySettings {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let defaults = Self::default();
        let settings = RelaySettings {
            delay: Duration::from_secs(positive(
                &lookup,
                RELAY_DELAY_ENV_VAR,
                defaults.delay.as_secs(),
            )?),
            batch: positive(&lookup, RELAY_BATCH_ENV_VAR, defaults.batch)?,
            confirm_window: positive(
                &lookup,
                RELAY_CONFIRM_WINDOW_ENV_VAR,
                defaults.confirm_window,
            )?,
            budget: Duration::from_secs(positive(
                &lookup,
                RELAY_BUDGET_ENV_VAR,
                defaults.budget.as_secs(),
            )?),
        };
        if settings.delay < 2 * OUTBOX_DELIVERY_WINDOW {
            bail!(
                "{RELAY_DELAY_ENV_VAR} must be at least {:?}, twice the longest delivery",
                2 * OUTBOX_DELIVERY_WINDOW
            );
        }
        if settings.delay > MAX_RELAY_DELAY {
            bail!(
                "{RELAY_DELAY_ENV_VAR} must not exceed {} seconds",
                MAX_RELAY_DELAY.as_secs()
            );
        }
        if settings.budget > MAX_RELAY_BUDGET {
            bail!(
                "{RELAY_BUDGET_ENV_VAR} must not exceed {} seconds",
                MAX_RELAY_BUDGET.as_secs()
            );
        }
        if settings.confirm_window > MAX_RELAY_CONFIRM_WINDOW {
            bail!("{RELAY_CONFIRM_WINDOW_ENV_VAR} must not exceed {MAX_RELAY_CONFIRM_WINDOW}");
        }
        Ok(settings)
    }
}

/// An event stored in the outbox, waiting to be published. Whoever commits
/// the transaction that stored it dispatches it ([`dispatch_log_events`]).
#[derive(Debug, Clone)]
#[must_use = "dispatch the event once its transaction commits"]
pub struct PendingLogEvent {
    pub id: Uuid,
    pub input: LogEventInput,
}

/// Stores an event in the outbox, in the caller's transaction.
pub async fn store_log_event(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    input: LogEventInput,
) -> Result<PendingLogEvent> {
    let row = transaction
        .query_one(
            "INSERT INTO sequent_backend.electoral_log_outbox \
             (tenant_id, election_event_id, input) VALUES ($1, $2, $3) RETURNING id",
            &[tenant_id, election_event_id, &serde_json::to_value(&input)?],
        )
        .await
        .context("Error storing the electoral log event in the outbox")?;
    Ok(PendingLogEvent {
        id: row.try_get(0)?,
        input,
    })
}

/// Stores an event in the outbox, in the caller's transaction, under the
/// tenant and election event it names.
pub async fn store_event(
    transaction: &Transaction<'_>,
    input: LogEventInput,
) -> Result<PendingLogEvent> {
    let tenant_id = Uuid::parse_str(&input.tenant_id).context("Invalid tenant id")?;
    let election_event_id =
        Uuid::parse_str(&input.election_event_id).context("Invalid election event id")?;
    store_log_event(transaction, &tenant_id, &election_event_id, input).await
}

/// Dispatches the events a transaction stored in the outbox, once it commits.
/// An event that cannot be published now stays there for the relay.
pub fn dispatch_log_events(events: impl IntoIterator<Item = PendingLogEvent>) {
    for event in events {
        let outbox_id = event.id;
        if let Dispatch::LeftForRelay(reason) = dispatch_log_event(event) {
            debug!(%outbox_id, ?reason, "Electoral log event left in the outbox for the relay");
        }
    }
}

/// Stores `input` in the outbox in a transaction of its own and dispatches it
/// once that commits, for an entry that has no transaction of its change to
/// share (a refused vote, a change made outside the database). The caller
/// does not wait for RabbitMQ, and an event that cannot be published then
/// stays in the outbox for the relay.
#[instrument(skip(input), err)]
pub async fn record_log_event(
    tenant_id: &str,
    election_event_id: &str,
    input: LogEventInput,
) -> Result<()> {
    let tenant_id = Uuid::parse_str(tenant_id).context("Invalid tenant id")?;
    let election_event_id =
        Uuid::parse_str(election_event_id).context("Invalid election event id")?;
    let mut client = get_hasura_pool()
        .await
        .get()
        .await
        .context("Error getting a Hasura client for the electoral log outbox")?;
    let transaction = client
        .transaction()
        .await
        .context("Error starting the electoral log outbox transaction")?;
    let event = store_log_event(&transaction, &tenant_id, &election_event_id, input).await?;
    transaction
        .commit()
        .await
        .context("Error committing the electoral log outbox transaction")?;
    drop(client);
    dispatch_log_events([event]);
    Ok(())
}

/// Commits `transaction`, which stored `entry`, and dispatches the entry. For
/// a change that is partly saved elsewhere before this commit (voters in
/// Keycloak): that part stays if the commit fails, so the entry is then
/// recorded on its own. The failed commit is still the result.
#[instrument(skip_all, err)]
pub async fn commit_or_record_alone(
    transaction: Transaction<'_>,
    entry: PendingLogEvent,
) -> Result<()> {
    let Err(commit_error) = transaction.commit().await else {
        dispatch_log_events([entry]);
        return Ok(());
    };
    let input = entry.input;
    let (tenant_id, election_event_id) = (input.tenant_id.clone(), input.election_event_id.clone());
    if let Err(err) = record_log_event(&tenant_id, &election_event_id, input).await {
        error!("Unable to record the entry of a change saved elsewhere: {err:#}");
    }
    Err(commit_error).context("Error committing the transaction of an entry")
}

/// The `enqueue_electoral_log_event` Celery message body of an event.
pub fn celery_body(input: &LogEventInput) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&serde_json::json!([
        [],
        { "input": input },
        { "callbacks": null, "errbacks": null, "chain": null, "chord": null }
    ]))?)
}

fn event_queue() -> Result<String> {
    let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
    Ok(Queue::ElectoralLogEvent.queue_name(&slug))
}

/// Runs `work` for at most `limit`. On timeout `work` is dropped with what it
/// holds: an open transaction is rolled back and a pending confirmation is
/// no longer awaited.
pub async fn within<T>(limit: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(limit, work)
        .await
        .map_err(|_| anyhow!("Timed out after {limit:?} delivering electoral log events"))?
}

/// Resolves once RabbitMQ has stored a published event, or fails.
pub type Confirm = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

/// Publishes outbox events to the electoral log event queue.
#[async_trait]
pub trait LogEventPublisher: Send + Sync + 'static {
    /// Sends the event and returns the wait for RabbitMQ's confirmation.
    async fn publish(&self, event: &PendingLogEvent) -> Result<Confirm>;
}

/// A value shared by the tasks of a process and replaced when it fails.
/// Each value has a generation, so a failure seen on a value that was
/// already replaced does not discard its replacement, and callers that find
/// it missing wait for a single replacement.
pub struct Slot<T> {
    current: Mutex<Option<(u64, T)>>,
    generation: AtomicU64,
}

impl<T: Clone> Default for Slot<T> {
    fn default() -> Self {
        Slot {
            current: Mutex::new(None),
            generation: AtomicU64::new(0),
        }
    }
}

impl<T: Clone> Slot<T> {
    /// The current value and its generation, opening a new one when there is
    /// none or the current one is no longer usable.
    pub async fn get<F, Fut>(&self, usable: impl Fn(&T) -> bool, open: F) -> Result<(u64, T)>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let mut current = self.current.lock().await;
        if let Some((generation, value)) = current.as_ref() {
            if usable(value) {
                return Ok((*generation, value.clone()));
            }
        }
        *current = None;
        let value = open().await?;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        *current = Some((generation, value.clone()));
        Ok((generation, value))
    }

    /// Discards the value of `generation`, if it is still the current one,
    /// and returns it.
    pub async fn discard(&self, generation: u64) -> Option<T> {
        let mut current = self.current.lock().await;
        match current.as_ref() {
            Some((current_generation, _)) if *current_generation == generation => {
                current.take().map(|(_, value)| value)
            }
            _ => None,
        }
    }
}

/// Gives the RabbitMQ connection a publisher opens its channel on.
pub type Connect =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Arc<Connection>>> + Send>> + Send + Sync>;

/// Publishes on one confirmed channel per publisher, reopened after it
/// fails.
pub struct AmqpPublisher {
    queue: String,
    confirm_timeout: Duration,
    connect: Connect,
    channel: Arc<Slot<Channel>>,
}

impl AmqpPublisher {
    /// A publisher on the process's RabbitMQ connection.
    pub fn new(queue: String, confirm_timeout: Duration) -> Self {
        Self::with_connection(
            queue,
            confirm_timeout,
            Arc::new(|| Box::pin(get_celery_connection())),
        )
    }

    pub fn with_connection(queue: String, confirm_timeout: Duration, connect: Connect) -> Self {
        AmqpPublisher {
            queue,
            confirm_timeout,
            connect,
            channel: Arc::new(Slot::default()),
        }
    }

    /// Opens the channel now if there is none, so that a later publish does
    /// not wait for it.
    pub async fn open(&self) -> Result<()> {
        self.channel().await.map(|_| ())
    }

    async fn channel(&self) -> Result<(u64, Channel)> {
        self.channel
            .get(
                |channel| channel.status().connected(),
                || open_publish_channel(&self.connect, &self.queue),
            )
            .await
    }
}

async fn open_publish_channel(connect: &Connect, queue: &str) -> Result<Channel> {
    let connection = connect().await?;
    let channel = connection
        .create_channel()
        .await
        .context("Error creating RabbitMQ channel")?;
    channel
        .queue_declare(
            queue,
            QueueDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await
        .with_context(|| format!("Error declaring queue {queue}"))?;
    channel
        .confirm_select(ConfirmSelectOptions::default())
        .await
        .context("Error enabling publisher confirms")?;
    Ok(channel)
}

/// Discards a failed channel and closes it, unless it was replaced already.
async fn discard_channel(slot: &Slot<Channel>, generation: u64) {
    if let Some(channel) = slot.discard(generation).await {
        if channel.status().connected() {
            tokio::spawn(async move {
                if let Err(err) = channel.close(200, "OK").await {
                    debug!(error = ?err, "Error closing a discarded RabbitMQ channel");
                }
            });
        }
    }
}

/// A channel generation with a publish whose confirmation is still awaited.
/// A wait that its caller abandons, for example on its own deadline, leaves
/// the channel in doubt: dropped while pending, it discards the generation,
/// so the next publish opens a new channel instead of waiting on a stuck one.
struct ChannelInDoubt {
    slot: Arc<Slot<Channel>>,
    generation: u64,
    pending: bool,
}

impl ChannelInDoubt {
    /// The publish was settled and the channel can be reused.
    fn keep(mut self) {
        self.pending = false;
    }

    async fn discard(mut self) {
        self.pending = false;
        discard_channel(&self.slot, self.generation).await;
    }
}

impl Drop for ChannelInDoubt {
    fn drop(&mut self) {
        if !self.pending {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let slot = self.slot.clone();
            let generation = self.generation;
            runtime.spawn(async move { discard_channel(&slot, generation).await });
        }
    }
}

fn message_properties(id: &str) -> BasicProperties {
    let mut headers = FieldTable::default();
    headers.insert(
        ShortString::from("id"),
        AMQPValue::LongString(id.to_string().into()),
    );
    headers.insert(
        ShortString::from("task"),
        AMQPValue::LongString(enqueue_electoral_log_event::NAME.into()),
    );
    BasicProperties::default()
        .with_correlation_id(id.into())
        .with_content_type("application/json".into())
        .with_content_encoding("utf-8".into())
        .with_delivery_mode(PERSISTENT_DELIVERY_MODE)
        .with_headers(headers)
}

#[async_trait]
impl LogEventPublisher for AmqpPublisher {
    async fn publish(&self, event: &PendingLogEvent) -> Result<Confirm> {
        let body = celery_body(&event.input)?;
        let (generation, channel) = self.channel().await?;
        let in_doubt = ChannelInDoubt {
            slot: self.channel.clone(),
            generation,
            pending: true,
        };
        let sent = channel
            .basic_publish(
                "",
                &self.queue,
                BasicPublishOptions {
                    mandatory: true,
                    ..Default::default()
                },
                &body,
                message_properties(&event.id.to_string()),
            )
            .await;
        let confirmation = match sent {
            Ok(confirmation) => confirmation,
            Err(err) => {
                in_doubt.discard().await;
                return Err(err).context("Error publishing the electoral log event");
            }
        };
        let queue = self.queue.clone();
        let confirm_timeout = self.confirm_timeout;
        Ok(Box::pin(async move {
            let outcome = match tokio::time::timeout(confirm_timeout, confirmation).await {
                Ok(Ok(Confirmation::Ack(None))) => {
                    in_doubt.keep();
                    return Ok(());
                }
                // RabbitMQ could not store it; the channel is still sound.
                Ok(Ok(Confirmation::Nack(_))) => {
                    in_doubt.keep();
                    return Err(anyhow!("RabbitMQ rejected the event for {queue}"));
                }
                // Only the reply is reported: the returned message holds the
                // event.
                Ok(Ok(Confirmation::Ack(Some(returned)))) => Err(anyhow!(
                    "RabbitMQ returned the event for {queue}: {} {}",
                    returned.reply_code,
                    returned.reply_text.as_str()
                )),
                Ok(Ok(Confirmation::NotRequested)) => {
                    Err(anyhow!("The channel to {queue} does not confirm publishes"))
                }
                Ok(Err(err)) => {
                    Err(anyhow!(err).context("Error confirming the electoral log event publish"))
                }
                Err(_) => Err(anyhow!(
                    "RabbitMQ did not confirm the event within {confirm_timeout:?}"
                )),
            };
            // A returned event means the queue is gone and a withheld
            // confirmation that the channel is stuck: a new channel declares
            // the queue again and does not keep the stale confirmations.
            in_doubt.discard().await;
            outcome
        }))
    }
}

/// Counters of a process's deliveries, logged periodically.
#[derive(Debug, Default)]
pub struct OutboxStats {
    pub dispatched: AtomicU64,
    pub delivered: AtomicU64,
    pub permits_exhausted: AtomicU64,
    pub publish_failed: AtomicU64,
    pub deleted: AtomicU64,
    pub delete_flushes: AtomicU64,
    pub delete_dropped: AtomicU64,
}

impl OutboxStats {
    fn add(counter: &AtomicU64, count: u64) {
        counter.fetch_add(count, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> [u64; 7] {
        [
            &self.dispatched,
            &self.delivered,
            &self.permits_exhausted,
            &self.publish_failed,
            &self.deleted,
            &self.delete_flushes,
            &self.delete_dropped,
        ]
        .map(|counter| counter.load(Ordering::Relaxed))
    }
}

async fn log_stats(stats: Arc<OutboxStats>) {
    let mut last = stats.snapshot();
    loop {
        tokio::time::sleep(OUTBOX_STATS_INTERVAL).await;
        let now = stats.snapshot();
        if now == last {
            continue;
        }
        let [dispatched, delivered, permits_exhausted, publish_failed, deleted, delete_flushes, delete_dropped] =
            now;
        let left_for_relay = permits_exhausted + publish_failed + delete_dropped;
        let left_before = last[2] + last[3] + last[6];
        let message = "Electoral log outbox deliveries since start";
        if left_for_relay > left_before {
            warn!(
                dispatched,
                delivered,
                permits_exhausted,
                publish_failed,
                deleted,
                delete_flushes,
                delete_dropped,
                "{message}, some left for the relay"
            );
        } else {
            info!(
                dispatched,
                delivered,
                permits_exhausted,
                publish_failed,
                deleted,
                delete_flushes,
                delete_dropped,
                "{message}"
            );
        }
        last = now;
    }
}

/// Removes published events from the outbox.
#[async_trait]
pub trait OutboxRows: Send + Sync + 'static {
    /// Removes the rows that no relay holds and returns how many it removed.
    async fn remove(&self, ids: &[Uuid]) -> Result<u64>;
}

/// The outbox in the Hasura database.
pub struct HasuraOutboxRows;

#[async_trait]
impl OutboxRows for HasuraOutboxRows {
    async fn remove(&self, ids: &[Uuid]) -> Result<u64> {
        let client = get_hasura_pool()
            .await
            .get()
            .await
            .context("Error getting DB pool")?;
        remove_published(&client, ids).await
    }
}

/// Removes published events from the outbox, except those a relay holds,
/// which the relay removes.
pub async fn remove_published(client: &DbClient, ids: &[Uuid]) -> Result<u64> {
    client
        .execute(
            "DELETE FROM sequent_backend.electoral_log_outbox WHERE id IN \
             (SELECT id FROM sequent_backend.electoral_log_outbox \
              WHERE id = ANY($1) FOR UPDATE SKIP LOCKED)",
            &[&ids],
        )
        .await
        .context("Error removing published electoral log events from the outbox")
}

/// Collects the IDs of confirmed events and removes them in batches. It
/// never makes a delivery wait: an ID it cannot take or remove is dropped,
/// and its row is left to the relay.
#[derive(Clone)]
pub struct OutboxDeleter {
    sender: mpsc::Sender<Uuid>,
    stats: Arc<OutboxStats>,
}

impl OutboxDeleter {
    /// Starts the task that removes the rows.
    pub fn start<R: OutboxRows>(
        rows: R,
        settings: &DeliverySettings,
        stats: Arc<OutboxStats>,
    ) -> Self {
        let (sender, receiver) = mpsc::channel(settings.delete_queue);
        tokio::spawn(remove_in_batches(
            rows,
            receiver,
            settings.delete_flush_interval,
            settings.delete_flush_max,
            stats.clone(),
        ));
        OutboxDeleter { sender, stats }
    }

    /// Queues a confirmed event's row for removal.
    pub fn remove(&self, id: Uuid) {
        if self.sender.try_send(id).is_err() {
            OutboxStats::add(&self.stats.delete_dropped, 1);
        }
    }
}

async fn remove_in_batches<R: OutboxRows>(
    rows: R,
    mut receiver: mpsc::Receiver<Uuid>,
    interval: Duration,
    max: usize,
    stats: Arc<OutboxStats>,
) {
    let mut batch = Vec::with_capacity(max);
    while let Some(first) = receiver.recv().await {
        batch.push(first);
        let flush_at = tokio::time::Instant::now() + interval;
        while batch.len() < max {
            let room = max - batch.len();
            match tokio::time::timeout_at(flush_at, receiver.recv_many(&mut batch, room)).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
        let count = batch.len() as u64;
        OutboxStats::add(&stats.delete_flushes, 1);
        match within(OUTBOX_RELAY_STEP_TIMEOUT, rows.remove(&batch)).await {
            Ok(_) => OutboxStats::add(&stats.deleted, count),
            Err(err) => {
                OutboxStats::add(&stats.delete_dropped, count);
                warn!(error = ?err, count, "Published electoral log events left in the outbox for the relay");
            }
        }
        batch.clear();
    }
}

/// Why an event was left to the relay without being published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftForRelay {
    /// The process already has as many deliveries in flight as allowed.
    PermitsExhausted,
    /// The process cannot deliver events, for example because it is not
    /// configured to.
    DeliveryUnavailable,
}

/// What happened to an accepted vote's event once dispatched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
    /// It is being published in the background.
    Started,
    /// It stays in the outbox for the relay.
    LeftForRelay(LeftForRelay),
}

/// Publishes stored events in the background, a bounded number at a time,
/// and has the confirmed ones removed.
pub struct OutboxDelivery<P> {
    publisher: Arc<P>,
    deleter: OutboxDeleter,
    permits: Arc<Semaphore>,
    timeout: Duration,
    stats: Arc<OutboxStats>,
}

impl<P: LogEventPublisher> OutboxDelivery<P> {
    pub fn new(
        publisher: Arc<P>,
        deleter: OutboxDeleter,
        settings: &DeliverySettings,
        stats: Arc<OutboxStats>,
    ) -> Self {
        OutboxDelivery {
            publisher,
            deleter,
            permits: Arc::new(Semaphore::new(settings.permits)),
            timeout: settings.timeout,
            stats,
        }
    }

    pub fn stats(&self) -> &Arc<OutboxStats> {
        &self.stats
    }

    /// Starts publishing an event and returns at once. On error or timeout
    /// the event stays in the outbox for the relay.
    pub fn dispatch(&self, event: PendingLogEvent) -> Dispatch {
        let Ok(permit) = self.permits.clone().try_acquire_owned() else {
            OutboxStats::add(&self.stats.permits_exhausted, 1);
            return Dispatch::LeftForRelay(LeftForRelay::PermitsExhausted);
        };
        OutboxStats::add(&self.stats.dispatched, 1);
        let publisher = self.publisher.clone();
        let deleter = self.deleter.clone();
        let stats = self.stats.clone();
        let timeout = self.timeout;
        tokio::spawn(async move {
            let _permit = permit;
            match within(timeout, async { publisher.publish(&event).await?.await }).await {
                Ok(()) => {
                    OutboxStats::add(&stats.delivered, 1);
                    deleter.remove(event.id);
                }
                Err(err) => {
                    OutboxStats::add(&stats.publish_failed, 1);
                    debug!(outbox_id = %event.id, error = ?err, "Electoral log event left in the outbox for the relay");
                }
            }
        });
        Dispatch::Started
    }
}

static DELIVERY: once_cell::sync::OnceCell<OutboxDelivery<AmqpPublisher>> =
    once_cell::sync::OnceCell::new();

fn configured_delivery() -> Result<&'static OutboxDelivery<AmqpPublisher>> {
    DELIVERY.get_or_try_init(|| {
        let settings = DeliverySettings::from_env()?;
        let stats = Arc::new(OutboxStats::default());
        let publisher = Arc::new(AmqpPublisher::new(event_queue()?, settings.timeout));
        let deleter = OutboxDeleter::start(HasuraOutboxRows, &settings, stats.clone());
        tokio::spawn(log_stats(stats.clone()));
        Ok(OutboxDelivery::new(publisher, deleter, &settings, stats))
    })
}

/// Dispatches an event stored in the outbox, after the transaction that stored
/// it commits, on the process's delivery configured from the environment.
pub fn dispatch_log_event(event: PendingLogEvent) -> Dispatch {
    match configured_delivery() {
        Ok(delivery) => delivery.dispatch(event),
        Err(err) => {
            error!(outbox_id = %event.id, error = ?err, "Electoral log event left in the outbox for the relay");
            Dispatch::LeftForRelay(LeftForRelay::DeliveryUnavailable)
        }
    }
}

/// What a relay run did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RelayReport {
    /// Events confirmed and removed.
    pub relayed: usize,
    /// Events RabbitMQ rejected or did not confirm in time, left in the
    /// outbox.
    pub unconfirmed: usize,
    /// Rows whose event could not be read, left in the outbox.
    pub unreadable: usize,
}

/// Publishes the outbox events older than `settings.delay`, oldest first,
/// in transactions of up to `settings.batch` rows, and removes those
/// RabbitMQ confirms. Rows are locked while they are published, so
/// concurrent relays take different events. A run stops when no rows are
/// left, when a batch has none confirmed, when a publish fails or when its
/// budget is spent; an event that is rejected or not confirmed in time stays
/// in the outbox for the next run, and the run fails once it is done.
pub async fn relay_log_events<P: LogEventPublisher>(
    client: &mut DbClient,
    publisher: &P,
    settings: &RelaySettings,
) -> Result<RelayReport> {
    let deadline = tokio::time::Instant::now()
        .checked_add(settings.budget)
        .with_context(|| format!("Relay budget of {:?} is too long", settings.budget))?;
    let mut report = RelayReport::default();
    let mut failure = None;
    while failure.is_none() && tokio::time::Instant::now() < deadline {
        let (transaction, rows) = within(OUTBOX_RELAY_STEP_TIMEOUT, async {
            let transaction = client.transaction().await?;
            let rows = transaction
                .query(
                    "SELECT id, input FROM sequent_backend.electoral_log_outbox \
                     WHERE created_at < now() - make_interval(secs => $1) \
                     ORDER BY created_at LIMIT $2 FOR UPDATE SKIP LOCKED",
                    &[&settings.delay.as_secs_f64(), &settings.batch],
                )
                .await
                .context("Error reading the electoral log outbox")?;
            Ok((transaction, rows))
        })
        .await?;
        let selected = rows.len();
        let mut events = Vec::with_capacity(selected);
        for row in rows {
            let id: Uuid = row.try_get(0)?;
            match serde_json::from_value::<LogEventInput>(row.try_get(1)?) {
                Ok(input) => events.push(PendingLogEvent { id, input }),
                Err(err) => {
                    report.unreadable += 1;
                    error!(outbox_id = %id, error = ?err, "Unreadable electoral log outbox event");
                }
            }
        }

        let mut confirmed = Vec::with_capacity(events.len());
        let mut waiting = FuturesUnordered::new();
        let mut events = events.into_iter();
        loop {
            if waiting.len() < settings.confirm_window && failure.is_none() {
                if let Some(event) = events.next() {
                    match tokio::time::timeout_at(deadline, publisher.publish(&event)).await {
                        Ok(Ok(confirm)) => waiting.push(async move { (event.id, confirm.await) }),
                        Ok(Err(err)) => failure = Some(err),
                        Err(_) => {
                            failure = Some(anyhow!(
                                "Relay budget of {:?} spent publishing",
                                settings.budget
                            ))
                        }
                    }
                    continue;
                }
            }
            match tokio::time::timeout_at(deadline, waiting.next()).await {
                Ok(Some((id, Ok(())))) => confirmed.push(id),
                Ok(Some((id, Err(err)))) => {
                    report.unconfirmed += 1;
                    debug!(outbox_id = %id, error = ?err, "Relayed electoral log event not confirmed");
                }
                Ok(None) => break,
                Err(_) => {
                    report.unconfirmed += waiting.len();
                    failure.get_or_insert_with(|| {
                        anyhow!(
                            "RabbitMQ did not confirm within the relay budget of {:?}",
                            settings.budget
                        )
                    });
                    break;
                }
            }
        }
        drop(waiting);

        within(OUTBOX_RELAY_STEP_TIMEOUT, async {
            transaction
                .execute(
                    "DELETE FROM sequent_backend.electoral_log_outbox WHERE id = ANY($1)",
                    &[&confirmed],
                )
                .await
                .context("Error removing published electoral log events from the outbox")?;
            transaction.commit().await?;
            Ok(())
        })
        .await?;
        report.relayed += confirmed.len();
        // A batch of which nothing was confirmed would be selected again.
        if selected < settings.batch as usize || confirmed.is_empty() {
            break;
        }
    }

    let oldest_age = oldest_outbox_age(client).await;
    if report != RelayReport::default() {
        info!(
            relayed = report.relayed,
            unconfirmed = report.unconfirmed,
            unreadable = report.unreadable,
            oldest_age_secs = ?oldest_age.as_ref().ok().and_then(|age| *age).map(|age| age.as_secs()),
            "Relayed electoral log events from the outbox"
        );
    }
    if let Ok(Some(age)) = oldest_age {
        if age > settings.delay.saturating_add(settings.budget) {
            warn!(
                oldest_age_secs = age.as_secs(),
                "Electoral log outbox events are waiting longer than a relay run"
            );
        }
    }
    match failure {
        Some(err) => Err(err.context(format!(
            "Relayed {} electoral log events before stopping",
            report.relayed
        ))),
        None if report.unconfirmed > 0 => Err(anyhow!(
            "RabbitMQ did not store {} of the relayed electoral log events",
            report.unconfirmed
        )),
        None => Ok(report),
    }
}

/// How long the oldest event has been waiting in the outbox.
async fn oldest_outbox_age(client: &DbClient) -> Result<Option<Duration>> {
    let row = within(OUTBOX_RELAY_STEP_TIMEOUT, async {
        client
            .query_one(
                "SELECT EXTRACT(EPOCH FROM now() - min(created_at))::float8 \
                     FROM sequent_backend.electoral_log_outbox",
                &[],
            )
            .await
            .context("Error reading the electoral log outbox age")
    })
    .await?;
    let seconds: Option<f64> = row.try_get(0)?;
    Ok(seconds.map(|seconds| Duration::from_secs_f64(seconds.max(0.0))))
}

static RELAY_PUBLISHER: tokio::sync::OnceCell<(AmqpPublisher, RelaySettings)> =
    tokio::sync::OnceCell::const_new();

/// Runs the relay against the configured database and broker. The broker
/// channel is opened first, so that reconnecting does not hold a database
/// client.
pub async fn relay_configured_log_events() -> Result<RelayReport> {
    let (publisher, settings) = RELAY_PUBLISHER
        .get_or_try_init(|| async {
            let settings = RelaySettings::from_env()?;
            Ok::<_, anyhow::Error>((
                AmqpPublisher::new(event_queue()?, settings.budget),
                settings,
            ))
        })
        .await?;
    let mut client = within(OUTBOX_RELAY_STEP_TIMEOUT, async {
        publisher.open().await?;
        get_hasura_pool()
            .await
            .get()
            .await
            .context("Error getting DB pool")
    })
    .await?;
    relay_log_events(&mut client, publisher, settings).await
}

#[cfg(test)]
#[path = "electoral_log_outbox_unit_tests.rs"]
mod unit_tests;

#[cfg(test)]
mod tests {
    use crate::tasks::electoral_log::{electoral_log_batch_dispatcher, relay_electoral_log_outbox};
    use celery::protocol::Message;

    fn expired(message: &Message) -> bool {
        message
            .headers
            .expires
            .is_some_and(|expires| expires <= chrono::Utc::now())
    }

    #[test]
    fn relay_taken_late_by_a_worker_still_runs() {
        let relay = Message::try_from(relay_electoral_log_outbox::new()).unwrap();
        // Control: the dispatcher's one-second expiry shows the check works.
        let dispatcher = Message::try_from(electoral_log_batch_dispatcher::new()).unwrap();
        // A worker busy with a long dispatcher run takes the relay later.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(expired(&dispatcher));
        assert!(!expired(&relay));
    }
}
