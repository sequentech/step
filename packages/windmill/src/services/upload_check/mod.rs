// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a file uploaded by a user passes before the platform uses it: its
//! size, its type as its content shows it, and, where the deployment runs
//! ClamAV, the malware scan.

pub mod clamd;
pub mod content_type;
pub mod signing_key;

use clamd::{Clamd, Verdict};
use sequent_core::types::hasura::core::{UploadPurpose, UploadRefusal};
use std::fmt;
use std::path::Path;
use tracing::{instrument, warn};

#[derive(Debug)]
pub enum CheckError {
    Refused(UploadRefusal),
    /// The file could not be checked. Trying again later can work.
    Unavailable(anyhow::Error),
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => write!(f, "The file was refused: {refusal}"),
            Self::Unavailable(error) => {
                write!(f, "The file could not be checked, try again: {error:#}")
            }
        }
    }
}

impl std::error::Error for CheckError {}

/// Checks a file's type and scans it, and returns its MIME type. Neither the
/// contents nor the name of the file are logged.
#[instrument(skip(path), err)]
pub async fn check_file(path: &Path, purpose: UploadPurpose) -> Result<&'static str, CheckError> {
    let clamd = Clamd::from_env().map_err(CheckError::Unavailable)?;
    check_file_with(clamd.as_ref(), path, purpose).await
}

async fn check_file_with(
    clamd: Option<&Clamd>,
    path: &Path,
    purpose: UploadPurpose,
) -> Result<&'static str, CheckError> {
    let mime_type = check_type(path, purpose).await?;
    // Its strict type check is all a private key gets: it must not leave the
    // process.
    if purpose == UploadPurpose::SigningKey {
        return Ok(mime_type);
    }
    let Some(clamd) = clamd else {
        return Ok(mime_type);
    };
    match clamd.scan(path).await.map_err(CheckError::Unavailable)? {
        Verdict::Clean => Ok(mime_type),
        Verdict::Found(signature) => {
            warn!("clamd found {signature} in an uploaded file");
            Err(CheckError::Refused(UploadRefusal::Malware))
        }
        Verdict::TooLarge => {
            warn!("An uploaded file is over the size limits of clamd");
            Err(CheckError::Refused(UploadRefusal::TooLargeToScan))
        }
    }
}

/// Only what `check_file` does before the scan, for the files taken out of an
/// archive that was scanned whole.
#[instrument(skip(path), err)]
pub async fn check_type(path: &Path, purpose: UploadPurpose) -> Result<&'static str, CheckError> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || match purpose {
        UploadPurpose::SigningKey => signing_key::check(&path),
        _ => content_type::check(&path, purpose),
    })
    .await
    .map_err(|error| CheckError::Unavailable(error.into()))?
}

/// The media type a checked file is stored with. A browser acts on the one a
/// public file is served with, so that is the type found and not the claimed.
pub fn stored_media_type<'a>(is_public: bool, claimed: Option<&'a str>, found: &'a str) -> &'a str {
    match claimed {
        Some(claimed) if !is_public && !claimed.is_empty() => claimed,
        _ => found,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::upload_check::clamd::tests::fake_clamd;
    use std::io::Write;
    use std::time::Duration;
    use tempfile::NamedTempFile;

    fn file(content: &[u8]) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(content).unwrap();
        file
    }

    async fn check_answered(reply: &'static [u8]) -> Result<&'static str, CheckError> {
        let (clamd, _received) = fake_clamd(reply, usize::MAX).await;
        let voters = file(b"username,email\nana,ana@example.org\n");
        check_file_with(Some(&clamd), voters.path(), UploadPurpose::Import).await
    }

    #[tokio::test]
    async fn only_what_the_scanner_calls_clean_passes() {
        assert!(check_answered(b"stream: OK\0").await.is_ok());
        for (reply, expected) in [
            (
                &b"stream: Win.Test.EICAR_HDB-1 FOUND\0"[..],
                UploadRefusal::Malware,
            ),
            (
                b"stream: Heuristics.Limits.Exceeded.MaxFileSize FOUND\0",
                UploadRefusal::TooLargeToScan,
            ),
            (
                b"INSTREAM size limit exceeded. ERROR\0",
                UploadRefusal::TooLargeToScan,
            ),
        ] {
            let error = check_answered(reply).await.unwrap_err();
            assert!(matches!(error, CheckError::Refused(refusal) if refusal == expected));
        }
        for reply in [
            &b"stream: Can't allocate memory ERROR\0"[..],
            b"HTTP/1.1 400 Bad Request\r\n\r\n\0",
            b"stream: OK",
            b"",
        ] {
            let error = check_answered(reply).await.unwrap_err();
            assert!(matches!(error, CheckError::Unavailable(_)));
        }
    }

    #[tokio::test]
    async fn without_a_scanner_the_type_is_still_checked() {
        let voters = file(b"username,email\nana,ana@example.org\n");
        assert!(check_file_with(None, voters.path(), UploadPurpose::Import)
            .await
            .is_ok());
        let program = file(b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0");
        assert!(matches!(
            check_file_with(None, program.path(), UploadPurpose::Import).await,
            Err(CheckError::Refused(UploadRefusal::Program))
        ));
    }

    #[tokio::test]
    async fn a_public_page_taken_for_text_is_not_served_as_a_page() {
        // Too little for the model to be sure of, and yet a page to a browser.
        let page = file(b"hello <b>there</b> <img src=x onerror=alert(1)>");
        let found = check_type(page.path(), UploadPurpose::SupportMaterial)
            .await
            .unwrap();
        assert_eq!(
            stored_media_type(true, Some("text/html"), found),
            "text/plain"
        );
        assert_eq!(
            stored_media_type(false, Some("text/csv"), found),
            "text/csv"
        );
        assert_eq!(stored_media_type(false, Some(""), found), found);
    }

    #[tokio::test]
    async fn a_private_key_is_never_sent_to_the_scanner() {
        // Reaching this address would fail, and so refuse the key.
        let clamd = Clamd {
            address: "127.0.0.1:1".to_string(),
            timeout: Duration::from_millis(100),
        };
        let key = file(signing_key::tests::pem_key().as_bytes());
        assert!(
            check_file_with(Some(&clamd), key.path(), UploadPurpose::SigningKey)
                .await
                .is_ok()
        );
        assert!(matches!(
            check_file_with(Some(&clamd), key.path(), UploadPurpose::General).await,
            Err(CheckError::Unavailable(_))
        ));
    }
}
