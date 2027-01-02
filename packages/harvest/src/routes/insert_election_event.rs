// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{
    authorize, import_users_privileges, permission_labels_allow,
};
use anyhow::Result;
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use sequent_core::util::integrity_check::{
    integrity_check, HashFileVerifyError,
};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument};
use uuid::Uuid;
use windmill::services;
use windmill::services::celery_app::get_celery_app;
use windmill::services::database::get_hasura_pool;
use windmill::services::electoral_log::ElectoralLogAdminContext;
use windmill::services::import::import_election_event::{
    get_document, get_zip_entries,
};
use windmill::services::task_password::store_task_password;
use windmill::services::tasks_execution::*;
use windmill::services::tasks_execution::{update_complete, update_fail};
use windmill::tasks::import_election_event;
use windmill::tasks::insert_election_event::{self, CreateElectionEventInput};
use windmill::types::tasks::ETasksExecution;

#[derive(Serialize, Deserialize, Debug)]

pub struct CreateElectionEventOutput {
    id: Option<String>,
    message: Option<String>,
    error: Option<String>,
    task_execution: Option<TasksExecution>,
}

fn authorize_insert_election_event(
    claims: &JwtClaims,
    object: &CreateElectionEventInput,
) -> Result<(), (Status, String)> {
    authorize(
        claims,
        true,
        Some(object.tenant_id.clone()),
        vec![Permissions::ELECTION_EVENT_CREATE],
    )?;
    authorize_new_event_label(claims, object.permission_label.as_deref())
}

/// An event is created or imported by the service account, which no
/// permission label limits, so the label it will carry is checked here: an
/// admin user may only give a new event a label they hold, as Hasura requires
/// of an insert, or the event would be out of their own reach.
fn authorize_new_event_label(
    claims: &JwtClaims,
    permission_label: Option<&str>,
) -> Result<(), (Status, String)> {
    let permission_label = permission_label.filter(|label| !label.is_empty());
    if permission_labels_allow(claims, permission_label) {
        Ok(())
    } else {
        Err((
            Status::Forbidden,
            "The election event's permission label is outside the user's \
             permission labels"
                .to_string(),
        ))
    }
}

#[instrument(skip(claims))]
#[post("/insert-election-event", format = "json", data = "<body>")]
pub async fn insert_election_event_f(
    body: Json<CreateElectionEventInput>,
    claims: JwtClaims,
) -> Result<Json<CreateElectionEventOutput>, (Status, String)> {
    let object = body.into_inner();
    authorize_insert_election_event(&claims, &object)?;

    let tenant_id = object.tenant_id.clone();
    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    let celery_app = get_celery_app().await;
    // always set an id;
    let id = object.id.clone().unwrap_or(Uuid::new_v4().to_string());

    // Insert the task execution record
    let task_execution: TasksExecution = match post(
        &tenant_id,
        Some(&id),
        ETasksExecution::CREATE_ELECTION_EVENT,
        &executer_name,
    )
    .await
    {
        Ok(task_execution) => task_execution,
        Err(err) => {
            return Ok(Json(CreateElectionEventOutput {
                id: None,
                message: None,
                error: Some(format!(
                    "Failed to insert task execution record: {err:?}"
                )),
                task_execution: None,
            }))
        }
    };

    let _celery_task = match celery_app
        .send_task(insert_election_event::insert_election_event_t::new(
            object,
            id.clone(),
            task_execution.clone(),
        ))
        .await
    {
        Ok(celery_task) => celery_task,
        Err(err) => {
            return Ok(Json(CreateElectionEventOutput {
                id: Some(id),
                message: None,
                error: Some(format!(
                    "Error sending Insert Election Event task: ${err}"
                )),
                task_execution: Some(task_execution.clone()),
            }));
        }
    };

    info!("Sent INSERT_ELECTION_EVENT task {}", task_execution.id);
    Ok(Json(CreateElectionEventOutput {
        id: Some(id),
        message: None,
        error: None,
        task_execution: Some(task_execution.clone()),
    }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ImportElectionEventOutput {
    id: Option<String>,
    message: Option<String>,
    error: Option<String>,
    task_execution: Option<TasksExecution>,
}

#[instrument(skip(claims))]
#[post("/import-election-event", format = "json", data = "<body>")]
pub async fn import_election_event_f(
    body: Json<import_election_event::ImportElectionEventBody>,
    claims: JwtClaims,
) -> Result<Json<ImportElectionEventOutput>, (Status, String)> {
    let mut input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![Permissions::ELECTION_EVENT_CREATE],
    )?;
    input.may_write_secret_attributes = authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![Permissions::VOTER_SECRET_ATTRIBUTE_WRITE],
    )
    .is_ok();
    input.secret_write_initiator = input
        .may_write_secret_attributes
        .then(|| ElectoralLogAdminContext::from_claims(&claims));
    input.privileges = import_users_privileges(&claims, &input.tenant_id);

    let mut hasura_db_client: DbClient =
        get_hasura_pool().await.get().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error getting hasura db pool: {err}"),
            )
        })?;

    let hasura_transaction = hasura_db_client.transaction().await.map_err(
        |err: tokio_postgres::Error| {
            (
                Status::InternalServerError,
                format!("Error starting hasura transaction: {err}"),
            )
        },
    )?;

    // Insert the task execution record
    let task_execution: TasksExecution = post(
        &tenant_id,
        None,
        ETasksExecution::IMPORT_ELECTION_EVENT,
        &executer_name,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to insert task execution record: {error:?}"),
        )
    })?;

    let (temp_file_path, _document, document_type) =
        match get_document(&hasura_transaction, input.clone(), None).await {
            Ok((temp_file_path, document, document_type)) => {
                (temp_file_path, document, document_type)
            }
            Err(err) => {
                let _res = update_fail(
                    &task_execution,
                    &format!("Failed to get the document: {err:?}"),
                )
                .await;
                return Ok(Json(ImportElectionEventOutput {
                    id: None,
                    message: None,
                    error: Some(err.to_string()),
                    task_execution: Some(task_execution),
                }));
            }
        };

    match input.sha256.clone() {
        Some(hash) if !hash.is_empty() => {
            match integrity_check(&temp_file_path, hash) {
                Ok(_) => {
                    info!("Hash verified !");
                }
                Err(err) => {
                    let err_str = if let HashFileVerifyError::HashMismatch(
                        input_hash,
                        gen_hash,
                    ) = err
                    {
                        format!("Failed to verify the integrity: Hash of voters file: {gen_hash} does not match with the input hash: {input_hash}")
                    } else {
                        format!("Failed to verify the integrity: {err:?}")
                    };
                    info!("Failed to verify the integrity!");
                    let _res = update_fail(&task_execution, &err_str).await;
                    return Ok(Json(ImportElectionEventOutput {
                        id: None,
                        message: None,
                        error: Some(err_str),
                        task_execution: Some(task_execution),
                    }));
                }
            }
        }
        _ => {
            info!("No hash provided, skipping integrity check");
        }
    }

    let zip_entries_result =
        get_zip_entries(temp_file_path, &document_type).await;

    let (_zip_entries, file_election_event_schema) = match zip_entries_result {
        Ok((zip_entries, file_election_event_schema)) => {
            (zip_entries, file_election_event_schema)
        }
        Err(err) => {
            let _res = update_fail(
                &task_execution,
                &format!("Error checking import: {err:?}"),
            )
            .await;
            return Ok(Json(ImportElectionEventOutput {
                id: None,
                message: None,
                error: Some(format!("Error checking import: {:?}", err)),
                task_execution: Some(task_execution),
            }));
        }
    };

    let document_result =
        services::import::import_election_event::get_election_event_schema(
            &file_election_event_schema,
            None,
            tenant_id.clone(),
        )
        .await;

    let (election_event_schema, _replacement_map) = match document_result {
        Ok((election_event_schema, replacement_map)) => {
            (election_event_schema, replacement_map)
        }
        Err(err) => {
            let _res = update_fail(
                &task_execution,
                &format!("Error checking import: {err:?}"),
            )
            .await;
            return Ok(Json(ImportElectionEventOutput {
                id: None,
                message: None,
                error: Some(format!("Error checking import: {:?}", err)),
                task_execution: Some(task_execution),
            }));
        }
    };

    if let Err((_, message)) = authorize_new_event_label(
        &claims,
        election_event_schema
            .election_event
            .permission_label
            .as_deref(),
    ) {
        let _res = update_fail(&task_execution, &message).await;
        return Ok(Json(ImportElectionEventOutput {
            id: None,
            message: None,
            error: Some(message),
            task_execution: Some(task_execution),
        }));
    }

    let id = election_event_schema.election_event.id.clone();

    let check_only = input.check_only.unwrap_or(false);
    if check_only {
        let _res =
            update_complete(&task_execution, Some(input.document_id.clone()))
                .await;
        return Ok(Json(ImportElectionEventOutput {
            id: Some(id),
            message: Some("Import document checked".to_string()),
            error: None,
            task_execution: Some(task_execution),
        }));
    }

    // The task message carries only the vault secret id of the password:
    // `ImportElectionEventBody` never serializes it.
    let password_secret_id = match input
        .password
        .as_ref()
        .filter(|password| !password.is_empty())
    {
        Some(password) => match store_task_password(
            &input.tenant_id,
            &task_execution.id,
            password,
        )
        .await
        {
            Ok(secret_id) => Some(secret_id),
            Err(err) => {
                let message =
                    format!("Failed to store the import password: {err:?}");
                let _res = update_fail(&task_execution, &message).await;
                return Ok(Json(ImportElectionEventOutput {
                    id: Some(id),
                    message: None,
                    error: Some(message),
                    task_execution: Some(task_execution),
                }));
            }
        },
        None => None,
    };

    let celery_app = get_celery_app().await;
    let _celery_task = match celery_app
        .send_task(import_election_event::import_election_event::new(
            input.clone(),
            id.clone(),
            input.tenant_id.clone(),
            task_execution.clone(),
            password_secret_id,
        ))
        .await
    {
        Ok(celery_task) => celery_task,
        Err(err) => {
            let _res = update_fail(
                &task_execution,
                &format!("Error sending Import Election Event task: {err:?}"),
            )
            .await;
            return Ok(Json(ImportElectionEventOutput {
                id: Some(id),
                message: Some(format!(
                    "Error sending Import Election Event task: ${err}"
                )),
                error: Some(format!("Failed to verify the integrity: {err:?}")),
                task_execution: Some(task_execution),
            }));
        }
    };

    info!("Sent IMPORT_ELECTION_EVENT task {}", task_execution.id);

    Ok(Json(ImportElectionEventOutput {
        id: Some(id),
        message: Some("Task created: import_election_event".to_string()),
        error: None,
        task_execution: Some(task_execution),
    }))
}

#[cfg(test)]
mod insert_election_event_tests {
    use super::*;

    fn admin(tenant_id: &str) -> JwtClaims {
        serde_json::from_value(serde_json::json!({
            "exp": 1, "iat": 0, "jti": "test", "iss": "test",
            "sub": "admin", "typ": "Bearer", "azp": "admin-portal",
            "acr": "1", "allowed-origins": [], "scope": "openid",
            "email_verified": false,
            "https://hasura.io/jwt/claims": {
                "x-hasura-default-role": "admin-user",
                "x-hasura-tenant-id": tenant_id,
                "x-hasura-user-id": "admin",
                "x-hasura-allowed-roles": [
                    Permissions::ELECTION_EVENT_CREATE.to_string()
                ]
            }
        }))
        .unwrap()
    }

    fn event_in(tenant_id: &str) -> CreateElectionEventInput {
        serde_json::from_value(serde_json::json!({
            "tenant_id": tenant_id,
            "name": "event"
        }))
        .unwrap()
    }

    #[test]
    fn create_is_allowed_in_the_callers_tenant() {
        let tenant_id = Uuid::new_v4().to_string();
        assert!(authorize_insert_election_event(
            &admin(&tenant_id),
            &event_in(&tenant_id)
        )
        .is_ok());
    }

    #[test]
    fn create_is_rejected_in_another_tenant() {
        let result = authorize_insert_election_event(
            &admin(&Uuid::new_v4().to_string()),
            &event_in(&Uuid::new_v4().to_string()),
        );
        assert_eq!(
            result.map_err(|(status, _)| status),
            Err(Status::Unauthorized)
        );
    }

    fn holding(mut claims: JwtClaims, permission_labels: &str) -> JwtClaims {
        claims.hasura_claims.permission_labels =
            Some(permission_labels.to_string());
        claims
    }

    #[test]
    fn a_new_event_takes_only_a_label_its_creator_holds() {
        let tenant_id = Uuid::new_v4().to_string();
        let mut event = event_in(&tenant_id);
        event.permission_label = Some("north".to_string());

        for outsider in [
            admin(&tenant_id),
            holding(admin(&tenant_id), r#"{"south"}"#),
        ] {
            assert_eq!(
                authorize_insert_election_event(&outsider, &event)
                    .map_err(|(status, _)| status),
                Err(Status::Forbidden)
            );
        }
        assert!(authorize_insert_election_event(
            &holding(admin(&tenant_id), r#"{"north", "south"}"#),
            &event
        )
        .is_ok());

        event.permission_label = Some(String::new());
        assert!(
            authorize_insert_election_event(&admin(&tenant_id), &event).is_ok()
        );
    }
}
