// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Tracking ID v3: the ballot box's VRF over the device's commitment.
//!
//! Written from Vitrine's v43 contract (PLAN section 3), not from Vitrine's
//! code. The device commits to its ballot's public part and to a log head it
//! verified (head0) before it can know its code:
//!
//! ```text
//! c  = SHA-256("vitrine/ballot-commit/v3" || opaque8(event_id) || opaque8(election_id)
//!              || u8(suite) || opaque8(digest) || opaque16(voter key DER)
//!              || u64(head_size) || head_root)
//! r  = SHA-256("vitrine/vrf-output/v1" || proof),   proof = BLS12-381 min-pk signature of c
//! ID = SHA-256("vitrine/ballot-id/v3" || c || r)
//! ```
//!
//! The VRF is a BLS12-381 unique signature: public key in G1 (48 bytes
//! compressed), proof in G2 (96 bytes compressed), hash to curve with the
//! Vitrine DST. Nothing here depends on a ballot's plaintext or randomness.

use bls12_381::hash_to_curve::{ExpandMsgXmd, HashToCurve};
use bls12_381::{pairing, G1Affine, G1Projective, G2Affine, G2Projective, Scalar};
use sha2_09::{Digest, Sha256};

/// The hash-to-curve domain separation tag of the ballot box's VRF.
pub const VRF_DST: &[u8] = b"VITRINE-V01-CS01-with-BLS12381G2_XMD:SHA-256_SSWU_RO_";
/// The policy's name for the scheme: `vrf <log> bls12-381 <base64 key>`.
pub const VRF_SCHEME: &str = "bls12-381";
/// Suite 1: the digest is the 32 bytes of today's `hash_ballot`.
pub const SUITE_1: u8 = 1;

const COMMIT_LABEL: &[u8] = b"vitrine/ballot-commit/v3";
const OUTPUT_LABEL: &[u8] = b"vitrine/vrf-output/v1";
const ID_LABEL: &[u8] = b"vitrine/ballot-id/v3";

pub const SECRET_KEY_BYTES: usize = 32;
pub const PUBLIC_KEY_BYTES: usize = 48;
pub const PROOF_BYTES: usize = 96;
pub const HASH_BYTES: usize = 32;
/// A short ID has 12 characters once a log holds this many entries.
pub const LONG_SHORT_ID_FROM: u64 = 1 << 20;

pub type VrfHash = [u8; HASH_BYTES];

quick_error! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum VrfError {
        Malformed(message: String) {
            display("Malformed VRF input: {}", message)
        }
    }
}

fn malformed(message: &str) -> VrfError {
    VrfError::Malformed(message.to_string())
}

/// What the device commits to.
#[derive(Debug, Clone, Copy)]
pub struct CommitInput<'a> {
    /// As field 0 of the entry: the event's UUID text.
    pub event_id: &'a str,
    /// As field 1 of the entry: the election's UUID text.
    pub election_id: &'a str,
    pub suite: u8,
    /// Suite 1: the 32 bytes of `hash_ballot`, hex-decoded.
    pub digest: &'a [u8],
    /// The voter's key as DER SubjectPublicKeyInfo; empty when none.
    pub voter_key: &'a [u8],
    pub head_size: u64,
    pub head_root: &'a [u8; HASH_BYTES],
}

fn opaque8(out: &mut Vec<u8>, value: &[u8], what: &str) -> Result<(), VrfError> {
    let len = u8::try_from(value.len())
        .ok()
        .filter(|len| *len > 0)
        .ok_or_else(|| malformed(&format!("{what} has 1 to 255 bytes")))?;
    out.push(len);
    out.extend_from_slice(value);
    Ok(())
}

fn opaque16(out: &mut Vec<u8>, value: &[u8], what: &str) -> Result<(), VrfError> {
    let len = u16::try_from(value.len())
        .map_err(|_| malformed(&format!("{what} has at most 65535 bytes")))?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(value);
    Ok(())
}

fn sha256(parts: &[&[u8]]) -> VrfHash {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// The bytes `c` hashes.
pub fn commit_input_v3(input: &CommitInput<'_>) -> Result<Vec<u8>, VrfError> {
    let mut out = COMMIT_LABEL.to_vec();
    opaque8(&mut out, input.event_id.as_bytes(), "event_id")?;
    opaque8(&mut out, input.election_id.as_bytes(), "election_id")?;
    out.push(input.suite);
    opaque8(&mut out, input.digest, "digest")?;
    opaque16(&mut out, input.voter_key, "voter key")?;
    out.extend_from_slice(&input.head_size.to_be_bytes());
    out.extend_from_slice(input.head_root);
    Ok(out)
}

/// The device's commitment `c`.
pub fn commit_v3(input: &CommitInput<'_>) -> Result<VrfHash, VrfError> {
    if input.suite != SUITE_1 {
        return Err(malformed("unknown suite"));
    }
    Ok(sha256(&[&commit_input_v3(input)?]))
}

fn hash_to_g2(message: &[u8]) -> G2Projective {
    <G2Projective as HashToCurve<ExpandMsgXmd<Sha256>>>::hash_to_curve(message, VRF_DST)
}

/// A VRF secret key: a scalar written as 32 big-endian bytes. Wiped from
/// memory when dropped.
#[derive(Clone)]
pub struct VrfSecretKey(Scalar);

impl Drop for VrfSecretKey {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.0.zeroize();
    }
}

impl zeroize::ZeroizeOnDrop for VrfSecretKey {}

impl std::fmt::Debug for VrfSecretKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VrfSecretKey(..)")
    }
}

impl VrfSecretKey {
    /// Reads 32 big-endian bytes; refuses zero and values not below the
    /// group order.
    pub fn from_bytes(bytes: &[u8; SECRET_KEY_BYTES]) -> Result<Self, VrfError> {
        use zeroize::Zeroize;
        let mut le = *bytes;
        le.reverse();
        let scalar: Option<Scalar> = Scalar::from_bytes(&le).into();
        le.zeroize();
        let scalar = scalar.ok_or_else(|| malformed("secret key out of range"))?;
        if scalar == Scalar::zero() {
            return Err(malformed("zero secret key"));
        }
        Ok(VrfSecretKey(scalar))
    }

    pub fn from_hex(text: &str) -> Result<Self, VrfError> {
        use zeroize::Zeroize;
        let mut decoded =
            hex::decode(text.trim()).map_err(|_| malformed("secret key is not hex"))?;
        let mut bytes = [0u8; SECRET_KEY_BYTES];
        let key = if decoded.len() == SECRET_KEY_BYTES {
            bytes.copy_from_slice(&decoded);
            Self::from_bytes(&bytes)
        } else {
            Err(malformed("a secret key has 32 bytes"))
        };
        decoded.zeroize();
        bytes.zeroize();
        key
    }

    /// A fresh key from 64 uniformly random bytes reduced modulo the order.
    pub fn from_wide(wide: &[u8; 64]) -> Result<Self, VrfError> {
        let scalar = Scalar::from_bytes_wide(wide);
        if scalar == Scalar::zero() {
            return Err(malformed("zero secret key"));
        }
        Ok(VrfSecretKey(scalar))
    }

    pub fn generate() -> Result<Self, VrfError> {
        use rand::RngCore;
        let mut wide = [0u8; 64];
        rand::rngs::OsRng.fill_bytes(&mut wide);
        let key = Self::from_wide(&wide);
        zeroize::Zeroize::zeroize(&mut wide);
        key
    }

    pub fn to_bytes(&self) -> [u8; SECRET_KEY_BYTES] {
        let mut be = self.0.to_bytes();
        be.reverse();
        be
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.to_bytes())
    }

    /// The compressed G1 public key.
    pub fn public_key(&self) -> [u8; PUBLIC_KEY_BYTES] {
        G1Affine::from(G1Projective::generator() * self.0).to_compressed()
    }

    /// The proof for `c`: `sk * H(c)` in G2, compressed.
    pub fn prove(&self, c: &[u8]) -> [u8; PROOF_BYTES] {
        G2Affine::from(hash_to_g2(c) * self.0).to_compressed()
    }
}

/// Checks a proof: both points decode with subgroup checks, the key is not
/// the identity and `e(pk, H(c)) == e(G1, proof)`.
pub fn verify(public_key: &[u8; PUBLIC_KEY_BYTES], c: &[u8], proof: &[u8; PROOF_BYTES]) -> bool {
    let key: Option<G1Affine> = G1Affine::from_compressed(public_key).into();
    let proof: Option<G2Affine> = G2Affine::from_compressed(proof).into();
    let (Some(key), Some(proof)) = (key, proof) else {
        return false;
    };
    if bool::from(key.is_identity()) {
        return false;
    }
    pairing(&key, &G2Affine::from(hash_to_g2(c))) == pairing(&G1Affine::generator(), &proof)
}

/// `r = SHA-256("vitrine/vrf-output/v1" || proof)`.
pub fn output(proof: &[u8; PROOF_BYTES]) -> VrfHash {
    sha256(&[OUTPUT_LABEL, proof])
}

/// `ID = SHA-256("vitrine/ballot-id/v3" || c || r)`.
pub fn tracking_id_v3(c: &VrfHash, r: &VrfHash) -> VrfHash {
    sha256(&[ID_LABEL, c, r])
}

/// How many characters the short ID has for a log of `head_size` entries.
pub fn short_len(head_size: u64) -> usize {
    if head_size >= LONG_SHORT_ID_FROM {
        12
    } else {
        8
    }
}

/// Suite 1's digest: the 32 bytes of `hash_ballot`'s hex output.
pub fn suite1_digest(ballot_hash: &str) -> Result<VrfHash, VrfError> {
    hex::decode(ballot_hash)
        .map_err(|_| malformed("ballot hash is not hex"))?
        .try_into()
        .map_err(|_| malformed("a ballot hash has 32 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    // spike/vectors-v43.json
    const SK: &str = "0643cee9d93b438a2882ec6b92d602fb6477319a5b9ce83bde6db68511dc0246";
    const PK: &str = "8e036c05bb770e07af2b57c4a65958430027939094b332574208c430750a5609554e4adb683f771581da15204e0b966d";
    const PK_B64: &str = "jgNsBbt3DgevK1fEpllYQwAnk5CUszJXQgjEMHUKVglVTkrbaD93FYHaFSBOC5Zt";
    const EVENT: &str = "6f1d2c3b-4a59-4e87-9d10-2b3c4d5e6f70";
    const ELECTION: &str = "0a1b2c3d-4e5f-4061-8273-8495a6b7c8d9";
    const DIGEST: &str = "42e75541f9c3129cf4294bfa5c67dbad77d9d31176e532517f30523023c02e2f";
    const VOTER_KEY: &str = "MCowBQYDK2VwAyEA6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=";
    const HEAD_SIZE: u64 = 1234;
    const HEAD_ROOT: &str = "95f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd";
    const COMMIT_INPUT: &str = "76697472696e652f62616c6c6f742d636f6d6d69742f76332436663164326333622d346135392d346538372d396431302d3262336334643565366637302430613162326333642d346535662d343036312d383237332d383439356136623763386439012042e75541f9c3129cf4294bfa5c67dbad77d9d31176e532517f30523023c02e2f002c302a300506032b6570032100ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c00000000000004d295f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd";
    const COMMIT: &str = "f33d64c79be7dd93dcdb6bfeb294ad49ea2b7e49226549e109caa3022255ec2a";
    const PROOF: &str = "8ab0970270a6e6fd2cbe168ff9a534eb531ea081aadacb8174d53b9964429d95453d36b10998f7ceb417c9156bc81e071632261f5d2e3d6d5c475e623ff80db4e8722feb5e7bedf31744c080e0f3644132cb8bde0aeec0c6d6c97d233a59f947";
    const R: &str = "0a4495236c8a3a14091bec1e22600a46860581f6131dff3ce261df4087319b1e";
    const ID: &str = "6f25e9b07214c1eeb08f611bea1e8d83232657c09e871b54e4f33b12e1b47b92";

    fn arr<const N: usize>(text: &str) -> [u8; N] {
        hex::decode(text).unwrap().try_into().unwrap()
    }

    fn input<'a>(digest: &'a [u8], voter_key: &'a [u8], root: &'a [u8; 32]) -> CommitInput<'a> {
        CommitInput {
            event_id: EVENT,
            election_id: ELECTION,
            suite: SUITE_1,
            digest,
            voter_key,
            head_size: HEAD_SIZE,
            head_root: root,
        }
    }

    #[test]
    fn the_vectors_reproduce_byte_for_byte() {
        let digest = hex::decode(DIGEST).unwrap();
        let voter_key = STANDARD.decode(VOTER_KEY).unwrap();
        let root = arr::<32>(HEAD_ROOT);
        let input = input(&digest, &voter_key, &root);
        assert_eq!(hex::encode(commit_input_v3(&input).unwrap()), COMMIT_INPUT);
        let c = commit_v3(&input).unwrap();
        assert_eq!(hex::encode(c), COMMIT);

        let sk = VrfSecretKey::from_hex(SK).unwrap();
        assert_eq!(sk.to_hex(), SK);
        assert_eq!(hex::encode(sk.public_key()), PK);
        assert_eq!(STANDARD.encode(sk.public_key()), PK_B64);

        let proof = sk.prove(&c);
        assert_eq!(hex::encode(proof), PROOF);
        assert!(verify(&arr(PK), &c, &proof));
        let r = output(&proof);
        assert_eq!(hex::encode(r), R);
        assert_eq!(hex::encode(tracking_id_v3(&c, &r)), ID);
        assert_eq!(
            crate::ballot_receipt::format_tracking_id(&arr(ID)),
            "DWJY-KC3J-2K0Y-XC4F-C4DY-M7MD-GCHJ-CNY0-KT3H-PN74-YCXH-5RDM-FE90"
        );
    }

    #[test]
    fn a_wrong_key_a_changed_commit_or_a_changed_proof_does_not_verify() {
        let c = arr::<32>(COMMIT);
        let proof = arr::<96>(PROOF);
        let mut five = [0u8; 32];
        five[31] = 5;
        let other = VrfSecretKey::from_bytes(&five).unwrap().public_key();
        assert!(!verify(&other, &c, &proof));
        let mut changed = c;
        changed[0] ^= 1;
        assert!(!verify(&arr(PK), &changed, &proof));
        let mut bad = proof;
        bad[5] ^= 1;
        assert!(!verify(&arr(PK), &c, &bad));
        let identity = G1Affine::identity().to_compressed();
        assert!(!verify(&identity, &c, &proof));
    }

    #[test]
    fn short_ids_grow_at_a_million_entries() {
        assert_eq!(short_len(0), 8);
        assert_eq!(short_len((1 << 20) - 1), 8);
        assert_eq!(short_len(1 << 20), 12);
    }

    #[test]
    fn an_empty_voter_key_and_bad_inputs() {
        let root = [0u8; 32];
        let digest = [1u8; 32];
        let mut i = input(&digest, &[], &root);
        let bytes = commit_input_v3(&i).unwrap();
        assert_eq!(&bytes[bytes.len() - 42..bytes.len() - 40], &[0, 0]);
        i.suite = 2;
        assert!(commit_v3(&i).is_err());
        i.suite = 1;
        i.event_id = "";
        assert!(commit_v3(&i).is_err());
        assert!(VrfSecretKey::from_bytes(&[0u8; 32]).is_err());
        assert!(VrfSecretKey::from_bytes(&[0xff; 32]).is_err());
    }

    #[test]
    fn a_generated_key_round_trips() {
        let sk = VrfSecretKey::generate().unwrap();
        let again = VrfSecretKey::from_hex(&sk.to_hex()).unwrap();
        assert_eq!(sk.public_key(), again.public_key());
        let proof = sk.prove(b"c");
        assert!(verify(&again.public_key(), b"c", &proof));
    }
}
