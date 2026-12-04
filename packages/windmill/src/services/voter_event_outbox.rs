// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Voter events of accepted votes, for services outside the platform. When
//! the election event's `voter_events_policy` is `publish`, the vote's
//! transaction stores a row in `sequent_backend.voter_event_outbox`, so an
//! accepted vote always has its event. `relay_voter_event_outbox` then
//! publishes each event to the voter events queue and removes its row.
//!
//! The event's body is built when it is published, from committed data, so
//! `all_ballots_cast` counts every vote committed by then. Two votes of one
//! voter committed together can therefore both say that all ballots are
//! cast; consumers must tolerate that, and a redelivered event, by its
//! `event_id` or by their own key.

use crate::services::cast_votes::CastVoteStatus;
use crate::services::celery_app::{get_celery_connection, Queue};
use crate::services::database::get_hasura_pool;
use crate::services::electoral_log_outbox::within;
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::{Client as DbClient, Transaction};
use lapin::{
    options::{BasicPublishOptions, ConfirmSelectOptions, QueueDeclareOptions},
    publisher_confirm::Confirmation,
    types::FieldTable,
    BasicProperties, Connection,
};
use sequent_core::ballot::VoterEventsPolicy;
use sequent_core::types::hasura::core::ElectionEvent;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use strum_macros::{Display, EnumString};
use tracing::{info, warn};
use uuid::Uuid;

/// AMQP delivery mode that makes RabbitMQ store a message on disk.
const PERSISTENT_DELIVERY_MODE: u8 = 2;
const JSON_CONTENT_TYPE: &str = "application/json";
/// Most events one relay run publishes.
pub const VOTER_EVENT_RELAY_BATCH: i64 = 500;
/// Longest a relay run publishes. The events confirmed by then are removed
/// and the others are left to the next run.
pub const VOTER_EVENT_RELAY_PUBLISH_BUDGET: Duration = Duration::from_secs(30);
/// Longest a relay run waits for its connections, for its rows and for
/// removing the events it published.
pub const VOTER_EVENT_RELAY_STEP_TIMEOUT: Duration = Duration::from_secs(5);
/// An event whose vote has not become valid after this long is dropped: the
/// vote was discarded or never confirmed.
pub const VOTER_EVENT_MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// The kinds of voter event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString)]
pub enum VoterEventType {
    #[serde(rename = "vote_cast")]
    #[strum(serialize = "vote_cast")]
    VoteCast,
}

/// The message published to the voter events queue. It names the voter and
/// the election, never the area, the ballot or its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoterEvent {
    pub event_id: Uuid,
    #[serde(rename = "type")]
    pub event_type: VoterEventType,
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub election_id: Uuid,
    pub voter_id: String,
    pub username: Option<String>,
    pub cast_at: DateTime<Utc>,
    /// Whether the voter has a valid vote in every election with a published
    /// ballot style for their area.
    pub all_ballots_cast: bool,
}

/// Whether the election event publishes voter events. An event without the
/// policy, or whose presentation cannot be read, does not.
pub fn publishes_voter_events(election_event: &ElectionEvent) -> bool {
    election_event
        .get_presentation()
        .ok()
        .flatten()
        .and_then(|presentation| presentation.voter_events_policy)
        .unwrap_or_default()
        == VoterEventsPolicy::PUBLISH
}

/// Stores the event of a vote in the outbox, in the vote's transaction. The
/// ballot ID ties the row to that vote and no other of the voter; it is not
/// part of the published event.
pub async fn store_voter_event(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    area_id: &Uuid,
    voter_id: &str,
    username: &Option<String>,
    ballot_id: &str,
) -> Result<()> {
    transaction
        .execute(
            "INSERT INTO sequent_backend.voter_event_outbox \
             (tenant_id, election_event_id, election_id, area_id, voter_id, username, ballot_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[
                tenant_id,
                election_event_id,
                election_id,
                area_id,
                &voter_id,
                username,
                &ballot_id,
            ],
        )
        .await
        .context("Error storing the voter event in the outbox")?;
    Ok(())
}

/// What the relay does with an outbox row it takes.
#[derive(Debug, PartialEq, Eq)]
pub enum OutboxDecision {
    Publish(VoterEvent),
    /// The row's vote did not become valid; it is removed without an event.
    Drop,
}

struct OutboxRow {
    id: Uuid,
    tenant_id: Uuid,
    election_event_id: Uuid,
    election_id: Uuid,
    area_id: Uuid,
    voter_id: String,
    username: Option<String>,
    /// Status and time of the vote that stored the row, when it still exists.
    vote: Option<(String, DateTime<Utc>)>,
}

/// Builds the event of an outbox row from its own vote. Another vote of the
/// voter in the election, such as the one a revote replaces, never stands in
/// for it.
async fn decide(transaction: &Transaction<'_>, row: &OutboxRow) -> Result<OutboxDecision> {
    let valid = CastVoteStatus::Valid.to_string();
    let cast_at = match &row.vote {
        Some((status, cast_at)) if *status == valid => *cast_at,
        _ => return Ok(OutboxDecision::Drop),
    };
    // The elections the voter can vote in are those with a published ballot
    // style for their area, as the voting portal lists them.
    let all_ballots_cast: bool = transaction
        .query_one(
            "WITH required AS ( \
                 SELECT DISTINCT style.election_id \
                 FROM sequent_backend.ballot_style AS style \
                 JOIN sequent_backend.ballot_publication AS publication ON \
                     publication.id = style.ballot_publication_id AND \
                     publication.tenant_id = style.tenant_id AND \
                     publication.election_event_id = style.election_event_id \
                 WHERE style.tenant_id = $1 AND style.election_event_id = $2 \
                   AND style.area_id = $3 AND style.deleted_at IS NULL \
                   AND publication.is_generated IS TRUE \
                   AND publication.published_at IS NOT NULL \
                   AND publication.deleted_at IS NULL \
             ) \
             SELECT EXISTS (SELECT 1 FROM required) AND NOT EXISTS ( \
                 SELECT 1 FROM required WHERE NOT EXISTS ( \
                     SELECT 1 FROM sequent_backend.cast_vote AS vote \
                     WHERE vote.tenant_id = $1 AND vote.election_event_id = $2 \
                       AND vote.election_id = required.election_id \
                       AND vote.voter_id_string = $4 AND vote.status = $5))",
            &[
                &row.tenant_id,
                &row.election_event_id,
                &row.area_id,
                &row.voter_id,
                &valid,
            ],
        )
        .await
        .context("Error reading the voter's remaining elections")?
        .try_get(0)?;
    Ok(OutboxDecision::Publish(VoterEvent {
        event_id: row.id,
        event_type: VoterEventType::VoteCast,
        tenant_id: row.tenant_id,
        election_event_id: row.election_event_id,
        election_id: row.election_id,
        voter_id: row.voter_id.clone(),
        username: row.username.clone(),
        cast_at,
        all_ballots_cast,
    }))
}

/// Publishes an event to the voter events queue and returns once RabbitMQ has
/// stored it.
pub async fn publish_voter_event(
    connection: &Connection,
    queue: &str,
    event: &VoterEvent,
) -> Result<()> {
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
    let id = event.event_id.to_string();
    let confirmation = channel
        .basic_publish(
            "",
            queue,
            BasicPublishOptions {
                mandatory: true,
                ..Default::default()
            },
            &serde_json::to_vec(event)?,
            BasicProperties::default()
                .with_message_id(id.clone().into())
                .with_correlation_id(id.into())
                .with_type(event.event_type.to_string().into())
                .with_content_type(JSON_CONTENT_TYPE.into())
                .with_delivery_mode(PERSISTENT_DELIVERY_MODE),
        )
        .await
        .context("Error publishing the voter event")?
        .await
        .context("Error confirming the voter event publish")?;
    match confirmation {
        Confirmation::Ack(None) => Ok(()),
        other => Err(anyhow!(
            "RabbitMQ did not store the voter event in {queue}: {other:?}"
        )),
    }
}

/// Publishes the outbox events, oldest first, and removes them. A row is
/// taken once its vote is no longer in progress, or once it has waited
/// `max_wait`; rows that are still waiting are not selected, so they never
/// fill a run and hold back the events of valid votes. Rows are locked while
/// they are published, so concurrent relays take different events. Publishing stops at the first event that fails or that RabbitMQ
/// has not confirmed within `budget`; the events confirmed before it are
/// removed. Returns how many were published.
pub async fn relay_voter_events(
    client: &mut DbClient,
    connection: &Connection,
    queue: &str,
    max_wait: Duration,
    limit: i64,
    budget: Duration,
) -> Result<usize> {
    let (transaction, rows) = within(VOTER_EVENT_RELAY_STEP_TIMEOUT, async move {
        let transaction = client.transaction().await?;
        let rows = transaction
            .query(
                "SELECT outbox.id, outbox.tenant_id, outbox.election_event_id, \
                        outbox.election_id, outbox.area_id, outbox.voter_id, outbox.username, \
                        vote.status, vote.created_at \
                 FROM sequent_backend.voter_event_outbox AS outbox \
                 LEFT JOIN sequent_backend.cast_vote AS vote ON \
                     vote.tenant_id = outbox.tenant_id AND \
                     vote.election_event_id = outbox.election_event_id AND \
                     vote.election_id = outbox.election_id AND \
                     vote.voter_id_string = outbox.voter_id AND \
                     vote.ballot_id = outbox.ballot_id \
                 WHERE vote.status IS DISTINCT FROM $3 \
                    OR outbox.created_at < now() - make_interval(secs => $1) \
                 ORDER BY outbox.created_at LIMIT $2 FOR UPDATE OF outbox SKIP LOCKED",
                &[
                    &max_wait.as_secs_f64(),
                    &limit,
                    &CastVoteStatus::InProgress.to_string(),
                ],
            )
            .await
            .context("Error reading the voter event outbox")?;
        Ok((transaction, rows))
    })
    .await?;
    let deadline = tokio::time::Instant::now() + budget;
    let mut finished = Vec::with_capacity(rows.len());
    let mut published = 0usize;
    let mut failure = None;
    for row in rows {
        let row = OutboxRow {
            id: row.try_get(0)?,
            tenant_id: row.try_get(1)?,
            election_event_id: row.try_get(2)?,
            election_id: row.try_get(3)?,
            area_id: row.try_get(4)?,
            voter_id: row.try_get(5)?,
            username: row.try_get(6)?,
            vote: row
                .try_get::<_, Option<String>>(7)?
                .zip(row.try_get::<_, Option<DateTime<Utc>>>(8)?),
        };
        let step = async {
            match decide(&transaction, &row).await? {
                OutboxDecision::Publish(event) => {
                    publish_voter_event(connection, queue, &event).await?;
                    Ok(true)
                }
                OutboxDecision::Drop => Ok(false),
            }
        };
        match tokio::time::timeout_at(deadline, step).await {
            Ok(Ok(was_published)) => {
                if was_published {
                    published += 1;
                } else {
                    warn!(outbox_id = %row.id, "Voter event dropped: its vote did not become valid");
                }
                finished.push(row.id);
            }
            Ok(Err(err)) => {
                failure = Some(err);
                break;
            }
            Err(_) => {
                failure = Some(anyhow!(
                    "Voter event {} was not published within {budget:?}",
                    row.id
                ));
                break;
            }
        }
    }
    within(VOTER_EVENT_RELAY_STEP_TIMEOUT, async {
        transaction
            .execute(
                "DELETE FROM sequent_backend.voter_event_outbox WHERE id = ANY($1)",
                &[&finished],
            )
            .await
            .context("Error removing published voter events from the outbox")?;
        transaction.commit().await?;
        Ok(())
    })
    .await?;
    if published > 0 {
        info!("Relayed {published} voter events from the outbox");
    }
    match failure {
        Some(err) => Err(err.context(format!(
            "Relayed {published} voter events before a publish failed"
        ))),
        None => Ok(published),
    }
}

/// Runs the relay against the configured database and broker. The broker is
/// reached only when the outbox has rows, so an environment that publishes no
/// voter events pays one query per run.
pub async fn relay_configured_voter_events() -> Result<usize> {
    let mut client = within(VOTER_EVENT_RELAY_STEP_TIMEOUT, async {
        get_hasura_pool()
            .await
            .get()
            .await
            .context("Error getting DB pool")
    })
    .await?;
    let pending: bool = client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM sequent_backend.voter_event_outbox)",
            &[],
        )
        .await
        .context("Error reading the voter event outbox")?
        .try_get(0)?;
    if !pending {
        return Ok(0);
    }
    let connection = within(VOTER_EVENT_RELAY_STEP_TIMEOUT, get_celery_connection()).await?;
    let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
    relay_voter_events(
        &mut client,
        &connection,
        &Queue::VoterEvent.queue_name(&slug),
        VOTER_EVENT_MAX_WAIT,
        VOTER_EVENT_RELAY_BATCH,
        VOTER_EVENT_RELAY_PUBLISH_BUDGET,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn election_event(presentation: Option<serde_json::Value>) -> ElectionEvent {
        serde_json::from_value(json!({
            "id": "event",
            "tenant_id": "tenant",
            "encryption_protocol": "protocol",
            "is_archived": false,
            "presentation": presentation,
        }))
        .unwrap()
    }

    #[test]
    fn only_the_publish_policy_publishes_voter_events() {
        assert!(!publishes_voter_events(&election_event(None)));
        assert!(!publishes_voter_events(&election_event(Some(json!({})))));
        assert!(!publishes_voter_events(&election_event(Some(
            json!({"voter_events_policy": "disabled"})
        ))));
        assert!(publishes_voter_events(&election_event(Some(
            json!({"voter_events_policy": "publish"})
        ))));
        // A presentation that cannot be read must not refuse the vote.
        assert!(!publishes_voter_events(&election_event(Some(
            json!({"voter_events_policy": "unknown"})
        ))));
    }

    #[test]
    fn the_message_names_the_voter_and_the_election_only() {
        let event = VoterEvent {
            event_id: Uuid::nil(),
            event_type: VoterEventType::VoteCast,
            tenant_id: Uuid::nil(),
            election_event_id: Uuid::nil(),
            election_id: Uuid::nil(),
            voter_id: "voter".to_string(),
            username: Some("username".to_string()),
            cast_at: DateTime::parse_from_rfc3339("2026-01-02T03:04:05.678Z")
                .unwrap()
                .into(),
            all_ballots_cast: true,
        };
        let nil = Uuid::nil().to_string();
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({
                "event_id": nil,
                "type": "vote_cast",
                "tenant_id": nil,
                "election_event_id": nil,
                "election_id": nil,
                "voter_id": "voter",
                "username": "username",
                "cast_at": "2026-01-02T03:04:05.678Z",
                "all_ballots_cast": true,
            })
        );
        assert_eq!(VoterEventType::VoteCast.to_string(), "vote_cast");
    }
}
