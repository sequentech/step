// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! ML-DSA-44 (FIPS 204, pure) for Vitrine format v2, through RustCrypto's
//! `ml-dsa` crate (Apache-2.0 OR MIT): Step implements no ML-DSA itself.
//!
//! Two uses share one algorithm and differ in the FIPS 204 context string:
//! C2SP `0x06` checkpoint cosignatures (empty context) and Vitrine's note
//! type T (context `vitrine/note/v1`). Keys are 32-byte seeds.
//!
//! Signing is hedged (randomized, with the operating system's random source)
//! in the `native` build. Deterministic signing exists for tests and for
//! comparing with Vitrine's vectors; nothing may assume that signing the same
//! text twice gives the same bytes. Neither the crate nor this wrapper is
//! independently audited, and neither claims constant-time execution.

use anyhow::{anyhow, ensure, Result};
use ml_dsa::{EncodedVerifyingKey, ExpandedSigningKey, MlDsa44, Signature, VerifyingKey};

/// An ML-DSA-44 public key's length.
pub const PK_LEN: usize = 1312;
/// An ML-DSA-44 signature's length.
pub const SIG_LEN: usize = 2420;
/// A signing key's seed length.
pub const SEED_LEN: usize = 32;
/// The context of `0x06` cosignatures: empty (C2SP names none).
pub const COSIG_CTX: &[u8] = b"";
/// The context of the note type T.
pub const NOTE_CTX: &[u8] = b"vitrine/note/v1";

/// Verifies a pure ML-DSA-44 signature over `msg` with context `ctx`. The
/// signature is decoded strictly (FIPS 204 `sigDecode`).
pub fn verify(pk: &[u8], msg: &[u8], ctx: &[u8], sig: &[u8]) -> Result<()> {
    ensure!(pk.len() == PK_LEN, "an ML-DSA-44 public key has {PK_LEN} bytes");
    ensure!(sig.len() == SIG_LEN, "an ML-DSA-44 signature has {SIG_LEN} bytes");
    let sig = Signature::<MlDsa44>::try_from(sig)
        .map_err(|_| anyhow!("the ML-DSA-44 signature isn't a valid encoding"))?;
    let enc = EncodedVerifyingKey::<MlDsa44>::try_from(pk)
        .map_err(|_| anyhow!("bad ML-DSA-44 public key"))?;
    let key = VerifyingKey::<MlDsa44>::decode(&enc);
    ensure!(
        key.verify_with_context(msg, ctx, &sig),
        "the ML-DSA-44 signature doesn't verify"
    );
    Ok(())
}

/// An ML-DSA-44 signing key: its seed and its expanded form.
#[derive(Clone)]
pub struct SecretKey {
    key: Box<ExpandedSigningKey<MlDsa44>>,
    pk: Box<[u8; PK_LEN]>,
}

impl std::fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("mldsa::SecretKey(..)")
    }
}

impl SecretKey {
    /// FIPS 204 `ML-DSA.KeyGen_internal(seed)`.
    pub fn from_seed(seed: &[u8; SEED_LEN]) -> Self {
        let key = ExpandedSigningKey::<MlDsa44>::from_seed(&ml_dsa::Seed::from(*seed));
        let mut pk = Box::new([0u8; PK_LEN]);
        pk.copy_from_slice(key.verifying_key().encode().as_slice());
        SecretKey {
            key: Box::new(key),
            pk,
        }
    }

    pub fn public_key(&self) -> &[u8; PK_LEN] {
        &self.pk
    }

    /// Signs hedged in the `native` build, deterministically otherwise (no
    /// random source in the browser build, which never signs for a service).
    pub fn sign(&self, msg: &[u8], ctx: &[u8]) -> Result<Vec<u8>> {
        #[cfg(feature = "native")]
        {
            let mut rng = ml_dsa::common::getrandom::SysRng;
            let sig = self
                .key
                .sign_randomized(msg, ctx, &mut rng)
                .map_err(|_| anyhow!("ML-DSA-44 signing failed"))?;
            Ok(sig.encode().to_vec())
        }
        #[cfg(not(feature = "native"))]
        {
            self.sign_deterministic(msg, ctx)
        }
    }

    /// Deterministic signing (FIPS 204 with `rnd` = 0^32): tests and vectors.
    pub fn sign_deterministic(&self, msg: &[u8], ctx: &[u8]) -> Result<Vec<u8>> {
        let sig = self
            .key
            .sign_deterministic(msg, ctx)
            .map_err(|_| anyhow!("ML-DSA-44 signing failed"))?;
        Ok(sig.encode().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contexts_separate_the_two_uses() {
        let key = SecretKey::from_seed(&[7; 32]);
        let sig = key.sign(b"text\n", NOTE_CTX).unwrap();
        assert_eq!(sig.len(), SIG_LEN);
        verify(key.public_key(), b"text\n", NOTE_CTX, &sig).unwrap();
        assert!(verify(key.public_key(), b"text\n", COSIG_CTX, &sig).is_err());
        assert!(verify(key.public_key(), b"text!", NOTE_CTX, &sig).is_err());
        assert!(verify(key.public_key(), b"text\n", NOTE_CTX, &sig[1..]).is_err());
        let det = key.sign_deterministic(b"text\n", NOTE_CTX).unwrap();
        assert_eq!(det, key.sign_deterministic(b"text\n", NOTE_CTX).unwrap());
        verify(key.public_key(), b"text\n", NOTE_CTX, &det).unwrap();
    }
}
