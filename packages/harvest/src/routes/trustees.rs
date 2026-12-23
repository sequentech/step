// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::audit;
use crate::services::authorization::authorize;
use crate::services::dependencies::HarvestServices;
use anyhow::{anyhow, Context, Result};
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::services::jwt;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use sequent_core::types::secret::SecretString;
use serde::{Deserialize, Serialize};
use tracing::{event, instrument, Level};
use uuid::Uuid;
use windmill::services::audit_log::AuditObject;
use windmill::services::celery_app::get_celery_app;
use windmill::services::task_password::store_task_password;
use windmill::services::tasks_execution::*;
use windmill::tasks::export_election_event::{self, ExportOptions};
use windmill::tasks::export_trustees;
use windmill::types::tasks::ETasksExecution;

#[derive(Serialize, Deserialize, Debug)]
pub struct ExportTrusteesInput {
    password: SecretString,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ExportTrusteesOutput {
    document_id: String,
    task_execution: TasksExecution,
}

#[instrument(skip(services, claims, input))]
#[post("/export-trustees", format = "json", data = "<input>")]
pub async fn export_trustees_route(
    claims: jwt::JwtClaims,
    input: Json<ExportTrusteesInput>,
    services: &State<HarvestServices>,
) -> Result<Json<ExportTrusteesOutput>, (Status, String)> {
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let body = input.into_inner();
    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    // Insert the task execution record
    let task_execution = post(
        &tenant_id,
        None,
        ETasksExecution::EXPORT_TRUSTEES,
        &executer_name,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to insert task execution record: {error:?}"),
        )
    })?;

    if let Err(error) = authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TRUSTEES_EXPORT],
    ) {
        update_fail(
            &task_execution,
            &format!("Failed to authorize executing the task: {error:?}"),
        )
        .await
        .map_err(|err| {
            (
                Status::InternalServerError,
                format!("Failed to record update failure: {err:?} {error:?}"),
            )
        })?;
        return Err(error);
    };

    let document_id = Uuid::new_v4().to_string();

    // The task message carries only the vault secret id of the password.
    let password_secret_id = match store_task_password(
        &tenant_id,
        &task_execution.id,
        &body.password,
    )
    .await
    {
        Ok(secret_id) => secret_id,
        Err(error) => {
            let message =
                format!("Failed to store the export password: {error:?}");
            let _ = update_fail(&task_execution, &message).await;
            return Err((Status::InternalServerError, message));
        }
    };

    let celery_app = get_celery_app().await;

    let celery_task = celery_app
        .send_task(export_trustees::export_trustees_task::new(
            tenant_id,
            document_id.clone(),
            password_secret_id,
            task_execution.clone(),
        ))
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error sending export_trustees task: {error:?}"),
            )
        })?;

    let entry = audit::exported(
        &claims,
        audit::target(&claims.hasura_claims.tenant_id, None)?,
        AuditObject::new("trustee", audit::MANY, None),
        "Requested the export of the trustees",
        Some(&task_execution.id),
        Some(&document_id),
    );
    audit::record(services, &entry).await?;

    let output = ExportTrusteesOutput {
        document_id,
        task_execution: task_execution.clone(),
    };

    info!("Sent EXPORT_TRUSTEES task  {:?}", &task_execution);

    Ok(Json(output))
}
