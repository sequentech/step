// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::database::get_hasura_pool;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::services::date::ISO8601;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::{
    ceremonies::Log,
    hasura::{core::TasksExecution, extra::TasksExecutionStatus},
};
use serde_json::value::Value;
use std::collections::HashMap;
use tokio_postgres::row::Row;
use tracing::{event, instrument, Level};
use uuid::Uuid;

pub struct TasksExecutionWrapper(pub TasksExecution);

// implements a conversion from a database row to that TasksExecutionWrapper structure
impl TryFrom<Row> for TasksExecutionWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        Ok(TasksExecutionWrapper(TasksExecution {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item
                .try_get::<_, Option<Uuid>>("election_event_id")?
                .map(|uuid| uuid.to_string()),
            name: item.try_get::<_, String>("name")?.to_string(),
            task_type: item.try_get::<_, String>("type")?.to_string(),
            execution_status: item.try_get::<_, String>("execution_status")?.to_string(),
            created_at: item.get("created_at"),
            start_at: item.get("start_at"),
            end_at: item.get("end_at"),
            annotations: item.try_get("annotations")?,
            labels: item.try_get("labels")?,
            logs: item.try_get("logs")?,
            executed_by_user: item.try_get::<_, String>("executed_by_user")?.to_string(),
        }))
    }
}

#[instrument(skip(annotations, labels, logs), err)]
pub async fn insert_tasks_execution(
    tenant_id: &str,
    election_event_id: Option<&str>,
    name: &str,
    task_type: &str,
    execution_status: TasksExecutionStatus,
    annotations: Option<Value>,
    labels: Option<Value>,
    logs: Option<Value>,
    executed_by_user: &str,
) -> Result<TasksExecution> {
    insert_tasks_execution_with_participation(
        tenant_id,
        election_event_id,
        name,
        task_type,
        execution_status,
        annotations,
        labels,
        logs,
        executed_by_user,
        None,
    )
    .await
}

/// The final argument is server-derived and never comes from public annotations.
pub async fn insert_tasks_execution_with_participation(
    tenant_id: &str,
    election_event_id: Option<&str>,
    name: &str,
    task_type: &str,
    execution_status: TasksExecutionStatus,
    annotations: Option<Value>,
    labels: Option<Value>,
    logs: Option<Value>,
    executed_by_user: &str,
    participation_authorization: Option<Value>,
) -> Result<TasksExecution> {
    let db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| anyhow!("Error getting hasura db pool: {err}"))?;

    let tenant_uuid =
        parse_uuid_v4(tenant_id).map_err(|err| anyhow!("Error parsing tenant UUID: {}", err))?;

    let election_event_uuid = if let Some(event_id) = election_event_id {
        if !event_id.is_empty() {
            Some(
                parse_uuid_v4(event_id)
                    .map_err(|err| anyhow!("Error parsing election event UUID: {}", err))?,
            )
        } else {
            None
        }
    } else {
        None
    };

    let statement = db_client
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.tasks_execution
                (tenant_id, election_event_id, name, type, execution_status, annotations, labels, logs, executed_by_user, participation_authorization)
                VALUES (
                    $1, $2, $3, $4, $5, $6, $7, $8, $9, $10
                )
                RETURNING
                    *;
            "#,
        )
        .await?;

    let row = db_client
        .query_one(
            &statement,
            &[
                &tenant_uuid,
                &election_event_uuid,
                &name,
                &task_type,
                &execution_status.to_string(),
                &annotations,
                &labels,
                &logs,
                &executed_by_user,
                &participation_authorization,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting task execution: {}", err))?;

    // Convert the resulting row into `TasksExecution` struct
    let task_execution: TasksExecution = row
        .try_into()
        .map(|wrapper: TasksExecutionWrapper| wrapper.0)
        .context("Error converting database row to TasksExecution")?;

    Ok(task_execution)
}

pub async fn update_task_execution_status(
    tenant_id: &str,
    task_execution_id: &str,
    new_status: TasksExecutionStatus,
    new_logs: Option<Value>,
    annotations: Value,
) -> Result<()> {
    let db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .context("Failed to get database client from pool")?;

    let task_execution_uuid =
        parse_uuid_v4(task_execution_id).context("Failed to parse task_execution_id as UUID")?;

    let tenant_uuid = parse_uuid_v4(tenant_id).context("Failed to parse tenant_id as UUID")?;

    let statement = db_client
        .prepare(
            r#"
            UPDATE sequent_backend.tasks_execution
            SET 
                execution_status = $1,
                logs = $2,
                end_at = CASE
                    WHEN $1 != 'IN_PROGRESS' THEN now()
                    ELSE end_at
                END,
                    annotations = COALESCE(annotations, '{}'::jsonb) || $3::jsonb
            WHERE
                id = $4 AND
                tenant_id = $5;
            "#,
        )
        .await
        .context("Failed to prepare SQL statement")?;

    // Execute the update statement
    db_client
        .execute(
            &statement,
            &[
                &new_status.to_string(),
                &new_logs,
                &annotations,
                &task_execution_uuid,
                &tenant_uuid,
            ],
        )
        .await
        .context("Failed to execute update task execution status query")?;

    Ok(())
}

/// Performs a terminal status transition only while the task is still
/// active. Duplicate or late deliveries must never change a terminal export
/// from SUCCESS back to FAILED (or overwrite its document annotation).
pub async fn update_task_execution_status_if_in_progress(
    tenant_id: &str,
    task_execution_id: &str,
    new_status: TasksExecutionStatus,
    new_logs: Option<Value>,
    annotations: Option<Value>,
) -> Result<bool> {
    let db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .context("Failed to get database client from pool")?;
    let task_execution_uuid =
        parse_uuid_v4(task_execution_id).context("Failed to parse task_execution_id as UUID")?;
    let tenant_uuid = parse_uuid_v4(tenant_id).context("Failed to parse tenant_id as UUID")?;

    let statement = db_client
        .prepare(
            r#"
            UPDATE sequent_backend.tasks_execution
            SET
                execution_status = $1,
                logs = $2,
                end_at = now(),
                annotations = CASE WHEN $3::jsonb IS NULL THEN annotations
                                   ELSE COALESCE(annotations, '{}'::jsonb) || $3::jsonb END
            WHERE
                id = $4 AND
                tenant_id = $5 AND
                execution_status = 'IN_PROGRESS';
            "#,
        )
        .await
        .context("Failed to prepare conditional task update")?;

    let updated_rows = db_client
        .execute(
            &statement,
            &[
                &new_status.to_string(),
                &new_logs,
                &annotations,
                &task_execution_uuid,
                &tenant_uuid,
            ],
        )
        .await
        .context("Failed to conditionally update task status")?;

    Ok(updated_rows == 1)
}

/// Merges task annotations using an existing Hasura transaction.
///
/// This is used by workflows that must commit their durable retry state in
/// the same transaction as the resource produced by the task.
pub async fn merge_task_execution_annotations(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    task_execution_id: &str,
    annotations: &Value,
) -> Result<()> {
    let task_execution_uuid =
        parse_uuid_v4(task_execution_id).context("Failed to parse task_execution_id as UUID")?;
    let tenant_uuid = parse_uuid_v4(tenant_id).context("Failed to parse tenant_id as UUID")?;

    let statement = hasura_transaction
        .prepare(
            r#"
            UPDATE sequent_backend.tasks_execution
            SET annotations = COALESCE(annotations, '{}'::jsonb) || $1::jsonb
            WHERE id = $2 AND tenant_id = $3;
            "#,
        )
        .await
        .context("Failed to prepare task annotation update")?;

    let updated_rows = hasura_transaction
        .execute(
            &statement,
            &[&annotations, &task_execution_uuid, &tenant_uuid],
        )
        .await
        .context("Failed to update task annotations")?;
    if updated_rows != 1 {
        return Err(anyhow!(
            "Expected to update one task execution, updated {updated_rows}"
        ));
    }

    Ok(())
}

#[instrument(skip(), err)]
pub async fn get_task_by_id(task_id: &str) -> Result<TasksExecution> {
    let db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| anyhow!("Error getting hasura db pool: {err}"))?;

    let task_uuid =
        parse_uuid_v4(task_id).map_err(|err| anyhow!("Error parsing task UUID: {}", err))?;

    let statement = db_client
        .prepare(
            r#"
                SELECT
                    *
                FROM 
                    sequent_backend.tasks_execution
                WHERE
                    id = $1
            "#,
        )
        .await?;

    let row = db_client
        .query_one(&statement, &[&task_uuid])
        .await
        .map_err(|err| anyhow!("Error fetching task: {}", err))?;

    // Convert the resulting row into `TasksExecution` struct
    let task_execution: TasksExecution = row
        .try_into()
        .map(|wrapper: TasksExecutionWrapper| wrapper.0)
        .context("Error converting database row to TasksExecution")?;

    Ok(task_execution)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_task_by_id_with_transaction(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    task_id: &str,
) -> Result<TasksExecution> {
    let task_uuid =
        parse_uuid_v4(task_id).map_err(|err| anyhow!("Error parsing task UUID: {err}"))?;
    let tenant_uuid =
        parse_uuid_v4(tenant_id).map_err(|err| anyhow!("Error parsing tenant UUID: {err}"))?;

    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT *
                FROM sequent_backend.tasks_execution
                WHERE id = $1 AND tenant_id = $2
            "#,
        )
        .await?;

    let row = hasura_transaction
        .query_one(&statement, &[&task_uuid, &tenant_uuid])
        .await
        .map_err(|err| anyhow!("Error fetching task: {err}"))?;

    row.try_into()
        .map(|wrapper: TasksExecutionWrapper| wrapper.0)
        .context("Error converting database row to TasksExecution")
}

/// The latest successful task of `task_type` in an election event whose
/// result annotations name `document_id`.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_successful_task_by_document_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    task_type: &str,
    document_id: &str,
) -> Result<Option<TasksExecution>> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).map_err(|err| anyhow!("Error parsing tenant UUID: {err}"))?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .map_err(|err| anyhow!("Error parsing election event UUID: {err}"))?;

    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT *
                FROM sequent_backend.tasks_execution
                WHERE
                    tenant_id = $1
                    AND election_event_id = $2
                    AND type = $3
                    AND execution_status = $4
                    AND annotations->>'document_id' = $5
                ORDER BY created_at DESC
                LIMIT 1
            "#,
        )
        .await?;

    let row = hasura_transaction
        .query_opt(
            &statement,
            &[
                &tenant_uuid,
                &election_event_uuid,
                &task_type,
                &TasksExecutionStatus::SUCCESS.to_string(),
                &document_id,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error fetching task: {err}"))?;

    row.map(|row| {
        row.try_into()
            .map(|wrapper: TasksExecutionWrapper| wrapper.0)
    })
    .transpose()
    .context("Error converting database row to TasksExecution")
}

/// Serializes all attempts for one export task. Transaction-scoped advisory
/// locks are released automatically on commit, rollback, connection loss, or
/// worker crash, so a redelivery can safely recover instead of being stranded.
#[instrument(skip(hasura_transaction), err)]
pub async fn lock_export_task_with_transaction(
    hasura_transaction: &Transaction<'_>,
    task_id: &str,
) -> Result<()> {
    let statement = hasura_transaction
        .prepare("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .await?;
    hasura_transaction
        .query_one(&statement, &[&task_id])
        .await
        .context("Error locking export task")?;

    Ok(())
}

/// The event's tasks of the tenant that an admin holding `permission_labels`
/// sees, as Hasura shows them (meta#15628): a task of no Post, or of a Post
/// without a label or with one of `permission_labels`.
#[instrument(skip(), err)]
pub async fn get_tasks_by_election_event_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    permission_labels: &[String],
) -> Result<Vec<TasksExecution>> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).map_err(|err| anyhow!("Error parsing tenant UUID: {}", err))?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .map_err(|err| anyhow!("Error parsing task UUID: {}", err))?;

    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM 
                sequent_backend.tasks_execution
            WHERE
                tenant_id = $1
                AND election_event_id = $2
                AND type IS DISTINCT FROM 'CREATE_BALLOT_RECEIPT'
                AND (
                    election_id IS NULL
                    OR EXISTS (
                        SELECT 1
                        FROM sequent_backend.election post
                        WHERE post.tenant_id = tasks_execution.tenant_id
                            AND post.election_event_id = tasks_execution.election_event_id
                            AND post.id = tasks_execution.election_id
                            AND (post.permission_label IS NULL
                                OR post.permission_label = ANY($3))
                    )
                )
        "#,
        )
        .await?;

    let rows = hasura_transaction
        .query(
            &statement,
            &[&tenant_uuid, &election_event_uuid, &permission_labels],
        )
        .await
        .map_err(|err| anyhow!("Error fetching tasks: {}", err))?;

    // Convert the resulting row into `TasksExecution` struct
    let tasks_execution: Vec<TasksExecution> = rows
        .into_iter()
        .map(|row| {
            row.try_into()
                .map(|wrapper: TasksExecutionWrapper| wrapper.0)
        })
        .collect::<Result<Vec<_>, _>>()
        .context("Error converting database rows to TasksExecution")?;

    Ok(tasks_execution)
}

/// The tenant's task rows of one type whose annotations record `key = value`,
/// newest first: earlier runs of the same operation on the same input.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_tasks_by_annotation(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    task_type: &str,
    key: &str,
    value: &str,
) -> Result<Vec<TasksExecution>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT *
                FROM sequent_backend.tasks_execution
                WHERE tenant_id = $1 AND type = $2 AND annotations ->> $3 = $4
                ORDER BY created_at DESC;
            "#,
        )
        .await?;
    let rows = hasura_transaction
        .query(
            &statement,
            &[&parse_uuid_v4(tenant_id)?, &task_type, &key, &value],
        )
        .await?;
    rows.into_iter()
        .map(|row| {
            row.try_into()
                .map(|wrapper: TasksExecutionWrapper| wrapper.0)
        })
        .collect()
}
