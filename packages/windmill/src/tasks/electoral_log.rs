// SPDX-FileCopyrightText: 2025 Eduardo Robles <edu@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::election_event::get_election_event_by_id;
use crate::services::celery_app::get_celery_app;
use crate::services::celery_app::get_celery_connection;
use crate::services::celery_app::Queue;
use crate::services::database::get_hasura_pool;
use crate::services::database::get_keycloak_pool;
use crate::services::database::PgConfig;
use crate::services::election_event_board::get_election_event_board;
use crate::services::electoral_log::ElectoralLog;
use crate::services::protocol_manager::{get_board_client, get_protocol_manager};
use crate::services::users::{get_user_area_id, get_username_by_id};
use crate::types::error::{Error, Result};
use anyhow::{anyhow, Context};
use b3::messages::message::Signer;
use celery::error::TaskError;
use deadpool_postgres::{Client as DbClient, Transaction};
use electoral_log::client::board_client::ElectoralLogMessage;
use electoral_log::messages::message::Message;
use electoral_log::messages::statement::StatementBody;
use immudb_rs::TxMode;
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::services::keycloak::get_event_realm;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use strand::backend::ristretto::RistrettoCtx;
use strand::signature::StrandSignaturePk;
use tracing::{error, event, info, instrument};

use lapin::{
    options::{
        BasicAckOptions, BasicGetOptions, BasicNackOptions, BasicPublishOptions,
        ConfirmSelectOptions, QueueDeclareOptions,
    },
    publisher_confirm::Confirmation,
    types::{AMQPValue, FieldTable},
    BasicProperties,
};

/// Classifies the type of an incoming log event.
///
/// Serializes as a plain string for wire compatibility:
/// - `Internal`            → `"internal"`
/// - `KeycloakEvent(s)`   → `s` (the raw Keycloak event type, e.g. `"LOGIN"`)
#[derive(Clone, Debug, PartialEq)]
pub enum LogMessageType {
    Internal,
    KeycloakEvent(String),
}

impl Serialize for LogMessageType {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            LogMessageType::Internal => serializer.serialize_str("internal"),
            LogMessageType::KeycloakEvent(event_type) => serializer.serialize_str(event_type),
        }
    }
}

impl<'de> Deserialize<'de> for LogMessageType {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Ok(match s.as_str() {
            "internal" => LogMessageType::Internal,
            _ => LogMessageType::KeycloakEvent(s),
        })
    }
}

/// Represents the typed content of a log event body.
///
/// Serializes as a plain string for wire compatibility:
/// - `Communications(msg)` → `"communications <msg>"`
/// - `Plain(s)`            → `s`
#[derive(Clone, Debug, PartialEq)]
pub enum LogEventBody {
    /// Body from a send-template action; contains the template message.
    Communications(String),
    /// Body from a standard Keycloak event; typically the error field or "null".
    Plain(String),
}

impl LogEventBody {
    pub fn as_raw(&self) -> String {
        match self {
            LogEventBody::Communications(msg) => format!("communications {}", msg),
            LogEventBody::Plain(s) => s.clone(),
        }
    }
}

impl Serialize for LogEventBody {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.as_raw())
    }
}

impl<'de> Deserialize<'de> for LogEventBody {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Ok(if let Some(msg) = s.strip_prefix("communications ") {
            LogEventBody::Communications(msg.trim().to_string())
        } else {
            LogEventBody::Plain(s)
        })
    }
}

/// Represents an incoming log event.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LogEventInput {
    pub election_event_id: String,
    pub message_type: LogMessageType,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub tenant_id: String,
    pub body: LogEventBody,
    /// How many times the event went back to the queue.
    #[serde(default)]
    pub attempts: u32,
    /// Unix time in seconds before which the dispatcher leaves the event in
    /// the queue.
    #[serde(default)]
    pub retry_at: Option<i64>,
}

/// Times an event whose board key can't be read goes back to the queue.
const MAX_REQUEUES: u32 = 10;
/// Seconds an event waits in the queue before the next attempt.
const REQUEUE_DELAY_SECONDS: i64 = 60;

/// The event to put back in the queue after a failed attempt, or `None` once
/// it was requeued `MAX_REQUEUES` times.
fn requeued_input(input: &LogEventInput, now: i64) -> Option<LogEventInput> {
    (input.attempts < MAX_REQUEUES).then(|| LogEventInput {
        attempts: input.attempts + 1,
        retry_at: Some(now + REQUEUE_DELAY_SECONDS),
        ..input.clone()
    })
}

/// Whether the dispatcher should leave the event in the queue for now.
fn is_waiting(input: &LogEventInput, now: i64) -> bool {
    input.retry_at.is_some_and(|retry_at| retry_at > now)
}

/// Parses the row an internal producer queued and returns its signed message,
/// checked with the election event's system key and with its unsigned metadata
/// bound to the statement (`ElectoralLogMessage::verified_message`).
fn verified_internal_message(
    input: &LogEventInput,
    system_pk: &StrandSignaturePk,
) -> anyhow::Result<Message> {
    let row: ElectoralLogMessage = deserialize_str(&input.body.as_raw())
        .with_context(|| "Error parsing input.body into a ElectoralLogMessage")?;
    row.verified_message(system_pk, &input.election_event_id)
}

/// The columns of a voter's log entries that the signed statement does not
/// carry, as the voter's Keycloak account holds them.
#[derive(Debug, Default, PartialEq)]
struct VoterAccount {
    username: Option<String>,
    area_id: Option<String>,
}

/// Reads the account of the user a verified internal message is bound to, if
/// it has one.
async fn read_voter_account(
    keycloak_transaction: &Transaction<'_>,
    realm: &str,
    message: &Message,
) -> anyhow::Result<Option<VoterAccount>> {
    let Some(user_id) = &message.user_id else {
        return Ok(None);
    };
    Ok(Some(VoterAccount {
        username: get_username_by_id(keycloak_transaction, realm, user_id)
            .await
            .with_context(|| "Error getting the voter's username")?,
        area_id: get_user_area_id(keycloak_transaction, realm, user_id)
            .await
            .with_context(|| "Error getting the voter's area")?,
    }))
}

/// Sets the `area_id` of a verified internal message, and the `username` of a
/// cast vote or cast vote error, from the account of its user, whose
/// `user_id` the statement binds. The queued values are unsigned and were
/// cleared when the message was verified; the producers read them from the
/// same account (the voter's token).
fn add_voter_columns(message: &mut Message, account: Option<VoterAccount>) {
    let Some(account) = account else {
        return;
    };
    message.area_id = account.area_id;
    if matches!(
        message.statement.body,
        StatementBody::CastVote(..) | StatementBody::CastVoteError(..)
    ) {
        message.username = account.username;
    }
}

/// The public key of the system signature on a board's internal rows.
async fn read_system_pk(
    hasura_tx: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    board_name: &str,
) -> anyhow::Result<StrandSignaturePk> {
    let protocol_manager = get_protocol_manager::<RistrettoCtx>(
        hasura_tx,
        tenant_id,
        Some(election_event_id),
        board_name,
    )
    .await
    .with_context(|| "Error getting protocol manager")?;
    StrandSignaturePk::from_sk(protocol_manager.get_signing_key())
        .with_context(|| "Error getting protocol manager public key")
}

/// An event that is not stored, and why.
type DeadLetter = (LogEventInput, String);

/// Puts the event in `requeued_events`, or in `dead_letters` once it was
/// requeued `MAX_REQUEUES` times.
fn requeue_or_dead_letter(
    input: &LogEventInput,
    err: &anyhow::Error,
    requeued_events: &mut Vec<LogEventInput>,
    dead_letters: &mut Vec<DeadLetter>,
) {
    match requeued_input(input, chrono::Utc::now().timestamp()) {
        Some(requeued) => requeued_events.push(requeued),
        None => {
            error!(
                tenant_id = %input.tenant_id,
                election_event_id = %input.election_event_id,
                "Dead-lettering electoral log event after {MAX_REQUEUES} attempts"
            );
            dead_letters.push((
                input.clone(),
                format!("Not stored after {MAX_REQUEUES} requeues: {err:#}"),
            ));
        }
    }
}

/// AMQP delivery mode that makes RabbitMQ store a message on disk.
const PERSISTENT_DELIVERY_MODE: u8 = 2;
/// Header of a dead-lettered event that says why it was not stored, so an
/// operator can tell, say, an entry whose signature does not verify (never to
/// be queued again) from one refused for a fixable reason.
const REJECTION_REASON_HEADER: &str = "x-electoral-log-rejection-reason";
/// The longest reason a dead letter carries; the error log has it whole.
const MAX_REJECTION_REASON_CHARS: usize = 4_000;

/// The message that keeps `input` in the dead-letter queue: an
/// `enqueue_electoral_log_event` body, as the dispatcher reads it, with its
/// requeues reset, so moving it back to the event queue retries it, and the
/// reason in a header.
fn dead_letter_message(
    input: &LogEventInput,
    reason: &str,
) -> anyhow::Result<(Vec<u8>, BasicProperties)> {
    let input = LogEventInput {
        attempts: 0,
        retry_at: None,
        ..input.clone()
    };
    let payload = serde_json::to_vec(&serde_json::json!([[], { "input": input }, {}]))
        .context("Error serializing a dead-lettered electoral log event")?;
    let mut headers = FieldTable::default();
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
    let properties = BasicProperties::default()
        .with_content_type("application/json".into())
        .with_delivery_mode(PERSISTENT_DELIVERY_MODE)
        .with_headers(headers);
    Ok((payload, properties))
}

/// Keeps a copy of each event that is not stored, with why, in the durable
/// electoral_log_dead_letter_queue, as release/10.x does, for an operator to
/// inspect and, if right, move back to the electoral_log_event_queue. The
/// dispatcher acknowledged these events before this task ran, so this queue is
/// their only copy.
async fn dead_letter_events(dead_letters: &[DeadLetter]) -> anyhow::Result<()> {
    if dead_letters.is_empty() {
        return Ok(());
    }
    let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
    let queue_name = Queue::ElectoralLogDeadLetter.queue_name(&slug);
    let channel = get_celery_connection()
        .await?
        .create_channel()
        .await
        .context("Error creating RabbitMQ channel")?;
    channel
        .queue_declare(
            &queue_name,
            QueueDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await
        .with_context(|| format!("Error declaring queue {queue_name}"))?;
    channel
        .confirm_select(ConfirmSelectOptions::default())
        .await
        .context("Error enabling publisher confirms")?;
    for (input, reason) in dead_letters {
        let (payload, properties) = dead_letter_message(input, reason)?;
        let confirmation = channel
            .basic_publish(
                "",
                &queue_name,
                BasicPublishOptions {
                    mandatory: true,
                    ..Default::default()
                },
                &payload,
                properties,
            )
            .await
            .context("Error publishing to the electoral log dead-letter queue")?
            .await
            .context("Error confirming the electoral log dead-letter publish")?;
        anyhow::ensure!(
            matches!(confirmation, Confirmation::Ack(None)),
            "RabbitMQ did not store the event in {queue_name}: {confirmation:?}"
        );
    }
    Ok(())
}

/// Enqueue the electoral log event.
/// This task is routed to the durable electoral_log_batch_queue.
#[instrument(skip_all, err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0)]
pub async fn enqueue_electoral_log_event(input: LogEventInput) -> Result<()> {
    // By calling this task, the event is enqueued into the electoral_log_batch_queue.
    Ok(())
}

/// Process a batch of electoral log events.
/// Uses a single Hasura transaction to fetch event details and group messages by board,
/// then for each board group, opens an immudb session/transaction to insert all messages.
#[instrument(skip_all, err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0)]
pub async fn process_electoral_log_events_batch(events: Vec<LogEventInput>) -> Result<()> {
    let mut messages_by_board: HashMap<String, Vec<ElectoralLogMessage>> = HashMap::new();

    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .with_context(|| "Error getting DB pool for batch processing")?;
    let hasura_tx = hasura_db_client
        .transaction()
        .await
        .with_context(|| "Error starting Hasura transaction")?;

    let mut keycloak_db_client: DbClient = get_keycloak_pool()
        .await
        .get()
        .await
        .with_context(|| "Error getting keycloak DB pool for batch processing")?;
    let keycloak_transaction = keycloak_db_client
        .transaction()
        .await
        .with_context(|| "Error starting keycloak transaction")?;

    let mut system_pks: HashMap<(String, String, String), StrandSignaturePk> = HashMap::new();
    // The dispatcher already acknowledged these events and this task doesn't
    // retry, so an event whose board key can't be read goes back to the queue
    // (a bounded number of times) instead of failing the batch and losing
    // every event in it.
    let mut requeued_events: Vec<LogEventInput> = Vec::new();
    // Events that will never be stored, kept in the dead-letter queue after
    // the board writes.
    let mut dead_letters: Vec<DeadLetter> = Vec::new();

    for input in events.iter() {
        let election_event =
            get_election_event_by_id(&hasura_tx, &input.tenant_id, &input.election_event_id)
                .await
                .with_context(|| "Error getting election event")?;

        let board_name = get_election_event_board(election_event.bulletin_board_reference.clone())
            .with_context(|| "Error getting election event board")?;

        let event_message = match &input.message_type {
            LogMessageType::Internal => {
                let cache_key = (
                    input.tenant_id.clone(),
                    election_event.id.clone(),
                    board_name.clone(),
                );
                let system_pk = match system_pks.get(&cache_key) {
                    Some(system_pk) => system_pk.clone(),
                    None => {
                        let system_pk = match read_system_pk(
                            &hasura_tx,
                            &input.tenant_id,
                            &election_event.id,
                            &board_name,
                        )
                        .await
                        {
                            Ok(system_pk) => system_pk,
                            Err(err) => {
                                error!(
                                    tenant_id = %input.tenant_id,
                                    election_event_id = %input.election_event_id,
                                    "Requeueing electoral log event: {err:?}"
                                );
                                requeue_or_dead_letter(
                                    input,
                                    &err,
                                    &mut requeued_events,
                                    &mut dead_letters,
                                );
                                continue;
                            }
                        };
                        system_pks.insert(cache_key, system_pk.clone());
                        system_pk
                    }
                };
                let mut message = match verified_internal_message(input, &system_pk) {
                    Ok(message) => message,
                    Err(err) => {
                        error!(
                            tenant_id = %input.tenant_id,
                            election_event_id = %input.election_event_id,
                            "Dead-lettering internal electoral log message: {err:?}"
                        );
                        dead_letters.push((input.clone(), format!("{err:#}")));
                        continue;
                    }
                };
                let realm = get_event_realm(&input.tenant_id, &input.election_event_id);
                let account =
                    match read_voter_account(&keycloak_transaction, &realm, &message).await {
                        Ok(account) => account,
                        Err(err) => {
                            error!(
                                tenant_id = %input.tenant_id,
                                election_event_id = %input.election_event_id,
                                "Requeueing electoral log event: {err:?}"
                            );
                            requeue_or_dead_letter(
                                input,
                                &err,
                                &mut requeued_events,
                                &mut dead_letters,
                            );
                            continue;
                        }
                    };
                add_voter_columns(&mut message, account);
                match ElectoralLogMessage::try_from(&message) {
                    Ok(message) => message,
                    Err(err) => {
                        error!(
                            tenant_id = %input.tenant_id,
                            election_event_id = %input.election_event_id,
                            "Dead-lettering internal electoral log message: {err:?}"
                        );
                        dead_letters.push((input.clone(), format!("{err:#}")));
                        continue;
                    }
                }
            }
            LogMessageType::KeycloakEvent(event_type) => {
                let user_id = input
                    .user_id
                    .clone()
                    .unwrap_or_else(|| "unknown_user".into());
                let username = input.username.clone();
                let realm = get_event_realm(&input.tenant_id, &input.election_event_id);
                let user_area_id = get_user_area_id(&keycloak_transaction, &realm, &user_id)
                    .await
                    .with_context(|| "Error getting user area id")?;
                let electoral_log = match ElectoralLog::new(
                    &hasura_tx,
                    &input.tenant_id,
                    Some(&election_event.id),
                    &board_name,
                )
                .await
                {
                    Ok(electoral_log) => electoral_log,
                    Err(err) => {
                        error!(
                            tenant_id = %input.tenant_id,
                            election_event_id = %input.election_event_id,
                            "Requeueing electoral log event: {err:?}"
                        );
                        requeue_or_dead_letter(
                            input,
                            &err,
                            &mut requeued_events,
                            &mut dead_letters,
                        );
                        continue;
                    }
                };

                if let LogEventBody::Communications(ref template_body) = input.body {
                    let send_template_msg = electoral_log
                        .build_send_template_message(
                            Some(template_body.clone()),
                            input.election_event_id.clone(),
                            Some(user_id.clone()),
                            username.clone(),
                            None,
                            user_area_id.clone(),
                        )
                        .with_context(|| "Error building send template message")?;
                    messages_by_board
                        .entry(board_name.clone())
                        .or_insert_with(Vec::new)
                        .push(send_template_msg);
                }

                electoral_log
                    .build_keycloak_event_message(
                        input.election_event_id.clone(),
                        event_type.clone(),
                        input.body.as_raw(),
                        Some(user_id.clone()),
                        username.clone(),
                        user_area_id,
                    )
                    .with_context(|| "Error building keycloak event message")?
            }
        };

        messages_by_board
            .entry(board_name.clone())
            .or_insert_with(Vec::new)
            .push(event_message);
    }

    hasura_tx
        .commit()
        .await
        .with_context(|| "Error committing Hasura transaction")?;

    for (board, messages) in messages_by_board.into_iter() {
        let mut board_client = get_board_client().await?;
        board_client.open_session(&board).await?;
        let immudb_tx = board_client.new_tx(TxMode::ReadWrite).await?;
        board_client
            .insert_electoral_log_messages_batch(&immudb_tx, &messages)
            .await
            .with_context(|| {
                format!(
                    "Error inserting batch electoral log messages for board {}",
                    board
                )
            })?;
        board_client
            .commit(&immudb_tx)
            .await
            .with_context(|| format!("Error committing immudb transaction for board {}", board))?;
        board_client.close_session().await?;
    }

    // After the verified rows are written, so a failed send can't drop them.
    // An event that can't be requeued is kept with the dead letters.
    if !requeued_events.is_empty() {
        let celery_app = get_celery_app().await;
        for input in requeued_events {
            if let Err(err) = celery_app
                .send_task(enqueue_electoral_log_event::new(input.clone()))
                .await
            {
                error!("Error requeueing electoral log event: {err:?}");
                dead_letters.push((input, format!("Requeue failed: {err:?}")));
            }
        }
    }
    if let Err(err) = dead_letter_events(&dead_letters).await {
        error!(
            count = dead_letters.len(),
            "Error dead-lettering electoral log events: {err:?}"
        );
        return Err(anyhow!(
            "Error dead-lettering {} electoral log events: {err:#}",
            dead_letters.len()
        )
        .into());
    }

    Ok(())
}

/// Dispatcher: repeatedly reads batches of messages from the electoral_log_batch_queue and dispatches them
/// to the processing task. Each batch is processed sequentially so that only a single batch is held in memory.
#[instrument(skip_all, err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(time_limit = 30, max_retries = 0, expires = 1)]
pub async fn electoral_log_batch_dispatcher() -> Result<()> {
    info!("starting electoral_log_batch_dispatcher");

    // Reuse the global AMQP connection.
    let connection_arc = get_celery_connection().await?;
    let channel = connection_arc
        .create_channel()
        .await
        .with_context(|| "Error creating RabbitMQ channel")?;

    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let queue_name = Queue::ElectoralLogEvent.queue_name(&slug);
    let _queue = channel
        .queue_declare(
            &queue_name,
            QueueDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await
        .with_context(|| "Error declaring electoral_log_batch_queue")?;

    // Get the batch size from PgConfig.
    let batch_size: usize = PgConfig::from_env()?.default_sql_batch_size.try_into()?;

    // Events that wait for their next attempt stay unacknowledged until the
    // loop is over, so this run doesn't read them again, and then go back to
    // the queue for the next run.
    let mut waiting_deliveries = Vec::new();
    let result = dispatch_batches(&channel, &queue_name, batch_size, &mut waiting_deliveries).await;
    for delivery in waiting_deliveries {
        channel
            .basic_nack(
                delivery.delivery_tag,
                BasicNackOptions {
                    requeue: true,
                    ..Default::default()
                },
            )
            .await
            .with_context(|| "Error returning a waiting event to the queue")?;
    }
    result?;
    info!("finishing electoral_log_batch_dispatcher");
    Ok(())
}

/// Reads the queue in batches until it is empty and dispatches each batch to
/// the processing task. Events that wait for a retry are left in
/// `waiting_deliveries`, unacknowledged.
async fn dispatch_batches(
    channel: &lapin::Channel,
    queue_name: &str,
    batch_size: usize,
    waiting_deliveries: &mut Vec<lapin::message::BasicGetMessage>,
) -> Result<()> {
    loop {
        info!("starting a new batch for queue {queue_name}, max batch_size={batch_size}");
        let now = chrono::Utc::now().timestamp();
        let mut batch_deliveries = Vec::with_capacity(batch_size);
        let mut fetched = 0;
        for _ in 0..batch_size {
            if let Some(delivery) = channel
                .basic_get(queue_name, BasicGetOptions { no_ack: false })
                .await?
            {
                info!("adding delivery element to batch_deliveries");
                fetched += 1;
                batch_deliveries.push(delivery);
            } else {
                info!("not adding to batch_deliveries, break");
                break;
            }
        }

        if fetched == 0 {
            info!("no more elements to process in queue");
            break;
        }
        info!(
            "deserializing {len} elements for this batch",
            len = batch_deliveries.len()
        );

        // Deserialize messages sequentially.
        let mut events = Vec::with_capacity(batch_deliveries.len());
        for delivery in std::mem::take(&mut batch_deliveries) {
            // Parse the raw message into a JSON value.
            let v: serde_json::Value = serde_json::from_slice(&delivery.data)
                .with_context(|| "Error parsing Celery message as JSON")?;
            // Expect the message to be an array.
            if let serde_json::Value::Array(arr) = v {
                if arr.len() < 2 {
                    return Err(
                        "Invalid message format: expected array with at least 2 elements".into(),
                    );
                }
                let payload = &arr[1];
                let input_value = payload
                    .get("input")
                    .ok_or_else(|| anyhow!("Missing 'input' field in message payload"))?;
                let event: LogEventInput = serde_json::from_value(input_value.clone())
                    .with_context(|| "Error deserializing LogEventInput from input field")?;
                if is_waiting(&event, now) {
                    waiting_deliveries.push(delivery);
                } else {
                    events.push(event);
                    batch_deliveries.push(delivery);
                }
            } else {
                return Err("Invalid message format: expected JSON array".into());
            }
        }

        if events.is_empty() {
            continue;
        }

        // Dispatch the processing task via the Celery app.
        let celery_app = crate::services::celery_app::get_celery_app().await;
        let celery_task = process_electoral_log_events_batch::new(events);
        info!("sending processing task for current batch");
        celery_app
            .send_task(celery_task)
            .await
            .with_context(|| "Error sending process_electoral_log_events_batch task")?;

        // Acknowledge all messages in the current batch.
        for delivery in batch_deliveries {
            channel
                .basic_ack(delivery.delivery_tag, BasicAckOptions::default())
                .await
                .with_context(|| "Error acknowledging message")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::insert_cast_vote::hash_voter_id;
    use electoral_log::messages::message::SigningData;
    use electoral_log::messages::newtypes::{
        CastVoteHash, ElectionIdString, EventIdString, PseudonymHash, PublicKeyDerB64,
        TenantIdString, VoterCountryString, VoterIpString,
    };
    use strand::hash::HashWrapper;
    use strand::serialization::{StrandDeserialize, StrandSerialize};
    use strand::signature::StrandSignatureSk;

    const EVENT_ID: &str = "event-id";

    fn queued_cast_vote(system_sk: &StrandSignatureSk) -> anyhow::Result<LogEventInput> {
        let signing_data = SigningData::new(system_sk.clone(), "voter-id", system_sk.clone());
        let message = Message::cast_vote_message(
            EventIdString(EVENT_ID.to_string()),
            ElectionIdString(Some("election-id".to_string())),
            PseudonymHash(HashWrapper::new(hash_voter_id("voter-id")?)),
            CastVoteHash::new([2; 64]),
            &signing_data,
            VoterIpString("ip".to_string()),
            VoterCountryString("country".to_string()),
            Some("voter-id".to_string()),
            Some("voter".to_string()),
            "area-id".to_string(),
        )?;
        let board_message: ElectoralLogMessage = (&message).try_into()?;
        Ok(LogEventInput {
            election_event_id: EVENT_ID.to_string(),
            message_type: LogMessageType::Internal,
            attempts: 0,
            retry_at: None,
            user_id: Some("voter-id".to_string()),
            username: Some("voter".to_string()),
            tenant_id: "tenant-id".to_string(),
            body: LogEventBody::Plain(serde_json::to_string(&board_message)?),
        })
    }

    #[test]
    fn internal_message_signed_with_the_event_key_is_accepted() -> anyhow::Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let input = queued_cast_vote(&system_sk)?;

        let message = verified_internal_message(&input, &system_pk)?;

        assert_eq!(message.statement.head.kind.to_string(), "CastVote");
        assert_eq!(message.user_id.as_deref(), Some("voter-id"));
        Ok(())
    }

    #[test]
    fn a_queued_cast_vote_takes_the_username_and_area_of_the_voter_account() -> anyhow::Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let mut input = queued_cast_vote(&system_sk)?;
        let mut row: ElectoralLogMessage = deserialize_str(&input.body.as_raw())?;
        let mut queued = Message::strand_deserialize(&row.message)?;
        queued.username = Some("other-voter".to_string());
        queued.area_id = Some("other-area-id".to_string());
        row.message = queued.strand_serialize()?;
        input.body = LogEventBody::Plain(serde_json::to_string(&row)?);
        let mut message = verified_internal_message(&input, &system_pk)?;
        assert_eq!(message.username, None);
        assert_eq!(message.area_id, None);

        add_voter_columns(
            &mut message,
            Some(VoterAccount {
                username: Some("voter".to_string()),
                area_id: Some("area-id".to_string()),
            }),
        );
        let row = ElectoralLogMessage::try_from(&message)?;

        assert_eq!(row.username.as_deref(), Some("voter"));
        assert_eq!(row.area_id.as_deref(), Some("area-id"));
        let stored = Message::strand_deserialize(&row.message)?;
        assert_eq!(stored.username.as_deref(), Some("voter"));
        assert_eq!(stored.area_id.as_deref(), Some("area-id"));
        Ok(())
    }

    #[test]
    fn a_voter_public_key_takes_only_the_area_of_the_voter_account() -> anyhow::Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let signing_data = SigningData::new(system_sk.clone(), "", system_sk.clone());
        let mut message = Message::voter_public_key_message(
            TenantIdString("tenant-id".to_string()),
            EventIdString(EVENT_ID.to_string()),
            PseudonymHash(HashWrapper::new(hash_voter_id("voter-id")?)),
            PublicKeyDerB64("pk".to_string()),
            &signing_data,
            Some("voter-id".to_string()),
            None,
            None,
        )?;

        add_voter_columns(
            &mut message,
            Some(VoterAccount {
                username: Some("voter".to_string()),
                area_id: Some("area-id".to_string()),
            }),
        );

        assert_eq!(message.username, None);
        assert_eq!(message.area_id.as_deref(), Some("area-id"));
        Ok(())
    }

    #[test]
    fn internal_message_signed_with_another_key_is_rejected() -> anyhow::Result<()> {
        let input = queued_cast_vote(&StrandSignatureSk::r#gen()?)?;
        let event_pk = StrandSignaturePk::from_sk(&StrandSignatureSk::r#gen()?)?;

        assert!(verified_internal_message(&input, &event_pk).is_err());
        Ok(())
    }

    #[test]
    fn internal_message_for_another_election_event_is_rejected() -> anyhow::Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let input = LogEventInput {
            election_event_id: "other-event-id".to_string(),
            ..queued_cast_vote(&system_sk)?
        };

        assert!(verified_internal_message(&input, &system_pk).is_err());
        Ok(())
    }

    #[test]
    fn internal_message_with_a_forged_voter_is_rejected() -> anyhow::Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let mut input = queued_cast_vote(&system_sk)?;
        let mut row: ElectoralLogMessage = deserialize_str(&input.body.as_raw())?;
        let mut message = Message::strand_deserialize(&row.message)?;
        message.user_id = Some("other-voter-id".to_string());
        row.message = message.strand_serialize()?;
        input.body = LogEventBody::Plain(serde_json::to_string(&row)?);

        assert!(verified_internal_message(&input, &system_pk).is_err());
        Ok(())
    }

    #[test]
    fn hash_voter_id_is_the_pseudonym_of_the_electoral_log() -> anyhow::Result<()> {
        assert_eq!(
            hash_voter_id("voter-id")?,
            electoral_log::messages::message::hash_voter_id("voter-id")?
        );
        Ok(())
    }

    fn queued_event(attempts: u32) -> LogEventInput {
        LogEventInput {
            election_event_id: EVENT_ID.to_string(),
            message_type: LogMessageType::Internal,
            attempts,
            retry_at: None,
            user_id: None,
            username: None,
            tenant_id: "tenant-id".to_string(),
            body: LogEventBody::Plain("body".to_string()),
        }
    }

    #[test]
    fn a_requeued_event_counts_its_attempts_and_waits() {
        let requeued = requeued_input(&queued_event(0), 1_000).unwrap();

        assert_eq!(requeued.attempts, 1);
        assert_eq!(requeued.retry_at, Some(1_000 + REQUEUE_DELAY_SECONDS));
        assert!(is_waiting(&requeued, 1_000));
        assert!(!is_waiting(&requeued, 1_000 + REQUEUE_DELAY_SECONDS));
    }

    #[test]
    fn an_event_out_of_requeues_is_dead_lettered_with_its_reason() {
        let (mut requeued, mut dead_letters) = (Vec::new(), Vec::new());

        requeue_or_dead_letter(
            &queued_event(MAX_REQUEUES - 1),
            &anyhow!("vault unavailable"),
            &mut requeued,
            &mut dead_letters,
        );
        assert_eq!(requeued.len(), 1);
        assert!(dead_letters.is_empty());

        requeue_or_dead_letter(
            &queued_event(MAX_REQUEUES),
            &anyhow!("vault unavailable"),
            &mut requeued,
            &mut dead_letters,
        );
        assert_eq!(requeued.len(), 1);
        assert_eq!(dead_letters.len(), 1);
        assert_eq!(
            dead_letters[0].1,
            format!("Not stored after {MAX_REQUEUES} requeues: vault unavailable")
        );
    }

    #[test]
    fn a_dead_letter_is_an_event_the_dispatcher_reads_again() -> anyhow::Result<()> {
        let event = LogEventInput {
            retry_at: Some(1_000),
            ..queued_event(MAX_REQUEUES)
        };

        let (payload, properties) = dead_letter_message(&event, &"x".repeat(5_000))?;

        let value: serde_json::Value = serde_json::from_slice(&payload)?;
        let read: LogEventInput = serde_json::from_value(value[1]["input"].clone())?;
        assert_eq!(read.attempts, 0);
        assert_eq!(read.retry_at, None);
        assert_eq!(read.election_event_id, event.election_event_id);
        assert_eq!(read.body, event.body);
        assert_eq!(properties.delivery_mode(), &Some(PERSISTENT_DELIVERY_MODE));
        let headers = properties.headers().clone().expect("headers");
        assert_eq!(
            headers
                .inner()
                .get(&lapin::types::ShortString::from(REJECTION_REASON_HEADER)),
            Some(&AMQPValue::LongString(
                "x".repeat(MAX_REJECTION_REASON_CHARS).into()
            ))
        );
        Ok(())
    }

    #[test]
    fn an_event_is_requeued_a_bounded_number_of_times() {
        assert!(requeued_input(&queued_event(MAX_REQUEUES - 1), 0).is_some());
        assert!(requeued_input(&queued_event(MAX_REQUEUES), 0).is_none());
    }

    #[test]
    fn an_event_without_attempts_in_the_queue_is_ready() -> anyhow::Result<()> {
        let json = r#"{"election_event_id":"e","message_type":"internal","user_id":null,"username":null,"tenant_id":"t","body":"b"}"#;
        let event: LogEventInput = serde_json::from_str(json)?;

        assert_eq!(event.attempts, 0);
        assert!(!is_waiting(&event, 0));
        Ok(())
    }
}
