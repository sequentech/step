// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! PAdES signatures by P-256 keys that a signing service holds for their
//! holders. The server builds the CMS signed attributes of a prepared
//! revision, the service signs them, and the server checks the signature
//! and the whole CMS before writing it into the revision.

use super::operational_cms::{OperationalCms, OperationalCmsError};
use super::pades::{self, CmsTrust, PadesError, PreparedRevision};
use async_trait::async_trait;
use der::{Decode, Encode};
use openssl::x509::X509;
use sha2::{Digest, Sha256};
use x509_cert::Certificate;

/// The length of an uncompressed SEC1 P-256 point.
pub const P256_POINT_BYTES: usize = 65;

/// A P-256 key held by a signing service.
#[async_trait]
pub trait ServerKey: Send + Sync {
    /// The key's uncompressed SEC1 point.
    fn public_point(&self) -> [u8; P256_POINT_BYTES];

    /// ECDSA with SHA-256 over `message`, as a DER `ECDSA-Sig-Value`.
    async fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>>;
}

#[derive(Debug, thiserror::Error)]
pub enum ServerSigningError {
    #[error("the certificate chain is empty or unreadable")]
    InvalidChain,
    #[error("the signing certificate is not the key's")]
    KeyMismatch,
    #[error("the CMS could not be built: {0}")]
    Cms(#[from] OperationalCmsError),
    #[error("the key did not sign: {0}")]
    Key(anyhow::Error),
    #[error(transparent)]
    Pades(#[from] PadesError),
}

/// Signs `prepared`, a revision built on `latest`, with `key`. `chain_der`
/// is the key's certificate followed by its issuers, all of which go into
/// the CMS. The signed revision is returned only after [`pades::finalize`]
/// verified it under `trust`.
pub async fn sign_revision(
    prepared: &PreparedRevision,
    latest: &[u8],
    key: &dyn ServerKey,
    chain_der: &[Vec<u8>],
    trust: &CmsTrust<'_>,
) -> Result<Vec<u8>, ServerSigningError> {
    pades::ensure_extends(prepared, latest)?;
    let leaf_der = chain_der.first().ok_or(ServerSigningError::InvalidChain)?;
    let leaf = Certificate::from_der(leaf_der).map_err(|_| ServerSigningError::InvalidChain)?;
    let spki = &leaf.tbs_certificate.subject_public_key_info;
    if spki.subject_public_key.as_bytes() != Some(key.public_point().as_slice()) {
        return Err(ServerSigningError::KeyMismatch);
    }
    let spki_der = spki
        .to_der()
        .map_err(|_| ServerSigningError::InvalidChain)?;
    let cms = OperationalCms::prepare(
        chain_der,
        Sha256::digest(leaf_der).into(),
        Sha256::digest(spki_der).into(),
        prepared.digest_sha256(),
    )?;
    let signature = key
        .sign(cms.exact_message())
        .await
        .map_err(ServerSigningError::Key)?;
    let cms_der = cms.finish(&signature)?;
    let signer = X509::from_der(leaf_der).map_err(PadesError::from)?;
    Ok(pades::finalize(prepared, latest, &cms_der, &signer, trust)?)
}
