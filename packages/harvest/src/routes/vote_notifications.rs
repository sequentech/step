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
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use uuid::Uuid;
use windmill::postgres::election_event::get_election_event_by_id_if_exist;
use windmill::services::database::get_hasura_pool;
use windmill::services::vote_notifications::keys::{
    exists, generate_and_store, KeyAlgorithm, KeyConfig, KeyRing, PublicKey,
};
use windmill::services::vote_notifications::reconcile::reconcile;
use windmill::services::vote_notifications::settings::{self, Settings};

/// Longest key ID accepted. It is part of the name of the key's secret and
/// travels in the header of every signature.
const MAX_KID_LENGTH: usize = 64;

#[derive(Serialize, Deserialize, Debug)]
pub struct GenerateVoteNotificationKeyInput {
    election_event_id: Uuid,
    kid: String,
    alg: KeyAlgorithm,
    active_from: DateTime<Utc>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VoteNotificationEventInput {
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
            active_from: timestamp(&key.active_from),
            public_key: key.pem,
            public_key_sha256: key.sha256,
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VoteNotificationKeysOutput {
    keys: Vec<VoteNotificationPublicKey>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct VoteNotificationReconciliationOutput {
    document: String,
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

/// The caller's tenant, once the caller is known to configure election
/// events in it.
fn authorized_tenant(claims: &JwtClaims) -> Result<Uuid, RouteError> {
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    authorize(
        claims,
        true,
        Some(tenant_id.clone()),
        vec![Permissions::ELECTION_EVENT_WRITE],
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

/// Refuses an election event the caller's permission labels do not cover.
async fn authorize_permission_label(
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
    .map_err(unauthorized)
}

/// Refuses an election event the caller may not see or the tenant does not
/// have.
async fn authorize_election_event(
    transaction: &Transaction<'_>,
    claims: &JwtClaims,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<(), RouteError> {
    authorize_permission_label(
        transaction,
        claims,
        tenant_id,
        election_event_id,
    )
    .await?;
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

/// The election event's settings; an election event without vote
/// notifications has no keys and no reconciliation.
async fn settings_of(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<Settings, RouteError> {
    settings::load(transaction, tenant_id, election_event_id)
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
                "The election event has no vote notification settings",
                ErrorCode::VoteNotificationsNotConfigured,
            )
        })
}

fn timestamp(time: &DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Whether a key ID can name a secret and travel in a signature header.
fn valid_kid(kid: &str) -> bool {
    let allowed = |character: char| {
        character.is_ascii_alphanumeric() || "-_.".contains(character)
    };
    !kid.is_empty() && kid.len() <= MAX_KID_LENGTH && kid.chars().all(allowed)
}

/// Generates a signing key for the election event's vote notifications and
/// stores its private key in the secrets. Answers with the key's entry for
/// the settings and its public key; the private key never leaves the secrets.
#[instrument(skip(claims))]
#[post("/generate-vote-notification-key", format = "json", data = "<input>")]
pub async fn generate_vote_notification_key(
    claims: JwtClaims,
    input: Json<GenerateVoteNotificationKeyInput>,
) -> Result<Json<VoteNotificationPublicKey>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let body = input.into_inner();
    if !valid_kid(&body.kid) {
        return Err(ErrorResponse::new(
            Status::BadRequest,
            &format!(
                "kid must be 1 to {MAX_KID_LENGTH} characters: letters, digits, '-', '_' or '.'"
            ),
            ErrorCode::InvalidVoteNotificationKey,
        ));
    }
    let key = KeyConfig {
        kid: body.kid,
        alg: body.alg,
        active_from: body.active_from,
    };

    let mut client: DbClient =
        get_hasura_pool().await.get().await.map_err(internal)?;
    let transaction = client.transaction().await.map_err(internal)?;
    authorize_election_event(
        &transaction,
        &claims,
        &tenant_id,
        &body.election_event_id,
    )
    .await?;

    let taken =
        exists(&transaction, &tenant_id, &body.election_event_id, &key.kid)
            .await
            .map_err(internal)?;
    if taken {
        return Err(ErrorResponse::new(
            Status::Conflict,
            &format!(
                "The election event already has a key {}; a signing key is never replaced",
                key.kid
            ),
            ErrorCode::VoteNotificationKeyExists,
        ));
    }

    let public_key = generate_and_store(
        &transaction,
        &tenant_id,
        &body.election_event_id,
        &key,
    )
    .await
    .map_err(internal)?;
    transaction.commit().await.map_err(internal)?;
    Ok(Json(public_key.into()))
}

/// The public key of every key in the election event's settings.
#[instrument(skip(claims))]
#[post("/vote-notification-keys", format = "json", data = "<input>")]
pub async fn vote_notification_keys(
    claims: JwtClaims,
    input: Json<VoteNotificationEventInput>,
) -> Result<Json<VoteNotificationKeysOutput>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let election_event_id = input.into_inner().election_event_id;

    let mut client: DbClient =
        get_hasura_pool().await.get().await.map_err(internal)?;
    let transaction = client.transaction().await.map_err(internal)?;
    authorize_permission_label(
        &transaction,
        &claims,
        &tenant_id,
        &election_event_id,
    )
    .await?;
    let settings =
        settings_of(&transaction, &tenant_id, &election_event_id).await?;
    let keys = KeyRing::load(
        &transaction,
        &tenant_id,
        &election_event_id,
        &settings.keys,
    )
    .await
    .map_err(internal)?
    .public_keys()
    .into_iter()
    .map(VoteNotificationPublicKey::from)
    .collect();
    Ok(Json(VoteNotificationKeysOutput { keys }))
}

/// The election event's signed reconciliation document: one compact JWS.
#[instrument(skip(claims))]
#[post("/vote-notification-reconciliation", format = "json", data = "<input>")]
pub async fn vote_notification_reconciliation(
    claims: JwtClaims,
    input: Json<VoteNotificationEventInput>,
) -> Result<Json<VoteNotificationReconciliationOutput>, RouteError> {
    let tenant_id = authorized_tenant(&claims)?;
    let election_event_id = input.into_inner().election_event_id;

    let pool = get_hasura_pool().await;
    {
        let mut client: DbClient = pool.get().await.map_err(internal)?;
        let transaction = client.transaction().await.map_err(internal)?;
        authorize_permission_label(
            &transaction,
            &claims,
            &tenant_id,
            &election_event_id,
        )
        .await?;
        settings_of(&transaction, &tenant_id, &election_event_id).await?;
    }

    let document = Box::pin(reconcile(&pool, &tenant_id, &election_event_id))
        .await
        .map_err(internal)?;
    let document = String::from_utf8(document).map_err(internal)?;
    Ok(Json(VoteNotificationReconciliationOutput { document }))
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
}
