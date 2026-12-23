// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::export::export_trustees::read_trustees_config;
use crate::services::providers::transactions_provider::provide_hasura_transaction;
use crate::services::task_password::read_task_password;
use crate::services::tasks_execution::update_fail;
use crate::types::error::{Error, Result as TaskResult};
use anyhow::{anyhow, Context, Result};
use celery::error::TaskError;
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::types::hasura::core::TasksExecution;
use serde::{Deserialize, Serialize};
use tracing::{event, instrument, Level};

/// `password_secret_id` is the vault secret that harvest stored the export
/// password in: the task message never carries the password itself.
#[instrument(err)]
async fn export_trustees_service(
    tenant_id: String,
    document_id: String,
    password_secret_id: String,
    task_execution: TasksExecution,
) -> Result<()> {
    provide_hasura_transaction(|hasura_transaction| {
        let tenant_id = tenant_id.clone();
        let document_id = document_id.clone();
        let password_secret_id = password_secret_id.clone();
        let task_execution = task_execution.clone();
        Box::pin(async move {
            let password = match read_task_password(
                hasura_transaction,
                &tenant_id,
                &task_execution.id,
                &password_secret_id,
            )
            .await
            {
                Ok(password) => password,
                Err(err) => {
                    update_fail(
                        &task_execution,
                        &format!("Failed to read the export password: {err:?}"),
                    )
                    .await
                    .context(
                        "Failed to update the export trustees task execution status to FAILED",
                    )?;
                    return Err(err);
                }
            };
            read_trustees_config(
                hasura_transaction,
                &tenant_id,
                &document_id,
                password.expose_secret(),
                &task_execution,
            )
            .await
        })
    })
    .await
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0)]
pub async fn export_trustees_task(
    tenant_id: String,
    document_id: String,
    password_secret_id: String,
    task_execution: TasksExecution,
) -> TaskResult<()> {
    export_trustees_service(tenant_id, document_id, password_secret_id, task_execution).await?;
    Ok(())
}
