// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Lets administrators see and replace the VoterView connection of a Datafix
//! election event. The password can be written but is never returned.

use crate::services::authorization::{
    authorize, authorize_election_event_permission_label,
};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use chrono::{DateTime, Local};
use deadpool_postgres::Transaction;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::{error, instrument};
use windmill::postgres::election_event::get_election_event_by_id;
use windmill::services::database::get_hasura_pool;
use windmill::services::datafix::types::VoterviewTransportPolicy;
use windmill::services::datafix::utils::datafix_annotations;
use windmill::services::datafix::voterview_connection::{
    get_voterview_connection, save_voterview_connection, VoterviewConnection,
};

#[derive(Deserialize, Debug)]
pub struct GetVoterviewConnectionInput {
    pub election_event_id: String,
}

/// The stored connection without its password.
#[derive(Serialize, Debug, Default, PartialEq)]
pub struct GetVoterviewConnectionOutput {
    pub configured: bool,
    pub url: Option<String>,
    pub usr: Option<String>,
    pub transport_policy: Option<VoterviewTransportPolicy>,
    pub saved_at: Option<DateTime<Local>>,
}

impl From<(VoterviewConnection, Option<DateTime<Local>>)>
    for GetVoterviewConnectionOutput
{
    fn from(
        (connection, saved_at): (VoterviewConnection, Option<DateTime<Local>>),
    ) -> Self {
        Self {
            configured: true,
            url: Some(connection.url),
            usr: Some(connection.usr),
            transport_policy: Some(connection.transport_policy),
            saved_at,
        }
    }
}

/// Every field is required, so that the URL can't be changed while the stored
/// password is kept.
#[derive(Deserialize)]
pub struct UpdateVoterviewConnectionInput {
    pub election_event_id: String,
    pub url: String,
    pub usr: String,
    pub psw: String,
    pub transport_policy: VoterviewTransportPolicy,
}

#[derive(Serialize)]
pub struct UpdateVoterviewConnectionOutput {
    pub updated: bool,
}

fn internal_error(message: &str, err: impl std::fmt::Debug) -> JsonError {
    error!("{message}: {err:?}");
    ErrorResponse::new(
        Status::InternalServerError,
        message,
        ErrorCode::InternalServerError,
    )
}

fn invalid_connection(message: &str) -> JsonError {
    ErrorResponse::new(
        Status::BadRequest,
        message,
        ErrorCode::InvalidVoterviewConnection,
    )
}

fn authorize_connection(
    claims: &JwtClaims,
    permission: Permissions,
) -> Result<(), JsonError> {
    authorize(
        claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![permission],
    )
    .map_err(|err| {
        error!("Authorization failed: {err:?}");
        ErrorResponse::new(
            Status::Forbidden,
            "Authorization failed",
            ErrorCode::Unauthorized,
        )
    })
}

async fn authorize_event(
    transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
) -> Result<(), JsonError> {
    authorize_election_event_permission_label(
        transaction,
        claims,
        &claims.hasura_claims.tenant_id,
        election_event_id,
    )
    .await
    .map_err(|(status, message)| {
        let code = if status == Status::Forbidden {
            ErrorCode::Unauthorized
        } else {
            ErrorCode::InternalServerError
        };
        ErrorResponse::new(status, &message, code)
    })
}

#[instrument(skip_all)]
#[post("/get-voterview-connection", format = "json", data = "<input>")]
pub async fn get_voterview_connection_route(
    claims: JwtClaims,
    input: Json<GetVoterviewConnectionInput>,
) -> Result<Json<GetVoterviewConnectionOutput>, JsonError> {
    let body = input.into_inner();
    authorize_connection(&claims, Permissions::ELECTION_EVENT_READ)?;

    let mut client =
        get_hasura_pool().await.get().await.map_err(|err| {
            internal_error("Error getting a DB connection", err)
        })?;
    let transaction = client
        .transaction()
        .await
        .map_err(|err| internal_error("Error starting a transaction", err))?;
    authorize_event(&transaction, &claims, &body.election_event_id).await?;

    let connection = get_voterview_connection(
        &transaction,
        &claims.hasura_claims.tenant_id,
        &body.election_event_id,
    )
    .await
    .map_err(|err| {
        internal_error("Failed to get the VoterView connection", err)
    })?;

    Ok(Json(connection.map(Into::into).unwrap_or_default()))
}

#[instrument(skip_all)]
#[post("/update-voterview-connection", format = "json", data = "<input>")]
pub async fn update_voterview_connection_route(
    claims: JwtClaims,
    input: Json<UpdateVoterviewConnectionInput>,
) -> Result<Json<UpdateVoterviewConnectionOutput>, JsonError> {
    let body = input.into_inner();
    authorize_connection(&claims, Permissions::ELECTION_EVENT_WRITE)?;
    let tenant_id = &claims.hasura_claims.tenant_id;

    let connection = VoterviewConnection {
        url: body.url.trim().to_string(),
        usr: body.usr,
        psw: body.psw,
        transport_policy: body.transport_policy,
    };
    connection
        .validate()
        .map_err(|err| invalid_connection(&err.to_string()))?;

    let mut client =
        get_hasura_pool().await.get().await.map_err(|err| {
            internal_error("Error getting a DB connection", err)
        })?;
    let transaction = client
        .transaction()
        .await
        .map_err(|err| internal_error("Error starting a transaction", err))?;
    authorize_event(&transaction, &claims, &body.election_event_id).await?;

    let election_event = get_election_event_by_id(
        &transaction,
        tenant_id,
        &body.election_event_id,
    )
    .await
    .map_err(|err| internal_error("Error getting the election event", err))?;
    datafix_annotations(&election_event)
        .map_err(|err| invalid_connection(&err.to_string()))?
        .ok_or_else(|| {
            invalid_connection("The election event does not use Datafix")
        })?;

    save_voterview_connection(
        &transaction,
        tenant_id,
        &body.election_event_id,
        &connection,
    )
    .await
    .map_err(|err| {
        internal_error("Failed to save the VoterView connection", err)
    })?;
    transaction.commit().await.map_err(|err| {
        internal_error("Failed to save the VoterView connection", err)
    })?;

    Ok(Json(UpdateVoterviewConnectionOutput { updated: true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT_ID: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";

    fn claims(permissions: &[Permissions]) -> JwtClaims {
        serde_json::from_value(serde_json::json!({
            "exp": 1, "iat": 0, "jti": "test", "iss": "test",
            "sub": "admin", "typ": "Bearer", "azp": "admin-portal",
            "acr": "1", "allowed-origins": [], "scope": "openid",
            "email_verified": false,
            "https://hasura.io/jwt/claims": {
                "x-hasura-default-role": "admin-user",
                "x-hasura-tenant-id": TENANT_ID,
                "x-hasura-user-id": "admin",
                "x-hasura-allowed-roles": permissions
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
            }
        }))
        .unwrap()
    }

    #[test]
    fn the_output_never_has_the_password() {
        let output = GetVoterviewConnectionOutput::from((
            VoterviewConnection {
                url: "https://voterview.example/mvv".to_string(),
                usr: "voterview-user".to_string(),
                psw: "voterview-password".to_string(),
                transport_policy: VoterviewTransportPolicy::HttpsOnly,
            },
            None,
        ));
        assert_eq!(
            serde_json::to_value(&output).unwrap(),
            serde_json::json!({
                "configured": true,
                "url": "https://voterview.example/mvv",
                "usr": "voterview-user",
                "transport_policy": "https-only",
                "saved_at": null,
            })
        );
    }

    #[test]
    fn a_connection_without_the_password_is_refused() {
        let input = serde_json::json!({
            "election_event_id": "event",
            "url": "https://voterview.example/mvv",
            "usr": "voterview-user",
            "transport_policy": "https-only",
        });
        assert!(serde_json::from_value::<UpdateVoterviewConnectionInput>(
            input
        )
        .is_err());
    }

    #[rocket::async_test]
    async fn reading_the_event_is_not_enough_to_save_the_connection() {
        let result = update_voterview_connection_route(
            claims(&[Permissions::ELECTION_EVENT_READ]),
            Json(UpdateVoterviewConnectionInput {
                election_event_id: "33f18502-a67c-4853-8333-a58630663559"
                    .to_string(),
                url: "https://voterview.example/mvv".to_string(),
                usr: "voterview-user".to_string(),
                psw: "voterview-password".to_string(),
                transport_policy: VoterviewTransportPolicy::HttpsOnly,
            }),
        )
        .await;
        assert_eq!(result.err().map(|err| err.0), Some(Status::Forbidden));
    }

    #[rocket::async_test]
    async fn reading_the_connection_needs_to_read_the_event() {
        let result = get_voterview_connection_route(
            claims(&[]),
            Json(GetVoterviewConnectionInput {
                election_event_id: "33f18502-a67c-4853-8333-a58630663559"
                    .to_string(),
            }),
        )
        .await;
        assert_eq!(result.err().map(|err| err.0), Some(Status::Forbidden));
    }
}
