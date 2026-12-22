// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::skip_unparseable_rows;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::scheduled_event::*;
use sequent_core::{
    serialization::deserialize_with_path::deserialize_value,
    types::scheduled_event::{EventProcessors, ScheduledEvent},
};
use serde_json::Value;
use std::str::FromStr;
use tokio_postgres::row::Row;
use tracing::instrument;
use uuid::Uuid;

pub struct ScheduledEventWrapper(pub ScheduledEvent);

impl TryFrom<Row> for ScheduledEventWrapper {
    type Error = anyhow::Error;

    #[instrument(skip_all, err)]
    fn try_from(item: Row) -> Result<Self> {
        let event_processors_js: Option<String> = item.try_get("event_processor")?;
        let event_processors: Option<EventProcessors> =
            if let Some(val) = event_processors_js {
                Some(EventProcessors::from_str(&val).map_err(|err| {
                    anyhow!("Error mapping {val:?} into an EventProcessor: {err:?}")
                })?)
            } else {
                None
            };

        let cron_config_js: Option<Value> = item
            .try_get("cron_config")
            .map_err(|err| anyhow!("Error deserializing cron_config: {err}"))?;
        let cron_config: Option<CronConfig> = cron_config_js
            .map(|val| deserialize_value(val))
            .transpose()?;

        Ok(ScheduledEventWrapper(ScheduledEvent {
            id: item
                .try_get::<_, Uuid>("id")
                .map_err(|err| anyhow!("Error deserializing id: {err}"))?
                .to_string(),
            tenant_id: item
                .try_get::<_, Option<Uuid>>("tenant_id")
                .map_err(|err| anyhow!("Error deserializing tenant_id: {err}"))?
                .map(|val| val.to_string()),
            election_event_id: item
                .try_get::<_, Option<Uuid>>("election_event_id")
                .map_err(|err| anyhow!("Error deserializing election_event_id: {err}"))?
                .map(|val| val.to_string()),
            created_at: item
                .try_get("created_at")
                .context("Error deserializing created_at")?,
            stopped_at: item
                .try_get("stopped_at")
                .context("Error deserializing stopped_at")?,
            archived_at: item
                .try_get("archived_at")
                .context("Error deserializing archived_at")?,
            labels: item
                .try_get("labels")
                .context("Error deserializing labels")?,
            annotations: item
                .try_get("annotations")
                .context("Error deserializing annotations")?,
            event_processor: event_processors,
            cron_config: cron_config,
            event_payload: item
                .try_get("event_payload")
                .context("Error deserializing event_payload")?,
            task_id: item
                .try_get("task_id")
                .context("Error deserializing task_id")?,
        }))
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn find_all_active_events(
    hasura_transaction: &Transaction<'_>,
) -> Result<Vec<ScheduledEvent>> {
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM "sequent_backend".scheduled_event
            WHERE
                stopped_at IS NULL
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[])
        .await
        .map_err(|err| anyhow!("Error running the find_all_active_events query: {err}"))?;

    let scheduled_events = skip_unparseable_rows(rows.into_iter().map(|row| {
        let id = row
            .try_get::<_, Uuid>("id")
            .map(|id| id.to_string())
            .unwrap_or_default();
        ScheduledEventWrapper::try_from(row)
            .map(|res| res.0)
            .with_context(|| format!("Skipping scheduled_event id={id}"))
    }));
    Ok(scheduled_events)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn find_scheduled_event_by_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Option<String>,
    election_event_id: Option<String>,
    id: &str,
) -> Result<Option<ScheduledEvent>> {
    let tenant_uuid: Option<uuid::Uuid> = match tenant_id {
        Some(ref tenant_id) => {
            Some(parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?)
        }
        None => None,
    };
    let election_event_uuid: Option<uuid::Uuid> = match election_event_id {
        Some(ref election_event_id) => Some(
            parse_uuid_v4(election_event_id)
                .with_context(|| "Error parsing election_event_id as UUID")?,
        ),
        None => None,
    };
    let id_uuid: uuid::Uuid = parse_uuid_v4(id).with_context(|| "Error parsing id as UUID")?;

    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM "sequent_backend".scheduled_event
            WHERE
                (tenant_id = $1 OR $1 IS NULL)
                AND (election_event_id = $2 OR $2 IS NULL)
                AND id = $3
                AND stopped_at IS NULL
                AND archived_at IS NULL
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&tenant_uuid, &election_event_uuid, &id_uuid])
        .await
        .map_err(|err| anyhow!("Error running the find_scheduled_event_by_id query: {err}"))?;

    let scheduled_events = rows
        .into_iter()
        .map(|row| -> Result<ScheduledEvent> {
            row.try_into()
                .map(|res: ScheduledEventWrapper| -> ScheduledEvent { res.0 })
        })
        .collect::<Result<Vec<ScheduledEvent>>>()
        .with_context(|| "Error converting rows into ScheduledEvent")?;

    Ok(scheduled_events.get(0).cloned())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn find_scheduled_event_by_task_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    task_id: &str,
) -> Result<Option<ScheduledEvent>> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM "sequent_backend".scheduled_event
            WHERE
                tenant_id = $1
                AND election_event_id = $2
                AND task_id = $3
                AND archived_at IS NULL
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error running the find_scheduled_event_by_task_id query: {err}"))?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&tenant_uuid, &election_event_uuid, &task_id])
        .await
        .map_err(|err| anyhow!("Error running the find_scheduled_event_by_task_id query: {err}"))?;

    let scheduled_events = rows
        .into_iter()
        .map(|row| -> Result<ScheduledEvent> {
            row.try_into()
                .map(|res: ScheduledEventWrapper| -> ScheduledEvent { res.0 })
        })
        .collect::<Result<Vec<ScheduledEvent>>>()
        .with_context(|| "Error converting rows into ScheduledEvent")?;

    Ok(scheduled_events.get(0).cloned())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn stop_scheduled_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
) -> Result<()> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: uuid::Uuid =
        parse_uuid_v4(id).with_context(|| "Error parsing election_event_id as UUID")?;

    let statement = hasura_transaction
        .prepare(
            r#"
            UPDATE
                "sequent_backend".scheduled_event
            SET
                stopped_at = NOW()
            WHERE
                tenant_id = $1
                AND id = $2
                AND stopped_at IS NULL
            "#,
        )
        .await?;

    let _rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&tenant_uuid, &id_uuid])
        .await
        .map_err(|err| anyhow!("Error running the stop_scheduled_event query: {err}"))?;

    Ok(())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn archive_scheduled_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
) -> Result<()> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: uuid::Uuid =
        parse_uuid_v4(id).with_context(|| "Error parsing election_event_id as UUID")?;

    let statement = hasura_transaction
        .prepare(
            r#"
            UPDATE
                "sequent_backend".scheduled_event
            SET
                stopped_at = NOW(),
                archived_at = NOW()
            WHERE
                tenant_id = $1
                AND id = $2
            "#,
        )
        .await?;

    let _rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&tenant_uuid, &id_uuid])
        .await
        .map_err(|err| anyhow!("Error running the archive_scheduled_event query: {err}"))?;

    Ok(())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn update_scheduled_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
    cron_config: CronConfig,
    voting_channels: Option<&Vec<sequent_core::ballot::VotingStatusChannel>>,
    task_id: Option<&str>,
) -> Result<u64> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: uuid::Uuid =
        parse_uuid_v4(id).with_context(|| "Error parsing election_event_id as UUID")?;

    let cron_config_js: Value = serde_json::to_value(cron_config)?;

    let statement = hasura_transaction
        .prepare(
            r#"
            UPDATE
                "sequent_backend".scheduled_event
            SET
                cron_config = $3,
                task_id = COALESCE($5, task_id),
                event_payload = CASE WHEN $4::jsonb IS NULL THEN event_payload
                    ELSE COALESCE(event_payload, '{}'::jsonb) || jsonb_build_object('voting_channels', $4::jsonb) END
            WHERE
                tenant_id = $1
                AND id = $2
                AND stopped_at IS NULL
                AND archived_at IS NULL
            "#,
        )
        .await?;

    let updated = hasura_transaction
        .execute(
            &statement,
            &[
                &tenant_uuid,
                &id_uuid,
                &cron_config_js,
                &voting_channels.map(serde_json::to_value).transpose()?,
                &task_id,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error running the update_scheduled_event query: {err}"))?;

    Ok(updated)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn insert_scheduled_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    event_processor: EventProcessors,
    task_id: &str,
    cron_config: CronConfig,
    event_payload: Value,
) -> Result<ScheduledEvent> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;
    let cron_config_js: Value = serde_json::to_value(cron_config)?;
    let event_processor_s = event_processor.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    "sequent_backend".scheduled_event
                (
                    tenant_id,
                    election_event_id,
                    created_at,
                    event_processor,
                    cron_config,
                    task_id,
                    event_payload
                )
                VALUES (
                    $1,
                    $2,
                    NOW(),
                    $3,
                    $4,
                    $5,
                    $6
                )
                RETURNING
                    id,
                    tenant_id,
                    election_event_id,
                    created_at,
                    stopped_at,
                    archived_at,
                    labels,
                    annotations,
                    event_processor,
                    cron_config,
                    event_payload,
                    task_id;
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing scheduled event statement: {}", err))?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &tenant_uuid,
                &election_event_uuid,
                &event_processor_s,
                &cron_config_js,
                &task_id,
                &event_payload,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting scheduled event: {}", err))?;

    let rows: Vec<ScheduledEvent> = rows
        .into_iter()
        .map(|row| -> Result<ScheduledEvent> {
            row.try_into()
                .map(|res: ScheduledEventWrapper| -> ScheduledEvent { res.0 })
        })
        .collect::<Result<Vec<ScheduledEvent>>>()
        .map_err(|err| anyhow!("Error deserializing scheduled event: {}", err))?;

    if 1 == rows.len() {
        Ok(rows[0].clone())
    } else {
        Err(anyhow!("Unexpected rows affected {}", rows.len()))
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn find_scheduled_event_by_election_event_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<ScheduledEvent>> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM "sequent_backend".scheduled_event
            WHERE
                tenant_id = $1
                AND election_event_id = $2
                AND archived_at IS NULL
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error running the find_scheduled_event_by_task_id query: {err}"))?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&tenant_uuid, &election_event_uuid])
        .await
        .map_err(|err| anyhow!("Error running the find_scheduled_event_by_task_id query: {err}"))?;

    let scheduled_events = rows
        .into_iter()
        .map(|row| -> Result<ScheduledEvent> {
            row.try_into()
                .map(|res: ScheduledEventWrapper| -> ScheduledEvent { res.0 })
        })
        .collect::<Result<Vec<ScheduledEvent>>>()
        .with_context(|| "Error converting rows into ScheduledEvent")?;

    Ok(scheduled_events)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn find_scheduled_event_by_election_event_id_and_event_processor(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    event_processor: &str,
) -> Result<Vec<ScheduledEvent>> {
    let tenant_uuid: uuid::Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM "sequent_backend".scheduled_event
            WHERE
                tenant_id = $1
                AND election_event_id = $2
                AND event_processor = $3
                AND archived_at IS NULL
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error running the find_scheduled_event_by_task_id query: {err}"))?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&tenant_uuid, &election_event_uuid])
        .await
        .map_err(|err| anyhow!("Error running the find_scheduled_event_by_task_id query: {err}"))?;

    let scheduled_events = rows
        .into_iter()
        .map(|row| -> Result<ScheduledEvent> {
            row.try_into()
                .map(|res: ScheduledEventWrapper| -> ScheduledEvent { res.0 })
        })
        .collect::<Result<Vec<ScheduledEvent>>>()
        .with_context(|| "Error converting rows into ScheduledEvent")?;

    Ok(scheduled_events)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn insert_new_scheduled_event(
    hasura_transaction: &Transaction<'_>,
    new_event: ScheduledEvent,
) -> Result<ScheduledEvent> {
    let tenant_uuid: Option<uuid::Uuid> = match new_event.tenant_id {
        Some(ref tenant_id) => {
            Some(parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?)
        }
        None => None,
    };
    let election_event_uuid: Option<uuid::Uuid> = match new_event.election_event_id {
        Some(ref election_event_id) => Some(
            parse_uuid_v4(election_event_id)
                .with_context(|| "Error parsing election_event_id as UUID")?,
        ),
        None => None,
    };
    let cron_config_js: Option<Value> = new_event
        .cron_config
        .map(|config| serde_json::to_value(config))
        .transpose()?;
    let event_processor_s: Option<String> = new_event
        .event_processor
        .map(|processor| processor.to_string());

    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    "sequent_backend".scheduled_event
                (
                    id,
                    tenant_id,
                    election_event_id,
                    created_at,
                    stopped_at,
                    archived_at,
                    labels,
                    annotations,
                    event_processor,
                    cron_config,
                    event_payload,
                    task_id
                )
                VALUES (
                    $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12
                )
                RETURNING
                    *
            "#,
        )
        .await
        .map_err(|err| {
            anyhow!(
                "Error preparing insert_new_scheduled_event statement: {}",
                err
            )
        })?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(&new_event.id).with_context(|| "Error parsing id as UUID")?,
                &tenant_uuid,
                &election_event_uuid,
                &new_event.created_at,
                &new_event.stopped_at,
                &new_event.archived_at,
                &new_event.labels,
                &new_event.annotations,
                &event_processor_s,
                &cron_config_js,
                &new_event.event_payload,
                &new_event.task_id,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting new scheduled event: {}", err))?;

    let rows: Vec<ScheduledEvent> = rows
        .into_iter()
        .map(|row| -> Result<ScheduledEvent> {
            row.try_into()
                .map(|res: ScheduledEventWrapper| -> ScheduledEvent { res.0 })
        })
        .collect::<Result<Vec<ScheduledEvent>>>()
        .map_err(|err| anyhow!("Error deserializing new scheduled event: {}", err))?;

    if rows.len() == 1 {
        Ok(rows[0].clone())
    } else {
        Err(anyhow!(
            "Unexpected number of rows affected: {}",
            rows.len()
        ))
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn lock_scheduling_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<()> {
    let rows = hasura_transaction.query(
        "SELECT id FROM sequent_backend.election_event WHERE tenant_id = $1 AND id = $2 FOR NO KEY UPDATE",
        &[&parse_uuid_v4(tenant_id)?, &parse_uuid_v4(election_event_id)?],
    ).await?;
    if rows.len() != 1 {
        return Err(anyhow!("Election event not found"));
    }
    Ok(())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn rename_scheduled_event_task(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
    task_id: &str,
) -> Result<()> {
    hasura_transaction.execute(
        "UPDATE sequent_backend.scheduled_event SET task_id = $3 WHERE tenant_id = $1 AND id = $2 AND archived_at IS NULL AND task_id IS DISTINCT FROM $3",
        &[&parse_uuid_v4(tenant_id)?, &parse_uuid_v4(id)?, &task_id],
    ).await?;
    Ok(())
}
