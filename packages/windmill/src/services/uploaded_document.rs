// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The way of an uploaded document from its pending key, the only one its
//! presigned URL can write to, to its final key, where the platform reads it
//! and the public bucket serves it.
//!
//! The bytes stored under the final key are the ones that were checked: they
//! are written from the local copy the check read. Sending another file to the
//! presigned URL afterwards changes nothing.

use crate::postgres::document::{finish_document_upload, get_document};
use crate::services::database::get_hasura_pool;
use crate::services::upload_check::{check_file, CheckError};
use anyhow::{anyhow, Context, Result};
use futures::future::{BoxFuture, FutureExt, Shared};
use once_cell::sync::Lazy;
use sequent_core::services::s3::{self, ObjectDownload};
use sequent_core::types::hasura::core::{
    Document, DocumentAnnotations, DocumentUpload, UploadPurpose, UploadRefusal, UploadStatus,
};
use std::collections::HashMap;
use std::env;
use std::sync::Mutex;
use std::time::Duration;
use tempfile::NamedTempFile;
use tokio::sync::Semaphore;
use tracing::{error, instrument, warn};

/// Each check holds a copy of the file on disk.
const MAX_CONCURRENT_CHECKS: usize = 4;
/// Not `AWS_S3_MAX_UPLOAD_BYTES`, which was never applied and is set lower than
/// real imports in some deployments.
const MAX_BYTES_ENV: &str = "DOCUMENT_UPLOAD_MAX_BYTES";
/// The largest object a presigned upload can create in S3.
const DEFAULT_MAX_UPLOAD_BYTES: u64 = 5 * 1024 * 1024 * 1024;

static CHECK_SLOTS: Semaphore = Semaphore::const_new(MAX_CONCURRENT_CHECKS);

type RunningCheck = Shared<BoxFuture<'static, UploadCheck>>;
static RUNNING_CHECKS: Lazy<Mutex<HashMap<(String, String), RunningCheck>>> =
    Lazy::new(Default::default);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadCheck {
    Accepted,
    Refused(UploadRefusal),
    /// Still running: ask again.
    Checking,
    /// It could not be done, as when the scanner does not answer. The file is
    /// kept, so asking again is enough.
    Unavailable,
    /// Nothing was sent to the presigned URL.
    NotUploaded,
    DocumentNotFound,
}

/// `None` for documents that were not uploaded by a user, and for those that
/// predate the check.
pub fn document_upload(document: &Document) -> Result<Option<DocumentUpload>> {
    Ok(document
        .annotations
        .clone()
        .map(serde_json::from_value::<DocumentAnnotations>)
        .transpose()
        .context("Error reading the annotations of a document")?
        .and_then(|annotations| annotations.upload))
}

pub fn ensure_downloadable(document: &Document) -> Result<()> {
    match document_upload(document)? {
        None => Ok(()),
        Some(upload) if upload.purpose == UploadPurpose::SigningKey => {
            Err(anyhow!("A signing key cannot be downloaded"))
        }
        Some(upload) => match upload.status {
            UploadStatus::Accepted => Ok(()),
            UploadStatus::Pending => Err(anyhow!("The uploaded file was not checked yet")),
            UploadStatus::Refused => Err(anyhow!("The uploaded file was refused")),
        },
    }
}

/// Waits for the check of an uploaded document and fails unless it is accepted.
#[instrument(err)]
pub async fn ensure_checked(
    tenant_id: &str,
    document_id: &str,
    purpose: Option<UploadPurpose>,
) -> Result<()> {
    match run_check(tenant_id, document_id, purpose).await? {
        UploadCheck::Accepted => Ok(()),
        UploadCheck::Refused(refusal) => Err(CheckError::Refused(refusal).into()),
        UploadCheck::NotUploaded => Err(anyhow!("The file was not uploaded")),
        UploadCheck::DocumentNotFound => Err(anyhow!("Document not found")),
        UploadCheck::Checking | UploadCheck::Unavailable => {
            Err(anyhow!("The file could not be checked, try again"))
        }
    }
}

/// Checks an uploaded document, or joins the check already running for it in
/// this process, and waits for it up to `patience`. The check goes on after
/// that, so a large file does not depend on one long request.
#[instrument]
pub async fn check_uploaded_document(
    tenant_id: &str,
    document_id: &str,
    patience: Duration,
) -> UploadCheck {
    let running = join_or_start(tenant_id, document_id);
    tokio::time::timeout(patience, running)
        .await
        .unwrap_or(UploadCheck::Checking)
}

fn join_or_start(tenant_id: &str, document_id: &str) -> RunningCheck {
    let id = (tenant_id.to_string(), document_id.to_string());
    let mut running = RUNNING_CHECKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(check) = running.get(&id) {
        return check.clone();
    }
    let task = tokio::spawn({
        let id = id.clone();
        async move {
            // Dropped when the check ends, however it does.
            let _forget = ForgetOnDrop(id.clone());
            let _slot = CHECK_SLOTS.acquire().await;
            run_check(&id.0, &id.1, None).await.unwrap_or_else(|err| {
                error!("Error checking an uploaded document: {err:#}");
                UploadCheck::Unavailable
            })
        }
    });
    let check = task
        .map(|result| result.unwrap_or(UploadCheck::Unavailable))
        .boxed()
        .shared();
    running.insert(id, check.clone());
    check
}

struct ForgetOnDrop((String, String));

impl Drop for ForgetOnDrop {
    fn drop(&mut self) {
        RUNNING_CHECKS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.0);
    }
}

/// `purpose` replaces the one stated for the upload.
async fn run_check(
    tenant_id: &str,
    document_id: &str,
    purpose: Option<UploadPurpose>,
) -> Result<UploadCheck> {
    let Some(document) = read_document(tenant_id, document_id).await? else {
        return Ok(UploadCheck::DocumentNotFound);
    };
    let Some(upload) = document_upload(&document)? else {
        return Ok(UploadCheck::Accepted);
    };
    if upload.status != UploadStatus::Pending {
        return Ok(outcome(&upload));
    }
    let purpose = effective_purpose(
        purpose.unwrap_or(upload.purpose),
        document.is_public.unwrap_or(false),
    );

    let pending_key = s3::get_pending_upload_key(tenant_id, document_id);
    let download = s3::get_object_up_to(
        &s3::get_private_bucket()?,
        &pending_key,
        "upload-",
        ".tmp",
        max_upload_bytes(),
    )
    .await?;
    let checked = match download {
        ObjectDownload::Missing => {
            // Another check may have finished, and moved it, meanwhile.
            return Ok(match read_document(tenant_id, document_id).await? {
                Some(document) => match document_upload(&document)? {
                    Some(upload) if upload.status != UploadStatus::Pending => outcome(&upload),
                    _ => UploadCheck::NotUploaded,
                },
                None => UploadCheck::DocumentNotFound,
            });
        }
        ObjectDownload::TooLarge => Err(CheckError::Refused(UploadRefusal::TooLarge)),
        ObjectDownload::File(file) => check_file(file.path(), purpose)
            .await
            .map(|mime_type| (file, mime_type)),
    };
    let result = match checked {
        Ok((file, mime_type)) => accept(tenant_id, &document, purpose, &file, mime_type).await?,
        Err(CheckError::Refused(refusal)) => {
            warn!("Uploaded document {document_id} refused: {refusal}");
            refuse(tenant_id, document_id, purpose, refusal).await?
        }
        Err(CheckError::Unavailable(error)) => return Err(error),
    };
    if let Err(error) = s3::delete_object_from_s3(&s3::get_private_bucket()?, &pending_key).await {
        warn!("The pending copy of document {document_id} is left behind: {error:#}");
    }
    Ok(result)
}

/// What is public is served as it is, so its uploader does not get to call it
/// anything else.
fn effective_purpose(stated: UploadPurpose, is_public: bool) -> UploadPurpose {
    match (stated, is_public) {
        (UploadPurpose::Image, true) => UploadPurpose::Image,
        (_, true) => UploadPurpose::SupportMaterial,
        (stated, false) => stated,
    }
}

fn outcome(upload: &DocumentUpload) -> UploadCheck {
    match upload.status {
        UploadStatus::Accepted => UploadCheck::Accepted,
        UploadStatus::Refused => {
            UploadCheck::Refused(upload.refusal.unwrap_or(UploadRefusal::WrongType))
        }
        UploadStatus::Pending => UploadCheck::Checking,
    }
}

pub fn max_upload_bytes() -> u64 {
    env::var(MAX_BYTES_ENV)
        .ok()
        .and_then(|bytes| bytes.trim().parse().ok())
        .unwrap_or(DEFAULT_MAX_UPLOAD_BYTES)
}

async fn read_document(tenant_id: &str, document_id: &str) -> Result<Option<Document>> {
    let mut client = get_hasura_pool().await.get().await?;
    let transaction = client.transaction().await?;
    get_document(&transaction, tenant_id, None, document_id).await
}

async fn accept(
    tenant_id: &str,
    document: &Document,
    purpose: UploadPurpose,
    file: &NamedTempFile,
    mime_type: &str,
) -> Result<UploadCheck> {
    let upload = DocumentUpload {
        status: UploadStatus::Accepted,
        purpose,
        refusal: None,
    };
    let size = file.as_file().metadata()?.len();

    let mut client = get_hasura_pool().await.get().await?;
    let transaction = client.transaction().await?;
    let recorded = finish_document_upload(
        &transaction,
        tenant_id,
        &document.id,
        &upload,
        Some(size.try_into()?),
    )
    .await?;
    if !recorded {
        drop(transaction);
        drop(client);
        return finished_by_another(tenant_id, &document.id).await;
    }

    // Written with the row locked and before the commit: the document is never
    // accepted without its file, nor its file replaced once accepted.
    let is_public = document.is_public.unwrap_or(false);
    let bucket = if is_public {
        s3::get_public_bucket()?
    } else {
        s3::get_private_bucket()?
    };
    // A browser acts on the type a public file is served with, so it is the one
    // found, not the one claimed.
    let media_type = match &document.media_type {
        Some(claimed) if !is_public && !claimed.is_empty() => claimed.clone(),
        _ => mime_type.to_string(),
    };
    s3::upload_file_to_s3(
        final_key(tenant_id, document, purpose),
        /* is_public: always false because the server uploads the file */ false,
        bucket,
        media_type,
        file.path().to_string_lossy().to_string(),
        /* cache_control_policy */ None,
        /* download_filename */ None,
    )
    .await
    .context("Error storing a checked document")?;
    transaction.commit().await?;
    Ok(UploadCheck::Accepted)
}

fn final_key(tenant_id: &str, document: &Document, purpose: UploadPurpose) -> String {
    let event_id = document.election_event_id.as_deref();
    let name = document.name.as_deref().unwrap_or_default();
    if purpose == UploadPurpose::SigningKey {
        s3::get_signing_key_key(tenant_id, event_id, &document.id)
    } else if document.is_public.unwrap_or(false) {
        s3::get_public_document_key(tenant_id, &document.id, name)
    } else {
        s3::get_document_key(tenant_id, event_id, &document.id, name)
    }
}

async fn refuse(
    tenant_id: &str,
    document_id: &str,
    purpose: UploadPurpose,
    refusal: UploadRefusal,
) -> Result<UploadCheck> {
    let upload = DocumentUpload {
        status: UploadStatus::Refused,
        purpose,
        refusal: Some(refusal),
    };
    let mut client = get_hasura_pool().await.get().await?;
    let transaction = client.transaction().await?;
    let recorded =
        finish_document_upload(&transaction, tenant_id, document_id, &upload, None).await?;
    if !recorded {
        drop(transaction);
        drop(client);
        return finished_by_another(tenant_id, document_id).await;
    }
    transaction.commit().await?;
    Ok(UploadCheck::Refused(refusal))
}

async fn finished_by_another(tenant_id: &str, document_id: &str) -> Result<UploadCheck> {
    let Some(document) = read_document(tenant_id, document_id).await? else {
        return Ok(UploadCheck::DocumentNotFound);
    };
    Ok(document_upload(&document)?
        .as_ref()
        .map_or(UploadCheck::Accepted, outcome))
}

#[cfg(test)]
mod tests;
