// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{
    authorize, authorize_election_event_permission_label,
};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use chrono::{DateTime, SecondsFormat, Utc};
use deadpool_postgres::{Client as DbClient, Transaction};
use rocket::http::Status;
use rocket::serde::json::{self, Json};
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use uuid::Uuid;
use windmill::postgres::election_event::get_election_event_by_id_if_exist;
use windmill::services::celery_app::try_get_celery_app;
use windmill::services::database::get_hasura_pool;
use windmill::services::tasks_execution::{post, update_fail};
use windmill::services::vote_notifications::admin::{
    counts, save_settings, stored_settings, SaveError, StoredSettings,
};
use windmill::services::vote_notifications::keys::{
    store, KeyAlgorithm, KeyConfig, PrivateKey, PublicKey,
};
use windmill::services::vote_notifications::reconcile::reconcile;
use windmill::services::vote_notifications::resend::Unsent;
use windmill::services::vote_notifications::settings::{
    self, event_policies, tenant_is_enabled, Settings,
};
use windmill::tasks::vote_notifications as tasks;
use windmill::types::tasks::ETasksExecution;

/// Longest key ID accepted. It is part of the name of the key's secret and
/// travels in the header of every signature.
const MAX_KID_LENGTH: usize = 64;

/// No `Debug`: it holds the private key.
#[derive(Deserialize)]
pub struct ImportVoteNotificationKeyInput {
    kid: String,
    alg: KeyAlgorithm,
    active_from: DateTime<Utc>,
    /// PKCS#8 or PKCS#1 PEM.
    private_key: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VoteNotificationReconciliationInput {
    election_event_id: Uuid,
}

/// What the receiving side needs to verify a key's signatures.
#[derive(Serialize, Deserialize, Debug)]
pub struct VoteNotificationPublicKey {
    kid: String,
    alg: String,
    active_from: String,
    public_key: String,
    public_key_sha256: String,
}

impl From<PublicKey> for VoteNotificationPublicKey {
    fn from(key: PublicKey) -> Self {
        Self {
            kid: key.kid,
            alg: key.alg.to_string(),
            active_from: rfc3339_timestamp(&key.active_from),
            public_key: key.pem,
            public_key_sha256: key.sha256,
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VoteNotificationReconciliationOutput {
    document: String,
}

/// No `Debug`: the settings can hold a secret path in their endpoint.
#[derive(Deserialize)]
pub struct SaveVoteNotificationSettingsInput {
    settings: serde_json::Value,
}

/// The tenant's settings, or none, with the public keys of their keys.
#[derive(Serialize)]
pub struct VoteNotificationSettingsOutput {
    settings: Option<serde_json::Value>,
    keys: Vec<VoteNotificationPublicKey>,
}

impl From<Option<StoredSettings>> for VoteNotificationSettingsOutput {
    fn from(stored: Option<StoredSettings>) -> Self {
        let (settings, keys) = match stored {
            Some(stored) => (Some(stored.settings), stored.keys),
            None => (None, Vec::new()),
        };
        Self {
            settings,
            keys: keys.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VoteNotificationStatusInput {
    election_event_id: Uuid,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VoteNotificationStatusOutput {
    pending: i64,
    delivered: i64,
    failed: i64,
    expired: i64,
    not_due: i64,
    off: i64,
    oldest_pending: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ResendVoteNotificationsInput {
    election_event_id: Uuid,
    unsent: Vec<Unsent>,
}

#[derive(Serialize, Debug)]
pub struct ResendVoteNotificationsOutput {
    task_execution: TasksExecution,
}

/// Errors are JSON: Hasura passes an action's refusal on to the caller only
/// when it can read its message.
type RouteError = JsonError;

fn internal(error: impl std::fmt::Debug) -> RouteError {
    ErrorResponse::new(
        Status::InternalServerError,
        &format!("{error:?}"),
        ErrorCode::InternalServerError,
    )
}

fn unauthorized((status, message): (Status, String)) -> RouteError {
    ErrorResponse::new(status, &message, ErrorCode::Unauthorized)
}

/// The caller's tenant, once the caller is known to configure its vote
/// notifications.
fn authorized_tenant(claims: &JwtClaims) -> Result<Uuid, RouteError> {
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    authorize(
        claims,
        true,
        Some(tenant_id.clone()),
        vec![Permissions::VOTE_NOTIFICATION_WRITE],
    )
    .map_err(unauthorized)?;
    Uuid::parse_str(&tenant_id).map_err(|error| {
        ErrorResponse::new(
            Status::BadRequest,
            &format!("Invalid tenant_id: {error}"),
            ErrorCode::UuidParseFailed,
        )
    })
}

/// Refuses an election event the caller may not see or the tenant does not
/// have.
async fn authorize_election_event(
    transaction: &Transaction<'_>,
    claims: &JwtClaims,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<(), RouteError> {
    authorize_election_event_permission_label(
        transaction,
        claims,
        &tenant_id.to_string(),
        &election_event_id.to_string(),
    )
    .await
    .map_err(unauthorized)?;
    get_election_event_by_id_if_exist(
        transaction,
        &tenant_id.to_string(),
        &election_event_id.to_string(),
    )
    .await
    .map_err(internal)?
    .ok_or_else(|| {
        ErrorResponse::new(
            Status::NotFound,
            "Election event not found",
            ErrorCode::ElectionEventNotFound,
        )
    })?;
    Ok(())
}

/// The tenant's settings; a tenant without vote notifications has no
/// reconciliation.
async fn settings_of(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
) -> Result<Settings, RouteError> {
    settings::load(transaction, tenant_id)
        .await
        .map_err(|error| {
            ErrorResponse::new(
                Status::BadRequest,
                &format!("{error:#}"),
                ErrorCode::InvalidVoteNotificationSettings,
            )
        })?
        .ok_or_else(|| {
            ErrorResponse::new(
                Status::NotFound,
                "The tenant has no vote notification settings",
                ErrorCode::VoteNotificationsNotConfigured,
            )
        })
}

fn rfc3339_timestamp(time: &DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Whether a key ID can name a secret and travel in a signature header.
fn valid_kid(kid: &str) -> bool {
    let allowed = |character: char| {
        character.is_ascii_alphanumeric() || "-_.".contains(character)
    };
    !kid.is_empty() && kid.len() <= MAX_KID_LENGTH && kid.chars().all(allowed)
}

/// The key of an import. Rocket logs the whole body of a request it cannot
/// read, so such an import is refused here, without its private key.
fn key_to_import(
    input: Result<Json<ImportVoteNotificationKeyInput>, json::Error<'_>>,
) -> Result<ImportVoteNotificationKeyInput, RouteError> {
    input.map(Json::into_inner).map_err(|_| {
        ErrorResponse::new(
            Status::BadRequest,
            &format!(
                "An import needs a kid, the alg {}, an active_from such as 2026-02-01T00:00:00Z and a private_key",
                KeyAlgorithm::RS256
            ),
            ErrorCode::InvalidVoteNotificationKey,
        )
    })
}

/// Imports a signing key for the tenant's vote notifications: stores its
/// private key in the secrets and answers with the key's entry for the
/// settings and its public key. The private key is never logged.
#[instrument(skip(claims, input))]
#[post("/import-vote-notification-key", format = "json", data = "<input>")]
pub async fn import_vote_notification_key(
    claims: JwtClaims,
    input: Result<Json<ImportVoteNotificationKeyInput>, json::Error<'_>>,
) -> Result<Json<VoteNotificationPublicKey>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let body = key_to_import(input)?;
    if !valid_kid(&body.kid) {
        return Err(ErrorResponse::new(
            Status::BadRequest,
            &format!(
                "kid must be 1 to {MAX_KID_LENGTH} characters: letters, digits, '-', '_' or '.'"
            ),
            ErrorCode::InvalidVoteNotificationKey,
        ));
    }
    let private_key = PrivateKey::from_pem(body.alg, &body.private_key)
        .map_err(|error| {
            ErrorResponse::new(
                Status::BadRequest,
                &format!("{error:#}"),
                ErrorCode::InvalidVoteNotificationKey,
            )
        })?;
    let key = KeyConfig {
        kid: body.kid,
        alg: body.alg,
        active_from: body.active_from,
    };

    let mut client: DbClient =
        get_hasura_pool().await.get().await.map_err(internal)?;
    let transaction = client.transaction().await.map_err(internal)?;
    let public_key = store(&transaction, &tenant_id, &key, &private_key)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            ErrorResponse::new(
                Status::Conflict,
                &format!(
                    "The tenant already has a key {}; a signing key is never replaced",
                    key.kid
                ),
                ErrorCode::VoteNotificationKeyExists,
            )
        })?;
    transaction.commit().await.map_err(internal)?;
    Ok(Json(public_key.into()))
}

/// The election event's signed reconciliation document: one compact JWS.
#[instrument(skip(claims))]
#[post("/vote-notification-reconciliation", format = "json", data = "<input>")]
pub async fn vote_notification_reconciliation(
    claims: JwtClaims,
    input: Json<VoteNotificationReconciliationInput>,
) -> Result<Json<VoteNotificationReconciliationOutput>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let election_event_id = input.into_inner().election_event_id;

    let pool = get_hasura_pool().await;
    {
        let mut client: DbClient = pool.get().await.map_err(internal)?;
        let transaction = client.transaction().await.map_err(internal)?;
        authorize_election_event(
            &transaction,
            &claims,
            &tenant_id,
            &election_event_id,
        )
        .await?;
        settings_of(&transaction, &tenant_id).await?;
    }

    let document = Box::pin(reconcile(&pool, &tenant_id, &election_event_id))
        .await
        .map_err(internal)?;
    let document = String::from_utf8(document).map_err(internal)?;
    Ok(Json(VoteNotificationReconciliationOutput { document }))
}

/// The tenant's vote notification settings and the public keys of the keys
/// they name.
#[instrument(skip(claims))]
#[post("/vote-notification-settings")]
pub async fn vote_notification_settings(
    claims: JwtClaims,
) -> Result<Json<VoteNotificationSettingsOutput>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let mut client: DbClient =
        get_hasura_pool().await.get().await.map_err(internal)?;
    let transaction = client.transaction().await.map_err(internal)?;
    let stored = stored_settings(&transaction, &tenant_id)
        .await
        .map_err(internal)?;
    Ok(Json(stored.into()))
}

/// Saves the tenant's vote notification settings. Settings a notification
/// could not be sent with are refused.
#[instrument(skip(claims, input))]
#[post("/save-vote-notification-settings", format = "json", data = "<input>")]
pub async fn save_vote_notification_settings(
    claims: JwtClaims,
    input: Json<SaveVoteNotificationSettingsInput>,
) -> Result<Json<VoteNotificationSettingsOutput>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let mut client: DbClient =
        get_hasura_pool().await.get().await.map_err(internal)?;
    let transaction = client.transaction().await.map_err(internal)?;
    let saved = save_settings(&transaction, &tenant_id, &input.settings)
        .await
        .map_err(|error| match error {
            SaveError::Invalid(_) => ErrorResponse::new(
                Status::BadRequest,
                &error.to_string(),
                ErrorCode::InvalidVoteNotificationSettings,
            ),
            SaveError::NoTenant | SaveError::Internal(_) => internal(error),
        })?;
    transaction.commit().await.map_err(internal)?;
    Ok(Json(Some(saved).into()))
}

/// How the notifications of an election event went.
#[instrument(skip(claims))]
#[post("/vote-notification-status", format = "json", data = "<input>")]
pub async fn vote_notification_status(
    claims: JwtClaims,
    input: Json<VoteNotificationStatusInput>,
) -> Result<Json<VoteNotificationStatusOutput>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let election_event_id = input.into_inner().election_event_id;
    let mut client: DbClient =
        get_hasura_pool().await.get().await.map_err(internal)?;
    let transaction = client.transaction().await.map_err(internal)?;
    authorize_election_event(
        &transaction,
        &claims,
        &tenant_id,
        &election_event_id,
    )
    .await?;
    let counts = counts(&transaction, &tenant_id, &election_event_id)
        .await
        .map_err(internal)?;
    Ok(Json(VoteNotificationStatusOutput {
        pending: counts.pending,
        delivered: counts.delivered,
        failed: counts.failed,
        expired: counts.expired,
        not_due: counts.not_due,
        off: counts.off,
        oldest_pending: counts.oldest_pending.as_ref().map(rfc3339_timestamp),
    }))
}

/// Starts the task that sends again the notifications of an election event
/// that were not sent. They would not be sent either while the notifications
/// are off, so the request is refused then.
#[instrument(skip(claims))]
#[post("/resend-vote-notifications", format = "json", data = "<input>")]
pub async fn resend_vote_notifications(
    claims: JwtClaims,
    input: Json<ResendVoteNotificationsInput>,
) -> Result<Json<ResendVoteNotificationsOutput>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let ResendVoteNotificationsInput {
        election_event_id,
        unsent,
    } = input.into_inner();
    {
        let mut client: DbClient =
            get_hasura_pool().await.get().await.map_err(internal)?;
        let transaction = client.transaction().await.map_err(internal)?;
        authorize_election_event(
            &transaction,
            &claims,
            &tenant_id,
            &election_event_id,
        )
        .await?;
        let policies =
            event_policies(&transaction, &tenant_id, &election_event_id)
                .await
                .map_err(internal)?;
        let enabled = policies.is_enabled()
            && tenant_is_enabled(&transaction, &tenant_id)
                .await
                .map_err(internal)?;
        if !enabled {
            return Err(ErrorResponse::new(
                Status::Conflict,
                "Vote notifications are off for the election event or its tenant",
                ErrorCode::VoteNotificationsDisabled,
            ));
        }
    }

    // Before the task is recorded, which nothing would run without a broker.
    let celery_app = try_get_celery_app().await.map_err(internal)?;
    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());
    let (tenant_id, election_event_id) =
        (tenant_id.to_string(), election_event_id.to_string());
    let task_execution = post(
        &tenant_id,
        Some(&election_event_id),
        ETasksExecution::RESEND_VOTE_NOTIFICATIONS,
        &executer_name,
    )
    .await
    .map_err(internal)?;
    let task = tasks::resend_vote_notifications::new(
        tenant_id,
        election_event_id,
        unsent,
        task_execution.clone(),
    );
    if let Err(error) = celery_app.send_task(task).await {
        let message = format!("The task could not be sent: {error}");
        // Otherwise it is shown in progress with nothing to run it.
        update_fail(&task_execution, &message)
            .await
            .map_err(internal)?;
        return Err(internal(message));
    }
    Ok(Json(ResendVoteNotificationsOutput { task_execution }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_key_id_that_could_not_name_a_secret() {
        let long = "k".repeat(MAX_KID_LENGTH + 1);
        for kid in ["", " ", "a b", "a/b", "cl\u{e9}", long.as_str()] {
            assert!(!valid_kid(kid), "{kid}");
        }
        assert!(valid_kid(&long[1..]));
        assert!(valid_kid("2026-02"));
        assert!(valid_kid("k_1.a"));
    }

    #[test]
    fn refuses_an_import_it_cannot_read_without_its_private_key() {
        let read = |active_from: &str| {
            let body = serde_json::json!({
                "kid": "2026-02",
                "alg": "RS256",
                "active_from": active_from,
                "private_key": "a private key",
            })
            .to_string();
            let input = serde_json::from_str(&body)
                .map(Json)
                .map_err(|error| json::Error::Parse(&body, error));
            key_to_import(input).map(|key| key.kid).map_err(|refused| {
                (refused.0, serde_json::to_string(&*refused.1).unwrap())
            })
        };
        assert_eq!(read("2026-02-01T00:00:00Z"), Ok("2026-02".to_string()));
        let (status, answer) = read("2026-02-01").unwrap_err();
        assert_eq!(status, Status::BadRequest);
        assert!(answer.contains("active_from"), "{answer}");
        assert!(!answer.contains("a private key"), "{answer}");
    }
}
