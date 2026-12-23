// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A per-upload ephemeral JWE recipient. The browser sends a public-key
//! encrypted transfer password through Hasura. Only the verified staging
//! owner reaches the persisted key, and it is encrypted with the site's
//! existing vault key so any Harvest replica can handle the action.

use anyhow::{anyhow, ensure, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use josekit::jwe::{self, ECDH_ES};
use josekit::jwk::{
    alg::ec::{EcCurve, EcKeyPair},
    KeyPair,
};
use sequent_core::election_config::messaging_credentials::Zeroizing;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windmill::services::import::configuration_package_credentials as credentials;
use windmill::services::vault;

const USE: &str = "sequent-configuration-package-unlock+jwe";
const ALGORITHM: &str = "ECDH-ES";
const CIPHER: &str = "A256GCM";
const MAX_SEALED: usize = 7000;
const MAX_PASSWORD: usize = 1024;
const KEY_LIFETIME_SECONDS: i64 = 60 * 60;

#[derive(Deserialize, Serialize, Debug)]
pub(super) struct PublicRecipient {
    kty: String,
    crv: String,
    kid: String,
    x: String,
    y: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct KeyBinding {
    purpose: String,
    tenant: Uuid,
    document: Uuid,
    actor: String,
    expires_at: i64,
}

impl KeyBinding {
    fn check(
        &self,
        tenant: &Uuid,
        document: &Uuid,
        actor: &str,
        expires_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        ensure!(
            self.purpose == USE
                && self.tenant == *tenant
                && self.document == *document
                && self.actor == actor
                && self.expires_at == expires_at.timestamp()
                && expires_at > now,
            "staging key binding did not match"
        );
        Ok(())
    }
}

/// Decode sensitive strings directly into an owning zeroized buffer, even
/// when a subsequent field makes whole-object deserialization fail.
pub(super) fn secret_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Zeroizing<String>, D::Error> {
    String::deserialize(deserializer).map(Zeroizing::new)
}

#[derive(Serialize)]
struct KeyRecordToSeal<'a> {
    binding: KeyBinding,
    pkcs8: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SealedKeyRecord {
    binding: KeyBinding,
    #[serde(deserialize_with = "secret_string")]
    pkcs8: Zeroizing<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectedHeader {
    alg: String,
    enc: String,
    typ: String,
    kid: String,
    epk: EphemeralPoint,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EphemeralPoint {
    kty: String,
    crv: String,
    x: String,
    y: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Transfer {
    document_id: String,
    #[serde(deserialize_with = "secret_string")]
    password_b64: Zeroizing<String>,
    expected_sha256: Option<String>,
}

pub(super) struct UnsealedTransfer {
    pub(super) password: Zeroizing<String>,
    pub(super) expected_sha256: Option<String>,
}

fn generate_recipient(
    document: &Uuid,
) -> Result<(PublicRecipient, Zeroizing<Vec<u8>>)> {
    let key = EcKeyPair::generate(EcCurve::P256)?;
    let public = key.to_jwk_public_key();
    let coordinate = |name: &str| {
        public
            .parameter(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("missing public coordinate"))
    };
    Ok((
        PublicRecipient {
            kty: "EC".into(),
            crv: "P-256".into(),
            kid: document.to_string(),
            x: coordinate("x")?,
            y: coordinate("y")?,
        },
        Zeroizing::new(key.to_der_private_key()),
    ))
}

pub(super) async fn stage_recipient(
    tx: &Transaction<'_>,
    tenant: &Uuid,
    document: &Uuid,
    actor: &str,
) -> Result<PublicRecipient> {
    let (public, pkcs8) = generate_recipient(document)?;
    let expires = Utc::now().timestamp() + KEY_LIFETIME_SECONDS;
    let expiry = DateTime::from_timestamp(expires, 0)
        .ok_or_else(|| anyhow!("invalid unwrap key expiry"))?;
    let private = Zeroizing::new(URL_SAFE_NO_PAD.encode(&*pkcs8));
    let record = Zeroizing::new(serde_json::to_vec(&KeyRecordToSeal {
        binding: KeyBinding {
            purpose: USE.into(),
            tenant: *tenant,
            document: *document,
            actor: actor.to_owned(),
            expires_at: expires,
        },
        pkcs8: &private,
    })?);
    let ciphertext = vault::encrypt_with_master_secret(&record).await?;
    credentials::stage_unwrap_key(
        tx,
        tenant,
        document,
        actor,
        &ciphertext,
        expiry,
    )
    .await?;
    Ok(public)
}

fn bad_seal() -> anyhow::Error {
    anyhow!("invalid encrypted transfer")
}

fn canonical_segment(text: &str, exact_len: usize) -> bool {
    text.len() == (exact_len * 4).div_ceil(3)
        && URL_SAFE_NO_PAD.decode(text).is_ok_and(|bytes| {
            bytes.len() == exact_len && URL_SAFE_NO_PAD.encode(bytes) == text
        })
}

/// The library does JOSE key management and authenticated decryption. This
/// policy admits only this application's compact, uncompressed P-256 JWE;
/// never alternate algorithms, embedded private keys, key URLs or extensions.
fn check_header(compact: &str, document: &Uuid) -> Result<()> {
    ensure!(compact.len() <= MAX_SEALED, bad_seal());
    let parts: Vec<_> = compact.split('.').collect();
    let [header, key, iv, ciphertext, tag] = parts.as_slice() else {
        return Err(bad_seal());
    };
    ensure!(
        header.len() <= 1024
            && key.is_empty()
            && canonical_segment(iv, 12)
            && !ciphertext.is_empty()
            && canonical_segment(tag, 16),
        bad_seal()
    );
    let bytes = URL_SAFE_NO_PAD.decode(header).map_err(|_| bad_seal())?;
    ensure!(URL_SAFE_NO_PAD.encode(&bytes) == *header, bad_seal());
    let header: ProtectedHeader =
        serde_json::from_slice(&bytes).map_err(|_| bad_seal())?;
    ensure!(
        header.alg == ALGORITHM
            && header.enc == CIPHER
            && header.typ == USE
            && header.kid == document.to_string()
            && header.epk.kty == "EC"
            && header.epk.crv == "P-256"
            && canonical_segment(&header.epk.x, 32)
            && canonical_segment(&header.epk.y, 32),
        bad_seal()
    );
    Ok(())
}

fn decode_transfer(
    compact: &str,
    pkcs8: &[u8],
    document: &Uuid,
) -> Result<UnsealedTransfer> {
    check_header(compact, document)?;
    let decrypter =
        ECDH_ES.decrypter_from_der(pkcs8).map_err(|_| bad_seal())?;
    let (clear, _) = jwe::deserialize_compact(compact, &decrypter)
        .map_err(|_| bad_seal())?;
    let clear = Zeroizing::new(clear);
    let transfer: Transfer =
        serde_json::from_slice(&clear).map_err(|_| bad_seal())?;
    ensure!(transfer.document_id == document.to_string(), bad_seal());
    let bytes = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(transfer.password_b64.as_bytes())
            .map_err(|_| bad_seal())?,
    );
    let password = std::str::from_utf8(&bytes).map_err(|_| bad_seal())?;
    ensure!(
        password.len() <= MAX_PASSWORD && !password.trim().is_empty(),
        bad_seal()
    );
    Ok(UnsealedTransfer {
        password: Zeroizing::new(password.to_owned()),
        expected_sha256: transfer.expected_sha256,
    })
}

pub(super) async fn open_transfer(
    compact: &str,
    ciphertext: &[u8],
    tenant: &Uuid,
    document: &Uuid,
    actor: &str,
    expiry: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<UnsealedTransfer> {
    let record =
        Zeroizing::new(vault::decrypt_with_master_secret(ciphertext).await?);
    let record: SealedKeyRecord =
        serde_json::from_slice(&record).map_err(|_| bad_seal())?;
    record.binding.check(tenant, document, actor, expiry, now)?;
    let pkcs8 = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(record.pkcs8.as_bytes())
            .map_err(|_| bad_seal())?,
    );
    decode_transfer(compact, &pkcs8, document)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_recipient_binding_cannot_move_between_scopes_or_expiries() {
        let tenant = Uuid::new_v4();
        let document = Uuid::new_v4();
        let now = DateTime::from_timestamp(1_720_000_000, 0).unwrap();
        let expiry = now + chrono::Duration::minutes(1);
        let record = KeyBinding {
            purpose: USE.into(),
            tenant,
            document,
            actor: "operator-a".into(),
            expires_at: expiry.timestamp(),
        };
        assert!(record
            .check(&tenant, &document, "operator-a", expiry, now)
            .is_ok());
        assert!(record
            .check(&Uuid::new_v4(), &document, "operator-a", expiry, now)
            .is_err());
        assert!(record
            .check(&tenant, &Uuid::new_v4(), "operator-a", expiry, now)
            .is_err());
        assert!(record
            .check(&tenant, &document, "operator-b", expiry, now)
            .is_err());
        assert!(record
            .check(&tenant, &document, "operator-a", expiry, expiry)
            .is_err());
        assert!(record
            .check(
                &tenant,
                &document,
                "operator-a",
                expiry + chrono::Duration::seconds(1),
                now
            )
            .is_err());
    }

    fn rust_fixture(
        document: &Uuid,
        inner_document: &Uuid,
    ) -> (String, Zeroizing<Vec<u8>>) {
        let key = EcKeyPair::generate(EcCurve::P256).unwrap();
        let encrypter = ECDH_ES
            .encrypter_from_jwk(&key.to_jwk_public_key())
            .unwrap();
        let mut header = jwe::JweHeader::new();
        header.set_content_encryption(CIPHER);
        header.set_token_type(USE);
        header.set_key_id(document.to_string());
        let clear = serde_json::to_vec(&serde_json::json!({
            "document_id": inner_document,
            "password_b64": URL_SAFE_NO_PAD.encode("synthetic package password"),
            "expected_sha256": "ba".repeat(32),
        })).unwrap();
        (
            jwe::serialize_compact(&clear, &header, &encrypter).unwrap(),
            Zeroizing::new(key.to_der_private_key()),
        )
    }

    #[test]
    fn authenticates_document_and_digest_and_refuses_wrong_key_or_headers() {
        let document = Uuid::new_v4();
        let other_document = Uuid::new_v4();
        let (sealed, key) = rust_fixture(&document, &document);
        let accepted = decode_transfer(&sealed, &key, &document).unwrap();
        assert_eq!(accepted.password.as_str(), "synthetic package password");
        assert_eq!(
            accepted.expected_sha256.as_deref(),
            Some("ba".repeat(32).as_str())
        );
        assert!(decode_transfer(&sealed, &key, &other_document).is_err());
        let (_, other_key) = rust_fixture(&document, &document);
        assert!(decode_transfer(&sealed, &other_key, &document).is_err());
        let (wrong_inner, key) = rust_fixture(&document, &other_document);
        assert!(decode_transfer(&wrong_inner, &key, &document).is_err());

        let (header, rest) = sealed.split_once('.').unwrap();
        let original = URL_SAFE_NO_PAD.decode(header).unwrap();
        let original: serde_json::Value =
            serde_json::from_slice(&original).unwrap();
        for (field, value) in [
            ("alg", serde_json::json!("dir")),
            ("enc", serde_json::json!("A128GCM")),
            ("zip", serde_json::json!("DEF")),
            ("jku", serde_json::json!("https://keys.example.invalid")),
            ("crit", serde_json::json!(["extra"])),
            ("typ", serde_json::json!("unrelated")),
        ] {
            let mut changed = original.clone();
            changed[field] = value;
            let changed =
                URL_SAFE_NO_PAD.encode(serde_json::to_vec(&changed).unwrap());
            assert!(
                check_header(&format!("{changed}.{rest}"), &document).is_err()
            );
        }
    }

    #[test]
    #[ignore = "needs Node 22+ and the Admin Portal node_modules"]
    fn admin_portal_jwe_opens_in_harvest_at_the_full_password_limit() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let document = Uuid::new_v4();
        let (public, key) = generate_recipient(&document).unwrap();
        let mut child = Command::new("node")
            .args([
                "--experimental-strip-types",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/configuration-package-encrypt.mjs"
                ),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the isolated browser crypto fixture");
        serde_json::to_writer(child.stdin.as_mut().unwrap(), &public).unwrap();
        child.stdin.take().unwrap().flush().unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success());
        let ciphertext = std::str::from_utf8(&result.stdout).unwrap();
        let decoded = decode_transfer(ciphertext, &key, &document).unwrap();
        assert_eq!(
            decoded.password.as_str(),
            format!("é{}", "\0".repeat(1022))
        );
        assert_eq!(
            decoded.expected_sha256.as_deref(),
            Some("ab".repeat(32).as_str())
        );
    }
}
