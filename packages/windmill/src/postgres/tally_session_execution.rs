// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::{
    ceremonies::{TallyCeremonyStatus, TallyRunReason, TallySessionDocuments},
    hasura::core::TallySessionExecution,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::row::Row;
use tracing::{event, instrument, Level};
use uuid::Uuid;

pub struct TallySessionExecutionWrapper(pub TallySessionExecution);

impl TryFrom<Row> for TallySessionExecutionWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        Ok(TallySessionExecutionWrapper(TallySessionExecution {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            created_at: item.get("created_at"),
            last_updated_at: item.get("last_updated_at"),
            labels: item.try_get("labels")?,
            annotations: item.try_get("annotations")?,
            current_message_id: item.try_get("current_message_id")?,
            tally_session_id: item.try_get::<_, Uuid>("tally_session_id")?.to_string(),
            session_ids: item.try_get("session_ids")?,
            status: item.try_get("status")?,
            results_event_id: item
                .try_get::<_, Option<Uuid>>("results_event_id")?
                .map(|val| val.to_string()),
            documents: item.try_get("documents")?,
            run_reason: item.try_get("run_reason")?,
        }))
    }
}

/// Inserts a new latest execution of the tally session: the run's status
/// and logs, its results, batches and documents, and why it ran.
#[instrument(skip(hasura_transaction, status), err)]
pub async fn insert_tally_session_execution(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    current_message_id: i32,
    tally_session_id: &str,
    status: Option<TallyCeremonyStatus>,
    results_event_id: Option<String>,
    session_ids: Option<Vec<i32>>,
    documents: Option<TallySessionDocuments>,
    run_reason: TallyRunReason,
) -> Result<TallySessionExecution> {
    let run_reason_value = run_reason.to_string();
    let json_status = match status {
        Some(value) => Some(serde_json::to_value(value)?),
        None => None,
    };
    let results_event_uuid = match results_event_id {
        Some(value) => Some(parse_uuid_v4(&value)?),
        None => None,
    };

    let documents_value = match documents {
        Some(docs) => Some(serde_json::to_value(docs)?),
        None => None,
    };

    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.tally_session_execution
                (tenant_id, election_event_id, current_message_id, tally_session_id, status, results_event_id, session_ids, documents, run_reason, created_at)
                VALUES(
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    $9,
                    -- `now()` is the transaction start time. Runtime readers
                    -- order these rows by `created_at`, so record the actual
                    -- insertion time after any state lock wait instead.
                    clock_timestamp()
                )
                RETURNING
                    *;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &current_message_id,
                &parse_uuid_v4(tally_session_id)?,
                &json_status,
                &results_event_uuid,
                &session_ids,
                &documents_value,
                &run_reason_value,
            ],
        )
        .await
        .context("Error inserting the tally session execution")?;

    let values: Vec<TallySessionExecution> = rows
        .into_iter()
        .map(|row| -> Result<TallySessionExecution> {
            row.try_into()
                .map(|res: TallySessionExecutionWrapper| -> TallySessionExecution { res.0 })
        })
        .collect::<Result<Vec<TallySessionExecution>>>()?;

    let Some(value) = values.first() else {
        return Err(anyhow!("Error inserting row"));
    };
    Ok(value.clone())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_tally_session_executions(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<TallySessionExecution>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.tally_session_execution
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    tally_session_id = $3
                ORDER BY created_at DESC NULLS LAST;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tally_session_id)?,
            ],
        )
        .await?;

    let elements: Vec<TallySessionExecution> = rows
        .into_iter()
        .map(|row| -> Result<TallySessionExecution> {
            row.try_into()
                .map(|res: TallySessionExecutionWrapper| -> TallySessionExecution { res.0 })
        })
        .collect::<Result<Vec<TallySessionExecution>>>()?;

    Ok(elements)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_last_tally_session_execution(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Option<TallySessionExecution>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.tally_session_execution
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    tally_session_id = $3
                ORDER BY created_at DESC NULLS LAST
                LIMIT 1;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tally_session_id)?,
            ],
        )
        .await?;

    let elements: Vec<TallySessionExecution> = rows
        .into_iter()
        .map(|row| -> Result<TallySessionExecution> {
            row.try_into()
                .map(|res: TallySessionExecutionWrapper| -> TallySessionExecution { res.0 })
        })
        .collect::<Result<Vec<TallySessionExecution>>>()?;

    Ok(elements.first().cloned())
}

pub async fn get_event_tally_session_executions(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<TallySessionExecution>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.tally_session_execution
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await?;

    let elements: Vec<TallySessionExecution> = rows
        .into_iter()
        .map(|row| -> Result<TallySessionExecution> {
            row.try_into()
                .map(|res: TallySessionExecutionWrapper| -> TallySessionExecution { res.0 })
        })
        .collect::<Result<Vec<TallySessionExecution>>>()?;

    Ok(elements)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_tally_session_execution_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_execution_id: &str,
) -> Result<Option<TallySessionDocuments>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT documents
                FROM sequent_backend.tally_session_execution
                WHERE tenant_id = $1
                  AND election_event_id = $2
                  AND id = $3;
            "#,
        )
        .await?;
    let row = hasura_transaction
        .query_opt(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tally_session_execution_id)?,
            ],
        )
        .await?;

    row.map(|row| {
        row.try_get::<_, Option<Value>>("documents")?
            .map(serde_json::from_value)
            .transpose()
            .map_err(anyhow::Error::from)
    })
    .transpose()
    .map(Option::flatten)
}

#[derive(Debug, Serialize)]
struct InsertableTallySessionExecution {
    id: Uuid,
    tenant_id: Uuid,
    election_event_id: Uuid,
    created_at: Option<DateTime<Local>>,
    last_updated_at: Option<DateTime<Local>>,
    labels: Option<Value>,
    annotations: Option<Value>,
    current_message_id: i32,
    tally_session_id: Uuid,
    session_ids: Option<Vec<i32>>,
    status: Option<Value>,
    results_event_id: Option<Uuid>,
}

#[instrument(err, skip(hasura_transaction, executions))]
pub async fn insert_many_tally_session_executions(
    hasura_transaction: &Transaction<'_>,
    executions: Vec<TallySessionExecution>,
) -> Result<Vec<TallySessionExecution>> {
    if executions.is_empty() {
        return Ok(vec![]);
    }

    let insertable: Vec<InsertableTallySessionExecution> = executions
        .into_iter()
        .map(|e| {
            Ok(InsertableTallySessionExecution {
                id: parse_uuid_v4(&e.id)?,
                tenant_id: parse_uuid_v4(&e.tenant_id)?,
                election_event_id: parse_uuid_v4(&e.election_event_id)?,
                created_at: e.created_at,
                last_updated_at: e.last_updated_at,
                labels: e.labels.clone(),
                annotations: e.annotations.clone(),
                current_message_id: e.current_message_id,
                tally_session_id: parse_uuid_v4(&e.tally_session_id)?,
                session_ids: e.session_ids.clone(),
                status: e.status.clone(),
                results_event_id: match e.results_event_id {
                    Some(ref id) => Some(parse_uuid_v4(id)?),
                    None => None,
                },
            })
        })
        .collect::<Result<_>>()?;

    let json_data = serde_json::to_value(&insertable)?;

    let sql = r#"
        WITH data AS (
            SELECT * FROM jsonb_to_recordset($1::jsonb) AS t(
                id UUID,
                tenant_id UUID,
                election_event_id UUID,
                created_at TIMESTAMPTZ,
                last_updated_at TIMESTAMPTZ,
                labels JSONB,
                annotations JSONB,
                current_message_id INTEGER,
                tally_session_id UUID,
                session_ids INTEGER[],
                status JSONB,
                results_event_id UUID
            )
        )
        INSERT INTO sequent_backend.tally_session_execution (
            id, tenant_id, election_event_id, created_at, last_updated_at,
            labels, annotations, current_message_id, tally_session_id,
            session_ids, status, results_event_id
        )
        SELECT
            id, tenant_id, election_event_id, created_at, last_updated_at,
            labels, annotations, current_message_id, tally_session_id,
            session_ids, status, results_event_id
        FROM data
        RETURNING *;
    "#;

    let statement = hasura_transaction.prepare(sql).await?;
    let rows = hasura_transaction.query(&statement, &[&json_data]).await?;

    let inserted = rows
        .into_iter()
        .map(|row| {
            let wrapper: TallySessionExecutionWrapper = row.try_into()?;
            Ok(wrapper.0)
        })
        .collect::<Result<Vec<TallySessionExecution>>>()?;

    Ok(inserted)
}

#[instrument(err, skip_all)]
pub async fn update_tally_session_execution_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_execution_id: &str,
    documents: TallySessionDocuments,
) -> Result<()> {
    println!(
        "Updating tally session execution documents:{:?}",
        &tally_session_execution_id
    );

    let documents_value = serde_json::to_value(documents)?;

    let statement = hasura_transaction
        .prepare(
            r#"
            UPDATE
                sequent_backend.tally_session_execution
            SET
                documents = $1
            WHERE
                id = $2 AND
                tenant_id = $3 AND
                election_event_id = $4;
        "#,
        )
        .await?;

    let _rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &documents_value,
                &parse_uuid_v4(tally_session_execution_id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(&election_event_id)?,
            ],
        )
        .await
        .map_err(|err| {
            anyhow!("Error running query update tally session execution documents: {err}")
        })?;

    Ok(())
}

/// Append a line to the logs of a tally session's latest execution, in place.
///
/// Takes the tally session lock. Writers that copy the latest execution's status into
/// a new execution must read it under the same lock, as post-tally does, or they drop
/// lines appended here in the meantime.
#[instrument(skip(hasura_transaction), err)]
pub async fn append_tally_session_log(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    log_text: &str,
) -> Result<()> {
    crate::postgres::tally_session::lock_tally_session_for_update(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    let execution = get_last_tally_session_execution(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?
    .context("Tally session has no execution to log to")?;
    let mut status: sequent_core::types::ceremonies::TallyCeremonyStatus = match execution.status {
        Some(value) => serde_json::from_value(value).context("Invalid tally session status")?,
        None => Default::default(),
    };
    status.logs.push(sequent_core::types::ceremonies::Log {
        created_date: sequent_core::services::date::ISO8601::to_string(
            &sequent_core::services::date::ISO8601::now(),
        ),
        log_text: log_text.to_string(),
    });
    status.logs = crate::services::ceremonies::serialize_logs::sort_logs(&status.logs);
    hasura_transaction
        .execute(
            r#"
            UPDATE sequent_backend.tally_session_execution
            SET status = $1
            WHERE id = $2 AND tenant_id = $3 AND election_event_id = $4
            "#,
            &[
                &serde_json::to_value(&status)?,
                &parse_uuid_v4(&execution.id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .context("Error appending tally session log")?;
    Ok(())
}
