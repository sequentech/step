// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{
    authorize, authorize_election_event_access,
};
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
    match_idp_area_key, IdpAreaMapping, IdpAreaMappingImport,
    IdpAreaMappingImportMode, IdpAreaMappingMatch,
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
pub struct MatchIdpAreaKeyInput {
    election_event_id: String,
    idp_alias: String,
    mapper_id: String,
    key: String,
}

#[derive(Deserialize, Debug)]
pub struct ExportIdpAreaMappingInput {
    election_event_id: String,
    idp_alias: String,
    mapper_id: String,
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
) -> Result<(), (Status, String)> {
    let tenant_id = &claims.hasura_claims.tenant_id;
    authorize(
        claims,
        true,
        Some(tenant_id.clone()),
        vec![permission, Permissions::AREA_READ],
    )?;
    validate_keycloak_scope(tenant_id, Some(election_event_id))
        .map_err(|error| (Status::BadRequest, error.to_string()))?;
    authorize_election_event_access(claims, tenant_id, election_event_id).await
}

fn failed(
    message: &'static str,
) -> impl FnOnce(anyhow::Error) -> (Status, String) {
    move |error| {
        error!("{message}: {error:?}");
        (Status::InternalServerError, message.to_string())
    }
}

async fn get_client() -> Result<DbClient, (Status, String)> {
    get_hasura_pool().await.get().await.map_err(|error| {
        failed("Error getting a database client")(error.into())
    })
}

#[instrument(skip(claims))]
#[post("/get-idp-area-mappings", format = "json", data = "<input>")]
pub async fn get_idp_area_mappings_route(
    claims: JwtClaims,
    input: Json<GetIdpAreaMappingsInput>,
) -> Result<Json<GetIdpAreaMappingsOutput>, (Status, String)> {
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
#[post("/match-idp-area-key", format = "json", data = "<input>")]
pub async fn match_idp_area_key_route(
    claims: JwtClaims,
    input: Json<MatchIdpAreaKeyInput>,
) -> Result<Json<IdpAreaMappingMatch>, (Status, String)> {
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
    let found = match_idp_area_key(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        &body.election_event_id,
        &body.idp_alias,
        &body.mapper_id,
        &body.key,
    )
    .await
    .map_err(failed("Error looking up the key"))?;
    Ok(Json(found))
}

#[instrument(skip(claims))]
#[post("/export-idp-area-mapping", format = "json", data = "<input>")]
pub async fn export_idp_area_mapping_route(
    claims: JwtClaims,
    input: Json<ExportIdpAreaMappingInput>,
) -> Result<Json<ExportIdpAreaMappingOutput>, (Status, String)> {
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
) -> Result<Json<IdpAreaMappingImport>, (Status, String)> {
    let body = input.into_inner();
    authorize_mapping(
        &claims,
        &body.election_event_id,
        Permissions::KEYCLOAK_REALM_ATTRIBUTES_WRITE,
    )
    .await?;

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
