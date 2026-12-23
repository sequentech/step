// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::users::ensure_election_event_not_locked;
use crate::services::authorization::{
    authorize, authorize_election_event_access,
};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use anyhow::Result;
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::services::keycloak::validate_keycloak_scope;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::{error, instrument};
use windmill::services::database::get_hasura_pool;
use windmill::services::idp_area_mapping::{
    export_idp_area_mapping, get_idp_area_mappings, import_idp_area_mapping,
    IdpAreaMapping, IdpAreaMappingExportContent, IdpAreaMappingImport,
    IdpAreaMappingImportMode, IdpAreaMappingRefusal,
};

#[derive(Deserialize, Debug)]
pub struct GetIdpAreaMappingsInput {
    election_event_id: String,
}

#[derive(Serialize, Debug)]
pub struct GetIdpAreaMappingsOutput {
    mappings: Vec<IdpAreaMapping>,
}

#[derive(Deserialize, Debug)]
pub struct ExportIdpAreaMappingInput {
    election_event_id: String,
    idp_alias: String,
    mapper_id: String,
    content: IdpAreaMappingExportContent,
}

#[derive(Serialize, Debug)]
pub struct ExportIdpAreaMappingOutput {
    document_id: String,
}

#[derive(Deserialize, Debug)]
pub struct ImportIdpAreaMappingInput {
    election_event_id: String,
    idp_alias: String,
    mapper_id: String,
    document_id: String,
    sha256: Option<String>,
    mode: IdpAreaMappingImportMode,
}

/// Checks that the caller may see the event's areas and has the given
/// permission on its Keycloak settings.
async fn authorize_mapping(
    claims: &JwtClaims,
    election_event_id: &str,
    permission: Permissions,
) -> Result<(), JsonError> {
    let tenant_id = &claims.hasura_claims.tenant_id;
    authorize(
        claims,
        true,
        Some(tenant_id.clone()),
        vec![permission, Permissions::AREA_READ],
    )
    .map_err(denied)?;
    validate_keycloak_scope(tenant_id, Some(election_event_id)).map_err(
        |error| {
            ErrorResponse::new(
                Status::BadRequest,
                &error.to_string(),
                ErrorCode::UuidParseFailed,
            )
        },
    )?;
    authorize_election_event_access(claims, tenant_id, election_event_id)
        .await
        .map_err(denied)
}

fn denied((status, message): (Status, String)) -> JsonError {
    let code = if status == Status::InternalServerError {
        ErrorCode::InternalServerError
    } else {
        ErrorCode::Unauthorized
    };
    ErrorResponse::new(status, &message, code)
}

/// Answers with the reason only when the administrator can act on it.
fn failed(message: &'static str) -> impl FnOnce(anyhow::Error) -> JsonError {
    move |error| {
        error!("{message}: {error:?}");
        match error.downcast_ref::<IdpAreaMappingRefusal>() {
            Some(refusal) => ErrorResponse::new(
                Status::BadRequest,
                &refusal.to_string(),
                ErrorCode::IdpAreaMappingRefused,
            ),
            None => ErrorResponse::new(
                Status::InternalServerError,
                message,
                ErrorCode::InternalServerError,
            ),
        }
    }
}

async fn get_client() -> Result<DbClient, JsonError> {
    get_hasura_pool().await.get().await.map_err(|error| {
        failed("Error getting a database client")(error.into())
    })
}

#[instrument(skip(claims))]
#[post("/get-idp-area-mappings", format = "json", data = "<input>")]
pub async fn get_idp_area_mappings_route(
    claims: JwtClaims,
    input: Json<GetIdpAreaMappingsInput>,
) -> Result<Json<GetIdpAreaMappingsOutput>, JsonError> {
    let body = input.into_inner();
    authorize_mapping(
        &claims,
        &body.election_event_id,
        Permissions::KEYCLOAK_REALM_ATTRIBUTES_READ,
    )
    .await?;

    let mut client = get_client().await?;
    let hasura_transaction = client.transaction().await.map_err(|error| {
        failed("Error starting a transaction")(error.into())
    })?;
    let mappings = get_idp_area_mappings(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        &body.election_event_id,
    )
    .await
    .map_err(failed("Error getting the area mappings"))?;
    Ok(Json(GetIdpAreaMappingsOutput { mappings }))
}

#[instrument(skip(claims))]
#[post("/export-idp-area-mapping", format = "json", data = "<input>")]
pub async fn export_idp_area_mapping_route(
    claims: JwtClaims,
    input: Json<ExportIdpAreaMappingInput>,
) -> Result<Json<ExportIdpAreaMappingOutput>, JsonError> {
    let body = input.into_inner();
    authorize_mapping(
        &claims,
        &body.election_event_id,
        Permissions::KEYCLOAK_REALM_ATTRIBUTES_READ,
    )
    .await?;

    let mut client = get_client().await?;
    let hasura_transaction = client.transaction().await.map_err(|error| {
        failed("Error starting a transaction")(error.into())
    })?;
    let document_id = export_idp_area_mapping(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        &body.election_event_id,
        &body.idp_alias,
        &body.mapper_id,
        body.content,
    )
    .await
    .map_err(failed("Error exporting the area mapping"))?;
    hasura_transaction.commit().await.map_err(|error| {
        failed("Error committing the transaction")(error.into())
    })?;
    Ok(Json(ExportIdpAreaMappingOutput { document_id }))
}

#[instrument(skip(claims))]
#[post("/import-idp-area-mapping", format = "json", data = "<input>")]
pub async fn import_idp_area_mapping_route(
    claims: JwtClaims,
    input: Json<ImportIdpAreaMappingInput>,
) -> Result<Json<IdpAreaMappingImport>, JsonError> {
    let body = input.into_inner();
    authorize_mapping(
        &claims,
        &body.election_event_id,
        Permissions::KEYCLOAK_REALM_ATTRIBUTES_WRITE,
    )
    .await?;
    if body.mode == IdpAreaMappingImportMode::APPLY {
        ensure_election_event_not_locked(
            &claims.hasura_claims.tenant_id,
            &body.election_event_id,
        )
        .await
        .map_err(|(status, message)| {
            let code = if status == Status::Forbidden {
                ErrorCode::IdpAreaMappingRefused
            } else {
                ErrorCode::InternalServerError
            };
            ErrorResponse::new(status, &message, code)
        })?;
    }

    let mut client = get_client().await?;
    let hasura_transaction = client.transaction().await.map_err(|error| {
        failed("Error starting a transaction")(error.into())
    })?;
    let result = import_idp_area_mapping(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        &body.election_event_id,
        &body.idp_alias,
        &body.mapper_id,
        &body.document_id,
        body.sha256,
        body.mode,
    )
    .await
    .map_err(failed("Error importing the area mapping"))?;
    Ok(Json(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::authorization::test_claims::{
        admin_claims, CALLER_TENANT_ID,
    };

    /// Not a valid id, so a call with the needed permissions stops at the
    /// check after them.
    const INVALID_EVENT_ID: &str = "../another-realm";

    #[derive(Debug, Clone, Copy)]
    enum Route {
        Get,
        Export,
        Import,
    }

    async fn call(route: Route, permissions: &[Permissions]) -> JsonError {
        let roles: Vec<String> =
            permissions.iter().map(ToString::to_string).collect();
        let roles: Vec<&str> = roles.iter().map(String::as_str).collect();
        let claims = admin_claims(CALLER_TENANT_ID, &roles);
        let election_event_id = INVALID_EVENT_ID.to_string();
        let idp_alias = "saml".to_string();
        let mapper_id = "area".to_string();
        match route {
            Route::Get => get_idp_area_mappings_route(
                claims,
                Json(GetIdpAreaMappingsInput { election_event_id }),
            )
            .await
            .map(|_| ()),
            Route::Export => export_idp_area_mapping_route(
                claims,
                Json(ExportIdpAreaMappingInput {
                    election_event_id,
                    idp_alias,
                    mapper_id,
                    content: IdpAreaMappingExportContent::MAPPING,
                }),
            )
            .await
            .map(|_| ()),
            Route::Import => import_idp_area_mapping_route(
                claims,
                Json(ImportIdpAreaMappingInput {
                    election_event_id,
                    idp_alias,
                    mapper_id,
                    document_id: "document".to_string(),
                    sha256: None,
                    mode: IdpAreaMappingImportMode::VALIDATE,
                }),
            )
            .await
            .map(|_| ()),
        }
        .expect_err("the event id isn't valid")
    }

    #[rocket::async_test]
    async fn each_route_needs_its_keycloak_permission_and_area_read() {
        use Permissions::{
            AREA_READ, KEYCLOAK_REALM_ATTRIBUTES_READ as READ,
            KEYCLOAK_REALM_ATTRIBUTES_WRITE as WRITE,
        };
        for (route, needed, other) in [
            (Route::Get, READ, WRITE),
            (Route::Export, READ, WRITE),
            (Route::Import, WRITE, READ),
        ] {
            for missing in
                [vec![], vec![AREA_READ, other.clone()], vec![needed.clone()]]
            {
                let error = call(route, &missing).await;
                assert_eq!(
                    error.1.extensions.code, "Unauthorized",
                    "{route:?} with {missing:?}"
                );
            }
            let allowed = call(route, &[AREA_READ, needed]).await;
            assert_eq!(allowed.0, Status::BadRequest, "{route:?}");
        }
    }

    #[test]
    fn only_a_refusal_tells_its_reason() {
        let refused = failed("Error exporting")(
            IdpAreaMappingRefusal::RangeLikeKey("1..9".to_string()).into(),
        );
        assert_eq!(refused.0, Status::BadRequest);
        assert_eq!(refused.1.extensions.code, "IdpAreaMappingRefused");
        assert!(refused.1.message.contains("'1..9'"));

        let internal =
            failed("Error exporting")(anyhow::anyhow!("password=secret"));
        assert_eq!(internal.0, Status::InternalServerError);
        assert_eq!(internal.1.message, "Error exporting");
    }
}
