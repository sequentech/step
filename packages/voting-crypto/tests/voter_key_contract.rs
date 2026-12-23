// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use base64::{engine::general_purpose::STANDARD, Engine as _};
use p256::ecdsa::signature::Signer as _;
use voting_crypto::signing::{SigningKey, VerificationKey};
use voting_crypto::voter_key::{VoterKeyAlgorithm, VoterSignature, VoterVerificationKey};

const MESSAGE: &[u8] = b"the bytes a voter signs";
/// The order of P-256's base point.
const P256_ORDER: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51,
];

fn p256_key(seed: u8) -> p256::ecdsa::SigningKey {
    p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap()
}

/// The browser's export of the key: the uncompressed point.
fn raw_point(key: &p256::ecdsa::SigningKey) -> Vec<u8> {
    key.verifying_key().to_sec1_bytes().to_vec()
}

fn p256_signature(key: &p256::ecdsa::SigningKey, message: &[u8]) -> [u8; 64] {
    let signature: p256::ecdsa::Signature = key.sign(message);
    signature.to_bytes().as_slice().try_into().unwrap()
}

/// `n - s`: the other valid signature, which WebCrypto may produce.
fn high_s(signature: [u8; 64]) -> [u8; 64] {
    let mut out = signature;
    let mut borrow = 0i16;
    for index in (0..32).rev() {
        let value = P256_ORDER[index] as i16 - signature[32 + index] as i16 - borrow;
        borrow = i16::from(value < 0);
        out[32 + index] = value.rem_euclid(256) as u8;
    }
    out
}

fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

#[test]
fn p256_keys_verify_their_signatures() {
    let key = p256_key(7);
    let public = VoterVerificationKey::from_b64_string(&b64(&raw_point(&key))).unwrap();
    assert_eq!(public.algorithm(), VoterKeyAlgorithm::EcdsaP256);
    let signature = p256_signature(&key, MESSAGE);
    public.verify_b64(&b64(&signature), MESSAGE).unwrap();
    public
        .verify_b64(&b64(&high_s(signature)), MESSAGE)
        .unwrap();
}

#[test]
fn p256_signatures_bind_the_message_and_the_key() {
    let key = p256_key(7);
    let public = VoterVerificationKey::from_b64_string(&b64(&raw_point(&key))).unwrap();
    let signature = b64(&p256_signature(&key, MESSAGE));
    assert!(public.verify_b64(&signature, b"other bytes").is_err());
    let other = VoterVerificationKey::from_b64_string(&b64(&raw_point(&p256_key(8)))).unwrap();
    assert!(other.verify_b64(&signature, MESSAGE).is_err());
}

#[test]
fn p256_keys_read_and_write_subject_public_key_info() {
    let point = raw_point(&p256_key(7));
    let public = VoterVerificationKey::from_b64_string(&b64(&point)).unwrap();
    let der = public.to_der().unwrap();
    assert_eq!(der.len(), 91);
    assert!(der.ends_with(&point));
    assert_eq!(
        VoterVerificationKey::from_b64_string(&b64(&der)).unwrap(),
        public
    );
}

#[test]
fn ed25519_keys_keep_their_encodings() {
    let key = SigningKey::from_bytes([3; 32]).unwrap();
    let public = VerificationKey::from_sk(&key).unwrap();
    let raw = VoterVerificationKey::from_b64_string(&public.to_b64_string().unwrap()).unwrap();
    let der = VoterVerificationKey::from_b64_string(&b64(&public.to_der().unwrap())).unwrap();
    assert_eq!(raw, der);
    assert_eq!(raw.algorithm(), VoterKeyAlgorithm::Ed25519);
    assert_eq!(raw.to_der().unwrap(), public.to_der().unwrap());
    let signature = key.sign(MESSAGE).unwrap().to_b64_string().unwrap();
    raw.verify_b64(&signature, MESSAGE).unwrap();
    assert!(raw.verify_b64(&signature, b"other bytes").is_err());
}

#[test]
fn signatures_of_one_algorithm_fail_under_the_other() {
    let ed25519 = SigningKey::from_bytes([3; 32]).unwrap();
    let ed25519_public = VoterVerificationKey::from_b64_string(
        &VerificationKey::from_sk(&ed25519)
            .unwrap()
            .to_b64_string()
            .unwrap(),
    )
    .unwrap();
    let p256 = p256_key(7);
    let p256_public = VoterVerificationKey::from_b64_string(&b64(&raw_point(&p256))).unwrap();
    let p256_signature = b64(&p256_signature(&p256, MESSAGE));
    let ed25519_signature = ed25519.sign(MESSAGE).unwrap().to_b64_string().unwrap();
    assert!(ed25519_public.verify_b64(&p256_signature, MESSAGE).is_err());
    assert!(p256_public.verify_b64(&ed25519_signature, MESSAGE).is_err());
}

#[test]
fn malformed_keys_are_refused() {
    let point = raw_point(&p256_key(7));
    let compressed = p256_key(7)
        .verifying_key()
        .to_sec1_point(true)
        .as_bytes()
        .to_vec();
    let mut off_curve = point.clone();
    off_curve[64] ^= 1;
    let mut bad_tag = point.clone();
    bad_tag[0] = 0x05;
    for encoded in [
        "not base64!".to_string(),
        String::new(),
        b64(&[0; 31]),
        b64(&compressed),
        b64(&off_curve),
        b64(&bad_tag),
        b64(&point[..64]),
        b64(&[point.as_slice(), &[0]].concat()),
    ] {
        assert!(
            VoterVerificationKey::from_b64_string(&encoded).is_err(),
            "{encoded}"
        );
    }
}

#[test]
fn malformed_signatures_are_refused() {
    let key = p256_key(7);
    let public = VoterVerificationKey::from_b64_string(&b64(&raw_point(&key))).unwrap();
    let signature = p256_signature(&key, MESSAGE);
    let mut zero_r = signature;
    zero_r[..32].fill(0);
    for encoded in [
        "not base64!".to_string(),
        b64(&signature[..63]),
        b64(&[signature.as_slice(), &[0]].concat()),
        b64(&zero_r),
        b64(&[0xff; 64]),
    ] {
        assert!(public.verify_b64(&encoded, MESSAGE).is_err(), "{encoded}");
    }
}

#[test]
fn voter_signatures_keep_their_raw_bytes() {
    let signature = p256_signature(&p256_key(7), MESSAGE);
    let parsed = VoterSignature::from_b64_string(&b64(&signature)).unwrap();
    assert_eq!(parsed.to_bytes(), signature);
    assert_eq!(parsed.to_b64_string(), b64(&signature));
    assert!(VoterSignature::from_b64_string(&b64(&signature[..63])).is_err());
    assert!(VoterSignature::from_b64_string("not base64!").is_err());
}
