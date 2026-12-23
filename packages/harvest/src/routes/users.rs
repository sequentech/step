// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::adapters::user_tasks::{
    audit_secret_attributes, AuditedUserExportDocuments,
    CeleryUserTaskDispatch, ClaimsUserTaskAuthorization,
    WindmillUserTaskLedger,
};
use crate::ports::database::DatabasePools;
use crate::ports::identity::IdentityAdmin;
use crate::services::access::{
    create_user_permissions, delete_permission, edit_user_access,
    read_permission, same_attribute_values, sets_trustee,
    trustee_edit_permission, writes_secret_attributes, UserEdit,
    UserEditAccess, UserScope,
};
use crate::services::audit::{self, PasswordEdit};
use crate::services::authorization::{authorize, permitted_event_election_ids};
use crate::services::dependencies::HarvestServices;
use crate::services::tenant_activity::{TenantAction, TenantActivityRecorder};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use crate::types::optional::OptionalId;
use crate::types::resources::{Aggregate, DataList, TotalAggregate};
use anyhow::{anyhow, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use electoral_log::adapters::ballot_box_status::VoterBallotState;
use rocket::futures::future::join_all;
use rocket::http::Status;
use rocket::response::{Responder, Result as ResponseResult};
use rocket::serde::json::Json;
use rocket::Request;
use rocket::State;
use sequent_core::services::jwt;
use sequent_core::services::keycloak::validate_keycloak_scope;
use sequent_core::services::keycloak::{
    get_event_realm, get_realm_password_policy, get_tenant_realm,
    get_user_profile_validation_errors, is_keycloak_bad_request,
    PasswordPolicyViolation, UserProfileValidationError,
};
use sequent_core::services::keycloak::{GroupInfo, KeycloakAdminClient};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::keycloak::AREA_ID_ATTR_NAME;
use sequent_core::types::keycloak::{
    User, UserProfileAttribute, UserProfileConfiguration,
    MOBILE_PHONE_ATTR_NAME, TENANT_ID_ATTR_NAME,
};
use sequent_core::types::permissions::Permissions;
use serde::Deserialize;
use serde::Serialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::env;
use tracing::{info, instrument};
use uuid::Uuid;
use windmill::postgres::election::{get_election_area_links, ElectionAreaLink};
use windmill::postgres::election_event::get_election_event_by_id;
use windmill::postgres::signing_actions::posts_of_area;
use windmill::services::audit_log::AdminAction;
use windmill::services::ballot_box::get_voter_ballot_state;
use windmill::services::cast_votes::get_users_with_vote_info;
use windmill::services::celery_app::get_celery_app;
use windmill::services::database::{get_hasura_pool, get_keycloak_pool};
use windmill::services::electoral_log::{
    post_voter_password_change, ElectoralLogAdminContext,
    VoterPasswordChangeSource,
};
use windmill::services::electoral_log::{
    VoterSecretAttributeAction, VoterSecretAttributeAudit,
};
use windmill::services::export::export_users::{
    ExportBody, ExportTenantUsersBody, ExportUsersBody,
};
use windmill::services::external::utils::datafix_annotations;
use windmill::services::keycloak_events::list_keycloak_events_by_type;
use windmill::services::signing::actions::manual_verification::{
    check_voter_reach, check_voters_reach,
};
use windmill::services::signing::{SigningCaller, SigningError, SigningResult};
use windmill::services::tasks_execution::*;
use windmill::services::users::{census_edit_refusal, list_users_has_voted};
use windmill::services::users::{
    count_keycloak_users, list_users, list_users_with_vote_info,
};
use windmill::services::users::{
    voter_list_election_areas, ElectionArea, FilterOption, ListUsersFilter,
};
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

/// Why checking a voter's ballots failed, not that the voter has one.
fn ballot_check_error(err: anyhow::Error) -> (Status, String) {
    (
        Status::InternalServerError,
        format!("Error checking the voter's ballots: {err:?}"),
    )
}

async fn voter_ballot_state(
    databases: &dyn DatabasePools,
    tenant_id: &str,
    election_event_id: &str,
    user_id: &str,
) -> Result<VoterBallotState> {
    let mut hasura_db_client: DbClient = databases.hasura().await.get().await?;
    let hasura_transaction = hasura_db_client.transaction().await?;
    get_voter_ballot_state(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        user_id,
    )
    .await
    .map_err(|err| anyhow!("{err:?}"))
}

/// Refuses deleting a voter whose ballot is valid or still in progress: the
/// tally would no longer find the voter and would leave that ballot out.
async fn ensure_voter_has_no_active_ballot(
    databases: &dyn DatabasePools,
    tenant_id: &str,
    election_event_id: &str,
    user_id: &str,
) -> Result<(), (Status, String)> {
    for id in [tenant_id, election_event_id] {
        parse_uuid_v4(id)
            .map_err(|err| (Status::BadRequest, err.to_string()))?;
    }
    let state =
        voter_ballot_state(databases, tenant_id, election_event_id, user_id)
            .await
            .map_err(ballot_check_error)?;
    if state.has_active_vote() {
        return Err((
            Status::Conflict,
            "Cannot delete a voter who has cast a ballot".to_string(),
        ));
    }
    Ok(())
}

async fn census_refusal(
    databases: &dyn DatabasePools,
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    current_user: &User,
    enabled: Option<bool>,
    attributes: &HashMap<String, Vec<String>>,
) -> Result<Option<String>> {
    let mut keycloak_db_client: DbClient =
        databases.keycloak().await.get().await?;
    let keycloak_transaction = keycloak_db_client.transaction().await?;
    census_edit_refusal(
        hasura_transaction,
        &keycloak_transaction,
        tenant_id,
        election_event_id,
        current_user,
        enabled,
        attributes,
    )
    .await
    .map_err(|err| anyhow!("{err:?}"))
}

/// Refuses an edit that changes a census attribute counting a valid or
/// in-progress ballot: the tally reads those attributes when it runs, so the
/// edit would leave that ballot out or change its weight.
async fn ensure_census_edit_keeps_ballots(
    databases: &dyn DatabasePools,
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    current_user: &User,
    enabled: Option<bool>,
    attributes: &HashMap<String, Vec<String>>,
) -> Result<(), (Status, String)> {
    let refusal = census_refusal(
        databases,
        hasura_transaction,
        tenant_id,
        election_event_id,
        current_user,
        enabled,
        attributes,
    )
    .await
    .map_err(ballot_check_error)?;
    match refusal {
        Some(reason) => Err((Status::Conflict, reason)),
        None => Ok(()),
    }
}

async fn load_voter(
    identity: &dyn IdentityAdmin,
    tenant_id: &str,
    election_event_id: &str,
    user_id: &str,
) -> Result<User> {
    identity
        .client()
        .await?
        .get_user(&get_event_realm(tenant_id, election_event_id), user_id)
        .await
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

#[instrument(skip(claims, services))]
#[post("/delete-user", format = "json", data = "<body>")]
pub async fn delete_user(
    claims: jwt::JwtClaims,
    body: Json<DeleteUserBody>,
    services: &State<HarvestServices>,
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<OptionalId>, (Status, String)> {
    let input = body.into_inner();
    if input.election_event_id.is_none() {
        activity.record(
            &claims,
            TenantAction::DeleteUser,
            json!({"tenant_id": input.tenant_id, "user_id": input.user_id}),
        );
    }
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![delete_permission(UserScope::of(
            input.election_event_id.as_deref(),
        ))],
    )?;
    if let Some(election_event_id) = input.election_event_id.as_deref() {
        // Before the ballots, so a refusal doesn't tell whether they voted.
        ensure_voters_in_callers_posts(
            services,
            &claims,
            &input.tenant_id,
            election_event_id,
            std::slice::from_ref(&input.user_id),
        )
        .await?;
        // Lockdown freezes the event's setup only; voters stay editable.
        ensure_voter_has_no_active_ballot(
            services.databases.as_ref(),
            &input.tenant_id,
            election_event_id,
            &input.user_id,
        )
        .await?;
    }
    let realm = match input.election_event_id.as_ref() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    let target =
        audit::target(&input.tenant_id, input.election_event_id.as_deref())?;
    let client = services.identity.client().await.map_err(|e| {
        (
            Status::InternalServerError,
            format!("Error obtaining the client: {:?}", e),
        )
    })?;
    let deleted = client.get_user(&realm, &input.user_id).await.ok();
    client
        .delete_user(&realm, &input.user_id)
        .await
        .map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error deleting the user: {:?}", e),
            )
        })?;
    let username = deleted.as_ref().and_then(|user| user.username.as_deref());
    audit::record(
        services,
        &audit::change(
            &claims,
            target,
            audit::account(&target, &input.user_id, username),
            AdminAction::Delete,
        ),
    )
    .await?;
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

/// A get-users, count-users or delete-users error as the JSON error a Hasura
/// action reads. A server error's details stay in the log.
fn users_response_error((status, message): (Status, String)) -> JsonError {
    let code = if status == Status::Unauthorized || status == Status::Forbidden
    {
        ErrorCode::Unauthorized
    } else if status.class().is_client_error() {
        ErrorCode::UnknownError
    } else {
        tracing::error!("Users request failed: {message}");
        return ErrorResponse::new(
            status,
            "Could not complete the users request.",
            ErrorCode::InternalServerError,
        );
    };
    ErrorResponse::new(status, &message, code)
}

#[instrument(skip(claims, body, services))]
#[post("/delete-users", format = "json", data = "<body>")]
pub async fn delete_users(
    claims: jwt::JwtClaims,
    body: Json<DeleteUsersBody>,
    services: &State<HarvestServices>,
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<DeleteUsersOutput>, JsonError> {
    delete_users_response(claims, body, services, activity)
        .await
        .map_err(users_response_error)
}

async fn delete_users_response(
    claims: jwt::JwtClaims,
    body: Json<DeleteUsersBody>,
    services: &State<HarvestServices>,
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<DeleteUsersOutput>, (Status, String)> {
    let input = body.into_inner();
    if input.election_event_id.is_none() {
        activity.record(
            &claims,
            TenantAction::DeleteUsers,
            json!({
                "tenant_id": input.tenant_id,
                "user_ids": input.users_id,
                "select_all": input.select_all.unwrap_or(false),
            }),
        );
    }
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![delete_permission(UserScope::of(
            input.election_event_id.as_deref(),
        ))],
    )?;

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
        let target = audit::target(&input.tenant_id, None)?;
        let client = services
            .identity
            .client()
            .await
            .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;
        let user_ids = input
            .users_id
            .as_ref()
            .ok_or((Status::BadRequest, "No users selected".to_string()))?;
        // The accounts deleted before a failure are gone: they are logged
        // before the failure is answered.
        let mut deleted: Vec<String> = vec![];
        let mut failure = None;
        for id in user_ids {
            match client.delete_user(&realm, id).await {
                Ok(()) => deleted.push(id.clone()),
                Err(e) => {
                    failure = Some((
                        Status::InternalServerError,
                        format!("Error deleting the user: {e:?}"),
                    ));
                    break;
                }
            }
        }
        if !deleted.is_empty() {
            audit::record(
                services,
                &audit::accounts_deleted(&claims, target, &deleted),
            )
            .await?;
        }
        if let Some(failure) = failure {
            return Err(failure);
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
    if !select_all {
        ensure_voters_in_callers_posts(
            services,
            &claims,
            &input.tenant_id,
            &election_event_id,
            input.users_id.as_deref().unwrap_or_default(),
        )
        .await?;
    }
    let election_areas =
        if select_all && SigningCaller::from_claims(&claims).limited_to_posts()
        {
            let mut client =
                services.databases.hasura().await.get().await.map_err(
                    |error| {
                        (
                            Status::InternalServerError,
                            format!(
                                "Cannot read voter selection scope: {error}"
                            ),
                        )
                    },
                )?;
            let tx = client.transaction().await.map_err(|error| {
                (
                    Status::InternalServerError,
                    format!("Cannot read voter selection scope: {error}"),
                )
            })?;
            authorize_voter_list_scope(
                &tx,
                &claims,
                &input.tenant_id,
                Some(&election_event_id),
                input.authorized_to_election_alias.as_deref(),
            )
            .await?
        } else {
            None
        };
    let vote_elections = if select_all && input.has_voted.is_some() {
        let mut client = services
            .databases
            .hasura()
            .await
            .get()
            .await
            .map_err(|error| {
                (
                    Status::InternalServerError,
                    format!("Cannot read voter selection scope: {error}"),
                )
            })?;
        let tx = client.transaction().await.map_err(|error| {
            (
                Status::InternalServerError,
                format!("Cannot read voter selection scope: {error}"),
            )
        })?;
        permitted_event_election_ids(
            &tx,
            &claims,
            &input.tenant_id,
            &election_event_id,
        )
        .await?
    } else {
        None
    };
    let task_execution = Some(
        services
            .ledger
            .post(
                &input.tenant_id,
                Some(&election_event_id),
                ETasksExecution::DELETE_VOTERS,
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
            })?,
    );

    let filter = if select_all {
        Some(ListUsersFilter {
            tenant_id: input.tenant_id.clone(),
            election_event_id: input.election_event_id.clone(),
            election_id: input.election_id.clone(),
            permitted_election_ids: vote_elections,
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
            election_areas,
        })
    } else {
        None
    };

    if let Err(err) = services
        .tasks
        .send_task(delete_users_task::delete_users::new(
            realm,
            if select_all { None } else { input.users_id },
            filter,
            task_execution.clone(),
            Some(audit::actor(&claims)),
        ))
        .await
    {
        // Otherwise the row sits IN_PROGRESS forever with nothing to run it.
        if let Some(task_execution) = &task_execution {
            let _ = services
                .ledger
                .update_fail(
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

#[instrument(skip(claims, body))]
#[post("/count-users", format = "json", data = "<body>")]
pub async fn count_users(
    claims: jwt::JwtClaims,
    body: Json<GetUsersBody>,
) -> Result<Json<CountUserOutput>, JsonError> {
    count_users_response(claims, body)
        .await
        .map_err(users_response_error)
}

#[instrument(skip_all, ret)]
async fn count_users_response(
    claims: jwt::JwtClaims,
    body: Json<GetUsersBody>,
) -> Result<Json<CountUserOutput>, (Status, String)> {
    let input = body.into_inner();
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![read_permission(UserScope::of(
            input.election_event_id.as_deref(),
        ))],
    )?;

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

    let election_areas = authorize_voter_list_scope(
        &hasura_transaction,
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
        input.authorized_to_election_alias.as_deref(),
    )
    .await?;

    let vote_elections = match input.election_event_id.as_deref() {
        Some(event) if input.has_voted.is_some() => {
            permitted_event_election_ids(
                &hasura_transaction,
                &claims,
                &input.tenant_id,
                event,
            )
            .await?
        }
        _ => None,
    };
    let mut filter = ListUsersFilter {
        tenant_id: input.tenant_id.clone(),
        election_event_id: input.election_event_id.clone(),
        election_id: input.election_id.clone(),
        permitted_election_ids: vote_elections,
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
        election_areas,
    };

    let count = if filter.has_voted.is_some() {
        filter.limit = Some(0);
        list_users_has_voted(
            &hasura_transaction,
            &keycloak_transaction,
            filter,
            &input.tenant_id,
        )
        .await
        .map(|(_, count)| count)
    } else {
        count_keycloak_users(&hasura_transaction, &keycloak_transaction, filter)
            .await
    }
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

/// Which voters a caller lists or counts ([`voter_list_election_areas`]):
/// `links` are the elections of the event and their areas. With an `alias`
/// the list keeps to that alias's areas. `None` is the tenant's own users:
/// its administrators, not voters, whom the user permissions alone gate,
/// whatever the caller's Post labels.
fn voter_list_scope(
    caller: &SigningCaller,
    alias: Option<&str>,
    links: Option<&[ElectionAreaLink]>,
) -> Result<Option<Vec<ElectionArea>>, (Status, String)> {
    let Some(links) = links else {
        return Ok(None);
    };
    voter_list_election_areas(caller, alias, links)
        .map_err(|refusal| (Status::Forbidden, refusal.to_string()))
}

/// [`voter_list_scope`] for a get-users, count-users or delete-users request.
async fn authorize_voter_list_scope(
    hasura_transaction: &Transaction<'_>,
    claims: &jwt::JwtClaims,
    tenant_id: &str,
    election_event_id: Option<&str>,
    alias: Option<&str>,
) -> Result<Option<Vec<ElectionArea>>, (Status, String)> {
    let caller = SigningCaller::from_claims(claims);
    if !caller.limited_to_posts() {
        return Ok(None);
    }
    let links = match election_event_id {
        Some(event) => Some(
            get_election_area_links(hasura_transaction, tenant_id, event)
                .await
                .map_err(|error| {
                    (
                        Status::InternalServerError,
                        format!("Cannot read the elections' areas: {error:?}"),
                    )
                })?,
        ),
        None => None,
    };
    voter_list_scope(&caller, alias, links.as_deref())
}

/// [`check_voters_reach`] on the databases of `services`.
async fn voters_reach(
    services: &HarvestServices,
    caller: &SigningCaller,
    tenant: Uuid,
    election_event: Uuid,
    voters: &[String],
) -> SigningResult<()> {
    let hasura = services.databases.hasura().await;
    let mut hasura: DbClient =
        hasura.get().await.map_err(anyhow::Error::from)?;
    let hasura_transaction = hasura.transaction().await?;
    let keycloak = services.databases.keycloak().await;
    let mut keycloak: DbClient =
        keycloak.get().await.map_err(anyhow::Error::from)?;
    let keycloak_transaction = keycloak.transaction().await?;
    check_voters_reach(
        &hasura_transaction,
        &keycloak_transaction,
        caller,
        tenant,
        election_event,
        voters,
    )
    .await
}

fn voter_reach_error(error: SigningError) -> (Status, String) {
    match error {
        SigningError::Forbidden(message) => (Status::Forbidden, message),
        other => (
            Status::InternalServerError,
            format!("Error checking the voter's Post: {other:?}"),
        ),
    }
}

/// Refuses a caller limited to certain Posts unless every one of `voters`
/// belongs to them, the rule [`edit_user`] applies to the voter it edits.
async fn ensure_voters_in_callers_posts(
    services: &HarvestServices,
    claims: &jwt::JwtClaims,
    tenant_id: &str,
    election_event_id: &str,
    voters: &[String],
) -> Result<(), (Status, String)> {
    let caller = SigningCaller::from_claims(claims);
    if !caller.limited_to_posts() {
        return Ok(());
    }
    let parse = |id: &str| {
        Uuid::parse_str(id)
            .map_err(|error| (Status::BadRequest, error.to_string()))
    };
    voters_reach(
        services,
        &caller,
        parse(tenant_id)?,
        parse(election_event_id)?,
        voters,
    )
    .await
    .map_err(voter_reach_error)
}

/// Which voter lists of an election event a caller reads.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VoterListScope {
    /// The event-level list, and the list of each election they reach.
    Event,
    /// Only the list of each election they reach.
    Election,
}

#[derive(Deserialize, Debug)]
pub struct VoterListScopeInput {
    election_event_id: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VoterListScopeOutput {
    scope: VoterListScope,
}

/// The voter lists of the event the caller reads, so the Admin Portal shows
/// the event-level Voters list exactly when `/get-users` answers it: its own
/// list of elections is already filtered by the caller's labels.
#[instrument(skip(claims, services))]
#[post("/election-event/voter-list-scope", format = "json", data = "<body>")]
pub async fn get_election_event_voter_list_scope(
    body: Json<VoterListScopeInput>,
    claims: jwt::JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<VoterListScopeOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![read_permission(UserScope::Voters)],
    )?;
    let caller = SigningCaller::from_claims(&claims);
    if !caller.limited_to_posts() {
        return Ok(Json(VoterListScopeOutput {
            scope: VoterListScope::Event,
        }));
    }
    let mut client =
        services
            .databases
            .hasura()
            .await
            .get()
            .await
            .map_err(|error| {
                (
                    Status::InternalServerError,
                    format!("Cannot read the voter list scope: {error}"),
                )
            })?;
    let tx = client.transaction().await.map_err(|error| {
        (
            Status::InternalServerError,
            format!("Cannot read the voter list scope: {error}"),
        )
    })?;
    let links = get_election_area_links(
        &tx,
        &claims.hasura_claims.tenant_id,
        &body.election_event_id,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Cannot read the elections' areas: {error:?}"),
        )
    })?;
    let scope = match voter_list_election_areas(&caller, None, &links) {
        Ok(_) => VoterListScope::Event,
        Err(_) => VoterListScope::Election,
    };
    Ok(Json(VoterListScopeOutput { scope }))
}

/// Drops the votes of elections outside the caller's permission labels, as
/// Hasura scoped the cast vote rows. Votes not tied to an election stay.
fn keep_permitted_votes(user: &mut User, elections: Option<&[String]>) {
    if let (Some(elections), Some(votes_info)) =
        (elections, user.votes_info.as_mut())
    {
        votes_info.retain(|votes| {
            votes.election_id.is_empty()
                || elections.contains(&votes.election_id)
        });
    }
}

#[instrument(skip(claims, body))]
#[post("/get-users", format = "json", data = "<body>")]
pub async fn get_users(
    claims: jwt::JwtClaims,
    body: Json<GetUsersBody>,
) -> Result<Json<DataList<User>>, JsonError> {
    get_users_response(claims, body)
        .await
        .map_err(users_response_error)
}

async fn get_users_response(
    claims: jwt::JwtClaims,
    body: Json<GetUsersBody>,
) -> Result<Json<DataList<User>>, (Status, String)> {
    let input = body.into_inner();
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![read_permission(UserScope::of(
            input.election_event_id.as_deref(),
        ))],
    )?;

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

    let election_areas = authorize_voter_list_scope(
        &hasura_transaction,
        &claims,
        &input.tenant_id,
        input.election_event_id.as_deref(),
        input.authorized_to_election_alias.as_deref(),
    )
    .await?;

    let vote_elections = match input.election_event_id.as_deref() {
        Some(election_event_id)
            if input.has_voted.is_some()
                || input.show_votes_info.unwrap_or(false) =>
        {
            permitted_event_election_ids(
                &hasura_transaction,
                &claims,
                &input.tenant_id,
                election_event_id,
            )
            .await?
        }
        _ => None,
    };

    let filter = ListUsersFilter {
        tenant_id: input.tenant_id.clone(),
        election_event_id: input.election_event_id.clone(),
        election_id: input.election_id.clone(),
        permitted_election_ids: vote_elections.clone(),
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
        election_areas,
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
            keep_permitted_votes(user, vote_elections.as_deref());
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
        keep_permitted_votes(user, vote_elections.as_deref());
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

#[derive(Deserialize, Debug)]
pub struct CreateUserBody {
    tenant_id: String,
    election_event_id: Option<String>,
    user: User,
    user_roles_ids: Option<Vec<String>>,
    #[serde(default)]
    secret_attributes: Option<HashMap<String, Option<Vec<String>>>>,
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

#[instrument(skip(claims, body, services))]
#[post("/create-user", format = "json", data = "<body>")]
pub async fn create_user(
    claims: jwt::JwtClaims,
    body: Json<CreateUserBody>,
    services: &State<HarvestServices>,
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<User>, JsonError> {
    let input = body.into_inner();
    if input.election_event_id.is_none() {
        activity.record(
            &claims,
            TenantAction::CreateUser,
            json!({
                "tenant_id": input.tenant_id,
                "username": input.user.username,
                "role_ids": input.user_roles_ids,
            }),
        );
    }
    let has_secret_attributes =
        writes_secret_attributes(input.secret_attributes.as_ref());
    let required_perms = create_user_permissions(
        UserScope::of(input.election_event_id.as_deref()),
        input.secret_attributes.as_ref(),
        input.user.attributes.as_ref(),
        input.user_roles_ids.as_deref(),
    )
    .map_err(|error| {
        ErrorResponse::new(
            Status::BadRequest,
            &error.to_string(),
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
    let (tenant_id_attribute, groups) = if input.election_event_id.is_some() {
        let voter_group_name =
            env::var("KEYCLOAK_VOTER_GROUP_NAME").map_err(|error| {
                ErrorResponse::new(
                    Status::InternalServerError,
                    &format!("Error reading voter group name: {error:?}"),
                    ErrorCode::InternalServerError,
                )
            })?;
        (
            Some(HashMap::from([(
                TENANT_ID_ATTR_NAME.to_string(),
                vec![input.tenant_id.clone()],
            )])),
            Some(vec![voter_group_name]),
        )
    } else {
        (
            Some(HashMap::from([(
                TENANT_ID_ATTR_NAME.to_string(),
                vec![input.tenant_id.clone()],
            )])),
            None,
        )
    };

    let mut user_attributes =
        match (&tenant_id_attribute, input.user.attributes.clone()) {
            (Some(tenant_id_attribute), Some(user_attributes)) => {
                let mut attributes = tenant_id_attribute.clone();
                for (key, mut values) in user_attributes {
                    attributes
                        .entry(key.clone())
                        .or_insert_with(Vec::new)
                        .append(&mut values);
                }
                Some(attributes)
            }
            (Some(tenant_id_attribute), None) => {
                Some(tenant_id_attribute.clone())
            }
            (None, Some(user_attributes)) => Some(user_attributes.clone()),
            (None, None) => None,
        };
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
            user_attributes
                .get_or_insert_with(HashMap::new)
                .extend(encrypted);
        }
    }

    let mut user = client
        .create_user(&realm, &user, user_attributes, groups)
        .await
        .map_err(|error| {
            keycloak_user_error(error, "Error creating user in Keycloak")
        })?;

    if let (Some(event_id), Some(voter_id)) =
        (input.election_event_id.as_deref(), user.id.as_deref())
    {
        let mut privacy_client =
            windmill::services::database::get_hasura_pool()
                .await
                .get()
                .await
                .map_err(|_| {
                    ErrorResponse::new(
                        Status::InternalServerError,
                        "Privacy registration unavailable",
                        ErrorCode::InternalServerError,
                    )
                })?;
        let privacy_tx = privacy_client.transaction().await.map_err(|_| {
            ErrorResponse::new(
                Status::InternalServerError,
                "Privacy registration unavailable",
                ErrorCode::InternalServerError,
            )
        })?;
        windmill::services::vote_privacy::allocate_added_voter(
            &privacy_tx,
            &input.tenant_id,
            event_id,
            voter_id,
        )
        .await
        .map_err(|_| {
            ErrorResponse::new(
                Status::InternalServerError,
                "Privacy registration unavailable",
                ErrorCode::InternalServerError,
            )
        })?;
        privacy_tx.commit().await.map_err(|_| {
            ErrorResponse::new(
                Status::InternalServerError,
                "Privacy registration unavailable",
                ErrorCode::InternalServerError,
            )
        })?;
    }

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

    let audit_error = |(status, message): (Status, String)| {
        ErrorResponse::new(status, &message, ErrorCode::InternalServerError)
    };
    let target =
        audit::target(&input.tenant_id, input.election_event_id.as_deref())
            .map_err(audit_error)?;
    audit::record(
        services,
        &audit::account_created(
            &claims,
            target,
            &user,
            input.user_roles_ids.as_deref().unwrap_or_default(),
        ),
    )
    .await
    .map_err(audit_error)?;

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

const EMAIL_AND_OR_MOBILE_ATTR_NAME: &str = "emailAndOrMobile";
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

/// Whether a caller may set a voter's `area-id` to areas whose Posts carry
/// `posts_per_area` labels (one list per new area). A Post-limited caller
/// must reach a Post of every new area ([`SigningCaller::reaches_voter`]);
/// an area in no Post, an unknown area, or clearing the area is refused, as
/// [`check_voter_reach`] refuses such a voter. Callers without labels are
/// not limited.
fn new_area_reached(
    caller: &SigningCaller,
    posts_per_area: &[Vec<Option<String>>],
) -> bool {
    !caller.limited_to_posts()
        || (!posts_per_area.is_empty()
            && posts_per_area.iter().all(|posts| {
                !posts.is_empty()
                    && caller.reaches_voter(posts.iter().map(Option::as_deref))
            }))
}

#[instrument(skip(claims, body, services))]
#[post("/edit-user", format = "json", data = "<body>")]
pub async fn edit_user(
    claims: jwt::JwtClaims,
    body: Json<EditUserBody>,
    services: &State<HarvestServices>,
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<EditUserOutput>, EditUserError> {
    let mut input = body.into_inner();
    if input.election_event_id.is_none() {
        activity.record(
            &claims,
            TenantAction::EditUser,
            json!({
                "tenant_id": input.tenant_id,
                "user_id": input.user_id,
                "enabled": input.enabled,
                "password_changed": input.password.is_some(),
            }),
        );
    }
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    let has_secret_changes =
        writes_secret_attributes(input.secret_attributes.as_ref());
    let UserEditAccess {
        permissions: required_perms,
        password_only,
        voter_voted_edit,
        ..
    } = edit_user_access(
        &UserEdit {
            scope: UserScope::of(input.election_event_id.as_deref()),
            enabled: input.enabled,
            attributes: input.attributes.as_ref(),
            secret_attributes: input.secret_attributes.as_ref(),
            email: input.email.as_deref(),
            first_name: input.first_name.as_deref(),
            last_name: input.last_name.as_deref(),
            username: input.username.as_deref(),
            password: input.password.as_deref(),
        },
        &claims.hasura_claims.allowed_roles,
    )
    .map_err(|error| {
        EditUserError::from((Status::BadRequest, error.to_string()))
    })?;
    let edit_scope = if input.election_event_id.is_some() && !password_only {
        VoterEditScope::from_allowed_roles(&claims.hasura_claims.allowed_roles)
    } else {
        VoterEditScope::Full
    };

    authorize(&claims, true, Some(input.tenant_id.clone()), required_perms)?;
    let realm = match input.election_event_id.clone() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    if sets_trustee(input.attributes.as_ref()) {
        let current_user = services
            .identity
            .client()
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
        services.databases.hasura().await.get().await.map_err(|e| {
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

    // An inspector edits only voters of their own Post.
    if let Some(election_event_id) = input.election_event_id.as_deref() {
        let ids = Uuid::parse_str(&input.tenant_id)
            .ok()
            .zip(Uuid::parse_str(election_event_id).ok());
        let caller = SigningCaller::from_claims(&claims);
        if ids.is_none() && caller.limited_to_posts() {
            return Err(EditUserError::from((
                Status::Forbidden,
                "This voter belongs to a Post you can't access.".to_string(),
            )));
        }
        if let Some((tenant, event)) = ids {
            check_voter_reach(
                &hasura_transaction,
                &caller,
                tenant,
                event,
                &input.user_id,
            )
            .await
            .map_err(voter_reach_error)?;
            // Nor moves a voter into another Post's area.
            if let Some(new_areas) = input
                .attributes
                .as_ref()
                .and_then(|attributes| attributes.get(AREA_ID_ATTR_NAME))
                .filter(|_| caller.limited_to_posts())
            {
                let mut posts_per_area = Vec::with_capacity(new_areas.len());
                for area in new_areas {
                    let posts = match Uuid::parse_str(area) {
                        Ok(area) => posts_of_area(
                            &hasura_transaction,
                            tenant,
                            event,
                            area,
                        )
                        .await
                        .map_err(|error| {
                            EditUserError::from((
                                Status::InternalServerError,
                                format!("Error reading the new area's Posts: {error:?}"),
                            ))
                        })?,
                        Err(_) => vec![],
                    };
                    posts_per_area.push(
                        posts
                            .into_iter()
                            .map(|post| post.permission_label)
                            .collect(),
                    );
                }
                if !new_area_reached(&caller, &posts_per_area) {
                    return Err(EditUserError::from((
                        Status::Forbidden,
                        "You can't move a voter to an area outside your Post."
                            .to_string(),
                    )));
                }
            }
        }
    }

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

    // Datafix edits run in the `edit_user` task, which checks the same under
    // the per-voter lock.
    if let (Some(election_event_id), None, false) = (
        input.election_event_id.as_deref(),
        datafix_election_event.as_ref(),
        password_only,
    ) {
        let current_user = load_voter(
            services.identity.as_ref(),
            &input.tenant_id,
            election_event_id,
            &input.user_id,
        )
        .await
        .map_err(ballot_check_error)?;
        ensure_census_edit_keeps_ballots(
            services.databases.as_ref(),
            &hasura_transaction,
            &input.tenant_id,
            election_event_id,
            &current_user,
            input.enabled,
            &new_attributes,
        )
        .await?;
    }

    hasura_transaction.commit().await.map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error committing voter checks: {err:?}"),
        )
    })?;
    drop(hasura_db_client);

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
                password: input.password.clone(),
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

    let client = services
        .identity
        .client()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
    let mut before =
        client
            .get_user(&realm, &input.user_id)
            .await
            .map_err(|error| {
                EditUserError::from_keycloak(
                    error,
                    "Error reading user in Keycloak",
                )
            })?;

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
                format!("Voter password changed, but its electoral-log entry failed: {error:#}"),
            )
                .into()
        })?;
    }

    redact_user(&mut user, &secret_names);
    redact_user(&mut before, &secret_names);
    let target =
        audit::target(&input.tenant_id, input.election_event_id.as_deref())?;
    // A voter's password change has its own electoral-log entry above.
    let password = match (&input.password, target.election_event_id) {
        (Some(_), None) => PasswordEdit::Set,
        _ => PasswordEdit::Kept,
    };
    let change =
        audit::account_edited(&claims, target, &before, &user, password);
    if input.password.is_none() || !change.changes.is_empty() {
        audit::record(services, &change).await?;
    }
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
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![read_permission(UserScope::of(
            input.election_event_id.as_deref(),
        ))],
    )?;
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
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<ImportUsersOutput>, (Status, String)> {
    if body.election_event_id.is_none() {
        activity.record(
            &claims,
            TenantAction::ImportUsers,
            json!({
                "tenant_id": body.tenant_id,
                "document_id": body.document_id,
            }),
        );
    }
    crate::services::user_tasks::import_users_with(
        &WindmillUserTaskLedger,
        &ClaimsUserTaskAuthorization,
        &CeleryUserTaskDispatch,
        claims,
        body.clone().into_inner(),
    )
    .await
    .map(Json)
}

#[instrument(skip(claims, input))]
#[post("/export-users", format = "json", data = "<input>")]
pub async fn export_users_f(
    claims: jwt::JwtClaims,
    input: Json<ExportUsersBody>,
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<ExportUsersOutput>, (Status, String)> {
    if input.election_event_id.is_none() {
        activity.record(
            &claims,
            TenantAction::ExportUsers,
            json!({
                "tenant_id": input.tenant_id,
                "include_secret_attributes": input.include_secret_attributes,
            }),
        );
    }
    crate::services::user_tasks::export_users_with(
        &WindmillUserTaskLedger,
        &ClaimsUserTaskAuthorization,
        &CeleryUserTaskDispatch,
        &AuditedUserExportDocuments,
        claims,
        input.into_inner(),
    )
    .await
    .map(Json)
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
            Some(audit::actor(&claims)),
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
    let required_perm =
        read_permission(UserScope::of(body.election_event_id.as_deref()));

    let input = body.into_inner();
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;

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
    let required_perm =
        read_permission(UserScope::of(body.election_event_id.as_deref()));

    let input = body.into_inner();
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;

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
    fn listed_votes_keep_only_the_permitted_elections() {
        let votes =
            |election_id: &str| sequent_core::types::keycloak::VotesInfo {
                election_id: election_id.to_string(),
                num_votes: 1,
                last_voted_at: String::new(),
            };
        let voter = || super::User {
            votes_info: Some(vec![votes("north"), votes("south"), votes("")]),
            ..Default::default()
        };
        let elections = |user: &super::User| -> Vec<String> {
            user.votes_info
                .iter()
                .flatten()
                .map(|votes| votes.election_id.clone())
                .collect()
        };

        let mut user = voter();
        super::keep_permitted_votes(&mut user, Some(&["north".to_string()]));
        assert_eq!(elections(&user), ["north", ""]);

        let mut user = voter();
        super::keep_permitted_votes(&mut user, Some(&[]));
        assert_eq!(elections(&user), [""]);

        let mut user = voter();
        super::keep_permitted_votes(&mut user, None);
        assert_eq!(elections(&user), ["north", "south", ""]);

        let mut user = super::User::default();
        super::keep_permitted_votes(&mut user, Some(&[]));
        assert!(user.votes_info.is_none());
    }

    /// A new user always gets the id of the tenant it is created in, so a
    /// request that carries a `tenant-id` attribute, whatever its value, is
    /// refused while other attributes are accepted.
    #[test]
    fn creating_with_a_tenant_id_attribute_is_rejected() {
        let user = |attributes: serde_json::Value| -> super::User {
            serde_json::from_value(serde_json::json!({
                "username": "new-user",
                "attributes": attributes,
            }))
            .expect("valid user")
        };
        for tenant_id in ["tenant", "another-tenant"] {
            let message = super::reject_tenant_id_attribute(&user(
                serde_json::json!({"tenant-id": [tenant_id]}),
            ))
            .expect_err("tenant-id must be rejected");
            assert!(message.contains(super::TENANT_ID_ATTR_NAME), "{message}");
        }
        assert!(super::reject_tenant_id_attribute(&user(
            serde_json::json!({"customerReference": ["REF-1"]})
        ))
        .is_ok());
    }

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

    mod voter_edit_scope {
        use super::super::{
            email_tlf_edit_violations, keep_only_email_tlf, EditUserBody,
            VoterEditScope, EMAIL_AND_OR_MOBILE_ATTR_NAME,
        };
        use sequent_core::types::keycloak::{
            User, AUTHORIZED_ELECTION_IDS_NAME, MOBILE_PHONE_ATTR_NAME,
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

#[cfg(test)]
#[path = "../../tests/support/user_service_errors.rs"]
mod user_service_errors;

#[cfg(test)]
#[path = "../../tests/support/user_ballot_guards.rs"]
mod user_ballot_guards;

#[cfg(test)]
#[path = "../../tests/support/account_audit_routes.rs"]
mod account_audit_routes;

#[cfg(test)]
#[path = "../../tests/support/user_list_routes.rs"]
mod user_list_routes;

#[cfg(test)]
#[path = "../../tests/support/voter_delete_routes.rs"]
mod voter_delete_routes;

#[cfg(test)]
mod voter_list_scope_tests {
    use super::*;
    use rocket::http::ContentType;
    use windmill::services::users::VoterListRefusal;

    fn caller(labels: &[&str]) -> SigningCaller {
        let mut caller = SigningCaller::from_claims(
            &serde_json::from_value(json!({
                "exp": 1, "iat": 0, "jti": "test", "iss": "test",
                "sub": "inspector", "typ": "Bearer", "azp": "admin-portal",
                "acr": "1", "allowed-origins": [], "scope": "openid",
                "email_verified": false,
                "https://hasura.io/jwt/claims": {
                    "x-hasura-default-role": "admin-user",
                    "x-hasura-tenant-id": "tenant",
                    "x-hasura-user-id": "inspector",
                    "x-hasura-allowed-roles": ["admin-user"]
                }
            }))
            .unwrap(),
        );
        caller.labels = labels.iter().map(|label| label.to_string()).collect();
        caller
    }

    fn label(label: &str) -> Vec<Option<String>> {
        vec![Some(label.to_string())]
    }

    const POSTS: [&str; 4] = ["BANGKOK", "HONGKONG", "CANBERRA", "MELBOURNE"];

    fn link(
        election_id: &str,
        external_id: Option<&str>,
        permission_label: Option<&str>,
        area_id: Option<&str>,
    ) -> ElectionAreaLink {
        ElectionAreaLink {
            election_id: election_id.to_string(),
            external_id: external_id.map(str::to_string),
            permission_label: permission_label.map(str::to_string),
            area_id: area_id.map(str::to_string),
        }
    }

    fn alias(post: &str) -> String {
        format!("center:1:context:{post} PCG")
    }

    fn test_alias(post: &str) -> String {
        format!("{}:test", alias(post))
    }

    fn area(post: &str) -> String {
        format!("area-{post}")
    }

    /// Each Post's election and its TEST election, both in the Post's area.
    fn posts() -> Vec<ElectionAreaLink> {
        POSTS
            .iter()
            .flat_map(|post| {
                [
                    link(
                        &format!("{post}-election"),
                        Some(&alias(post)),
                        Some(*post),
                        Some(&area(post)),
                    ),
                    link(
                        &format!("{post}-test"),
                        Some(&test_alias(post)),
                        Some(*post),
                        Some(&area(post)),
                    ),
                ]
            })
            .collect()
    }

    fn election_area(area_id: &str, election_alias: &str) -> ElectionArea {
        ElectionArea {
            area_id: area_id.to_string(),
            election_alias: election_alias.to_string(),
        }
    }

    fn scope(
        caller: &SigningCaller,
        alias: Option<&str>,
        links: &[ElectionAreaLink],
    ) -> Result<Option<Vec<ElectionArea>>, (Status, String)> {
        voter_list_scope(caller, alias, Some(links))
    }

    #[test]
    fn a_caller_reaching_every_post_lists_each_elections_voters_at_event_level()
    {
        let mut expected: Vec<ElectionArea> = POSTS
            .iter()
            .flat_map(|post| {
                [
                    election_area(&area(post), &alias(post)),
                    election_area(&area(post), &test_alias(post)),
                ]
            })
            .collect();
        expected.sort();
        assert_eq!(
            scope(&caller(&POSTS), None, &posts()).unwrap(),
            Some(expected)
        );
    }

    #[test]
    fn a_caller_missing_a_post_is_refused_the_event_level_list() {
        for labels in [&POSTS[..1], &POSTS[..3]] {
            let error = scope(&caller(labels), None, &posts()).unwrap_err();
            assert_eq!(error.0, Status::Forbidden);
            assert!(error.1.contains("authorized_to_election_alias"));
        }
    }

    #[test]
    fn an_election_with_no_area_counts_for_the_event_level_list() {
        let mut links = posts();
        links.push(link("draft", None, Some("ELSEWHERE"), None));
        assert_eq!(
            scope(&caller(&POSTS), None, &links).unwrap_err().0,
            Status::Forbidden
        );
        links.pop();
        links.push(link("draft", None, None, None));
        assert_eq!(
            scope(&caller(&POSTS), None, &links)
                .unwrap()
                .map(|e| e.len()),
            Some(8)
        );
    }

    #[test]
    fn an_alias_keeps_the_list_to_that_aliases_areas() {
        let inspector = caller(&["BANGKOK"]);
        assert_eq!(
            scope(&inspector, Some(&alias("BANGKOK")), &posts()).unwrap(),
            Some(vec![election_area(&area("BANGKOK"), &alias("BANGKOK"))])
        );
        assert_eq!(
            scope(&inspector, Some("BANGKOK-test"), &posts()).unwrap(),
            Some(vec![election_area(&area("BANGKOK"), "BANGKOK-test")])
        );
        // The same for a caller who reaches every Post.
        assert_eq!(
            scope(&caller(&POSTS), Some(&test_alias("CANBERRA")), &posts())
                .unwrap(),
            Some(vec![election_area(
                &area("CANBERRA"),
                &test_alias("CANBERRA")
            )])
        );
    }

    #[test]
    fn labelled_caller_reaches_an_unlabelled_election() {
        let links = [link("unlabelled", Some("ELEC-U"), None, Some("area-u"))];
        assert_eq!(
            scope(&caller(&["BANGKOK"]), Some("ELEC-U"), &links).unwrap(),
            Some(vec![election_area("area-u", "ELEC-U")])
        );
    }

    #[test]
    fn labelled_caller_is_refused_another_posts_election() {
        let error =
            scope(&caller(&["BANGKOK"]), Some(&alias("HONGKONG")), &posts())
                .unwrap_err();
        assert_eq!(error.0, Status::Forbidden);
    }

    #[test]
    fn labelled_caller_is_refused_when_any_matching_election_is_outside() {
        let links = [
            link("a", Some("ELEC"), Some("BANGKOK"), Some("area-a")),
            link("b", Some("ELEC"), Some("HONGKONG"), Some("area-b")),
        ];
        assert_eq!(
            scope(&caller(&["BANGKOK"]), Some("ELEC"), &links)
                .unwrap_err()
                .0,
            Status::Forbidden
        );
    }

    #[test]
    fn labelled_caller_is_refused_an_unknown_alias() {
        assert_eq!(
            scope(&caller(&["BANGKOK"]), Some("NOPE"), &posts())
                .unwrap_err()
                .0,
            Status::Forbidden
        );
    }

    #[test]
    fn labelled_caller_lists_and_counts_the_tenants_users() {
        for labels in [&POSTS[..], &POSTS[..1]] {
            for alias in [None, Some("ELEC")] {
                assert_eq!(
                    voter_list_scope(&caller(labels), alias, None).unwrap(),
                    None
                );
            }
        }
    }

    #[post("/event-level-refusal")]
    fn event_level_refusal() -> Result<(), JsonError> {
        voter_list_scope(&caller(&POSTS[..1]), None, Some(&posts()))
            .map(drop)
            .map_err(users_response_error)
    }

    #[rocket::async_test]
    async fn an_event_level_refusal_is_a_json_error_hasura_reads() {
        let client = rocket::local::asynchronous::Client::tracked(
            rocket::build().mount("/", routes![event_level_refusal]),
        )
        .await
        .unwrap();
        let response = client.post("/event-level-refusal").dispatch().await;
        assert_eq!(response.status(), Status::Forbidden);
        assert_eq!(response.content_type(), Some(ContentType::JSON));
        assert_eq!(
            response.into_json::<serde_json::Value>().await.unwrap(),
            json!({
                "message": VoterListRefusal::EventLevel.to_string(),
                "extensions": {"code": "Unauthorized"},
            })
        );
    }

    #[test]
    fn a_server_error_answers_without_its_details() {
        let error = users_response_error((
            Status::InternalServerError,
            "Error listing users: connection to 10.0.0.5 refused".into(),
        ));
        assert_eq!(error.0, Status::InternalServerError);
        assert_eq!(
            serde_json::to_value(error.1.into_inner()).unwrap(),
            json!({
                "message": "Could not complete the users request.",
                "extensions": {"code": "InternalServerError"},
            })
        );
        let error = users_response_error((
            Status::BadRequest,
            "select_all requires an election event".into(),
        ));
        assert_eq!(error.0, Status::BadRequest);
        assert_eq!(
            serde_json::to_value(error.1.into_inner()).unwrap(),
            json!({
                "message": "select_all requires an election event",
                "extensions": {"code": "UnknownError"},
            })
        );
    }

    #[test]
    fn labelled_caller_moves_a_voter_only_within_their_post() {
        let inspector = caller(&["post-a"]);
        assert!(new_area_reached(&inspector, &[label("post-a")]));
        assert!(new_area_reached(
            &inspector,
            &[vec![Some("post-b".into()), Some("post-a".into())]]
        ));
        assert!(!new_area_reached(&inspector, &[label("post-b")]));
        assert!(!new_area_reached(
            &inspector,
            &[label("post-a"), label("post-b")]
        ));
        // An area in no Post (or not an area), or clearing the area.
        assert!(!new_area_reached(&inspector, &[vec![]]));
        assert!(!new_area_reached(&inspector, &[]));
    }

    #[test]
    fn unlabelled_admin_moves_a_voter_anywhere() {
        assert!(new_area_reached(&caller(&[]), &[label("post-b")]));
        assert!(new_area_reached(&caller(&[]), &[]));
        assert!(new_area_reached(
            &SigningCaller::system("system"),
            &[vec![]]
        ));
    }

    #[test]
    fn unlabelled_admin_is_unchanged() {
        for admin in [caller(&[]), SigningCaller::system("system")] {
            assert_eq!(scope(&admin, None, &posts()).unwrap(), None);
            assert_eq!(
                scope(&admin, Some(&alias("HONGKONG")), &posts()).unwrap(),
                None
            );
            assert_eq!(scope(&admin, Some("NOPE"), &[]).unwrap(), None);
            assert_eq!(voter_list_scope(&admin, None, None).unwrap(), None);
        }
    }
}
