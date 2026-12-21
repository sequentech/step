// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::configuration_package_intake::intake_permissions;
use super::configuration_package_seal::{stage_recipient, PublicRecipient};
use crate::services::audit;
use crate::services::authorization::authorize;
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::services::keycloak;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use windmill::services::{
    database::get_hasura_pool, documents,
    providers::transactions_provider::provide_hasura_transaction,
};
#[derive(Serialize, Deserialize, Debug)]
pub struct UploadDocumentInput {
    name: String,
    media_type: String,
    size: usize,
    is_public: bool,
    is_local: Option<bool>,
    election_event_id: Option<String>,
    configuration_package: Option<bool>,
    configuration_package_v2: Option<bool>,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct UploadDocumentOutput {
    document_id: String,
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    unwrap_recipient: Option<PublicRecipient>,
}

#[instrument(skip(claims, body))]
#[post("/get-upload-url", format = "json", data = "<body>")]
pub async fn get_upload_url(
    claims: JwtClaims,
    body: Json<UploadDocumentInput>,
) -> Result<Json<UploadDocumentOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::DOCUMENT_UPLOAD],
    )?;

    let inner = body.into_inner();
    let restricted = inner.configuration_package.unwrap_or(false);
    let v2 = inner.configuration_package_v2 == Some(true);
    if v2 && !restricted {
        return Err((
            Status::BadRequest,
            "V2 intake requires protected staging".into(),
        ));
    }
    if restricted {
        authorize(
            &claims,
            true,
            Some(claims.hasura_claims.tenant_id.clone()),
            if v2 {
                intake_permissions()
            } else {
                super::apply_configuration_package::PACKAGE_PERMISSIONS.to_vec()
            },
        )?;
        if !documents::valid_configuration_package_size(inner.size) {
            return Err((
                Status::BadRequest,
                "Invalid configuration package size".into(),
            ));
        }
        if inner.is_public
            || inner.election_event_id.is_some()
            || inner.is_local == Some(true)
        {
            return Err((
                Status::BadRequest,
                "Package staging is private and tenant-scoped".into(),
            ));
        }
        // What a reset returns the tenant to, before its first package is
        // staged. Applying records it too, so a failure here only warns.
        if windmill::services::tenant_reset::enabled() {
            if let Err(err) = windmill::services::tenant_reset::ensure_baseline(
                &claims.hasura_claims.tenant_id,
                None,
            )
            .await
            {
                tracing::warn!(
                    "Could not record the tenant's reset baseline: {err:?}"
                );
            }
        }
    }

    let mut hasura_db_client: DbClient =
        get_hasura_pool().await.get().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error loading hasura db client: {err}"),
            )
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error creating a transaction: {err}"),
            )
        })?;
    audit::act_for(&hasura_transaction, &claims).await?;

    let (document, url) = if restricted {
        documents::stage_configuration_package(
            &hasura_transaction,
            inner.size,
            &claims.hasura_claims.tenant_id,
            // The verified token's user, as the audit actor records it: only
            // it may later unwrap this, and Preview/Apply its credentials.
            &claims.hasura_claims.user_id,
        )
        .await
        .map_err(|_| {
            (
                Status::InternalServerError,
                "Could not stage configuration package".into(),
            )
        })?
    } else {
        documents::get_upload_url(
            &hasura_transaction,
            &inner.name,
            &inner.media_type,
            inner.size,
            &claims.hasura_claims.tenant_id,
            inner.is_public,
            inner.is_local,
            inner.election_event_id,
        )
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?
    };

    let unwrap_recipient = if v2 {
        let generic = |_| {
            (
                Status::InternalServerError,
                "Could not stage the unwrap key".into(),
            )
        };
        let tenant = uuid::Uuid::parse_str(&claims.hasura_claims.tenant_id)
            .map_err(generic)?;
        let doc = uuid::Uuid::parse_str(&document.id).map_err(generic)?;
        Some(
            stage_recipient(
                &hasura_transaction,
                &tenant,
                &doc,
                &claims.hasura_claims.user_id,
            )
            .await
            .map_err(|_| {
                (
                    Status::InternalServerError,
                    "Could not stage the unwrap key".into(),
                )
            })?,
        )
    } else {
        None
    };
    hasura_transaction.commit().await.map_err(|err| {
        (
            Status::InternalServerError,
            format!("Failed to commit Hasura transactionn: {err}"),
        )
    })?;
    windmill::tasks::audit_log_outbox::kick_audit_log_outbox();

    Ok(Json(UploadDocumentOutput {
        document_id: document.id,
        url,
        unwrap_recipient,
    }))
}
