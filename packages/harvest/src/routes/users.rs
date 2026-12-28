// SPDX-FileCopyrightText: 2023 Eduardo Robles <edu@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{authorize, import_users_privileges};
use crate::types::optional::OptionalId;
use crate::types::resources::{Aggregate, DataList, TotalAggregate};
use deadpool_postgres::Client as DbClient;
use rocket::futures::future::join_all;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt;
use sequent_core::services::keycloak::validate_keycloak_scope;
use sequent_core::services::keycloak::{get_event_realm, get_tenant_realm};
use sequent_core::services::keycloak::{GroupInfo, KeycloakAdminClient};
use sequent_core::types::keycloak::{
    User, UserProfileAttribute, EMAIL_AND_OR_MOBILE_ATTR_NAME,
    MOBILE_PHONE_ATTR_NAME, PERMISSION_LABELS, TENANT_ID_ATTR_NAME,
    TRUSTEE_ATTR_NAME,
};
use sequent_core::types::permissions::Permissions;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::env;
use tracing::instrument;
use uuid::Uuid;
use windmill::postgres::election_event::{
    get_election_event_by_id, ElectionEventDatafix,
};
use windmill::services::cast_votes::get_users_with_vote_info;
use windmill::services::celery_app::get_celery_app;
use windmill::services::database::{get_hasura_pool, get_keycloak_pool};
use windmill::services::datafix;
use windmill::services::datafix::types::SoapRequest;
use windmill::services::datafix::utils::is_datafix_election_event;
use windmill::services::electoral_log::{
    enqueue_log_event, voter_delete_event, voter_edit_event, ElectoralLogUser,
    VoterChanges, VoterEdit,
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
use windmill::tasks::export_users::{self, ExportUsersOutput};
use windmill::tasks::import_users::{self, ImportUsersOutput};
use windmill::types::tasks::ETasksExecution;

#[derive(Deserialize, Debug)]
pub struct DeleteUserBody {
    tenant_id: String,
    election_event_id: Option<String>,
    user_id: String,
}

/// The admin a voter edit or delete entry names.
fn electoral_log_admin(claims: &jwt::JwtClaims) -> ElectoralLogUser<'_> {
    ElectoralLogUser {
        user_id: &claims.hasura_claims.user_id,
        username: claims.preferred_username.as_deref(),
    }
}

/// Records an Admin Portal voter edit in the electoral log, if it changed
/// anything.
async fn record_voter_edit(
    claims: &jwt::JwtClaims,
    tenant_id: &str,
    election_event_id: &str,
    voter: ElectoralLogUser<'_>,
    changes: &VoterChanges,
) -> anyhow::Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let event = voter_edit_event(
        tenant_id,
        election_event_id,
        voter,
        electoral_log_admin(claims),
        changes,
    )?;
    enqueue_log_event(event).await
}

/// Records an Admin Portal voter delete in the electoral log.
async fn record_voter_delete(
    claims: &jwt::JwtClaims,
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
) -> anyhow::Result<()> {
    let event = voter_delete_event(
        tenant_id,
        election_event_id,
        ElectoralLogUser {
            user_id: voter_id,
            username: None,
        },
        electoral_log_admin(claims),
    )?;
    enqueue_log_event(event).await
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
        Permissions::VOTER_WRITE
    } else {
        Permissions::USER_WRITE
    };
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    let realm = match input.election_event_id.as_deref() {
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
            &claims,
            &input.tenant_id,
            election_event_id,
            &input.user_id,
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!(
                    "Voter deleted, but its electoral-log entry failed: {error:#}"
                ),
            )
        })?;
    }
    Ok(Json(Default::default()))
}

#[derive(Deserialize, Debug)]
pub struct DeleteUsersBody {
    tenant_id: String,
    election_event_id: Option<String>,
    users_id: Vec<String>,
}

#[instrument(skip(claims, body))]
#[post("/delete-users", format = "json", data = "<body>")]
pub async fn delete_users(
    claims: jwt::JwtClaims,
    body: Json<DeleteUsersBody>,
) -> Result<Json<OptionalId>, (Status, String)> {
    let input = body.into_inner();
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    let required_perm: Permissions = if input.election_event_id.is_some() {
        Permissions::VOTER_WRITE
    } else {
        Permissions::USER_WRITE
    };
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )?;
    let realm = match input.election_event_id.as_deref() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    let client = KeycloakAdminClient::new()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    // Each voter's entry is queued as soon as it is deleted, so a later
    // failure leaves no deleted voter without one. A failed entry does not
    // stop the remaining deletes; it is reported at the end, or with the
    // error of a later delete that fails.
    let mut unlogged_deletes = Vec::new();
    for id in input.users_id {
        if let Err(e) = client.delete_user(&realm, &id).await {
            return Err((
                Status::InternalServerError,
                delete_failure_message(format!("{:?}", e), &unlogged_deletes),
            ));
        }
        if let Some(election_event_id) = input.election_event_id.as_deref() {
            if let Err(error) = record_voter_delete(
                &claims,
                &input.tenant_id,
                election_event_id,
                &id,
            )
            .await
            {
                unlogged_deletes.push(format!("{id}: {error:#}"));
            }
        }
    }
    if !unlogged_deletes.is_empty() {
        return Err((
            Status::InternalServerError,
            unlogged_deletes_message(&unlogged_deletes),
        ));
    }
    Ok(Json(Default::default()))
}

/// Names the deleted voters whose electoral-log entry failed.
fn unlogged_deletes_message(unlogged_deletes: &[String]) -> String {
    format!(
        "Voters deleted, but their electoral-log entries failed: {}",
        unlogged_deletes.join("; ")
    )
}

/// The error of a failed delete, with the voters deleted before it whose
/// entry failed: they stay deleted, so the response still names them.
fn delete_failure_message(
    error: String,
    unlogged_deletes: &[String],
) -> String {
    if unlogged_deletes.is_empty() {
        error
    } else {
        format!("{error}. {}", unlogged_deletes_message(unlogged_deletes))
    }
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

    let realm = match input.election_event_id {
        Some(ref election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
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
        user_ids: None,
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

    let realm = match input.election_event_id {
        Some(ref election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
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
        user_ids: None,
        attributes: input.attributes,
        enabled: input.enabled,
        email_verified: input.email_verified,
        sort: input.sort,
        has_voted: input.has_voted,
        authorized_to_election_alias: input.authorized_to_election_alias,
    };

    if input.has_voted.is_some() {
        let (users, count) = list_users_has_voted(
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

        return Ok(Json(DataList {
            items: users,
            total: TotalAggregate {
                aggregate: Aggregate {
                    count: count as i64,
                },
            },
        }));
    }

    let (users, count) = match input.show_votes_info.unwrap_or(false) {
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

    Ok(Json(DataList {
        items: users,
        total: TotalAggregate {
            aggregate: Aggregate {
                count: count as i64,
            },
        },
    }))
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

/// Attributes for a new user: the client's ones plus the user's tenant as its
/// only `tenant-id`. A client `tenant-id` naming another tenant is refused.
fn new_user_attributes(
    tenant_id: &str,
    client_attributes: Option<HashMap<String, Vec<String>>>,
) -> Result<HashMap<String, Vec<String>>, String> {
    let mut attributes = client_attributes.unwrap_or_default();
    if let Some(values) = attributes.remove(TENANT_ID_ATTR_NAME) {
        if values.iter().any(|value| value != tenant_id) {
            return Err("Cannot set tenant-id attribute".to_string());
        }
    }
    attributes
        .insert(TENANT_ID_ATTR_NAME.to_string(), vec![tenant_id.to_string()]);
    Ok(attributes)
}

#[derive(Deserialize, Debug)]
pub struct CreateUserBody {
    tenant_id: String,
    election_event_id: Option<String>,
    user: User,
    user_roles_ids: Option<Vec<String>>,
}

/// The permissions needed to create the requested user: the create permission
/// of the scope, plus the ones for the permission labels and the roles that
/// the request sets.
fn create_user_permissions(input: &CreateUserBody) -> Vec<Permissions> {
    let mut required_perms = Vec::<Permissions>::new();
    if input.election_event_id.is_some() {
        required_perms.push(Permissions::VOTER_CREATE)
    } else {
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
    if input
        .user_roles_ids
        .as_ref()
        .is_some_and(|role_ids| !role_ids.is_empty())
    {
        // The same permissions the set-user-role route requires.
        required_perms.push(Permissions::USER_WRITE);
        required_perms.push(Permissions::ROLE_WRITE);
    }
    required_perms
}

/// A new user always gets the id of the tenant it is created in, so the request
/// must not carry a `tenant-id` attribute of its own.
fn reject_tenant_id_attribute(user: &User) -> Result<(), (Status, String)> {
    if user
        .attributes
        .as_ref()
        .is_some_and(|attributes| attributes.contains_key(TENANT_ID_ATTR_NAME))
    {
        return Err((
            Status::BadRequest,
            format!("Cannot set {TENANT_ID_ATTR_NAME} attribute"),
        ));
    }
    Ok(())
}

#[instrument(skip(claims, body))]
#[post("/create-user", format = "json", data = "<body>")]
pub async fn create_user(
    claims: jwt::JwtClaims,
    body: Json<CreateUserBody>,
) -> Result<Json<User>, (Status, String)> {
    let input = body.into_inner();
    let required_perms = create_user_permissions(&input);
    authorize(&claims, true, Some(input.tenant_id.clone()), required_perms)?;
    reject_tenant_id_attribute(&input.user)?;
    let realm = match input.election_event_id.clone() {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    let client = KeycloakAdminClient::new()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
    let groups = if input.election_event_id.is_some() {
        let voter_group_name = env::var("KEYCLOAK_VOTER_GROUP_NAME")
            .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
        Some(vec![voter_group_name])
    } else {
        None
    };

    let user_attributes =
        new_user_attributes(&input.tenant_id, input.user.attributes.clone())
            .map_err(|message| (Status::BadRequest, message))?;
    let mut user = input.user.clone();
    user.email_verified = Some(true);

    let user = client
        .create_user(&realm, &user, Some(user_attributes), groups)
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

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

    Ok(Json(user))
}

#[derive(Deserialize, Debug)]
pub struct EditUserBody {
    tenant_id: String,
    user_id: String,
    enabled: Option<bool>,
    election_event_id: Option<String>,
    attributes: Option<HashMap<String, Vec<String>>>,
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
/// value, so a form that sends every field back unchanged passes. A supplied
/// password always counts, because this scope never changes credentials.
fn email_tlf_edit_violations(
    input: &EditUserBody,
    attributes: &HashMap<String, Vec<String>>,
    current: &User,
) -> Vec<String> {
    let mut violations = Vec::new();
    if input.password.is_some() {
        violations.push("password".to_string());
    }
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

#[instrument(skip(claims, body))]
#[post("/edit-user", format = "json", data = "<body>")]
pub async fn edit_user(
    claims: jwt::JwtClaims,
    body: Json<EditUserBody>,
) -> Result<Json<User>, (Status, String)> {
    let mut input = body.into_inner();
    validate_keycloak_scope(
        &input.tenant_id,
        input.election_event_id.as_deref(),
    )
    .map_err(|error| (Status::BadRequest, error.to_string()))?;
    let mut required_perms = Vec::<Permissions>::new();
    let mut voter_voted_edit = false;
    let mut edit_scope = VoterEditScope::Full;
    if input.election_event_id.is_some() {
        voter_voted_edit = claims
            .hasura_claims
            .allowed_roles
            .contains(&Permissions::VOTER_VOTED_EDIT.to_string());
        edit_scope = VoterEditScope::from_allowed_roles(
            &claims.hasura_claims.allowed_roles,
        );
        required_perms.push(match edit_scope {
            VoterEditScope::Full => Permissions::VOTER_WRITE,
            VoterEditScope::EmailTlfOnly => Permissions::VOTER_EMAIL_TLF_EDIT,
        });
    } else {
        required_perms.push(Permissions::USER_WRITE);
        if let Some(attributes) = &input.attributes {
            if attributes.contains_key(PERMISSION_LABELS) {
                // only user who has this permission can edit the user
                // permission_labels if it present in the body.
                required_perms.push(Permissions::PERMISSION_LABEL_WRITE);
            }
        }
    };

    authorize(&claims, true, Some(input.tenant_id.clone()), required_perms)?;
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
            .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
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
                ));
            };
            if let Some(votes_info) = voter.votes_info.clone() {
                if votes_info.len() > 0 {
                    return Err((
                        Status::Unauthorized,
                        format!("Can't edit a voter that has already cast its ballot"),
                    ));
                }
            }
        }
    }

    let client = KeycloakAdminClient::new()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    let mut new_attributes = input.attributes.clone().unwrap_or(HashMap::new());

    // maintain current user attributes and do not allow to override tenant-id
    if new_attributes.contains_key(TENANT_ID_ATTR_NAME) {
        return Err((
            Status::BadRequest,
            "Cannot change tenant-id attribute".to_string(),
        ));
    }

    // The voter before the edit, read once for the email/tlf scope check
    // and for the electoral-log entry of the edit.
    let mut previous_user: Option<User> = None;
    if edit_scope == VoterEditScope::EmailTlfOnly {
        let current_user = KeycloakAdminClient::new()
            .await
            .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?
            .get_user(&realm, &input.user_id)
            .await
            .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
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
            ));
        }
        keep_only_email_tlf(&mut input, &mut new_attributes);
        previous_user = Some(current_user);
    }

    // What the edit changes, for its electoral-log entry. A password-only
    // edit records nothing, so the voter is not read for it.
    let edit = VoterEdit {
        enabled: input.enabled,
        attributes: Some(&new_attributes),
        email: input.email.as_deref(),
        first_name: input.first_name.as_deref(),
        last_name: input.last_name.as_deref(),
        username: input.username.as_deref(),
    };
    let changes = match previous_user {
        Some(user) => Some(VoterChanges::from_edit(&user, &edit)),
        None if input.election_event_id.is_some()
            && edit.writes_recorded_fields() =>
        {
            let user =
                client.get_user(&realm, &input.user_id).await.map_err(|e| {
                    (Status::InternalServerError, format!("{:?}", e))
                })?;
            Some(VoterChanges::from_edit(&user, &edit))
        }
        None => None,
    };

    let user = client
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
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    // The edit is in Keycloak whatever happens next, so a failed entry does
    // not stop the Datafix SetNotVoted below: it is reported once that has
    // run.
    let entry_error =
        match (input.election_event_id.as_deref(), changes.as_ref()) {
            (Some(election_event_id), Some(changes)) => record_voter_edit(
                &claims,
                &input.tenant_id,
                election_event_id,
                ElectoralLogUser {
                    user_id: &input.user_id,
                    username: user.username.as_deref(),
                },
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

    // If the user is disabled via EDIT: send a SetNotVoted request to
    // VoterView, it is a Datafix requirement
    match (input.election_event_id, input.enabled) {
        (Some(election_event_id), Some(enabled)) if !enabled => {
            let election_event = get_election_event_by_id(
                &hasura_transaction,
                &input.tenant_id,
                &election_event_id,
            )
            .await
            .map_err(|e| {
                (
                    Status::InternalServerError,
                    with_entry_error(
                        format!("Error get_election_event_by_id {e:?}"),
                        entry_error.as_deref(),
                    ),
                )
            })?;
            if is_datafix_election_event(&election_event) {
                let res = datafix::voterview_requests::send(
                    SoapRequest::SetNotVoted,
                    ElectionEventDatafix(election_event),
                    &user.username,
                )
                .await;
                // TODO: Post the result in the electoral_log
            }
        }
        _ => {}
    }

    if let Some(error) = entry_error {
        return Err((Status::InternalServerError, error));
    }
    Ok(Json(user))
}

/// The error of a step that ran after a voter edit whose electoral-log entry
/// failed, naming both.
fn with_entry_error(error: String, entry_error: Option<&str>) -> String {
    match entry_error {
        Some(entry_error) => format!("{error}; {entry_error}"),
        None => error,
    }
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
    let realm = match input.election_event_id {
        Some(election_event_id) => {
            get_event_realm(&input.tenant_id, &election_event_id)
        }
        None => get_tenant_realm(&input.tenant_id),
    };
    let client = KeycloakAdminClient::new()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
    let user = client
        .get_user(&realm, &input.user_id)
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    Ok(Json(user))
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
    let celery_app = get_celery_app().await;

    let mut task_input = input.clone();
    task_input.is_admin = is_admin;
    task_input.privileges = import_users_privileges(&claims, &input.tenant_id);

    if let Err(err) = celery_app
        .send_task(import_users::import_users::new(
            task_input,
            task_execution.clone(),
        ))
        .await
    {
        tracing::error!(
            "Failed to send IMPORT_USERS task {}: {err:?}",
            task_execution.id
        );
        // The send may have failed after the task reached the queue, so only a
        // task still in progress is failed and a worker's final status is kept.
        // The portal's task widget reads the task by id and shows this log.
        update_fail_if_in_progress(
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

#[instrument(skip(claims))]
#[post("/export-users", format = "json", data = "<input>")]
pub async fn export_users_f(
    claims: jwt::JwtClaims,
    input: Json<ExportUsersBody>,
) -> Result<Json<ExportUsersOutput>, (Status, String)> {
    let body = input.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    let required_perm = if body.election_event_id.clone().is_some() {
        Permissions::VOTER_READ
    } else {
        Permissions::USER_READ
    };

    // Create task execution record only if election_event_id is present
    let task_execution =
        if let Some(ref election_event_id) = body.election_event_id {
            Some(
                post(
                    &tenant_id,
                    Some(election_event_id),
                    ETasksExecution::EXPORT_VOTERS,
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
            )
        } else {
            None
        };

    authorize(
        &claims,
        true,
        Some(body.tenant_id.clone()),
        vec![required_perm],
    )?;

    let document_id = Uuid::new_v4().to_string();
    let celery_app = get_celery_app().await;

    let celery_task = match celery_app
        .send_task(export_users::export_users::new(
            ExportBody::Users {
                tenant_id: body.tenant_id,
                election_event_id: body.election_event_id.clone(),
                election_id: body.election_id,
            },
            document_id.clone(),
            task_execution.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn create_user_body(body: serde_json::Value) -> CreateUserBody {
        serde_json::from_value(body).expect("valid create-user body")
    }

    fn required_for(body: serde_json::Value) -> Vec<Permissions> {
        create_user_permissions(&create_user_body(body))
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
            let response = reject_tenant_id_attribute(&body.user)
                .expect_err("tenant-id must be rejected");
            assert_eq!(response.0, Status::BadRequest);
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
            assert!(reject_tenant_id_attribute(&body.user).is_ok());
        }
    }

    /// A delete that fails after earlier voters' entries failed still names
    /// those voters, as the end of the loop would have.
    #[test]
    fn a_failed_delete_reports_the_earlier_failed_entries() {
        let unlogged = vec!["voter-a: queue down".to_string()];
        assert_eq!(
            delete_failure_message(
                "delete of voter-b failed".into(),
                &unlogged
            ),
            "delete of voter-b failed. Voters deleted, but their \
             electoral-log entries failed: voter-a: queue down"
        );
        assert_eq!(
            delete_failure_message("delete of voter-b failed".into(), &[]),
            "delete of voter-b failed"
        );
    }

    /// A later step's error keeps the failed entry of the edit before it.
    #[test]
    fn a_later_error_also_names_the_failed_entry() {
        assert_eq!(
            with_entry_error("lookup failed".into(), Some("entry failed")),
            "lookup failed; entry failed"
        );
        assert_eq!(
            with_entry_error("lookup failed".into(), None),
            "lookup failed"
        );
    }
}

#[cfg(test)]
mod voter_edit_tests {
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
        fn email_tlf_scope_rejects_password_change() {
            assert_eq!(
                violations(json!({"password": "new-secret"})),
                vec!["password"]
            );
        }

        #[test]
        fn email_tlf_scope_ignores_fields_left_out() {
            assert!(violations(json!({})).is_empty());
            assert!(violations(json!({"enabled": null, "attributes": {}}))
                .is_empty());
        }
    }

    use super::{
        new_user_attributes, trustee_attribute_permission,
        trustee_edit_permission,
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
    fn other_attributes_need_no_trustee_write() {
        let requested = attributes(&[("area-id", &["area"])]);
        assert_eq!(trustee_attribute_permission(Some(&requested), None), None);
        assert_eq!(trustee_attribute_permission(None, None), None);
    }

    #[test]
    fn new_user_attributes_refuse_another_tenant_id() {
        for values in [&["tenant-b"][..], &["tenant-a", "tenant-b"]] {
            let requested = attributes(&[(TENANT_ID_ATTR_NAME, values)]);
            assert!(new_user_attributes("tenant-a", Some(requested)).is_err());
        }
    }

    #[test]
    fn new_user_attributes_keep_a_single_own_tenant_id() {
        let requested = attributes(&[
            (TENANT_ID_ATTR_NAME, &["tenant-a"]),
            ("area-id", &["area"]),
        ]);
        assert_eq!(
            new_user_attributes("tenant-a", Some(requested)),
            Ok(attributes(&[
                (TENANT_ID_ATTR_NAME, &["tenant-a"]),
                ("area-id", &["area"]),
            ]))
        );
    }

    #[test]
    fn new_user_attributes_set_the_tenant_id() {
        assert_eq!(
            new_user_attributes("tenant-a", None),
            Ok(attributes(&[(TENANT_ID_ATTR_NAME, &["tenant-a"])]))
        );
    }
}
