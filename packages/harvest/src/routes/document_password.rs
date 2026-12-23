// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::access::document_extra_permissions;
use crate::services::audit;
use crate::services::authorization::{authorize, authorize_document_elections};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::DocumentAnnotations;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::{error, instrument};
use windmill::postgres::document::get_document;
use windmill::services::audit_log::{stage, AdminAction, AuditObject};
use windmill::services::database::get_hasura_pool;
use windmill::services::document_password::read_password;
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;

#[derive(Debug, Deserialize)]
pub struct GetDocumentPasswordInput {
    document_id: String,
}

#[derive(Serialize)]
pub struct GetDocumentPasswordOutput {
    password: String,
}

fn unavailable() -> JsonError {
    ErrorResponse::new(
        Status::NotFound,
        "Document password is not available",
        ErrorCode::DocumentPasswordUnavailable,
    )
}

fn internal_error(message: &str) -> JsonError {
    ErrorResponse::new(
        Status::InternalServerError,
        message,
        ErrorCode::InternalServerError,
    )
}

#[instrument(skip_all)]
#[post("/get-document-password", format = "json", data = "<input>")]
pub async fn get_document_password(
    claims: JwtClaims,
    input: Json<GetDocumentPasswordInput>,
) -> Result<Json<GetDocumentPasswordOutput>, JsonError> {
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    authorize(
        &claims,
        true,
        Some(tenant_id.clone()),
        vec![
            Permissions::DOCUMENT_DOWNLOAD,
            Permissions::DOCUMENT_PASSWORD_READ,
        ],
    )
    .map_err(|_| {
        ErrorResponse::new(
            Status::Forbidden,
            "Authorization failed",
            ErrorCode::Unauthorized,
        )
    })?;

    let mut client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|_| internal_error("Failed to get database client"))?;
    let transaction = client
        .transaction()
        .await
        .map_err(|_| internal_error("Failed to start database transaction"))?;
    let document = get_document(&transaction, &tenant_id, None, &input.document_id)
        .await
        .map_err(|error| {
            error!(document_id = %input.document_id, "Failed to read document: {error:#}");
            internal_error("Failed to read document")
        })?
        .ok_or_else(unavailable)?;
    // Recognised by its issuance ledger binding as well as by its `purpose`.
    let owner_access = windmill::services::signing::actions::manual_verification::may_read_document(
        &transaction,
        &document,
        &crate::services::signing_gate::caller(&claims),
    )
    .await
    .map_err(|_| internal_error("Document access policy unavailable"))?;
    if !owner_access || document.is_ballot_receipt() {
        return Err(unavailable());
    }
    // A Post's document (a signed Election Return of a task, meta#15628) is
    // revealed only within the caller's Posts, as fetchDocument downloads it.
    authorize_document_elections(&transaction, &claims, &document)
        .await
        .map_err(|(status, message)| {
            if status == Status::Forbidden {
                ErrorResponse::new(status, &message, ErrorCode::Unauthorized)
            } else {
                error!(document_id = %document.id, "Document Post check failed: {message}");
                internal_error("Failed to read document access metadata")
            }
        })?;
    let annotations = document
        .annotations
        .map(serde_json::from_value::<DocumentAnnotations>)
        .transpose()
        .map_err(|error| {
            error!(document_id = %document.id, "Invalid document access annotations: {error:#}");
            internal_error("Failed to read document access metadata")
        })?
        .ok_or_else(unavailable)?;
    let extra_permissions = document_extra_permissions(Some(&annotations));
    if !extra_permissions.is_empty() {
        authorize(&claims, true, Some(tenant_id.clone()), extra_permissions)
            .map_err(|_| {
                ErrorResponse::new(
                    Status::Forbidden,
                    "Authorization failed",
                    ErrorCode::Unauthorized,
                )
            })?;
    }
    let password_secret_id =
        annotations.password_secret_id().ok_or_else(unavailable)?;
    let secret = read_password(
        &transaction,
        &tenant_id,
        document.election_event_id.as_deref(),
        &document.id,
        password_secret_id,
    )
    .await
    .map_err(|error| {
        error!(document_id = %document.id, "Failed to retrieve document password: {error:#}");
        internal_error("Failed to retrieve document password")
    })?
    .ok_or_else(unavailable)?;

    // Revealing a document's password is logged with the reveal: both
    // commit together.
    let target =
        audit::target(&tenant_id, document.election_event_id.as_deref())
            .map_err(audit::json_error)?;
    let change = audit::change(
        &claims,
        target,
        AuditObject::new("document", &document.id, document.name.as_deref()),
        AdminAction::Export,
    )
    .with_description(format!(
        "Revealed the password of document {}",
        document.name.as_deref().unwrap_or(&document.id)
    ));
    stage(&transaction, &change)
        .await
        .map_err(audit::json_queue_error)?;

    transaction
        .commit()
        .await
        .map_err(|_| internal_error("Failed to finish password retrieval"))?;
    kick_audit_log_outbox();

    Ok(Json(GetDocumentPasswordOutput {
        password: secret.password,
    }))
}
