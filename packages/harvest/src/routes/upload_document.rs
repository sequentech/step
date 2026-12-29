// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::authorization::authorize;
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::services::keycloak;
use sequent_core::types::hasura::core::{UploadPurpose, UploadRefusal};
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tracing::instrument;
use windmill::services::{
    database::get_hasura_pool,
    documents,
    providers::transactions_provider::provide_hasura_transaction,
    uploaded_document::{
        check_uploaded_document, max_upload_bytes, UploadCheck,
    },
};

/// Hasura gives an action 30 seconds. Past this the client asks again.
const CHECK_PATIENCE: Duration = Duration::from_secs(15);

#[derive(Serialize, Deserialize, Debug)]
pub struct UploadDocumentInput {
    name: String,
    media_type: String,
    size: usize,
    is_public: bool,
    is_local: Option<bool>,
    election_event_id: Option<String>,
    #[serde(default)]
    purpose: Option<UploadPurpose>,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct UploadDocumentOutput {
    document_id: String,
    url: String,
}

#[instrument(skip(claims))]
#[post("/get-upload-url", format = "json", data = "<body>")]
pub async fn get_upload_url(
    claims: JwtClaims,
    body: Json<UploadDocumentInput>,
) -> Result<Json<UploadDocumentOutput>, JsonError> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::DOCUMENT_UPLOAD],
    )
    .map_err(|(status, message)| {
        ErrorResponse::new(status, &message, ErrorCode::Unauthorized)
    })?;

    let inner = body.into_inner();
    if inner.size as u64 > max_upload_bytes() {
        return Err(ErrorResponse::new(
            Status::PayloadTooLarge,
            "The file is over the upload size limit",
            ErrorCode::UploadTooLarge,
        ));
    }

    let mut hasura_db_client: DbClient =
        get_hasura_pool().await.get().await.map_err(|err| {
            internal_error(&format!("Error loading hasura db client: {err}"))
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|err| {
            internal_error(&format!("Error creating a transaction: {err}"))
        })?;

    let (document, url) = documents::get_upload_url(
        &hasura_transaction,
        &inner.name,
        &inner.media_type,
        inner.size,
        &claims.hasura_claims.tenant_id,
        inner.is_public,
        inner.is_local,
        inner.election_event_id,
        inner.purpose.unwrap_or_default(),
    )
    .await
    .map_err(|e| internal_error(&format!("{e:?}")))?;

    hasura_transaction.commit().await.map_err(|err| {
        internal_error(&format!("Failed to commit Hasura transactionn: {err}"))
    })?;

    Ok(Json(UploadDocumentOutput {
        document_id: document.id,
        url,
    }))
}

fn internal_error(message: &str) -> JsonError {
    ErrorResponse::new(
        Status::InternalServerError,
        message,
        ErrorCode::InternalServerError,
    )
}

#[derive(Deserialize, Debug)]
pub struct CheckUploadInput {
    document_id: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UploadCheckStatus {
    Accepted,
    Refused,
    Checking,
    Unavailable,
    NotUploaded,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct CheckUploadOutput {
    status: UploadCheckStatus,
    refusal: Option<UploadRefusal>,
}

/// Checks the content of a document sent to the URL of `get_upload_url`. Until
/// it is accepted the document cannot be used, downloaded or served.
#[instrument(skip(claims))]
#[post("/check-uploaded-document", format = "json", data = "<body>")]
pub async fn check_upload(
    claims: JwtClaims,
    body: Json<CheckUploadInput>,
) -> Result<Json<CheckUploadOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::DOCUMENT_UPLOAD],
    )?;

    let check = check_uploaded_document(
        &claims.hasura_claims.tenant_id,
        &body.document_id,
        CHECK_PATIENCE,
    )
    .await;
    check_output(check).map(Json)
}

fn check_output(
    check: UploadCheck,
) -> Result<CheckUploadOutput, (Status, String)> {
    let (status, refusal) = match check {
        UploadCheck::Accepted => (UploadCheckStatus::Accepted, None),
        UploadCheck::Refused(refusal) => {
            (UploadCheckStatus::Refused, Some(refusal))
        }
        UploadCheck::Checking => (UploadCheckStatus::Checking, None),
        UploadCheck::Unavailable => (UploadCheckStatus::Unavailable, None),
        UploadCheck::NotUploaded => (UploadCheckStatus::NotUploaded, None),
        UploadCheck::DocumentNotFound => {
            return Err((Status::NotFound, "Document not found".to_string()));
        }
    };
    Ok(CheckUploadOutput { status, refusal })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn uploads_without_a_purpose_are_still_taken() {
        let input = |purpose: serde_json::Value| {
            serde_json::from_value::<UploadDocumentInput>(json!({
                "name": "a.csv", "media_type": "text/csv", "size": 1,
                "is_public": false, "purpose": purpose
            }))
        };
        assert_eq!(input(json!(null)).unwrap().purpose, None);
        assert_eq!(
            input(json!("SUPPORT_MATERIAL")).unwrap().purpose,
            Some(UploadPurpose::SupportMaterial)
        );
        assert!(input(json!("ANYTHING")).is_err());
    }

    #[test]
    fn a_refusal_carries_its_reason() {
        let output =
            check_output(UploadCheck::Refused(UploadRefusal::TooLargeToScan))
                .unwrap();
        assert_eq!(
            serde_json::to_value(output).unwrap(),
            json!({"status": "REFUSED", "refusal": "TOO_LARGE_TO_SCAN"})
        );
        assert_eq!(
            check_output(UploadCheck::DocumentNotFound).unwrap_err().0,
            Status::NotFound
        );
    }
}
