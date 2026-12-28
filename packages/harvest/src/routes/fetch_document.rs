// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use windmill::services::ceremonies::result_readiness::require_complete_result_document;

use crate::services::authorization::{
    authorize, authorize_election_event_permission_label,
};
use anyhow::{anyhow, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::DocumentAnnotations;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use windmill::postgres::document::get_document;
use windmill::services::document_access_log::{
    store_document_access, DocumentAccessAction,
};
use windmill::services::electoral_log::ElectoralLogAdminContext;
use windmill::services::electoral_log_outbox::dispatch_log_event;
use windmill::services::{database::get_hasura_pool, documents};

#[derive(Deserialize, Debug)]
pub struct GetDocumentUrlBody {
    election_event_id: Option<String>,
    document_id: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GetDocumentUrlResponse {
    url: String,
}

#[instrument(skip(claims))]
#[post("/fetch-document", format = "json", data = "<body>")]
pub async fn fetch_document(
    body: Json<GetDocumentUrlBody>,
    claims: JwtClaims,
) -> Result<Json<GetDocumentUrlResponse>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::DOCUMENT_DOWNLOAD],
    )?;

    let input = body.into_inner();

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

    let document = get_document(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        input.election_event_id.clone(),
        &input.document_id,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Error reading document: {error:?}"),
        )
    })?
    .ok_or_else(|| (Status::NotFound, "Document not found".to_string()))?;
    if let Some(election_event_id) = document.election_event_id.as_deref() {
        authorize_election_event_permission_label(
            &hasura_transaction,
            &claims,
            &claims.hasura_claims.tenant_id,
            election_event_id,
        )
        .await?;
    }
    require_complete_result_document(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        &document,
        None,
    )
    .await
    .map_err(|error| (Status::Conflict, error.to_string()))?;
    let requires_secret_read = document
        .annotations
        .clone()
        .map(serde_json::from_value::<DocumentAnnotations>)
        .transpose()
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error reading document access policy: {error}"),
            )
        })?
        .is_some_and(|annotations| {
            annotations.requires_voter_secret_attribute_read()
        });
    if requires_secret_read {
        authorize(
            &claims,
            true,
            Some(claims.hasura_claims.tenant_id.clone()),
            vec![Permissions::VOTER_SECRET_ATTRIBUTE_READ],
        )?;
    }

    let url = documents::get_document_url(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        input.election_event_id.as_deref(),
        &input.document_id,
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?
    .ok_or_else(|| (Status::NotFound, "Document not found".to_string()))?;

    // The link is not returned unless its entry is stored.
    let log_event = match document.election_event_id.as_deref() {
        Some(election_event_id) => Some(
            store_document_access(
                &hasura_transaction,
                &claims.hasura_claims.tenant_id,
                election_event_id,
                &document.id,
                DocumentAccessAction::Download,
                &ElectoralLogAdminContext::from_claims(&claims),
            )
            .await
            .map_err(|error| {
                (
                    Status::InternalServerError,
                    format!(
                        "Error recording the electoral-log entry: {error:#}"
                    ),
                )
            })?,
        ),
        None => None,
    };

    hasura_transaction.commit().await.map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error committing transaction: {err}"),
        )
    })?;
    if let Some(log_event) = log_event {
        dispatch_log_event(log_event);
    }

    Ok(Json(GetDocumentUrlResponse { url }))
}
