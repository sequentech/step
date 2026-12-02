// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Turns the voter events of the queue into stored notifications. A message
//! is acknowledged only once every notification it produces is stored, so
//! stopping the notifier at any point loses none: the broker delivers the
//! message again and the notifications already stored are not duplicated.

use crate::metrics::Metrics;
use crate::registry::Registry;
use crate::store::Store;
use anyhow::{Context, Result};
use futures::StreamExt;
use lapin::options::{
    BasicAckOptions, BasicConsumeOptions, BasicNackOptions, BasicQosOptions, QueueDeclareOptions,
};
use lapin::types::FieldTable;
use lapin::{Connection, ConnectionProperties};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use tracing::{error, info, warn};
use uuid::Uuid;

const CONSUMER_TAG: &str = "notifier";
/// Pause before a message that could not be stored is taken again.
const REQUEUE_PAUSE: Duration = Duration::from_secs(1);

/// What the notifier itself reads of a voter event. The rest is the plugin's.
#[derive(Debug, Deserialize)]
struct EventScope {
    tenant_id: Uuid,
    election_event_id: Uuid,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Handled {
    /// The event's notifications are stored; this many were new.
    Stored(usize),
    /// The message is not a voter event and can never be handled.
    Unreadable,
}

/// Stores the notifications of one message. An error means nothing can be
/// said about the message yet: it must be delivered again.
pub async fn handle_event(
    body: &[u8],
    registry: &Registry,
    store: &Store,
    metrics: &Metrics,
) -> Result<Handled> {
    let (Ok(scope), Ok(event)) = (
        serde_json::from_slice::<EventScope>(body),
        serde_json::from_slice::<serde_json::Value>(body),
    ) else {
        return Ok(Handled::Unreadable);
    };
    let text = event.to_string();
    let mut stored = 0;
    for bound in registry.bindings_for(&scope.election_event_id) {
        let plugin = bound.plugin.clone();
        let (event_text, config) = (text.clone(), bound.config.clone());
        let key =
            tokio::task::spawn_blocking(move || plugin.notification_key(&event_text, &config))
                .await
                .context("The plugin call was interrupted")?;
        let key = match key {
            Ok(Some(key)) => key,
            Ok(None) => continue,
            Err(err) => {
                // A plugin that cannot read an event will not read it the
                // next time either; the queue must not stop behind it.
                error!(plugin = bound.plugin.name(), error = %format!("{err:#}"),
                    "The plugin failed on a voter event; no notification is stored");
                metrics.attempt(bound.plugin.name(), "plugin_error");
                continue;
            }
        };
        if store
            .insert(
                bound.plugin.name(),
                &scope.tenant_id,
                &scope.election_event_id,
                &key,
                &event,
                bound.retry_window,
            )
            .await?
        {
            metrics.notification_created(bound.plugin.name());
            stored += 1;
        }
    }
    Ok(Handled::Stored(stored))
}

/// Consumes the queue until the connection fails. `wake` is notified when a
/// notification is stored, so that delivery does not wait for its next poll.
pub async fn run(
    amqp_url: &str,
    queue: &str,
    prefetch: u16,
    registry: Arc<Registry>,
    store: Store,
    metrics: Arc<Metrics>,
    wake: Arc<Notify>,
) -> Result<()> {
    let connection = Connection::connect(amqp_url, ConnectionProperties::default())
        .await
        .context("Error connecting to RabbitMQ")?;
    let channel = connection.create_channel().await?;
    // Declared as the publisher declares it, so either side can start first.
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
        .basic_qos(prefetch, BasicQosOptions::default())
        .await?;
    let mut consumer = channel
        .basic_consume(
            queue,
            CONSUMER_TAG,
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await
        .with_context(|| format!("Error consuming queue {queue}"))?;
    info!(queue, "Consuming voter events");
    while let Some(delivery) = consumer.next().await {
        let delivery = delivery.context("Error receiving from RabbitMQ")?;
        match handle_event(&delivery.data, &registry, &store, &metrics).await {
            Ok(Handled::Stored(stored)) => {
                metrics.event_consumed();
                delivery.ack(BasicAckOptions::default()).await?;
                if stored > 0 {
                    wake.notify_one();
                }
            }
            Ok(Handled::Unreadable) => {
                metrics.event_rejected();
                warn!("Dropped a message that is not a voter event");
                delivery
                    .nack(BasicNackOptions {
                        requeue: false,
                        ..Default::default()
                    })
                    .await?;
            }
            Err(err) => {
                error!(error = %format!("{err:#}"), "Error storing a voter event's notifications");
                tokio::time::sleep(REQUEUE_PAUSE).await;
                delivery
                    .nack(BasicNackOptions {
                        requeue: true,
                        ..Default::default()
                    })
                    .await?;
            }
        }
    }
    anyhow::bail!("The RabbitMQ consumer ended")
}
