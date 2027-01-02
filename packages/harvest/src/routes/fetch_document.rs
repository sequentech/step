// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::access::document_extra_permissions;
use crate::services::audit;
use crate::services::authorization::{authorize, authorize_document_elections};
use crate::services::dependencies::HarvestServices;
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use anyhow::{anyhow, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::DocumentAnnotations;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use windmill::postgres::document::get_document;
use windmill::services::audit_log::{stage, AdminAction, AuditObject};
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;

#[derive(Deserialize, Debug)]
pub struct GetDocumentUrlBody {
    election_event_id: Option<String>,
    document_id: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GetDocumentUrlResponse {
    url: String,
}

/// The message of a missing document, with [`ErrorCode::DocumentNotFound`].
const DOCUMENT_NOT_FOUND: &str = "Document not found";

/// fetchDocument's error as JSON with a code, keeping the HTTP status:
/// Hasura forwards a JSON error's message and code to the portal also with
/// dev mode off, while it hides a plain-text body (R11 S4). Internal
/// details are logged, not answered.
pub(crate) fn fetch_document_error(
    (status, message): (Status, String),
) -> JsonError {
    if status == Status::NotFound {
        ErrorResponse::new(
            status,
            DOCUMENT_NOT_FOUND,
            ErrorCode::DocumentNotFound,
        )
    } else if status == Status::Unauthorized || status == Status::Forbidden {
        ErrorResponse::new(status, &message, ErrorCode::Unauthorized)
    } else {
        tracing::error!("fetchDocument failed: {message}");
        ErrorResponse::new(
            status,
            "Could not fetch the document.",
            ErrorCode::InternalServerError,
        )
    }
}

#[instrument(skip(claims, services))]
#[post("/fetch-document", format = "json", data = "<body>")]
pub async fn fetch_document(
    body: Json<GetDocumentUrlBody>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<GetDocumentUrlResponse>, JsonError> {
    fetch_document_url(body, claims, services)
        .await
        .map_err(fetch_document_error)
}

async fn fetch_document_url(
    body: Json<GetDocumentUrlBody>,
    claims: JwtClaims,
    services: &HarvestServices,
) -> Result<Json<GetDocumentUrlResponse>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::DOCUMENT_DOWNLOAD],
    )?;

    let input = body.into_inner();

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|err| {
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
    .ok_or_else(|| (Status::NotFound, DOCUMENT_NOT_FOUND.to_string()))?;
    // Receipt UUIDs are delivered to the requesting voter. Administrative
    // document/task access must not turn them into an enumeration shortcut.
    // A signed manual-verification PDF is recognised by its issuance ledger
    // binding too, so clearing its editable `purpose` does not open it.
    let owner_access = windmill::services::signing::actions::manual_verification::may_read_document(
        &hasura_transaction,
        &document,
        &crate::services::signing_gate::caller(&claims),
    )
    .await
    .map_err(|_| (Status::ServiceUnavailable, "Document access policy unavailable.".to_owned()))?;
    if !owner_access || document.is_ballot_receipt() {
        return Err((Status::NotFound, DOCUMENT_NOT_FOUND.to_string()));
    }
    // A Post's document is downloaded only within the caller's Posts. After
    // the receipt check: a 403 never confirms that a receipt exists.
    authorize_document_elections(&hasura_transaction, &claims, &document)
        .await?;
    let legacy_voter_export = document.election_event_id.is_some()
        && document.name.as_deref().is_some_and(|name| {
            name.starts_with("users-export-")
                || (name.starts_with("election-event-")
                    && name.contains("-export-sha256-"))
        });
    let annotations = document
        .annotations
        .map(serde_json::from_value::<DocumentAnnotations>)
        .transpose()
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error reading document access policy: {error}"),
            )
        })?;
    match annotations.as_ref().and_then(|value| value.participation_scope.as_ref()) {
        Some(scope) => {
            if document.election_event_id.as_deref() != Some(scope.election_event_id.as_str()) {
                return Err((Status::Forbidden, "Invalid voter export participation scope".into()));
            }
            let permitted = crate::services::authorization::explicit_participation_elections(
                &hasura_transaction, &claims, &scope.election_event_id,
            ).await?;
            if !scope.election_ids.iter().all(|id| permitted.contains(id)) {
                return Err((Status::Forbidden, "Election outside the user's permission labels".into()));
            }
        }
        None if legacy_voter_export => return Err((Status::Forbidden,
            "This voter export has no verified participation scope; create a new export".into())),
        None => {}
    }
    let extra_permissions = document_extra_permissions(annotations.as_ref());
    if !extra_permissions.is_empty() {
        authorize(
            &claims,
            true,
            Some(claims.hasura_claims.tenant_id.clone()),
            extra_permissions,
        )?;
    }

    let url = services
        .documents
        .url(
            &hasura_transaction,
            &claims.hasura_claims.tenant_id,
            input.election_event_id.as_deref(),
            &input.document_id,
        )
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?
        .ok_or_else(|| (Status::NotFound, DOCUMENT_NOT_FOUND.to_string()))?;

    // A download cannot be taken back: the link is returned only if its entry
    // commits.
    let target = audit::target(
        &claims.hasura_claims.tenant_id,
        document.election_event_id.as_deref(),
    )?;
    let change = audit::change(
        &claims,
        target,
        AuditObject::new("document", &document.id, document.name.as_deref()),
        AdminAction::Export,
    )
    .with_description(format!(
        "Downloaded the document {}",
        document.name.as_deref().unwrap_or(&document.id)
    ));
    stage(&hasura_transaction, &change)
        .await
        .map_err(audit::queue_error)?;

    hasura_transaction.commit().await.map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error committing transaction: {err}"),
        )
    })?;
    kick_audit_log_outbox();

    Ok(Json(GetDocumentUrlResponse { url }))
}

#[cfg(test)]
#[path = "../../tests/support/fetch_document_errors.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/support/fetch_document_routes.rs"]
mod route_tests;
