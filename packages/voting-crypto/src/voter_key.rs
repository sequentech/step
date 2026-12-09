// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The keys voters sign their ballots with. The voting portal signs either
//! with an Ed25519 key of its own or with an ECDSA P-256 key the browser
//! keeps and never hands out (WebCrypto, SHA-256). Both sign 64-byte
//! signatures: Ed25519's, or P-256's `r || s`.

use crate::signing::{Signature, VerificationKey};
use anyhow::{bail, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use p256::ecdsa::signature::Verifier as _;

/// The length of an uncompressed SEC1 P-256 point, as WebCrypto exports it.
pub const P256_POINT_BYTES: usize = 65;
/// A P-256 SubjectPublicKeyInfo's DER before its uncompressed point.
const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];
const ED25519_KEY_BYTES: usize = 32;
const SIGNATURE_BYTES: usize = 64;

/// What a voter's key signs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoterKeyAlgorithm {
    Ed25519,
    EcdsaP256,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum VoterKey {
    Ed25519(VerificationKey),
    EcdsaP256([u8; P256_POINT_BYTES]),
}

/// A voter's public key, as a ballot carries it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VoterVerificationKey(VoterKey);

/// A voter's 64-byte signature, of either algorithm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoterSignature([u8; SIGNATURE_BYTES]);

fn decode(encoded: &str) -> Result<Vec<u8>> {
    STANDARD.decode(encoded).context("invalid base64")
}

fn p256_key(point: &[u8]) -> Result<VoterKey> {
    let point: [u8; P256_POINT_BYTES] = point
        .try_into()
        .map_err(|_| anyhow::anyhow!("a P-256 key is a 65-byte uncompressed point"))?;
    if point[0] != 0x04 {
        bail!("a P-256 key is a 65-byte uncompressed point");
    }
    p256::ecdsa::VerifyingKey::from_sec1_bytes(&point)
        .map_err(|_| anyhow::anyhow!("the P-256 key is not a point on the curve"))?;
    Ok(VoterKey::EcdsaP256(point))
}

impl VoterVerificationKey {
    /// Reads a key as ballots carry it, in base64: an Ed25519 key, raw or as
    /// a SubjectPublicKeyInfo, or a P-256 key, as its uncompressed point or
    /// a SubjectPublicKeyInfo.
    pub fn from_b64_string(encoded: &str) -> Result<Self> {
        let bytes = decode(encoded)?;
        let key = match bytes.len() {
            ED25519_KEY_BYTES => VoterKey::Ed25519(VerificationKey::from_b64_string(encoded)?),
            P256_POINT_BYTES => p256_key(&bytes)?,
            _ => match bytes.strip_prefix(&P256_SPKI_PREFIX) {
                Some(point) => p256_key(point)?,
                None => VoterKey::Ed25519(VerificationKey::from_standard_encoding(&bytes)?),
            },
        };
        Ok(Self(key))
    }

    pub fn algorithm(&self) -> VoterKeyAlgorithm {
        match self.0 {
            VoterKey::Ed25519(_) => VoterKeyAlgorithm::Ed25519,
            VoterKey::EcdsaP256(_) => VoterKeyAlgorithm::EcdsaP256,
        }
    }

    /// The key's standard SubjectPublicKeyInfo.
    pub fn to_der(&self) -> Result<Vec<u8>> {
        match &self.0 {
            VoterKey::Ed25519(key) => key.to_der(),
            VoterKey::EcdsaP256(point) => Ok([P256_SPKI_PREFIX.as_slice(), point].concat()),
        }
    }

    /// Checks the key's signature, in base64, over `message`.
    pub fn verify_b64(&self, signature: &str, message: &[u8]) -> Result<()> {
        match &self.0 {
            VoterKey::Ed25519(key) => key.verify(&Signature::from_b64_string(signature)?, message),
            VoterKey::EcdsaP256(point) => {
                let signature = VoterSignature::from_b64_string(signature)?;
                let signature = p256::ecdsa::Signature::from_slice(&signature.0)
                    .map_err(|_| anyhow::anyhow!("malformed P-256 signature"))?;
                p256::ecdsa::VerifyingKey::from_sec1_bytes(point)
                    .map_err(|_| anyhow::anyhow!("the P-256 key is not a point on the curve"))?
                    .verify(message, &signature)
                    .map_err(|_| anyhow::anyhow!("the P-256 signature does not verify"))
            }
        }
    }
}

impl VoterSignature {
    /// Reads exactly 64 bytes of base64.
    pub fn from_b64_string(encoded: &str) -> Result<Self> {
        let bytes: [u8; SIGNATURE_BYTES] = decode(encoded)?
            .try_into()
            .map_err(|bytes: Vec<u8>| anyhow::anyhow!("expected 64 bytes, got {}", bytes.len()))?;
        Ok(Self(bytes))
    }

    pub fn to_bytes(&self) -> [u8; SIGNATURE_BYTES] {
        self.0
    }

    pub fn to_b64_string(&self) -> String {
        STANDARD.encode(self.0)
    }
}
