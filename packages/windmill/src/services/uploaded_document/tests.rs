// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::services::documents::{
    get_document_as_temp_file, get_document_url, get_signing_key_as_temp_file, get_upload_url,
};
use crate::services::upload_check::signing_key::tests::pem_key;
use serde_json::json;
use uuid::Uuid;

fn document(upload: Option<DocumentUpload>) -> Document {
    serde_json::from_value(json!({
        "id": Uuid::new_v4(),
        "annotations": upload.map(DocumentAnnotations::uploaded),
    }))
    .unwrap()
}

#[test]
fn only_a_checked_upload_can_be_downloaded() {
    let with_status = |status| {
        document(Some(DocumentUpload {
            status,
            ..DocumentUpload::pending(UploadPurpose::Import)
        }))
    };
    assert!(ensure_downloadable(&with_status(UploadStatus::Accepted)).is_ok());
    assert!(ensure_downloadable(&with_status(UploadStatus::Pending)).is_err());
    assert!(ensure_downloadable(&with_status(UploadStatus::Refused)).is_err());
    // Made by the platform, or older than the check.
    assert!(ensure_downloadable(&document(None)).is_ok());

    let key = document(Some(DocumentUpload {
        status: UploadStatus::Accepted,
        ..DocumentUpload::pending(UploadPurpose::SigningKey)
    }));
    assert!(ensure_downloadable(&key).is_err());
}

#[test]
fn an_upload_that_cannot_be_read_is_not_taken_for_a_trusted_document() {
    let mut document = document(None);
    document.annotations = Some(json!({"upload": {"status": "ANYTHING"}}));
    assert!(ensure_downloadable(&document).is_err());
}

#[test]
fn a_public_upload_is_checked_as_public_whatever_it_says_it_is() {
    for stated in [
        UploadPurpose::General,
        UploadPurpose::Import,
        UploadPurpose::SigningKey,
    ] {
        assert_eq!(
            effective_purpose(stated, true),
            UploadPurpose::SupportMaterial
        );
        assert_eq!(effective_purpose(stated, false), stated);
    }
    assert_eq!(
        effective_purpose(UploadPurpose::Image, true),
        UploadPurpose::Image
    );
}

const PATIENCE: Duration = Duration::from_secs(60);

struct Upload {
    document: Document,
    url: String,
}

impl Upload {
    async fn new(tenant: &str, name: &str, is_public: bool, purpose: UploadPurpose) -> Self {
        let mut client = get_hasura_pool().await.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let (document, url) = get_upload_url(
            &transaction,
            name,
            "text/csv",
            1,
            tenant,
            is_public,
            Some(true),
            None,
            purpose,
        )
        .await
        .unwrap();
        transaction.commit().await.unwrap();
        Self { document, url }
    }

    async fn send(&self, content: impl Into<Vec<u8>>) {
        let response = reqwest::Client::new()
            .put(&self.url)
            .body(content.into())
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success(), "{response:?}");
    }

    async fn check(&self) -> UploadCheck {
        check_uploaded_document(self.tenant(), &self.document.id, PATIENCE).await
    }

    fn tenant(&self) -> &str {
        self.document.tenant_id.as_deref().unwrap()
    }

    /// The row as it is now.
    async fn row(&self) -> Document {
        read_document(self.tenant(), &self.document.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn stored(&self, bucket: String, purpose: UploadPurpose) -> Option<Vec<u8>> {
        let key = final_key(self.tenant(), &self.document, purpose);
        match s3::get_object_up_to(&bucket, &key, "test-", ".tmp", 1024)
            .await
            .unwrap()
        {
            ObjectDownload::File(file) => Some(std::fs::read(file.path()).unwrap()),
            ObjectDownload::Missing => None,
            ObjectDownload::TooLarge => panic!("larger than any file of this test"),
        }
    }
}

const VOTERS: &[u8] = b"username,email\nana,ana@example.org\n";
const PROGRAM: &[u8] = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0";

/// Needs a disposable PostgreSQL, whose `sequent_backend` schema it replaces,
/// an S3-compatible store and a clamd at `TEST_CLAMD_ADDRESS`; the first two
/// through the `HASURA_DB__*` and `AWS_*` variables of the services.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs disposable PostgreSQL, S3 and clamd"]
async fn an_upload_is_used_only_once_checked() {
    let scanner = std::env::var("TEST_CLAMD_ADDRESS").unwrap();
    get_hasura_pool()
        .await
        .get()
        .await
        .unwrap()
        .batch_execute(
            "DROP SCHEMA IF EXISTS sequent_backend CASCADE; CREATE SCHEMA sequent_backend;
             CREATE TABLE sequent_backend.document(
                id uuid PRIMARY KEY DEFAULT gen_random_uuid(), tenant_id uuid,
                election_event_id uuid, name text, media_type text, size bigint, is_public bool,
                annotations jsonb, labels jsonb, created_at timestamptz DEFAULT now(),
                last_updated_at timestamptz DEFAULT now());",
        )
        .await
        .unwrap();
    let tenant = Uuid::new_v4().to_string();
    let private = s3::get_private_bucket().unwrap();
    let public = s3::get_public_bucket().unwrap();
    std::env::set_var("CLAMD_ADDRESS", &scanner);

    // Public: out of the public bucket until checked, and the same afterwards
    // whatever is sent to its URL.
    let material = Upload::new(&tenant, "a.csv", true, UploadPurpose::SupportMaterial).await;
    assert_eq!(material.check().await, UploadCheck::NotUploaded);
    material.send(VOTERS).await;
    assert_eq!(
        material
            .stored(public.clone(), UploadPurpose::SupportMaterial)
            .await,
        None
    );
    assert_eq!(
        check_uploaded_document(&Uuid::new_v4().to_string(), &material.document.id, PATIENCE).await,
        UploadCheck::DocumentNotFound,
        "of another tenant"
    );
    assert_eq!(material.check().await, UploadCheck::Accepted);
    material.send(PROGRAM).await;
    assert_eq!(material.check().await, UploadCheck::Accepted);
    assert_eq!(
        material
            .stored(public.clone(), UploadPurpose::SupportMaterial)
            .await
            .as_deref(),
        Some(VOTERS)
    );

    // Read by an import without asking for the check first.
    let voters = Upload::new(&tenant, "voters.csv", false, UploadPurpose::General).await;
    voters.send(VOTERS).await;
    let mut client = get_hasura_pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    assert!(
        get_document_url(&transaction, &tenant, None, &voters.document.id)
            .await
            .is_err()
    );
    drop(transaction);
    drop(client);
    let file = get_document_as_temp_file(&tenant, &voters.document)
        .await
        .unwrap();
    assert_eq!(std::fs::read(file.path()).unwrap(), VOTERS);
    let row = voters.row().await;
    assert_eq!(row.size, Some(VOTERS.len() as i64));
    assert!(ensure_downloadable(&row).is_ok());

    // Refused for good, also for who read the row before.
    let program = Upload::new(&tenant, "voters.csv", false, UploadPurpose::Import).await;
    program.send(PROGRAM).await;
    let refused = UploadCheck::Refused(UploadRefusal::Program);
    assert_eq!(program.check().await, refused);
    program.send(VOTERS).await;
    assert_eq!(program.check().await, refused);
    assert!(get_document_as_temp_file(&tenant, &program.document)
        .await
        .is_err());
    assert!(ensure_downloadable(&program.row().await).is_err());
    assert_eq!(
        program.stored(private.clone(), UploadPurpose::Import).await,
        None
    );

    // Checks in two processes at once agree.
    let shared = Upload::new(&tenant, "voters.csv", false, UploadPurpose::Import).await;
    shared.send(VOTERS).await;
    let check = || run_check(&tenant, &shared.document.id, None);
    let (one, other) = tokio::join!(check(), check());
    assert_eq!(one.unwrap(), UploadCheck::Accepted);
    assert_eq!(other.unwrap(), UploadCheck::Accepted);

    // The scanner is down: kept, and checked once it is back.
    std::env::set_var("CLAMD_ADDRESS", "127.0.0.1:1");
    let virus = Upload::new(&tenant, "virus.txt", false, UploadPurpose::Import).await;
    let test_virus = [
        r"X5O!P%@AP[4\PZX54(P^)7CC)7}$EICAR",
        r"-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*",
    ]
    .concat();
    virus.send(test_virus).await;
    assert_eq!(virus.check().await, UploadCheck::Unavailable);
    assert!(get_document_as_temp_file(&tenant, &virus.document)
        .await
        .is_err());

    // A private key does not go to the scanner, nor comes out as a document.
    let key = Upload::new(&tenant, "key.pem", false, UploadPurpose::General).await;
    let pem = pem_key();
    key.send(pem.clone()).await;
    let file = get_signing_key_as_temp_file(&tenant, &key.document)
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(file.path()).unwrap(), pem);
    let row = key.row().await;
    assert!(get_signing_key_as_temp_file(&tenant, &row).await.is_ok());
    assert!(get_document_as_temp_file(&tenant, &row).await.is_err());
    assert!(ensure_downloadable(&row).is_err());

    std::env::set_var("CLAMD_ADDRESS", &scanner);
    assert_eq!(
        virus.check().await,
        UploadCheck::Refused(UploadRefusal::Malware)
    );
}
