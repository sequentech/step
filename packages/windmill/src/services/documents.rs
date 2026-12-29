// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::document::{insert_document, insert_document_with_annotations};
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::uploaded_document::{document_upload, ensure_checked, ensure_downloadable};
use anyhow::{anyhow, Context, Result as AnyhowResult};
use deadpool_postgres::Transaction;
use deadpool_postgres::{Client as DbClient, Transaction as _};

use sequent_core::services::connection;
use sequent_core::types::hasura::core::{
    Document, DocumentAnnotations, DocumentUpload, UploadPurpose, UploadStatus,
};
use tempfile::NamedTempFile;
use tracing::{info, instrument};

use crate::postgres;
use crate::types::error::Result;
use sequent_core::services::date::ISO8601;
use sequent_core::services::s3;

#[instrument(skip(hasura_transaction), err)]
pub async fn upload_and_return_document(
    hasura_transaction: &Transaction<'_>,
    file_path: &str,
    file_size: u64,
    media_type: &str,
    tenant_id: &str,
    election_event_id: Option<String>,
    name: &str,
    document_id: Option<String>,
    is_public: bool,
) -> AnyhowResult<Document> {
    upload_and_return_document_inner(
        hasura_transaction,
        file_path,
        file_size,
        media_type,
        tenant_id,
        election_event_id,
        name,
        document_id,
        is_public,
        None,
    )
    .await
}

#[instrument(skip(hasura_transaction, annotations), err)]
pub async fn upload_and_return_document_with_annotations(
    hasura_transaction: &Transaction<'_>,
    file_path: &str,
    file_size: u64,
    media_type: &str,
    tenant_id: &str,
    election_event_id: Option<String>,
    name: &str,
    document_id: Option<String>,
    is_public: bool,
    annotations: &DocumentAnnotations,
) -> AnyhowResult<Document> {
    upload_and_return_document_inner(
        hasura_transaction,
        file_path,
        file_size,
        media_type,
        tenant_id,
        election_event_id,
        name,
        document_id,
        is_public,
        Some(annotations),
    )
    .await
}

async fn upload_and_return_document_inner(
    hasura_transaction: &Transaction<'_>,
    file_path: &str,
    file_size: u64,
    media_type: &str,
    tenant_id: &str,
    election_event_id: Option<String>,
    name: &str,
    document_id: Option<String>,
    is_public: bool,
    annotations: Option<&DocumentAnnotations>,
) -> AnyhowResult<Document> {
    let document = insert_document_with_annotations(
        hasura_transaction,
        tenant_id,
        election_event_id.clone(),
        name,
        media_type,
        file_size.try_into()?,
        is_public,
        document_id,
        annotations,
    )
    .await?;

    info!("Document inserted {document:?}");

    let (document_s3_key, bucket) = match is_public {
        true => {
            let document_s3_key = s3::get_public_document_key(tenant_id, &document.id, name);
            let bucket = s3::get_public_bucket()?;

            (document_s3_key, bucket)
        }
        false => {
            let document_s3_key =
                s3::get_document_key(tenant_id, election_event_id.as_deref(), &document.id, name);
            let bucket = s3::get_private_bucket()?;

            (document_s3_key, bucket)
        }
    };

    s3::upload_file_to_s3(
        /* key */ document_s3_key,
        /* is_public: always false because it's windmill that uploads the file */ false,
        /* s3_bucket */ bucket,
        /* media_type */ media_type.to_string(),
        /* file_path */ file_path.to_string(),
        /* cache_control_policy */ None,
        Some(name.to_string()),
    )
    .await
    .with_context(|| "Failed uploading file to s3")?;

    Ok(document)
}

/// Uploads a document to S3 public bucket and returns the created Document record.
/// The document is associated with the given election event ID and tenant ID.
/// The Document path does not include the document ID and will be used
/// for when the UI does not have access to the document ID.
#[instrument(skip(hasura_transaction), err)]
pub async fn upload_and_return_public_event_document(
    hasura_transaction: &Transaction<'_>,
    file_path: &str,
    file_size: u64,
    media_type: &str,
    tenant_id: &str,
    election_event_id: &str,
    name: &str,
    document_id: Option<String>,
) -> AnyhowResult<Document> {
    let document = insert_document(
        hasura_transaction,
        tenant_id,
        Some(election_event_id.to_string()),
        name,
        media_type,
        file_size.try_into()?,
        true,
        document_id,
    )
    .await?;

    info!("Document inserted {document:?}");
    let document_s3_key =
        s3::get_public_election_event_document_name_key(tenant_id, election_event_id, name);
    let bucket = s3::get_public_bucket()?;

    s3::upload_file_to_s3(
        /* key */ document_s3_key,
        /* is_public: always false because it's windmill that uploads the file */ false,
        /* s3_bucket */ bucket,
        /* media_type */ media_type.to_string(),
        /* file_path */ file_path.to_string(),
        /* cache_control_policy */ None,
        Some(name.to_string()),
    )
    .await
    .with_context(|| "Failed uploading file to s3")?;

    Ok(document)
}

/// Registers an upload and returns the URL to send the file to. The file goes
/// to a pending key of the private bucket, whatever it is for, and
/// `check_uploaded_document` moves it to its final key.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_upload_url(
    hasura_transaction: &Transaction<'_>,
    name: &str,
    media_type: &str,
    size: usize,
    tenant_id: &str,
    is_public: bool,
    is_local: Option<bool>,
    election_event_id: Option<String>,
    purpose: UploadPurpose,
) -> Result<(Document, String)> {
    let document = insert_document_with_annotations(
        &hasura_transaction,
        &tenant_id,
        election_event_id,
        &name,
        &media_type,
        size.try_into()?,
        is_public,
        None,
        Some(&DocumentAnnotations::uploaded(DocumentUpload::pending(
            purpose,
        ))),
    )
    .await
    .map_err(|err| format!("Error inserting document: {:?}", err))?;

    let url = s3::get_upload_url(
        s3::get_pending_upload_key(tenant_id, &document.id),
        /* is_public */ false,
        is_local.unwrap_or(false),
    )
    .await?;

    Ok((document, url))
}

#[instrument(err)]
pub async fn get_document_url(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: Option<&str>,
    document_id: &str,
) -> anyhow::Result<Option<String>> {
    let document = postgres::document::get_document(
        hasura_transaction,
        tenant_id,
        election_event_id.map(|id| id.to_string()),
        document_id,
    )
    .await?;

    let Some(document) = document else {
        info!("document is None");
        return Ok(None);
    };
    ensure_downloadable(&document)?;

    let document_s3_key = if document.is_public.unwrap_or(false) {
        s3::get_public_document_key(
            tenant_id,
            document_id,
            &document.name.clone().unwrap_or_default(),
        )
    } else {
        s3::get_document_key(
            tenant_id,
            election_event_id,
            document_id,
            &document.name.clone().unwrap_or_default(),
        )
    };

    let bucket = if document.is_public.unwrap_or(false) {
        s3::get_public_bucket()?
    } else {
        s3::get_private_bucket()?
    };

    let url = s3::get_document_url(document_s3_key, bucket).await?;

    Ok(Some(url))
}

/// Reads a document of the platform or one uploaded by a user, which is checked
/// first if it was not yet, as by API clients that do not ask for the check.
#[instrument(err)]
pub async fn get_document_as_temp_file(
    tenant_id: &str,
    document: &Document,
) -> anyhow::Result<NamedTempFile> {
    if let Some(upload) = document_upload(document)? {
        if upload.purpose == UploadPurpose::SigningKey {
            return Err(anyhow!("A signing key is not readable as a document"));
        }
        ensure_checked(tenant_id, &document.id, None).await?;
    }

    let s3_bucket = match document.is_public {
        Some(true) => s3::get_public_bucket()?,
        _ => s3::get_private_bucket()?,
    };

    let document_name = document.name.clone().unwrap_or_default();
    let election_event_id = document.election_event_id.clone();

    // Obtain the key for the document in S3
    let document_s3_key = s3::get_document_key(
        tenant_id,
        election_event_id.as_deref(),
        &document.id,
        &document_name,
    );

    let file = s3::get_object_into_temp_file(
        s3_bucket.as_str(),
        document_s3_key.as_str(),
        &document_name,
        ".tmp",
    )
    .await
    .with_context(|| "Failed to get S3 object into temporary file")?;

    // Return the temporary file and the separator as a tuple
    Ok(file)
}

/// Reads a private key uploaded for one signature. Whatever its upload says it
/// is for, it is never sent to the malware scanner.
#[instrument(err, skip(document))]
pub async fn get_signing_key_as_temp_file(
    tenant_id: &str,
    document: &Document,
) -> anyhow::Result<NamedTempFile> {
    let key = match document_upload(document)? {
        Some(upload)
            if upload.status == UploadStatus::Accepted
                && upload.purpose != UploadPurpose::SigningKey =>
        {
            return get_document_as_temp_file(tenant_id, document).await;
        }
        Some(_) => {
            ensure_checked(tenant_id, &document.id, Some(UploadPurpose::SigningKey)).await?;
            s3::get_signing_key_key(
                tenant_id,
                document.election_event_id.as_deref(),
                &document.id,
            )
        }
        None => return get_document_as_temp_file(tenant_id, document).await,
    };
    s3::get_object_into_temp_file(&s3::get_private_bucket()?, &key, "signing-key-", ".tmp").await
}
