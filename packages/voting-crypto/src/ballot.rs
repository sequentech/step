// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The ciphertext format shared by the voter, ballot box and tally.

use anyhow::{ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cryptography::context::{Context, RistrettoCtx};
use cryptography::cryptosystem::{elgamal, naoryung};
use cryptography::groups::ristretto255::RistrettoScalar;
use cryptography::groups::Ristretto255Group;
use cryptography::traits::groups::GroupElement;
use cryptography::utils::serialization::{Deserializable, Serializable};
use cryptography::Canonical;
use sha2::{Digest, Sha512};
use wbraid::trustee::ballot_encryption_context;

/// Domain of the ElGamal randomness a ballot's audit seed derives.
pub const RANDOMNESS_SEED_LABEL: &[u8] = b"step/ballot-randomness/v1";
/// An audit seed has 32 bytes.
pub const SEED_BYTES: usize = 32;

/// A single ciphertext carries the platform's 30-byte ballot codec payload.
pub const CIPHERTEXT_WIDTH: usize = 1;

/// One contest or a whole ballot, in canonical wbraid encoding.
#[derive(Clone, Debug, PartialEq, Canonical)]
pub struct BallotCiphertext<C: Context = RistrettoCtx> {
    /// The contests this ciphertext answers, in ballot style order.
    pub contest_ids: Vec<String>,
    /// The proof of well-formedness is part of the Naor–Yung ciphertext.
    pub ciphertext: naoryung::Ciphertext<C, CIPHERTEXT_WIDTH>,
}

impl<C: Context> BallotCiphertext<C> {
    /// Construct a stored ballot entry from an encrypted payload.
    pub fn new(contest_ids: Vec<String>, ciphertext: naoryung::Ciphertext<C, 1>) -> Self {
        Self {
            contest_ids,
            ciphertext,
        }
    }

    /// Padded standard base64 of the canonical contest IDs and ciphertext.
    pub fn encode(&self) -> String {
        STANDARD.encode(self.ser())
    }

    /// Read exactly one canonical entry.
    pub fn parse(encoded: &str) -> Result<Self> {
        let bytes = STANDARD
            .decode(encoded)
            .context("ballot ciphertext is not base64")?;
        Self::deser(&bytes).context("ballot ciphertext cannot be deserialized")
    }

    /// Consume the entry for publication in a wbraid Ballots message.
    pub fn into_ciphertext(self) -> naoryung::Ciphertext<C, 1> {
        self.ciphertext
    }

    /// Check the proof under the same context the trustees use before mixing.
    pub fn verify(&self, configuration_id: u128, joint_key: &C::Element) -> Result<()> {
        let label = ballot_encryption_context::<C>(configuration_id, joint_key);
        let public_key =
            naoryung::PublicKey::augment(&elgamal::PublicKey::<C>::new(joint_key.clone()), &label)?;
        public_key.strip(self.ciphertext.clone(), &label)?;
        Ok(())
    }
}

/// Encrypt a codec payload, keeping randomness for the voter's audit opening.
pub fn encrypt_payload(
    configuration_id: u128,
    joint_key: &<RistrettoCtx as Context>::Element,
    payload: &[u8; 30],
) -> Result<(
    naoryung::Ciphertext<RistrettoCtx, 1>,
    <RistrettoCtx as Context>::Scalar,
)> {
    let randomness = RistrettoCtx::random_scalar();
    let ciphertext =
        encrypt_payload_with_randomness(configuration_id, joint_key, payload, &randomness)?;
    Ok((ciphertext, randomness))
}

/// Reconstruct an encrypted ballot from the audit opening.
pub fn encrypt_payload_with_randomness(
    configuration_id: u128,
    joint_key: &<RistrettoCtx as Context>::Element,
    payload: &[u8; 30],
    randomness: &<RistrettoCtx as Context>::Scalar,
) -> Result<naoryung::Ciphertext<RistrettoCtx, 1>> {
    let label = ballot_encryption_context::<RistrettoCtx>(configuration_id, joint_key);
    let public_key = naoryung::PublicKey::augment(
        &elgamal::PublicKey::<RistrettoCtx>::new(joint_key.clone()),
        &label,
    )?;
    let encoded = Ristretto255Group::encode_30_bytes(payload)?;
    Ok(public_key.encrypt_with_r(&[encoded], &[randomness.clone()], &label)?)
}

/// Check that an audit opening reconstructs the ciphertext's encrypted values.
/// The randomized proof is verified independently, rather than compared bytewise.
pub fn verify_opening(
    entry: &BallotCiphertext,
    configuration_id: u128,
    joint_key: &<RistrettoCtx as Context>::Element,
    payload: &[u8; 30],
    randomness: &<RistrettoCtx as Context>::Scalar,
) -> Result<()> {
    entry.verify(configuration_id, joint_key)?;
    let reconstructed =
        encrypt_payload_with_randomness(configuration_id, joint_key, payload, randomness)?;
    ensure!(
        entry.ciphertext.u_b == reconstructed.u_b
            && entry.ciphertext.v_b == reconstructed.v_b
            && entry.ciphertext.u_a == reconstructed.u_a,
        "audit opening does not match the encrypted ballot"
    );
    Ok(())
}

/// The ElGamal randomness of the ciphertext at `index` of a ballot drawn from
/// its audit seed: `Scalar::from_bytes_mod_order_wide(SHA-512(
/// "step/ballot-randomness/v1" || seed || u32be(index)))`. One seed opens the
/// whole ballot, so the audit QR stays small whatever the ballot's size. The
/// proofs' randomness stays fresh.
pub fn randomness_from_seed(
    seed: &[u8; SEED_BYTES],
    index: u32,
) -> <RistrettoCtx as Context>::Scalar {
    let mut hasher = Sha512::new();
    hasher.update(RANDOMNESS_SEED_LABEL);
    hasher.update(seed);
    hasher.update(index.to_be_bytes());
    let wide: [u8; 64] = hasher.finalize().into();
    RistrettoScalar(curve25519_dalek::scalar::Scalar::from_bytes_mod_order_wide(
        &wide,
    ))
}

/// Encrypt a codec payload with the randomness the audit seed derives for the
/// ciphertext at `index`.
pub fn encrypt_payload_with_seed(
    configuration_id: u128,
    joint_key: &<RistrettoCtx as Context>::Element,
    payload: &[u8; 30],
    seed: &[u8; SEED_BYTES],
    index: u32,
) -> Result<(
    naoryung::Ciphertext<RistrettoCtx, 1>,
    <RistrettoCtx as Context>::Scalar,
)> {
    let randomness = randomness_from_seed(seed, index);
    let ciphertext =
        encrypt_payload_with_randomness(configuration_id, joint_key, payload, &randomness)?;
    Ok((ciphertext, randomness))
}

/// Opens a ciphertext with its randomness, with no secret key: checks
/// `u_b == r·G`, recovers `m = v_b − r·pk`, decodes the 30-byte embedding and
/// checks that encrypting it again with `r` gives the same ciphertext (and that
/// the proof verifies). Returns the payload.
pub fn open_with_randomness(
    entry: &BallotCiphertext,
    configuration_id: u128,
    joint_key: &<RistrettoCtx as Context>::Element,
    randomness: &<RistrettoCtx as Context>::Scalar,
) -> Result<[u8; 30]> {
    ensure!(
        entry.ciphertext.u_b[0] == RistrettoCtx::generator().exp(randomness),
        "the randomness does not open this ciphertext"
    );
    let mask = joint_key.exp(randomness);
    let message = entry.ciphertext.v_b[0].mul(&mask.inv());
    let payload = Ristretto255Group::decode_30_bytes(&message)?;
    verify_opening(entry, configuration_id, joint_key, &payload, randomness)?;
    Ok(payload)
}

#[cfg(test)]
mod seed_tests {
    use super::*;

    // spike/vectors-qr.json
    const SEED: &str = "12051bccf79222601e3c9a3998ab5339a4651237d66079461351a1c05310aeb5";

    #[test]
    fn the_seed_vectors_reproduce() {
        let seed: [u8; 32] = hex::decode(SEED).unwrap().try_into().unwrap();
        assert_eq!(
            hex::encode(randomness_from_seed(&seed, 0).0.to_bytes()),
            "784e1e154aca599a050df6bdc8723cdec34c4fdebcce554a85e0edf8819f330b"
        );
        assert_eq!(
            hex::encode(randomness_from_seed(&seed, 1).0.to_bytes()),
            "813fee635e1319f48c66ef08ef3912f2bc43106aed0947ae1e234592a8d77406"
        );
    }

    #[test]
    fn a_seeded_ciphertext_opens_with_its_randomness_only() {
        let seed = [7u8; 32];
        let joint_key = RistrettoCtx::random_element();
        let payload = [42u8; 30];
        let (ciphertext, randomness) =
            encrypt_payload_with_seed(9, &joint_key, &payload, &seed, 3).unwrap();
        let entry = BallotCiphertext::new(vec!["contest".into()], ciphertext);
        assert_eq!(
            open_with_randomness(&entry, 9, &joint_key, &randomness).unwrap(),
            payload
        );
        assert!(open_with_randomness(&entry, 9, &joint_key, &randomness_from_seed(&seed, 2))
            .is_err());
        // Same seed, same index: the same ciphertext values (fresh proof).
        let (again, _) = encrypt_payload_with_seed(9, &joint_key, &payload, &seed, 3).unwrap();
        assert_eq!(again.u_b, entry.ciphertext.u_b);
        assert_eq!(again.v_b, entry.ciphertext.v_b);
    }
}
