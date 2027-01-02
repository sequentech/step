// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{
    authorize, authorize_election_event_access, import_users_privileges,
};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use crate::types::optional::OptionalId;
use crate::types::resources::{Aggregate, DataList, TotalAggregate};
use anyhow::Result;
use deadpool_postgres::Client as DbClient;
use rocket::futures::future::join_all;
use rocket::http::Status;
use rocket::response::{Responder, Result as ResponseResult};
use rocket::serde::json::Json;
use rocket::Request;
use sequent_core::services::jwt;
use sequent_core::services::keycloak::validate_keycloak_scope;
use sequent_core::services::keycloak::{
    get_event_realm, get_realm_password_policy, get_tenant_realm,
    get_user_profile_validation_errors, is_keycloak_bad_request,
    PasswordPolicyViolation, UserProfileValidationError,
};
use sequent_core::services::keycloak::{GroupInfo, KeycloakAdminClient};
use sequent_core::types::keycloak::{
    User, UserProfileAttribute, UserProfileConfiguration,
    EMAIL_AND_OR_MOBILE_ATTR_NAME, MOBILE_PHONE_ATTR_NAME, PERMISSION_LABELS,
    TENANT_ID_ATTR_NAME, TRUSTEE_ATTR_NAME,
};
use sequent_core::types::permissions::Permissions;
use sequent_core::types::secret::SecretString;
use serde::Deserialize;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::env;
use tracing::{error, info, instrument};
use uuid::Uuid;
use windmill::postgres::election_event::get_election_event_by_id;
use windmill::services::cast_votes::get_users_with_vote_info;
use windmill::services::celery_app::get_celery_app;
use windmill::services::database::{get_hasura_pool, get_keycloak_pool};
use windmill::services::datafix::utils::datafix_annotations;
use windmill::services::election::is_election_event_locked_down;
use windmill::services::electoral_log::{
    post_voter_password_change, record_log_events, voter_delete_event,
    voter_edit_event, with_entry_error, ElectoralLogAdminContext,
    VoterChangeSource, VoterChanges, VoterEdit, VoterPasswordChangeSource,
};
use windmill::services::electoral_log::{
    post_voter_secret_attribute_audit, VoterSecretAttributeAction,
    VoterSecretAttributeAudit,
};
use windmill::services::export::export_users::{
    ExportBody, ExportTenantUsersBody, ExportUsersBody,
};
use windmill::services::keycloak_events::list_keycloak_events_by_type;
use windmill::services::tasks_execution::*;
use windmill::services::users::list_users_has_voted;
use windmill::services::users::{
    count_keycloak_users, list_users, list_users_with_vote_info,
};
use windmill::services::users::{FilterOption, ListUsersFilter};
use windmill::services::voter_secret_attributes::{
    decrypt_attribute_values, encrypt_secret_attribute_map,
    get_secret_attribute_config, redact_user, user_attribute_values,
    SecretAttributeConfig,
};
use windmill::tasks::delete_users::{
    self as delete_users_task, DeleteUsersOutput,
};
use windmill::tasks::edit_user::{EditUserOutput, EditUserTaskBody};
use windmill::tasks::export_users::{self, ExportUsersOutput};
use windmill::tasks::import_users::{self, ImportUsersOutput};
use windmill::types::tasks::ETasksExecution;

#[derive(Deserialize, Debug)]
pub struct DeleteUserBody {
    tenant_id: String,
    election_event_id: Option<String>,
    user_id: String,
}

async fn event_permitted(
    claims: &jwt::JwtClaims,
    tenant_id: &str,
    election_event_id: Option<&str>,
) -> Result<(), (Status, String)> {
    match election_event_id {
        Some(election_event_id) => {
            authorize_election_event_access(
                claims,
                tenant_id,
                election_event_id,
            )
            .await
        }
        None => Ok(()),
    }
}

pub(super) async fn ensure_election_event_not_locked(
    tenant_id: &str,
    election_event_id: &str,
) -> Result<(), (Status, String)> {
    match is_election_event_locked_down(tenant_id, election_event_id).await {
        Ok(false) => Ok(()),
        Ok(true) => Err((
            Status::Forbidden,
            "Election event is locked down".to_string(),
        )),
        Err(err) => Err((
            Status::InternalServerError,
            format!("Failed to check election event lockdown: {err}"),
        )),
    }
}

/// Records an Admin Portal voter edit in the electoral log, if it changed
/// anything.
async fn record_voter_edit(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    voter_username: Option<&str>,
    admin: &ElectoralLogAdminContext,
    changes: &VoterChanges,
) -> anyhow::Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let event = voter_edit_event(
        tenant_id,
        election_event_id,
        voter_id,
        voter_username,
        admin,
        VoterChangeSource::AdminPortal,
        changes,
    )?;
    record_log_events(tenant_id, election_event_id, vec![event]).await
}

/// Records an Admin Portal voter delete in the electoral log.
async fn record_voter_delete(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    admin: &ElectoralLogAdminContext,
) -> anyhow::Result<()> {
    let event = voter_delete_event(
        tenant_id,
        election_event_id,
        voter_id,
        None,
        admin,
    )?;
    record_log_events(tenant_id, election_event_id, vec![event]).await
}

async fn get_event_secret_attribute_config(
    tenant_id: &str,
    election_event_id: &str,
) -> Result<SecretAttributeConfig, (Status, String)> {
    get_secret_attribute_config(tenant_id, election_event_id)
        .await
        .map_err(|error| (Status::InternalServerError, format!("{error:#}")))
}

/// Secret attributes a write, reveal or decrypt path may operate on. A
/// misconfigured profile is rejected here rather than half-applied.
async fn get_event_validated_secret_names(
    tenant_id: &str,
    election_event_id: &str,
) -> Result<HashSet<String>, (Status, String)> {
    get_event_secret_attribute_config(tenant_id, election_event_id)
        .await?
        .validated_names()
        .map_err(|error| (Status::BadRequest, error.to_string()))
}

/// Secret attributes a read path must redact, misconfigured ones included.
async fn get_event_redacted_secret_names(
    tenant_id: &str,
    election_event_id: &str,
) -> Result<HashSet<String>, (Status, String)> {
    Ok(
        get_event_secret_attribute_config(tenant_id, election_event_id)
            .await?
            .redacted_names()
            .clone(),
    )
}

/// Records a secret-attribute action before it takes effect, so an action
/// that cannot be audited does not happen.
async fn audit_secret_attributes(
    claims: &jwt::JwtClaims,
    tenant_id: &str,
    election_event_id: &str,
    action: VoterSecretAttributeAction,
    audit: VoterSecretAttributeAudit<'_>,
) -> Result<(), (Status, String)> {
    post_voter_secret_attribute_audit(
        tenant_id,
        election_event_id,
        &ElectoralLogAdminContext::from_claims(claims),
        action,
        audit,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to record the secret-attribute electoral-log entry: {error:#}"),
        )
    })
}

/// Splits requested secret changes into the names being set and cleared.
fn secret_change_names(
    secret_attributes: &HashMap<String, Option<Vec<String>>>,
) -> (Vec<String>, Vec<String>) {
    let mut set = Vec::new();
    let mut cleared = Vec::new();
    for (name, values) in secret_attributes {
        if values.as_ref().is_some_and(|values| {
            values.iter().any(|value| !value.trim().is_empty())
        }) {
            set.push(name.clone());
        } else {
            cleared.push(name.clone());
        }
    }
    (set, cleared)
}

async fn audit_secret_changes(
    claims: &jwt::JwtClaims,
    tenant_id: &str,
    election_event_id: &str,
    voter_id: Option<&str>,
    voter_username: Option<&str>,
    secret_attributes: &HashMap<String, Option<Vec<String>>>,
) -> Result<(), (Status, String)> {
    let (set, cleared) = secret_change_names(secret_attributes);
    for (action, names) in [
        (VoterSecretAttributeAction::Set, set),
        (VoterSecretAttributeAction::Clear, cleared),
    ] {
        if names.is_empty() {
            continue;
        }
        audit_secret_attributes(
            claims,
            tenant_id,
            election_event_id,
            action,
            VoterSecretAttributeAudit {
                voter_id,
                voter_username,
                attribute_names: &names,
                document_id: None,
            },
        )
        .await?;
    }
    Ok(())
}

fn ensure_secret_attributes_not_queried(
    input: &GetUsersBody,
    secret_names: &HashSet<String>,
) -> Result<(), (Status, String)> {
    let filtered_secret = input.attributes.as_ref().and_then(|attributes| {
        attributes
            .keys()
            .find(|name| secret_names.contains(name.trim_matches('\'')))
    });
    let sorted_secret = input
        .sort
        .as_ref()
        .and_then(|sort| sort.get("'field'"))
        .filter(|name| secret_names.contains(name.trim_matches('\'')));
    if let Some(name) = filtered_secret.or(sorted_secret) {
        return Err((
            Status::BadRequest,
            format!("Encrypted voter attribute `{name}` cannot be filtered or sorted"),
        ));
    }
    Ok(())
}

#[instrument(skip(claims))]
#[post("/delete-user", format = "json", data = "<body>")]
pub async fn delete_user(
    claims: jwt::JwtClaims,
    body: Json<DeleteUserBody>,
) -> Result<Json<OptionalId>, (Status, String)> {
    let input = body.into_inner();
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    let required_perm: Permissions = if input.election_event_id.is_some() {
        Permissions::VOTER_DELETE
    } else {
        Permissions::USER_WRITE
    };
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;
    if let Some(election_event_id) = input.election_event_id.as_deref() {
        ensure_election_event_not_locked(&input.tenant_id, election_event_id)
            .await?;
    }
    let realm = match input.election_event_id.as_ref() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    let client = KeycloakAdminClient::new().await.map_err(|e| {
        (
            Status::InternalServerError,
            format!("Error obtaining the client: {:?}", e),
        )
    })?;
    client
        .delete_user(&realm, &input.user_id)
        .await
        .map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error deleting the user: {:?}", e),
            )
        })?;
    if let Some(election_event_id) = input.election_event_id.as_deref() {
        record_voter_delete(
            &input.tenant_id,
            election_event_id,
            &input.user_id,
            &ElectoralLogAdminContext::from_claims(&claims),
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Voter deleted, but its electoral-log entry failed: {error:#}"),
            )
        })?;
    }
    Ok(Json(Default::default()))
}

#[derive(Deserialize, Debug)]
pub struct DeleteUsersBody {
    tenant_id: String,
    election_event_id: Option<String>,
    election_id: Option<String>,
    /// The explicit selection. Absent when `select_all` is set.
    users_id: Option<Vec<String>>,
    /// Delete every voter matching the filters below rather than an explicit
    /// list. The browser only knows the page it has loaded, so "select all" has
    /// to be resolved server side.
    select_all: Option<bool>,
    /// The same filter set `get-users` accepts. It has to be the same set: any
    /// filter the list applies but the delete does not would resolve to MORE
    /// voters than the operator can see.
    first_name: Option<FilterOption>,
    last_name: Option<FilterOption>,
    username: Option<FilterOption>,
    email: Option<FilterOption>,
    attributes: Option<HashMap<String, String>>,
    has_voted: Option<bool>,
    enabled: Option<bool>,
    email_verified: Option<bool>,
    authorized_to_election_alias: Option<String>,
}

#[instrument(skip(claims, body))]
#[post("/delete-users", format = "json", data = "<body>")]
pub async fn delete_users(
    claims: jwt::JwtClaims,
    body: Json<DeleteUsersBody>,
) -> Result<Json<DeleteUsersOutput>, (Status, String)> {
    let input = body.into_inner();
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    let required_perm: Permissions = if input.election_event_id.is_some() {
        Permissions::VOTER_DELETE
    } else {
        Permissions::USER_WRITE
    };
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;

    let select_all = input.select_all.unwrap_or(false);
    if !select_all && input.users_id.as_ref().map_or(true, |ids| ids.is_empty())
    {
        return Err((
            Status::BadRequest,
            "No voters selected and select_all was not set".to_string(),
        ));
    }
    // Without an election event there is nothing to scope the filters to, so
    // select_all would resolve every non-service account in the tenant realm --
    // every admin, including the caller -- and there is no task_execution row
    // to audit it either. The tenant user list deletes by explicit selection.
    if select_all && input.election_event_id.is_none() {
        return Err((
            Status::BadRequest,
            "select_all requires an election event".to_string(),
        ));
    }
    if let Some(election_event_id) = input.election_event_id.as_deref() {
        ensure_election_event_not_locked(&input.tenant_id, election_event_id)
            .await?;
    }

    let realm = match input.election_event_id.as_ref() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };

    // Tenant users do not have an election event to own a task_execution row.
    // Keep this path synchronous so Keycloak failures are returned to the
    // caller instead of disappearing in an untracked worker task.
    if input.election_event_id.is_none() {
        let client = KeycloakAdminClient::new()
            .await
            .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;
        let user_ids = input
            .users_id
            .as_ref()
            .ok_or((Status::BadRequest, "No users selected".to_string()))?;
        for id in user_ids {
            client.delete_user(&realm, id).await.map_err(|e| {
                (
                    Status::InternalServerError,
                    format!("Error deleting the user: {e:?}"),
                )
            })?;
        }
        return Ok(Json(DeleteUsersOutput {
            ids: None,
            error_msg: None,
            task_execution: None,
        }));
    }

    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    let election_event_id = input
        .election_event_id
        .clone()
        .expect("tenant users returned above");
    let task_execution = Some(
        post(
            &input.tenant_id,
            Some(&election_event_id),
            ETasksExecution::DELETE_VOTERS,
            &executer_name,
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Failed to insert task execution record: {error:?}"),
            )
        })?,
    );

    let filter = if select_all {
        Some(ListUsersFilter {
            tenant_id: input.tenant_id.clone(),
            election_event_id: input.election_event_id.clone(),
            election_id: input.election_id.clone(),
            area_id: None,
            realm: realm.clone(),
            search: None,
            first_name: input.first_name,
            last_name: input.last_name,
            username: input.username,
            email: input.email,
            limit: None,
            offset: None,
            user_ids: None,
            attributes: input.attributes,
            enabled: input.enabled,
            email_verified: input.email_verified,
            sort: None,
            has_voted: input.has_voted,
            authorized_to_election_alias: input.authorized_to_election_alias,
        })
    } else {
        None
    };

    let celery_app = get_celery_app().await;
    if let Err(err) = celery_app
        .send_task(delete_users_task::delete_users::new(
            realm,
            if select_all { None } else { input.users_id },
            filter,
            task_execution.clone(),
            Some(ElectoralLogAdminContext::from_claims(&claims)),
        ))
        .await
    {
        // Otherwise the row sits IN_PROGRESS forever with nothing to run it.
        if let Some(task_execution) = &task_execution {
            let _ = update_fail(
                task_execution,
                &format!("Failed to enqueue the Delete Voters task: {err}"),
            )
            .await;
        }
        return Ok(Json(DeleteUsersOutput {
            ids: None,
            error_msg: Some(format!("Error sending Delete Voters task: {err}")),
            task_execution,
        }));
    }

    info!("Sent DELETE_VOTERS task");

    Ok(Json(DeleteUsersOutput {
        ids: None,
        error_msg: None,
        task_execution,
    }))
}

#[derive(Deserialize, Debug)]
pub struct GetUsersBody {
    tenant_id: String,
    election_event_id: Option<String>,
    election_id: Option<String>,
    search: Option<String>,
    first_name: Option<FilterOption>,
    last_name: Option<FilterOption>,
    username: Option<FilterOption>,
    email: Option<FilterOption>,
    limit: Option<i32>,
    offset: Option<i32>,
    user_ids: Option<Vec<String>>,
    show_votes_info: Option<bool>,
    attributes: Option<HashMap<String, String>>,
    email_verified: Option<bool>,
    enabled: Option<bool>,
    sort: Option<HashMap<String, String>>,
    has_voted: Option<bool>,
    authorized_to_election_alias: Option<String>,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct CountUserOutput {
    count: i64,
}

#[instrument(skip(claims, body), ret)]
#[post("/count-users", format = "json", data = "<body>")]
pub async fn count_users(
    claims: jwt::JwtClaims,
    body: Json<GetUsersBody>,
) -> Result<Json<CountUserOutput>, (Status, String)> {
    let input = body.into_inner();
    let required_perm: Permissions = if input.election_event_id.is_some() {
        Permissions::VOTER_READ
    } else {
        Permissions::USER_READ
    };
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;

    let realm = match input.election_event_id {
        Some(ref election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    if let Some(election_event_id) = input.election_event_id.as_deref() {
        let secret_names = get_event_redacted_secret_names(
            &input.tenant_id,
            election_event_id,
        )
        .await?;
        ensure_secret_attributes_not_queried(&input, &secret_names)?;
    }

    let mut keycloak_db_client: DbClient =
        get_keycloak_pool().await.get().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring keycloak db client from pool {:?}", e),
            )
        })?;
    let keycloak_transaction =
        keycloak_db_client.transaction().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring keycloak transaction {:?}", e),
            )
        })?;
    let mut hasura_db_client: DbClient =
        get_hasura_pool().await.get().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring hasura db client from pool {:?}", e),
            )
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring hasura transaction {:?}", e),
            )
        })?;

    let filter = ListUsersFilter {
        tenant_id: input.tenant_id.clone(),
        election_event_id: input.election_event_id.clone(),
        election_id: input.election_id.clone(),
        area_id: None,
        realm: realm.clone(),
        search: input.search,
        first_name: input.first_name,
        last_name: input.last_name,
        username: input.username,
        email: input.email,
        limit: input.limit,
        offset: input.offset,
        user_ids: input.user_ids,
        attributes: input.attributes,
        enabled: input.enabled,
        email_verified: input.email_verified,
        sort: input.sort,
        has_voted: input.has_voted,
        authorized_to_election_alias: input.authorized_to_election_alias,
    };

    let count = count_keycloak_users(
        &hasura_transaction,
        &keycloak_transaction,
        filter,
    )
    .await
    .map_err(|e| {
        (
            Status::InternalServerError,
            format!("Error counting users {:?}", e),
        )
    })?;

    Ok(Json(CountUserOutput {
        count: count.into(),
    }))
}

#[instrument(skip(claims, body))]
#[post("/get-users", format = "json", data = "<body>")]
pub async fn get_users(
    claims: jwt::JwtClaims,
    body: Json<GetUsersBody>,
) -> Result<Json<DataList<User>>, (Status, String)> {
    let input = body.into_inner();
    let required_perm: Permissions = if input.election_event_id.is_some() {
        Permissions::VOTER_READ
    } else {
        Permissions::USER_READ
    };
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;

    let realm = match input.election_event_id {
        Some(ref election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    let secret_names =
        if let Some(election_event_id) = input.election_event_id.as_deref() {
            let names = get_event_redacted_secret_names(
                &input.tenant_id,
                election_event_id,
            )
            .await?;
            ensure_secret_attributes_not_queried(&input, &names)?;
            names
        } else {
            HashSet::new()
        };

    let mut keycloak_db_client: DbClient =
        get_keycloak_pool().await.get().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring keycloak db client from pool {:?}", e),
            )
        })?;
    let keycloak_transaction =
        keycloak_db_client.transaction().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring keycloak transaction {:?}", e),
            )
        })?;
    let mut hasura_db_client: DbClient =
        get_hasura_pool().await.get().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring hasura db client from pool {:?}", e),
            )
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring hasura transaction {:?}", e),
            )
        })?;

    let filter = ListUsersFilter {
        tenant_id: input.tenant_id.clone(),
        election_event_id: input.election_event_id.clone(),
        election_id: input.election_id.clone(),
        area_id: None,
        realm: realm.clone(),
        search: input.search,
        first_name: input.first_name,
        last_name: input.last_name,
        username: input.username,
        email: input.email,
        limit: input.limit,
        offset: input.offset,
        user_ids: input.user_ids,
        attributes: input.attributes,
        enabled: input.enabled,
        email_verified: input.email_verified,
        sort: input.sort,
        has_voted: input.has_voted,
        authorized_to_election_alias: input.authorized_to_election_alias,
    };

    if input.has_voted.is_some() {
        let (mut users, count) = list_users_has_voted(
            &hasura_transaction,
            &keycloak_transaction,
            filter,
            &input.tenant_id,
        )
        .await
        .map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error listing users that has_voted {:?}", e),
            )
        })?;

        for user in &mut users {
            redact_user(user, &secret_names);
        }
        return Ok(Json(DataList {
            items: users,
            total: TotalAggregate {
                aggregate: Aggregate {
                    count: count as i64,
                },
            },
        }));
    }

    let (mut users, count) = match input.show_votes_info.unwrap_or(false) {
        true =>
        // If show_vote_info is true, call list_users_with_vote_info()
        {
            list_users_with_vote_info(
                &hasura_transaction,
                &keycloak_transaction,
                filter,
            )
            .await
            .map_err(|e| {
                (
                    Status::InternalServerError,
                    format!("Error listing users with vote info {:?}", e),
                )
            })?
        }
        // If show_vote_info is false, call list_users() and return empty
        // votes_info
        false => list_users(&hasura_transaction, &keycloak_transaction, filter)
            .await
            .map_err(|e| {
                (
                    Status::InternalServerError,
                    format!("Error listing users {:?}", e),
                )
            })?,
    };

    for user in &mut users {
        redact_user(user, &secret_names);
    }
    Ok(Json(DataList {
        items: users,
        total: TotalAggregate {
            aggregate: Aggregate {
                count: count as i64,
            },
        },
    }))
}

/// Names a refused attribute and the constraint it broke, for logs and for any
/// consumer that does not read the structured extensions. The constraint's
/// arguments are left to those extensions, which the admin portal renders in
/// the admin's own language.
fn describe_user_profile_validation(
    validation: &UserProfileValidationError,
) -> String {
    let field = validation.field.as_deref().unwrap_or("unknown attribute");
    let reason = validation
        .error_message
        .as_deref()
        .unwrap_or("invalid value");

    format!("Invalid value for \"{field}\": {reason}")
}

/// How many refused attributes are reported at once. Keycloak reports every
/// one it refused, and a mis-mapped import can refuse most of a profile, which
/// is more than an error message can usefully carry.
const MAX_REPORTED_USER_PROFILE_ERRORS: usize = 10;

/// Client error naming the attributes Keycloak refused, listing at most
/// MAX_REPORTED_USER_PROFILE_ERRORS of them and saying how many were left out.
fn user_profile_error(validations: &[UserProfileValidationError]) -> JsonError {
    let reported: Vec<UserProfileValidationError> = validations
        .iter()
        .take(MAX_REPORTED_USER_PROFILE_ERRORS)
        .cloned()
        .collect();
    let mut message = reported
        .iter()
        .map(describe_user_profile_validation)
        .collect::<Vec<String>>()
        .join("; ");
    let unreported = validations.len() - reported.len();
    if unreported > 0 {
        message.push_str(&format!(" (and {unreported} more)"));
    }

    ErrorResponse::user_profile_validation(
        Status::BadRequest,
        &message,
        &reported,
        validations.len(),
    )
}

/// Turn a refused Keycloak write into a client error naming the attributes it
/// refused, and into an internal error when Keycloak did not say which.
fn keycloak_user_error(error: anyhow::Error, context: &str) -> JsonError {
    let validations = get_user_profile_validation_errors(&error);
    if validations.is_empty() {
        return ErrorResponse::new(
            Status::InternalServerError,
            &format!("{context}: {error:?}"),
            ErrorCode::InternalServerError,
        );
    }

    user_profile_error(&validations)
}

/// The `trustee` attribute is the trustee a user acts as in the key and tally
/// ceremonies, so giving it a new value needs trustee write permission. The
/// values are compared in any order, as a form may send them back reordered.
fn trustee_attribute_permission(
    requested: Option<&HashMap<String, Vec<String>>>,
    current: Option<&HashMap<String, Vec<String>>>,
) -> Option<Permissions> {
    let requested = requested?.get(TRUSTEE_ATTR_NAME)?;
    let current =
        current.and_then(|attributes| attributes.get(TRUSTEE_ATTR_NAME));
    (!same_attribute_values(requested, current))
        .then_some(Permissions::TRUSTEE_WRITE)
}

/// `trustee_attribute_permission` for an edit, which also leaves an unchanged
/// `trustee` out of the update: a later write of the value read here would
/// undo a change made in between.
fn trustee_edit_permission(
    requested: &mut Option<HashMap<String, Vec<String>>>,
    current: Option<&HashMap<String, Vec<String>>>,
) -> Option<Permissions> {
    let permission = trustee_attribute_permission(requested.as_ref(), current);
    if permission.is_none() {
        if let Some(requested) = requested {
            requested.remove(TRUSTEE_ATTR_NAME);
        }
    }
    permission
}

/// A profile can mark `trustee` as encrypted, and then it arrives among the
/// secret attributes. Those can't be compared with the stored value, so any
/// request naming it needs trustee write permission.
fn trustee_secret_attribute_permission(
    secret_attributes: Option<&HashMap<String, Option<Vec<String>>>>,
) -> Option<Permissions> {
    secret_attributes?
        .contains_key(TRUSTEE_ATTR_NAME)
        .then_some(Permissions::TRUSTEE_WRITE)
}

/// Attributes for a new user: the client's ones plus the user's tenant as its
/// only `tenant-id`. `create_user` has already refused any client `tenant-id`.
fn new_user_attributes(
    tenant_id: &str,
    client_attributes: Option<HashMap<String, Vec<String>>>,
) -> HashMap<String, Vec<String>> {
    let mut attributes = client_attributes.unwrap_or_default();
    attributes
        .insert(TENANT_ID_ATTR_NAME.to_string(), vec![tenant_id.to_string()]);
    attributes
}

#[derive(Deserialize, Debug)]
pub struct CreateUserBody {
    tenant_id: String,
    election_event_id: Option<String>,
    user: User,
    user_roles_ids: Option<Vec<String>>,
    #[serde(default)]
    secret_attributes: Option<HashMap<String, Option<Vec<String>>>>,
}

/// The permissions needed to create the requested user: the create permission
/// of the scope, plus the ones for the secret attributes, the permission labels
/// and the roles that the request sets.
fn create_user_permissions(
    input: &CreateUserBody,
) -> Result<Vec<Permissions>, &'static str> {
    let has_secret_attributes = input
        .secret_attributes
        .as_ref()
        .is_some_and(|attributes| !attributes.is_empty());
    let mut required_perms = Vec::<Permissions>::new();
    if input.election_event_id.is_some() {
        required_perms.push(Permissions::VOTER_CREATE);
        if has_secret_attributes {
            required_perms.push(Permissions::VOTER_SECRET_ATTRIBUTE_WRITE);
        }
    } else {
        if has_secret_attributes {
            return Err("Encrypted attributes are only supported for election-event voters");
        }
        required_perms.push(Permissions::USER_CREATE);
        if let Some(attributes) = &input.user.attributes {
            if attributes.contains_key(PERMISSION_LABELS) {
                // only user who has this permission can edit the user
                // permission_labels if it present in the body.
                required_perms.push(Permissions::PERMISSION_LABEL_WRITE);
            }
        }
    };
    required_perms.extend(trustee_attribute_permission(
        input.user.attributes.as_ref(),
        None,
    ));
    required_perms.extend(trustee_secret_attribute_permission(
        input.secret_attributes.as_ref(),
    ));
    if input
        .user_roles_ids
        .as_ref()
        .is_some_and(|role_ids| !role_ids.is_empty())
    {
        // The same permissions the set-user-role route requires.
        required_perms.push(Permissions::USER_WRITE);
        required_perms.push(Permissions::ROLE_WRITE);
    }
    Ok(required_perms)
}

/// A new user always gets the id of the tenant it is created in, so the request
/// must not carry a `tenant-id` attribute of its own.
fn reject_tenant_id_attribute(user: &User) -> Result<(), String> {
    if user
        .attributes
        .as_ref()
        .is_some_and(|attributes| attributes.contains_key(TENANT_ID_ATTR_NAME))
    {
        return Err(format!("Cannot set {TENANT_ID_ATTR_NAME} attribute"));
    }
    Ok(())
}

#[instrument(skip(claims, body))]
#[post("/create-user", format = "json", data = "<body>")]
pub async fn create_user(
    claims: jwt::JwtClaims,
    body: Json<CreateUserBody>,
) -> Result<Json<User>, JsonError> {
    let input = body.into_inner();
    let has_secret_attributes = input
        .secret_attributes
        .as_ref()
        .is_some_and(|attributes| !attributes.is_empty());
    let required_perms =
        create_user_permissions(&input).map_err(|message| {
            ErrorResponse::new(
                Status::BadRequest,
                message,
                ErrorCode::UnknownError,
            )
        })?;
    authorize(&claims, true, Some(input.tenant_id.clone()), required_perms)
        .map_err(|(status, message)| {
            let code = if status == Status::InternalServerError {
                ErrorCode::InternalServerError
            } else {
                ErrorCode::Unauthorized
            };
            ErrorResponse::new(status, &message, code)
        })?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await
    .map_err(|(status, message)| {
        let code = if status == Status::Forbidden {
            ErrorCode::Unauthorized
        } else {
            ErrorCode::InternalServerError
        };
        ErrorResponse::new(status, &message, code)
    })?;
    reject_tenant_id_attribute(&input.user).map_err(|message| {
        ErrorResponse::new(
            Status::BadRequest,
            &message,
            ErrorCode::UnknownError,
        )
    })?;
    let realm = match input.election_event_id.clone() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    let client = KeycloakAdminClient::new().await.map_err(|error| {
        ErrorResponse::new(
            Status::InternalServerError,
            &format!("Error connecting to Keycloak: {error:?}"),
            ErrorCode::InternalServerError,
        )
    })?;
    let secret_names = if let Some(election_event_id) =
        input.election_event_id.as_deref()
    {
        let config = get_event_secret_attribute_config(
            &input.tenant_id,
            election_event_id,
        )
        .await
        .map_err(|(status, message)| {
            ErrorResponse::new(status, &message, ErrorCode::InternalServerError)
        })?;
        if has_secret_attributes {
            config.validated_names().map_err(|error| {
                ErrorResponse::new(
                    Status::BadRequest,
                    &error.to_string(),
                    ErrorCode::UnknownError,
                )
            })?
        } else {
            config.redacted_names().clone()
        }
    } else {
        HashSet::new()
    };
    if let Some(name) = input.user.attributes.as_ref().and_then(|attributes| {
        attributes.keys().find(|name| secret_names.contains(*name))
    }) {
        return Err(ErrorResponse::new(
            Status::BadRequest,
            &format!(
                "Encrypted voter attribute `{name}` must be supplied through secret_attributes"
            ),
            ErrorCode::UnknownError,
        ));
    }
    let groups = if input.election_event_id.is_some() {
        let voter_group_name =
            env::var("KEYCLOAK_VOTER_GROUP_NAME").map_err(|error| {
                ErrorResponse::new(
                    Status::InternalServerError,
                    &format!("Error reading voter group name: {error:?}"),
                    ErrorCode::InternalServerError,
                )
            })?;
        Some(vec![voter_group_name])
    } else {
        None
    };

    let mut user_attributes =
        new_user_attributes(&input.tenant_id, input.user.attributes.clone());
    let mut user = input.user.clone();
    user.email_verified = Some(true);
    let requested_enabled = user.enabled.unwrap_or(true);
    if has_secret_attributes {
        // Keycloak validates required attributes before assigning the user id.
        // Supply encrypted values under a provisional scope, then bind them to
        // the assigned id below. An incomplete voter must remain disabled.
        user.enabled = Some(false);
        let election_event_id =
            input.election_event_id.as_deref().ok_or_else(|| {
                ErrorResponse::new(
                    Status::BadRequest,
                    "Encrypted attributes require an election event",
                    ErrorCode::UnknownError,
                )
            })?;
        if let Some(secret_attributes) = input.secret_attributes.as_ref() {
            let provisional_id = Uuid::new_v4().to_string();
            let encrypted = encrypt_secret_attribute_map(
                &input.tenant_id,
                election_event_id,
                &provisional_id,
                &secret_names,
                secret_attributes.clone(),
            )
            .await
            .map_err(|error| {
                ErrorResponse::new(
                    Status::BadRequest,
                    &error.to_string(),
                    ErrorCode::UnknownError,
                )
            })?;
            audit_secret_changes(
                &claims,
                &input.tenant_id,
                election_event_id,
                None,
                user.username.as_deref(),
                secret_attributes,
            )
            .await
            .map_err(|(status, message)| {
                ErrorResponse::new(
                    status,
                    &message,
                    ErrorCode::InternalServerError,
                )
            })?;
            user_attributes.extend(encrypted);
        }
    }

    let mut user = client
        .create_user(&realm, &user, Some(user_attributes), groups)
        .await
        .map_err(|error| {
            keycloak_user_error(error, "Error creating user in Keycloak")
        })?;

    match (user.id.clone(), &input.user_roles_ids) {
        (Some(id), Some(user_roles_ids)) => {
            let res: Vec<_> = user_roles_ids
                .into_iter()
                .map(|role_id| client.set_user_role(&realm, &id, &role_id))
                .collect();

            join_all(res).await;
        }
        _ => (),
    };

    if let Some(secret_attributes) = input.secret_attributes {
        if !secret_attributes.is_empty() {
            let user_id = user.id.clone().ok_or_else(|| {
                ErrorResponse::new(
                    Status::InternalServerError,
                    "Keycloak created the voter without returning its id",
                    ErrorCode::InternalServerError,
                )
            })?;
            let election_event_id =
                input.election_event_id.as_deref().ok_or_else(|| {
                    ErrorResponse::new(
                        Status::BadRequest,
                        "Encrypted attributes require an election event",
                        ErrorCode::UnknownError,
                    )
                })?;
            let encrypted = encrypt_secret_attribute_map(
                &input.tenant_id,
                election_event_id,
                &user_id,
                &secret_names,
                secret_attributes.clone(),
            )
            .await
            .map_err(|error| {
                ErrorResponse::new(
                    Status::BadRequest,
                    &error.to_string(),
                    ErrorCode::UnknownError,
                )
            })?;
            audit_secret_changes(
                &claims,
                &input.tenant_id,
                election_event_id,
                Some(&user_id),
                user.username.as_deref(),
                &secret_attributes,
            )
            .await
            .map_err(|(status, message)| {
                ErrorResponse::new(
                    status,
                    &message,
                    ErrorCode::InternalServerError,
                )
            })?;
            user = KeycloakAdminClient::new()
                .await
                .map_err(|error| {
                    ErrorResponse::new(
                        Status::InternalServerError,
                        &format!("Error connecting to Keycloak: {error:?}"),
                        ErrorCode::InternalServerError,
                    )
                })?
                .edit_user(
                    &realm,
                    &user_id,
                    Some(requested_enabled),
                    Some(encrypted),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
                .await
                .map_err(|error| {
                    keycloak_user_error(
                        error,
                        "Voter was created, but its encrypted attributes could not be stored",
                    )
                })?;
        }
    }

    redact_user(&mut user, &secret_names);

    Ok(Json(user))
}

#[derive(Deserialize, Debug)]
pub struct EditUserBody {
    tenant_id: String,
    user_id: String,
    enabled: Option<bool>,
    election_event_id: Option<String>,
    attributes: Option<HashMap<String, Vec<String>>>,
    #[serde(default)]
    secret_attributes: Option<HashMap<String, Option<Vec<String>>>>,
    email: Option<String>,
    first_name: Option<String>,
    last_name: Option<String>,
    username: Option<String>,
    password: Option<String>,
    temporary: Option<bool>,
}

const EMAIL_TLF_ATTRIBUTES: [&str; 2] =
    [MOBILE_PHONE_ATTR_NAME, EMAIL_AND_OR_MOBILE_ATTR_NAME];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VoterEditScope {
    Full,
    EmailTlfOnly,
}

impl VoterEditScope {
    fn from_allowed_roles(allowed_roles: &[String]) -> Self {
        if allowed_roles.contains(&Permissions::VOTER_WRITE.to_string()) {
            Self::Full
        } else {
            Self::EmailTlfOnly
        }
    }
}

fn same_attribute_values(
    requested: &[String],
    current: Option<&Vec<String>>,
) -> bool {
    let mut requested = requested.to_vec();
    let mut current = current.cloned().unwrap_or_default();
    requested.sort();
    current.sort();
    requested == current
}

/// Fields the request would change besides the email and mobile number.
/// A field counts only when it is supplied and differs from the current
/// value, so a form that sends every field back unchanged passes.
fn email_tlf_edit_violations(
    input: &EditUserBody,
    attributes: &HashMap<String, Vec<String>>,
    current: &User,
) -> Vec<String> {
    let mut violations = Vec::new();
    if input
        .enabled
        .is_some_and(|enabled| current.enabled != Some(enabled))
    {
        violations.push("enabled".to_string());
    }
    for (field, requested, current) in [
        ("first_name", &input.first_name, &current.first_name),
        ("last_name", &input.last_name, &current.last_name),
        ("username", &input.username, &current.username),
    ] {
        if requested.is_some() && requested != current {
            violations.push(field.to_string());
        }
    }
    let current_attributes = current.attributes.as_ref();
    let mut changed_attributes: Vec<String> = attributes
        .iter()
        .filter(|(name, values)| {
            !EMAIL_TLF_ATTRIBUTES.contains(&name.as_str())
                && !same_attribute_values(
                    values,
                    current_attributes.and_then(|current| current.get(*name)),
                )
        })
        .map(|(name, _)| format!("attributes.{name}"))
        .collect();
    changed_attributes.sort();
    violations.extend(changed_attributes);
    violations
}

/// Drops everything but the email and mobile number from a request that
/// passed `email_tlf_edit_violations`, so that fields the caller may not
/// change are not written back from a stale copy of the form.
fn keep_only_email_tlf(
    input: &mut EditUserBody,
    attributes: &mut HashMap<String, Vec<String>>,
) {
    input.enabled = None;
    input.first_name = None;
    input.last_name = None;
    input.username = None;
    attributes.retain(|name, _| EMAIL_TLF_ATTRIBUTES.contains(&name.as_str()));
}

pub struct EditUserError(JsonError);

impl std::fmt::Debug for EditUserError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EditUserError")
            .field("status", &self.0 .0)
            .field("code", &self.0 .1 .0.extensions.code)
            .finish()
    }
}

impl EditUserError {
    fn new(status: Status, message: &str, code: ErrorCode) -> Self {
        Self(ErrorResponse::new(status, message, code))
    }

    fn password_policy_violation() -> Self {
        Self::new(
            Status::BadRequest,
            "The password does not comply with the election event password policy",
            ErrorCode::PasswordPolicyViolation,
        )
    }

    fn password_policy_violation_with_details(
        violation: &PasswordPolicyViolation,
    ) -> Self {
        Self(ErrorResponse::password_policy_violation(
            Status::BadRequest,
            &violation.to_string(),
            violation.rule.as_str(),
            violation.required_count,
        ))
    }

    fn from_keycloak(error: anyhow::Error, context: &str) -> Self {
        Self(keycloak_user_error(error, context))
    }
}

impl From<(Status, String)> for EditUserError {
    fn from((status, message): (Status, String)) -> Self {
        let code =
            if status == Status::Unauthorized || status == Status::Forbidden {
                ErrorCode::Unauthorized
            } else if status == Status::InternalServerError {
                ErrorCode::InternalServerError
            } else {
                ErrorCode::UnknownError
            };
        Self::new(status, &message, code)
    }
}

impl<'r> Responder<'r, 'static> for EditUserError {
    fn respond_to(self, request: &'r Request<'_>) -> ResponseResult<'static> {
        self.0.respond_to(request)
    }
}

#[instrument(skip(claims, body))]
#[post("/edit-user", format = "json", data = "<body>")]
pub async fn edit_user(
    claims: jwt::JwtClaims,
    body: Json<EditUserBody>,
) -> Result<Json<EditUserOutput>, EditUserError> {
    let mut input = body.into_inner();
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    let password_only = input.election_event_id.is_some()
        && input.password.is_some()
        && input.enabled.is_none()
        && input.attributes.is_none()
        && input.secret_attributes.is_none()
        && input.email.is_none()
        && input.first_name.is_none()
        && input.last_name.is_none()
        && input.username.is_none();
    let mut required_perms = Vec::<Permissions>::new();
    let has_secret_changes = input
        .secret_attributes
        .as_ref()
        .is_some_and(|attributes| !attributes.is_empty());
    let mut voter_voted_edit = false;
    let mut edit_scope = VoterEditScope::Full;
    if input.election_event_id.is_some() {
        if password_only {
            required_perms.push(Permissions::VOTER_CHANGE_PASSWORD);
        }
        voter_voted_edit = claims
            .hasura_claims
            .allowed_roles
            .contains(&Permissions::VOTER_VOTED_EDIT.to_string());

        if !password_only {
            edit_scope = VoterEditScope::from_allowed_roles(
                &claims.hasura_claims.allowed_roles,
            );
            required_perms.push(match edit_scope {
                VoterEditScope::Full => Permissions::VOTER_WRITE,
                VoterEditScope::EmailTlfOnly => {
                    Permissions::VOTER_EMAIL_TLF_EDIT
                }
            });
            if input.password.is_some() {
                required_perms.push(Permissions::VOTER_CHANGE_PASSWORD);
            }
            if has_secret_changes {
                required_perms.push(Permissions::VOTER_SECRET_ATTRIBUTE_WRITE);
                if edit_scope == VoterEditScope::EmailTlfOnly {
                    required_perms.push(Permissions::VOTER_WRITE);
                }
            }
        }
    } else {
        if has_secret_changes {
            return Err((
                Status::BadRequest,
                "Encrypted attributes are only supported for election-event voters".to_string(),
            )
                .into());
        }
        required_perms.push(Permissions::USER_WRITE);
        if let Some(attributes) = &input.attributes {
            if attributes.contains_key(PERMISSION_LABELS) {
                // only user who has this permission can edit the user
                // permission_labels if it present in the body.
                required_perms.push(Permissions::PERMISSION_LABEL_WRITE);
            }
        }
    };
    required_perms.extend(trustee_secret_attribute_permission(
        input.secret_attributes.as_ref(),
    ));

    authorize(&claims, true, Some(input.tenant_id.clone()), required_perms)?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;
    let realm = match input.election_event_id.clone() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    if input
        .attributes
        .as_ref()
        .is_some_and(|attributes| attributes.contains_key(TRUSTEE_ATTR_NAME))
    {
        let current_user = KeycloakAdminClient::new()
            .await
            .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?
            .get_user(&realm, &input.user_id)
            .await
            .map_err(|error| {
                EditUserError::from_keycloak(
                    error,
                    "Error reading user in Keycloak",
                )
            })?;
        if let Some(permission) = trustee_edit_permission(
            &mut input.attributes,
            current_user.attributes.as_ref(),
        ) {
            authorize(
                &claims,
                true,
                Some(input.tenant_id.clone()),
                vec![permission],
            )?;
        }
    }
    let secret_names = if let Some(election_event_id) =
        input.election_event_id.as_deref()
    {
        if has_secret_changes {
            get_event_validated_secret_names(
                &input.tenant_id,
                election_event_id,
            )
            .await?
        } else {
            get_event_redacted_secret_names(&input.tenant_id, election_event_id)
                .await?
        }
    } else {
        HashSet::new()
    };
    if let Some(name) = input.attributes.as_ref().and_then(|attributes| {
        attributes.keys().find(|name| secret_names.contains(*name))
    }) {
        return Err((
            Status::BadRequest,
            format!(
                "Encrypted voter attribute `{name}` must be supplied through secret_attributes"
            ),
        )
            .into());
    }

    if let (Some(election_event_id), Some(password)) = (
        input.election_event_id.as_deref(),
        input.password.as_deref(),
    ) {
        let password_policy =
            get_realm_password_policy(&input.tenant_id, election_event_id)
                .await
                .map_err(|error| {
                    (
                        Status::InternalServerError,
                        format!(
                    "Failed to read election event Password Policy: {error:#}"
                ),
                    )
                })?;
        password_policy
            .validate_password(password)
            .map_err(|violation| {
                EditUserError::password_policy_violation_with_details(
                    &violation,
                )
            })?;
    }

    let mut hasura_db_client: DbClient =
        get_hasura_pool().await.get().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring hasura db client from pool {:?}", e),
            )
        })?;

    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error acquiring hasura transaction {:?}", e),
            )
        })?;

    // check if the voter has voted
    if !voter_voted_edit {
        if let Some(election_event_id) = input.election_event_id.clone() {
            let mut user = User::default();
            user.id = Some(input.user_id.clone());
            let voters = get_users_with_vote_info(
                &hasura_transaction,
                &input.tenant_id,
                &election_event_id,
                None,
                vec![user],
                None, // filter_by_has_voted
            )
            .await
            .map_err(|e| {
                (
                    Status::InternalServerError,
                    format!("Error listing users with vote info {:?}", e),
                )
            })?;
            let Some(voter) = voters.first() else {
                return Err((
                    Status::InternalServerError,
                    format!("Error listing voter with vote info"),
                )
                    .into());
            };
            if let Some(votes_info) = voter.votes_info.clone() {
                if votes_info.len() > 0 {
                    return Err((
                        Status::Unauthorized,
                        format!("Can't edit a voter that has already cast its ballot"),
                    )
                        .into());
                }
            }
        }
    }

    let mut new_attributes = input.attributes.clone().unwrap_or(HashMap::new());
    if let Some(secret_attributes) = input.secret_attributes.clone() {
        if !secret_attributes.is_empty() {
            let election_event_id =
                input.election_event_id.as_deref().ok_or_else(|| {
                    EditUserError::from((
                        Status::BadRequest,
                        "Encrypted attributes require an election event"
                            .to_string(),
                    ))
                })?;
            let encrypted = encrypt_secret_attribute_map(
                &input.tenant_id,
                election_event_id,
                &input.user_id,
                &secret_names,
                secret_attributes,
            )
            .await
            .map_err(|error| {
                EditUserError::from((Status::BadRequest, error.to_string()))
            })?;
            new_attributes.extend(encrypted);
        }
    }

    // maintain current user attributes and do not allow to override tenant-id
    if new_attributes.contains_key(TENANT_ID_ATTR_NAME) {
        return Err((
            Status::BadRequest,
            "Cannot change tenant-id attribute".to_string(),
        )
            .into());
    }

    let datafix_election_event = match input.election_event_id.as_deref() {
        Some(election_event_id) => {
            let election_event = get_election_event_by_id(
                &hasura_transaction,
                &input.tenant_id,
                election_event_id,
            )
            .await
            .map_err(|err| {
                (
                    Status::InternalServerError,
                    format!("Error getting election event: {err:?}"),
                )
            })?;
            datafix_annotations(&election_event)
                .map_err(|err| (Status::InternalServerError, err.to_string()))?
                .map(|_| election_event)
        }
        None => None,
    };

    hasura_transaction.commit().await.map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error committing voter checks: {err:?}"),
        )
    })?;
    drop(hasura_db_client);

    // The voter before the edit, read once for the email/tlf scope check
    // and for the electoral-log entry of the edit.
    let mut previous_user: Option<User> = None;
    if edit_scope == VoterEditScope::EmailTlfOnly {
        let client = KeycloakAdminClient::new()
            .await
            .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
        let current_user = client
            .get_user(&realm, &input.user_id)
            .await
            .map_err(|error| {
                EditUserError::from_keycloak(
                    error,
                    "Error reading user in Keycloak",
                )
            })?;
        let violations =
            email_tlf_edit_violations(&input, &new_attributes, &current_user);
        if !violations.is_empty() {
            return Err((
                Status::Forbidden,
                format!(
                    "Without the {} permission only the email and mobile number can be changed: {}",
                    Permissions::VOTER_WRITE,
                    violations.join(", ")
                ),
            )
                .into());
        }
        keep_only_email_tlf(&mut input, &mut new_attributes);
        previous_user = Some(current_user);
    }

    if let (Some(election_event_id), Some(secret_attributes)) = (
        input.election_event_id.as_deref(),
        input.secret_attributes.as_ref(),
    ) {
        audit_secret_changes(
            &claims,
            &input.tenant_id,
            election_event_id,
            Some(&input.user_id),
            input.username.as_deref(),
            secret_attributes,
        )
        .await?;
    }

    // For Datafix election events the edit is offloaded to the `edit_user`
    // task, which notifies VoterView (SetNotVoted) and reconciles the voter's
    // cast votes under the per-voter lock. Deferring it keeps the Save button
    // from blocking on the VoterView round-trip, and the admin portal
    // tracks the outcome in the returned task widget. Non-Datafix edits stay
    // synchronous.
    if !password_only {
        if let (Some(election_event_id), Some(_election_event)) =
            (input.election_event_id.as_deref(), datafix_election_event)
        {
            let executer_name = claims
                .name
                .clone()
                .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

            let task_execution = post(
                &input.tenant_id,
                Some(election_event_id),
                ETasksExecution::EDIT_USER,
                &executer_name,
            )
            .await
            .map_err(|error| {
                (
                    Status::InternalServerError,
                    format!(
                        "Failed to insert task execution record: {error:?}"
                    ),
                )
            })?;

            let task_body = EditUserTaskBody {
                tenant_id: input.tenant_id.clone(),
                user_id: input.user_id.clone(),
                election_event_id: election_event_id.to_string(),
                enabled: input.enabled,
                attributes: new_attributes,
                email: input.email.clone(),
                first_name: input.first_name.clone(),
                last_name: input.last_name.clone(),
                username: input.username.clone(),
                password: input.password.clone().map(SecretString::from),
                temporary: input.temporary,
                initiator: Some(ElectoralLogAdminContext::from_claims(&claims)),
            };

            let celery_app = get_celery_app().await;
            if let Err(err) = celery_app
                .send_task(windmill::tasks::edit_user::edit_user::new(
                    task_body,
                    task_execution.clone(),
                ))
                .await
            {
                update_fail(
                    &task_execution,
                    &format!("Failed to send Edit Voter task: {err:?}"),
                )
                .await
                .ok();
                return Err((
                    Status::InternalServerError,
                    format!("Error sending Edit Voter task: {err:?}"),
                )
                    .into());
            }

            info!("Sent EDIT_USER task {}", task_execution.id);

            return Ok(Json(EditUserOutput {
                user: None,
                task_execution: Some(task_execution),
            }));
        }
    }

    let client = KeycloakAdminClient::new()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    // The voter before the edit, for its electoral-log entry. A password-only
    // edit has its own entry.
    let previous_user = match previous_user {
        Some(user) => Some(user),
        None if input.election_event_id.is_some() && !password_only => {
            let user = client.get_user(&realm, &input.user_id).await.map_err(
                |error| {
                    EditUserError::from_keycloak(
                        error,
                        "Error reading user in Keycloak",
                    )
                },
            )?;
            Some(user)
        }
        None => None,
    };
    let changes = previous_user.as_ref().map(|previous_user| {
        VoterChanges::from_edit(
            previous_user,
            &VoterEdit {
                enabled: input.enabled,
                attributes: Some(&new_attributes),
                email: input.email.as_deref(),
                first_name: input.first_name.as_deref(),
                last_name: input.last_name.as_deref(),
                username: input.username.as_deref(),
            },
        )
    });

    let mut user = client
        .edit_user(
            &realm,
            &input.user_id,
            input.enabled,
            Some(new_attributes),
            input.email.clone(),
            input.first_name.clone(),
            input.last_name.clone(),
            input.username.clone(),
            input.password.clone(),
            input.temporary,
        )
        .await
        .map_err(|error| {
            if password_only && is_keycloak_bad_request(&error) {
                EditUserError::password_policy_violation()
            } else {
                EditUserError::from_keycloak(
                    error,
                    "Error editing user in Keycloak",
                )
            }
        })?;

    // The edit is in Keycloak whatever happens next, so a failed voter-edit
    // entry does not stop the password-change entry: it is reported once that
    // has run.
    let edit_entry_error =
        match (input.election_event_id.as_deref(), changes.as_ref()) {
            (Some(election_event_id), Some(changes)) => record_voter_edit(
                &input.tenant_id,
                election_event_id,
                &input.user_id,
                user.username.as_deref(),
                &ElectoralLogAdminContext::from_claims(&claims),
                changes,
            )
            .await
            .err()
            .map(|error| {
                format!(
                "Voter edited, but its electoral-log entry failed: {error:#}"
            )
            }),
            _ => None,
        };

    if let (Some(election_event_id), Some(_)) =
        (input.election_event_id.as_deref(), input.password.as_ref())
    {
        let admin = ElectoralLogAdminContext {
            user_id: claims.hasura_claims.user_id.clone(),
            username: claims.preferred_username.clone(),
            authorized_election_ids: claims
                .hasura_claims
                .authorized_election_ids
                .clone(),
            area_id: claims.hasura_claims.area_id.clone(),
        };
        post_voter_password_change(
            &input.tenant_id,
            election_event_id,
            &input.user_id,
            user.username.clone(),
            &admin,
            VoterPasswordChangeSource::AdminPortal,
        )
        .await
        .map_err(|error| -> EditUserError {
            (
                Status::InternalServerError,
                with_entry_error(
                    format!("Voter password changed, but its electoral-log entry failed: {error:#}"),
                    edit_entry_error.as_deref(),
                ),
            )
                .into()
        })?;
    }
    if let Some(error) = edit_entry_error {
        return Err((Status::InternalServerError, error).into());
    }

    redact_user(&mut user, &secret_names);
    Ok(Json(EditUserOutput {
        user: Some(user),
        task_execution: None,
    }))
}

#[derive(Deserialize, Debug)]
pub struct GetUserBody {
    tenant_id: String,
    election_event_id: Option<String>,
    user_id: String,
}

#[instrument(skip(claims))]
#[post("/get-user", format = "json", data = "<body>")]
pub async fn get_user(
    claims: jwt::JwtClaims,
    body: Json<GetUserBody>,
) -> Result<Json<User>, (Status, String)> {
    let input = body.into_inner();
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    let required_perm: Permissions = if input.election_event_id.is_some() {
        Permissions::VOTER_READ
    } else {
        Permissions::USER_READ
    };
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;
    let realm = match input.election_event_id.as_ref() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    let client = KeycloakAdminClient::new()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
    let mut user = client
        .get_user(&realm, &input.user_id)
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    if let Some(election_event_id) = input.election_event_id.as_deref() {
        let secret_names = get_event_redacted_secret_names(
            &input.tenant_id,
            election_event_id,
        )
        .await?;
        redact_user(&mut user, &secret_names);
    }

    Ok(Json(user))
}

#[derive(Deserialize, Debug)]
pub struct RevealSecretAttributeBody {
    tenant_id: String,
    election_event_id: String,
    user_id: String,
    attribute_name: String,
}

#[derive(Serialize, Debug)]
pub struct RevealSecretAttributeOutput {
    attribute_name: String,
    values: Vec<String>,
}

#[instrument(skip(claims, body))]
#[post("/reveal-voter-secret-attribute", format = "json", data = "<body>")]
pub async fn reveal_voter_secret_attribute(
    claims: jwt::JwtClaims,
    body: Json<RevealSecretAttributeBody>,
) -> Result<Json<RevealSecretAttributeOutput>, (Status, String)> {
    let input = body.into_inner();
    validate_keycloak_scope(
        &input.tenant_id,
        Some(input.election_event_id.as_str()),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![
            Permissions::VOTER_READ,
            Permissions::VOTER_SECRET_ATTRIBUTE_READ,
        ],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        Some(input.election_event_id.as_str()),
    )
    .await?;
    let secret_names = get_event_validated_secret_names(
        &input.tenant_id,
        &input.election_event_id,
    )
    .await?;
    if !secret_names.contains(&input.attribute_name) {
        return Err((
            Status::BadRequest,
            format!(
                "User-profile attribute `{}` is not configured as encrypted",
                input.attribute_name
            ),
        ));
    }

    let realm = get_event_realm(&input.tenant_id, &input.election_event_id);
    let user = KeycloakAdminClient::new()
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error connecting to Keycloak: {error:?}"),
            )
        })?
        .get_user(&realm, &input.user_id)
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error reading voter from Keycloak: {error:?}"),
            )
        })?;
    let encrypted_values = user_attribute_values(&user, &input.attribute_name);
    let attribute_names = [input.attribute_name.clone()];
    audit_secret_attributes(
        &claims,
        &input.tenant_id,
        &input.election_event_id,
        VoterSecretAttributeAction::Reveal,
        VoterSecretAttributeAudit {
            voter_id: Some(&input.user_id),
            voter_username: user.username.as_deref(),
            attribute_names: &attribute_names,
            document_id: None,
        },
    )
    .await?;
    let values = decrypt_attribute_values(
        &input.tenant_id,
        &input.election_event_id,
        &input.user_id,
        &input.attribute_name,
        &encrypted_values,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Error decrypting voter attribute: {error:#}"),
        )
    })?;

    Ok(Json(RevealSecretAttributeOutput {
        attribute_name: input.attribute_name,
        values,
    }))
}

#[instrument(skip(claims))]
#[post("/import-users", format = "json", data = "<body>")]
pub async fn import_users_f(
    claims: jwt::JwtClaims,
    body: Json<import_users::ImportUsersBody>,
) -> Result<Json<ImportUsersOutput>, (Status, String)> {
    let input = body.clone().into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let election_event_id = input.election_event_id.clone().unwrap_or_default();
    let is_admin = election_event_id.is_empty();
    info!("Calculated is_admin: {}", is_admin);

    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());
    let required_perm: Permissions = if input.election_event_id.is_some() {
        Permissions::VOTER_CREATE
    } else {
        Permissions::USER_CREATE
    };

    // Insert the task execution record
    let task_execution = post(
        &tenant_id,
        Some(&election_event_id),
        ETasksExecution::IMPORT_USERS,
        &executer_name,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to insert task execution record: {error:?}"),
        )
    })?;

    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;
    let celery_app = get_celery_app().await;

    let mut task_input = input.clone();
    task_input.is_admin = is_admin;
    task_input.may_write_secret_attributes = input.election_event_id.is_some()
        && authorize(
            &claims,
            true,
            Some(input.tenant_id.clone()),
            vec![Permissions::VOTER_SECRET_ATTRIBUTE_WRITE],
        )
        .is_ok();
    task_input.secret_write_initiator = task_input
        .may_write_secret_attributes
        .then(|| ElectoralLogAdminContext::from_claims(&claims));
    task_input.privileges = import_users_privileges(&claims, &input.tenant_id);

    if let Err(err) = celery_app
        .send_task(import_users::import_users::new(
            task_input,
            task_execution.clone(),
        ))
        .await
    {
        error!(
            "Failed to send IMPORT_USERS task {}: {err:?}",
            task_execution.id
        );
        // The send may have failed after the task reached the queue, so only a
        // task still in progress is failed and a worker's final status is kept.
        // The portal's task widget reads the task by id and shows this log.
        update_export_fail(
            &task_execution,
            &format!(
                "Could not send the Import Voters task to the task queue: {err:?}. It is not known whether the task reached the queue, so check the voters before importing the file again."
            ),
        )
        .await
        .map_err(|update_error| {
            (
                Status::InternalServerError,
                format!(
                    "Error sending Import Voters task: {err:?}; failed to mark the task as failed: {update_error:?}"
                ),
            )
        })?;
        return Ok(Json(ImportUsersOutput { task_execution }));
    }

    info!("Sent IMPORT_USERS task {}", task_execution.id);

    let output = ImportUsersOutput {
        task_execution: task_execution.clone(),
    };

    Ok(Json(output))
}

#[instrument(skip(claims, input))]
#[post("/export-users", format = "json", data = "<input>")]
pub async fn export_users_f(
    claims: jwt::JwtClaims,
    input: Json<ExportUsersBody>,
) -> Result<Json<ExportUsersOutput>, (Status, String)> {
    let body = input.into_inner();
    let tenant_id = body.tenant_id.clone();
    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    let required_perm = if body.election_event_id.clone().is_some() {
        Permissions::VOTER_READ
    } else {
        Permissions::USER_READ
    };

    authorize(
        &claims,
        true,
        Some(body.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &body.tenant_id,
        body.election_event_id.as_deref(),
    )
    .await?;

    let may_read_secret_attributes = if body.include_secret_attributes {
        if body.election_event_id.is_none() {
            return Err((
                Status::BadRequest,
                "Secret attributes can only be included in an election-event voter export"
                    .to_string(),
            ));
        }
        authorize(
            &claims,
            true,
            Some(body.tenant_id.clone()),
            vec![Permissions::VOTER_SECRET_ATTRIBUTE_READ],
        )?;
        true
    } else {
        false
    };

    let document_id = Uuid::new_v4().to_string();
    if let (true, Some(election_event_id)) = (
        may_read_secret_attributes,
        body.election_event_id.as_deref(),
    ) {
        audit_secret_attributes(
            &claims,
            &body.tenant_id,
            election_event_id,
            VoterSecretAttributeAction::Export,
            VoterSecretAttributeAudit {
                voter_id: None,
                voter_username: None,
                attribute_names: &[],
                document_id: Some(&document_id),
            },
        )
        .await?;
    }

    // Authorize before creating the task row, then persist a task-bound grant.
    // The worker reloads this row and never trusts a broker-supplied boolean.
    let task_execution =
        if let Some(ref election_event_id) = body.election_event_id {
            Some(
                post_with_annotations(
                    &tenant_id,
                    Some(election_event_id),
                    ETasksExecution::EXPORT_VOTERS,
                    &executer_name,
                    secret_export_task_annotations(
                        &document_id,
                        may_read_secret_attributes,
                    ),
                )
                .await
                .map_err(|error| {
                    (
                        Status::InternalServerError,
                        format!(
                            "Failed to insert task execution record: {error:?}"
                        ),
                    )
                })?,
            )
        } else {
            None
        };

    let celery_app = get_celery_app().await;

    let celery_task = match celery_app
        .send_task(export_users::export_users::new(
            ExportBody::Users {
                tenant_id: body.tenant_id,
                election_event_id: body.election_event_id.clone(),
                election_id: body.election_id,
                include_secret_attributes: body.include_secret_attributes,
            },
            document_id.clone(),
            task_execution.clone(),
        ))
        .await
    {
        Ok(celery_task) => celery_task,
        Err(err) => {
            if let Some(task_execution) = &task_execution {
                update_fail(
                    task_execution,
                    &format!("Failed to enqueue voter export: {err:?}"),
                )
                .await
                .map_err(|update_error| {
                    (
                        Status::InternalServerError,
                        format!(
                            "Failed to revoke voter export authorization: {update_error:?}"
                        ),
                    )
                })?;
            }
            return Ok(Json(ExportUsersOutput {
                document_id,
                error_msg: Some(format!(
                    "Error sending Export Users task: ${err}"
                )),
                task_execution: task_execution.clone(),
            }));
        }
    };

    let output = ExportUsersOutput {
        document_id,
        error_msg: None,
        task_execution: task_execution.clone(),
    };

    info!("Sent EXPORT_USERS task");

    Ok(Json(output))
}

#[instrument(skip(claims))]
#[post("/export-tenant-users", format = "json", data = "<input>")]
pub async fn export_tenant_users_f(
    claims: jwt::JwtClaims,
    input: Json<ExportTenantUsersBody>,
) -> Result<Json<export_users::ExportUsersOutput>, (Status, String)> {
    let body = input.into_inner();
    let required_perm = Permissions::USER_READ;

    authorize(
        &claims,
        true,
        Some(body.tenant_id.clone()),
        vec![Permissions::USER_READ],
    )?;
    let document_id = Uuid::new_v4().to_string();
    let celery_app = get_celery_app().await;
    let celery_task = match celery_app
        .send_task(export_users::export_users::new(
            ExportBody::TenantUsers {
                tenant_id: body.tenant_id,
            },
            document_id.clone(),
            None,
        ))
        .await
    {
        Ok(celery_task) => celery_task,
        Err(err) => {
            return Ok(Json(ExportUsersOutput {
                document_id,
                error_msg: Some(format!(
                    "Error sending Export Users task: ${err}"
                )),
                task_execution: None,
            }));
        }
    };

    let output = export_users::ExportUsersOutput {
        document_id: document_id,
        error_msg: None,
        task_execution: None,
    };
    info!("Sent EXPORT_TENANT_USERS task {}", celery_task.task_id);

    Ok(Json(output))
}

#[derive(Deserialize, Debug)]
pub struct GetUserProfileAttributesBody {
    tenant_id: String,
    election_event_id: Option<String>,
}

#[instrument(skip(claims))]
#[post("/get-user-profile-attributes", format = "json", data = "<body>")]
pub async fn get_user_profile_attributes(
    claims: jwt::JwtClaims,
    body: Json<GetUserProfileAttributesBody>,
) -> Result<Json<Vec<UserProfileAttribute>>, (Status, String)> {
    let required_perm = if body.election_event_id.is_some() {
        Permissions::VOTER_READ
    } else {
        Permissions::USER_READ
    };

    let input = body.into_inner();
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;

    let realm = match input.election_event_id {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };

    let client = KeycloakAdminClient::new()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    let attributes_res = client
        .get_user_profile_attributes(&realm)
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    Ok(Json(attributes_res))
}

#[instrument(skip(claims))]
#[post("/get-user-profile-configuration", format = "json", data = "<body>")]
pub async fn get_user_profile_configuration(
    claims: jwt::JwtClaims,
    body: Json<GetUserProfileAttributesBody>,
) -> Result<Json<UserProfileConfiguration>, (Status, String)> {
    let required_perm = if body.election_event_id.is_some() {
        Permissions::VOTER_READ
    } else {
        Permissions::USER_READ
    };

    let input = body.into_inner();
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    event_permitted(
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .await?;

    let realm = match input.election_event_id {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };

    let client = KeycloakAdminClient::new()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    let configuration = client
        .get_user_profile_configuration(&realm)
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    Ok(Json(configuration))
}

#[cfg(test)]
mod tests {
    #[test]
    fn blank_secret_values_are_audited_as_clears() {
        let attributes = std::collections::HashMap::from([
            ("blank".into(), Some(vec!["".into(), "  ".into()])),
            ("value".into(), Some(vec!["".into(), " actual ".into()])),
        ]);
        let (set, cleared) = super::secret_change_names(&attributes);
        assert_eq!(set, vec!["value"]);
        assert_eq!(cleared, vec!["blank"]);
    }

    #[test]
    fn secret_query_guard_matches_sql_attribute_normalization() {
        let names =
            std::collections::HashSet::from(["private-reference".to_string()]);
        for attributes in [
            serde_json::json!({"private-reference": "value"}),
            serde_json::json!({"'private-reference'": "value"}),
        ] {
            let input: super::GetUsersBody =
                serde_json::from_value(serde_json::json!({
                    "tenant_id": "tenant", "attributes": attributes
                }))
                .unwrap();
            assert!(super::ensure_secret_attributes_not_queried(
                &input, &names
            )
            .is_err());
        }
        for field in ["private-reference", "'private-reference'"] {
            let input: super::GetUsersBody = serde_json::from_value(serde_json::json!({
                "tenant_id": "tenant", "sort": {"'field'": field, "'order'": "'ASC'"}
            })).unwrap();
            assert!(super::ensure_secret_attributes_not_queried(
                &input, &names
            )
            .is_err());
        }
        let public: super::GetUsersBody = serde_json::from_value(serde_json::json!({
            "tenant_id": "tenant", "attributes": {"'public-reference'": "value"},
            "sort": {"'field'": "'public-reference'", "'order'": "'ASC'"}
        })).unwrap();
        assert!(super::ensure_secret_attributes_not_queried(&public, &names)
            .is_ok());
    }

    use super::{
        new_user_attributes, trustee_attribute_permission,
        trustee_edit_permission, trustee_secret_attribute_permission,
    };
    use sequent_core::types::keycloak::{
        TENANT_ID_ATTR_NAME, TRUSTEE_ATTR_NAME,
    };
    use sequent_core::types::permissions::Permissions;
    use std::collections::HashMap;

    fn attributes(entries: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
        entries
            .iter()
            .map(|(name, values)| {
                (
                    name.to_string(),
                    values.iter().map(|value| value.to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn setting_the_trustee_attribute_requires_trustee_write() {
        let requested = attributes(&[(TRUSTEE_ATTR_NAME, &["trustee1"])]);
        assert_eq!(
            trustee_attribute_permission(Some(&requested), None),
            Some(Permissions::TRUSTEE_WRITE)
        );
    }

    #[test]
    fn changing_the_trustee_attribute_requires_trustee_write() {
        let current = attributes(&[(TRUSTEE_ATTR_NAME, &["trustee1"])]);
        for requested in [
            attributes(&[(TRUSTEE_ATTR_NAME, &["trustee2"])]),
            attributes(&[(TRUSTEE_ATTR_NAME, &["trustee1", "trustee2"])]),
            attributes(&[(TRUSTEE_ATTR_NAME, &[])]),
        ] {
            assert_eq!(
                trustee_attribute_permission(Some(&requested), Some(&current)),
                Some(Permissions::TRUSTEE_WRITE)
            );
        }
    }

    #[test]
    fn an_unchanged_trustee_attribute_needs_no_trustee_write() {
        let current = attributes(&[
            (TRUSTEE_ATTR_NAME, &["trustee1"]),
            ("area-id", &["area"]),
        ]);
        let requested = attributes(&[(TRUSTEE_ATTR_NAME, &["trustee1"])]);
        assert_eq!(
            trustee_attribute_permission(Some(&requested), Some(&current)),
            None
        );
    }

    #[test]
    fn reordered_trustee_values_need_no_trustee_write() {
        let current =
            attributes(&[(TRUSTEE_ATTR_NAME, &["trustee1", "trustee2"])]);
        let mut requested = Some(attributes(&[
            (TRUSTEE_ATTR_NAME, &["trustee2", "trustee1"]),
            ("other", &["value"]),
        ]));
        assert_eq!(
            trustee_attribute_permission(requested.as_ref(), Some(&current)),
            None
        );
        assert_eq!(
            trustee_edit_permission(&mut requested, Some(&current)),
            None
        );
        assert_eq!(requested, Some(attributes(&[("other", &["value"])])));
    }

    #[test]
    fn an_edit_leaves_an_unchanged_trustee_out_of_the_update() {
        let current = attributes(&[(TRUSTEE_ATTR_NAME, &["trustee1"])]);
        let mut requested = Some(attributes(&[
            (TRUSTEE_ATTR_NAME, &["trustee1"]),
            ("other", &["value"]),
        ]));
        assert_eq!(
            trustee_edit_permission(&mut requested, Some(&current)),
            None
        );
        assert_eq!(requested, Some(attributes(&[("other", &["value"])])));
    }

    #[test]
    fn an_edit_keeps_a_changed_trustee_in_the_update() {
        let current = attributes(&[(TRUSTEE_ATTR_NAME, &["trustee1"])]);
        let changed = attributes(&[(TRUSTEE_ATTR_NAME, &["trustee2"])]);
        let mut requested = Some(changed.clone());
        assert_eq!(
            trustee_edit_permission(&mut requested, Some(&current)),
            Some(Permissions::TRUSTEE_WRITE)
        );
        assert_eq!(requested, Some(changed));
    }

    #[test]
    fn a_secret_trustee_attribute_requires_trustee_write() {
        for value in [None, Some(vec!["trustee1".to_string()])] {
            let secret_attributes =
                HashMap::from([(TRUSTEE_ATTR_NAME.to_string(), value)]);
            assert_eq!(
                trustee_secret_attribute_permission(Some(&secret_attributes)),
                Some(Permissions::TRUSTEE_WRITE)
            );
        }
    }

    #[test]
    fn other_secret_attributes_need_no_trustee_write() {
        let secret_attributes =
            HashMap::from([("national-id".to_string(), None)]);
        assert_eq!(
            trustee_secret_attribute_permission(Some(&secret_attributes)),
            None
        );
        assert_eq!(trustee_secret_attribute_permission(None), None);
    }

    #[test]
    fn other_attributes_need_no_trustee_write() {
        let requested = attributes(&[("area-id", &["area"])]);
        assert_eq!(trustee_attribute_permission(Some(&requested), None), None);
        assert_eq!(trustee_attribute_permission(None, None), None);
    }

    #[test]
    fn new_user_attributes_keep_a_single_own_tenant_id() {
        let requested = attributes(&[
            (TENANT_ID_ATTR_NAME, &["tenant-a"]),
            ("area-id", &["area"]),
        ]);
        assert_eq!(
            new_user_attributes("tenant-a", Some(requested)),
            attributes(&[
                (TENANT_ID_ATTR_NAME, &["tenant-a"]),
                ("area-id", &["area"]),
            ])
        );
    }

    #[test]
    fn new_user_attributes_set_the_tenant_id() {
        assert_eq!(
            new_user_attributes("tenant-a", None),
            attributes(&[(TENANT_ID_ATTR_NAME, &["tenant-a"])])
        );
    }

    use super::{
        user_profile_error, EditUserError, MAX_REPORTED_USER_PROFILE_ERRORS,
    };
    use rocket::http::Status;
    use sequent_core::services::keycloak::{
        PasswordPolicyRule, PasswordPolicyViolation, UserProfileValidationError,
    };

    fn refused(field: &str) -> UserProfileValidationError {
        UserProfileValidationError {
            field: Some(field.to_string()),
            error_message: Some("error-invalid-length".to_string()),
            params: Some(vec![field.into(), 1.into(), 2.into()]),
        }
    }

    #[test]
    fn a_refused_attribute_is_a_structured_bad_request() {
        let response = user_profile_error(&[refused("roll")]);
        let extensions = &response.1 .0.extensions;

        assert_eq!(response.0, Status::BadRequest);
        assert_eq!(extensions.code, "UserProfileValidation");
        assert_eq!(extensions.user_profile_errors_total, Some(1));
        assert!(response.1 .0.message.contains("roll"));
        assert!(response.1 .0.message.contains("error-invalid-length"));
    }

    #[test]
    fn every_refused_attribute_is_reported_in_order() {
        let response = user_profile_error(&[refused("ward"), refused("roll")]);
        let reported = response
            .1
             .0
            .extensions
            .user_profile_errors
            .as_ref()
            .unwrap();

        assert_eq!(reported.len(), 2);
        assert_eq!(reported[0].field.as_deref(), Some("ward"));
        assert_eq!(reported[1].field.as_deref(), Some("roll"));
        let message = &response.1 .0.message;
        assert!(message.find("ward") < message.find("roll"));
    }

    #[test]
    fn a_long_list_of_refused_attributes_is_capped_and_counted() {
        let validations: Vec<UserProfileValidationError> = (0..15)
            .map(|index| refused(&format!("field_{index}")))
            .collect();

        let response = user_profile_error(&validations);
        let extensions = &response.1 .0.extensions;
        let reported = extensions.user_profile_errors.as_ref().unwrap();

        assert_eq!(reported.len(), MAX_REPORTED_USER_PROFILE_ERRORS);
        // The count is of everything refused, not of what was listed.
        assert_eq!(extensions.user_profile_errors_total, Some(15));
        assert!(response.1 .0.message.contains("(and 5 more)"));
        assert!(!response.1 .0.message.contains("field_10"));
    }

    #[test]
    fn a_short_list_does_not_claim_there_are_more() {
        let response = user_profile_error(&[refused("roll")]);

        assert!(!response.1 .0.message.contains("more"));
    }

    #[test]
    fn password_policy_violation_is_a_structured_bad_request() {
        let response = EditUserError::password_policy_violation_with_details(
            &PasswordPolicyViolation {
                rule: PasswordPolicyRule::Digits,
                required_count: 3,
            },
        );

        assert_eq!(response.0 .0, Status::BadRequest);
        assert_eq!(response.0 .1 .0.extensions.code, "PasswordPolicyViolation");
        assert_eq!(
            response.0 .1 .0.extensions.password_policy_rule.as_deref(),
            Some("digits")
        );
        assert_eq!(
            response.0 .1 .0.extensions.password_policy_required_count,
            Some(3)
        );
        assert_eq!(
            response.0 .1 .0.message,
            "Password does not contain enough digits"
        );
    }

    fn create_user_body(body: serde_json::Value) -> super::CreateUserBody {
        serde_json::from_value(body).expect("valid create-user body")
    }

    fn required_for(body: serde_json::Value) -> Vec<Permissions> {
        super::create_user_permissions(&create_user_body(body))
            .expect("permissions must be computed")
    }

    /// Setting roles on a new user needs the permissions of the set-user-role
    /// route, in the tenant scope and in the election-event scope.
    #[test]
    fn assigning_roles_on_create_requires_user_and_role_write() {
        for scope in [
            serde_json::json!({"tenant_id": "tenant"}),
            serde_json::json!({
                "tenant_id": "tenant", "election_event_id": "event"
            }),
        ] {
            let mut body = scope.clone();
            body["user"] = serde_json::json!({"username": "new-user"});
            body["user_roles_ids"] = serde_json::json!(["admin-group-id"]);
            let required = required_for(body);
            assert!(
                required.contains(&Permissions::USER_WRITE)
                    && required.contains(&Permissions::ROLE_WRITE),
                "{scope}: {required:?}"
            );
        }
    }

    /// The admin portal sends an empty role list when no role is selected, and
    /// that must keep needing only the create permission.
    #[test]
    fn creating_without_roles_requires_only_create() {
        for user_roles_ids in [serde_json::json!(null), serde_json::json!([])] {
            assert_eq!(
                required_for(serde_json::json!({
                    "tenant_id": "tenant",
                    "user": {"username": "new-user"},
                    "user_roles_ids": user_roles_ids,
                })),
                vec![Permissions::USER_CREATE]
            );
            assert_eq!(
                required_for(serde_json::json!({
                    "tenant_id": "tenant",
                    "election_event_id": "event",
                    "user": {"username": "new-voter"},
                    "user_roles_ids": user_roles_ids,
                })),
                vec![Permissions::VOTER_CREATE]
            );
        }
    }

    /// Permission labels keep needing their own permission, on top of the ones
    /// for the roles.
    #[test]
    fn creating_with_permission_labels_and_roles_requires_every_permission() {
        let required = required_for(serde_json::json!({
            "tenant_id": "tenant",
            "user": {
                "username": "new-user",
                "attributes": {"permission_labels": ["label-a"]}
            },
            "user_roles_ids": ["group-id"],
        }));
        assert_eq!(
            required,
            vec![
                Permissions::USER_CREATE,
                Permissions::PERMISSION_LABEL_WRITE,
                Permissions::USER_WRITE,
                Permissions::ROLE_WRITE,
            ]
        );
    }

    /// A new user always gets the id of the tenant it is created in, so a
    /// request that carries a `tenant-id` attribute, whatever its value, is
    /// refused while other attributes are accepted.
    #[test]
    fn creating_with_a_tenant_id_attribute_is_rejected() {
        for tenant_id in ["tenant", "another-tenant"] {
            let body = create_user_body(serde_json::json!({
                "tenant_id": "tenant",
                "user": {
                    "username": "new-user",
                    "attributes": {"tenant-id": [tenant_id]}
                },
            }));
            let message = super::reject_tenant_id_attribute(&body.user)
                .expect_err("tenant-id must be rejected");
            assert!(message.contains(super::TENANT_ID_ATTR_NAME), "{message}");
        }

        for user in [
            serde_json::json!({"username": "new-user"}),
            serde_json::json!({
                "username": "new-user",
                "attributes": {"customerReference": ["REF-1"]}
            }),
        ] {
            let body = create_user_body(serde_json::json!({
                "tenant_id": "tenant",
                "user": user,
            }));
            assert!(super::reject_tenant_id_attribute(&body.user).is_ok());
        }
    }

    mod voter_edit_scope {
        use super::super::{
            email_tlf_edit_violations, keep_only_email_tlf, EditUserBody,
            VoterEditScope,
        };
        use sequent_core::types::keycloak::{
            User, AUTHORIZED_ELECTION_IDS_NAME, EMAIL_AND_OR_MOBILE_ATTR_NAME,
            MOBILE_PHONE_ATTR_NAME,
        };
        use sequent_core::types::permissions::Permissions;
        use serde_json::{json, Value};
        use std::collections::HashMap;

        const AREA_ID: &str = "area-id";

        fn current_attributes() -> HashMap<String, Vec<String>> {
            HashMap::from([
                (AREA_ID.to_string(), vec!["area-1".to_string()]),
                (
                    AUTHORIZED_ELECTION_IDS_NAME.to_string(),
                    vec!["election-1".to_string(), "election-2".to_string()],
                ),
                (
                    MOBILE_PHONE_ATTR_NAME.to_string(),
                    vec!["+34600000001".to_string()],
                ),
                (
                    EMAIL_AND_OR_MOBILE_ATTR_NAME.to_string(),
                    vec!["email".to_string()],
                ),
            ])
        }

        fn current_voter() -> User {
            User {
                id: Some("voter".to_string()),
                attributes: Some(current_attributes()),
                email: Some("voter@example.com".to_string()),
                enabled: Some(true),
                first_name: Some("Ada".to_string()),
                last_name: Some("Lovelace".to_string()),
                username: Some("ada".to_string()),
                ..Default::default()
            }
        }

        fn violations(fields: Value) -> Vec<String> {
            let mut body = json!({
                "tenant_id": "tenant",
                "user_id": "voter",
                "election_event_id": "event",
            });
            if let (Some(body), Some(fields)) =
                (body.as_object_mut(), fields.as_object())
            {
                body.extend(fields.clone());
            }
            let input: EditUserBody =
                serde_json::from_value(body).expect("valid edit body");
            let attributes = input.attributes.clone().unwrap_or_default();
            email_tlf_edit_violations(&input, &attributes, &current_voter())
        }

        fn attributes_with(name: &str, values: &[&str]) -> Value {
            let mut attributes = current_attributes();
            attributes.insert(
                name.to_string(),
                values.iter().map(|value| value.to_string()).collect(),
            );
            json!(attributes)
        }

        #[test]
        fn voter_write_keeps_the_full_edit_scope() {
            let roles = vec![
                "admin-user".to_string(),
                Permissions::VOTER_WRITE.to_string(),
                Permissions::VOTER_EMAIL_TLF_EDIT.to_string(),
            ];
            assert_eq!(
                VoterEditScope::from_allowed_roles(&roles),
                VoterEditScope::Full
            );
        }

        #[test]
        fn email_tlf_edit_without_voter_write_is_limited_to_email_and_mobile() {
            let roles = vec![
                "admin-user".to_string(),
                Permissions::VOTER_EMAIL_TLF_EDIT.to_string(),
            ];
            assert_eq!(
                VoterEditScope::from_allowed_roles(&roles),
                VoterEditScope::EmailTlfOnly
            );
        }

        #[test]
        fn email_tlf_scope_rejects_enabled_change() {
            assert_eq!(violations(json!({"enabled": false})), vec!["enabled"]);
        }

        #[test]
        fn email_tlf_scope_rejects_name_and_username_changes() {
            assert_eq!(
                violations(json!({
                    "first_name": "Grace",
                    "last_name": "Hopper",
                    "username": "grace",
                })),
                vec!["first_name", "last_name", "username"]
            );
        }

        #[test]
        fn email_tlf_scope_rejects_area_change() {
            assert_eq!(
                violations(json!({
                    "attributes": attributes_with(AREA_ID, &["area-2"]),
                })),
                vec!["attributes.area-id"]
            );
        }

        #[test]
        fn email_tlf_scope_rejects_authorized_elections_change() {
            assert_eq!(
                violations(json!({
                    "attributes": attributes_with(
                        AUTHORIZED_ELECTION_IDS_NAME,
                        &["election-1"],
                    ),
                })),
                vec!["attributes.authorized-election-ids"]
            );
        }

        #[test]
        fn email_tlf_scope_rejects_new_attribute() {
            assert_eq!(
                violations(json!({"attributes": {"vote-weight": ["5"]}})),
                vec!["attributes.vote-weight"]
            );
        }

        #[test]
        fn email_tlf_scope_allows_email_and_mobile_changes() {
            let mut attributes = current_attributes();
            attributes.insert(
                MOBILE_PHONE_ATTR_NAME.to_string(),
                vec!["+34600000002".to_string()],
            );
            attributes.insert(
                EMAIL_AND_OR_MOBILE_ATTR_NAME.to_string(),
                vec!["email".to_string(), "mobile".to_string()],
            );
            attributes.insert(
                AUTHORIZED_ELECTION_IDS_NAME.to_string(),
                vec!["election-2".to_string(), "election-1".to_string()],
            );
            assert!(violations(json!({
                "enabled": true,
                "email": "new@example.com",
                "first_name": "Ada",
                "last_name": "Lovelace",
                "temporary": true,
                "attributes": attributes,
            }))
            .is_empty());
        }

        #[test]
        fn email_tlf_scope_forwards_only_email_and_mobile() {
            let body = json!({
                "tenant_id": "tenant",
                "user_id": "voter",
                "election_event_id": "event",
                "enabled": true,
                "email": "new@example.com",
                "first_name": "Ada",
                "last_name": "Lovelace",
                "username": "ada",
                "attributes": current_attributes(),
            });
            let mut input: EditUserBody =
                serde_json::from_value(body).expect("valid edit body");
            let mut attributes = input.attributes.clone().unwrap_or_default();
            keep_only_email_tlf(&mut input, &mut attributes);
            assert_eq!(input.enabled, None);
            assert_eq!(input.first_name, None);
            assert_eq!(input.last_name, None);
            assert_eq!(input.username, None);
            assert_eq!(input.email.as_deref(), Some("new@example.com"));
            let mut names: Vec<&str> =
                attributes.keys().map(String::as_str).collect();
            names.sort();
            assert_eq!(
                names,
                vec![EMAIL_AND_OR_MOBILE_ATTR_NAME, MOBILE_PHONE_ATTR_NAME]
            );
        }

        #[test]
        fn email_tlf_scope_ignores_fields_left_out() {
            assert!(violations(json!({})).is_empty());
            assert!(violations(json!({"enabled": null, "attributes": {}}))
                .is_empty());
        }
    }
}
