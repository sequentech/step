// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The signing keys the notifier holds for a plugin. A key has an
//! `active_from`: the newest key whose time has come signs, so a new key can
//! be configured, and its public key handed over, ahead of its first use.
//! A private key is read from a file or from the platform's secrets.

use crate::plugin::Signer;
use crate::secrets::SecretStore;
use anyhow::{anyhow, bail, Context, Result};
use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::rsa::KeySize;
use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair as _, ECDSA_P256_SHA256_FIXED_SIGNING};
use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use strum_macros::{Display, EnumString};
use uuid::Uuid;

const PKCS8_PEM_TAG: &str = "PRIVATE KEY";
const SPKI_PEM_TAG: &str = "PUBLIC KEY";
const SECRET_KEY_PREFIX: &str = "notifier_signing_key";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString)]
pub enum KeyAlgorithm {
    RS256,
    ES256,
}

impl From<KeyAlgorithm> for Algorithm {
    fn from(algorithm: KeyAlgorithm) -> Self {
        match algorithm {
            KeyAlgorithm::RS256 => Algorithm::RS256,
            KeyAlgorithm::ES256 => Algorithm::ES256,
        }
    }
}

/// A private key kept in the platform's secrets (`sequent_backend.secret`,
/// encrypted with the master secret of the configured secrets backend).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretRef {
    pub tenant_id: Uuid,
    #[serde(default)]
    pub election_event_id: Option<Uuid>,
    /// The secret's key. Keys are unique across the platform.
    pub key: String,
}

impl SecretRef {
    /// The key under which `generate-key` stores the key `kid` of a plugin.
    pub fn for_key(tenant_id: Uuid, election_event_id: Uuid, plugin: &str, kid: &str) -> Self {
        Self {
            tenant_id,
            election_event_id: Some(election_event_id),
            key: format!("{SECRET_KEY_PREFIX}-{tenant_id}-{election_event_id}-{plugin}-{kid}"),
        }
    }
}

/// Where a private key is read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    File(PathBuf),
    Secret(SecretRef),
}

/// A key as the configuration file names it. It has exactly one of
/// `private_key_file` and `private_key_secret`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyConfig {
    pub kid: String,
    pub alg: KeyAlgorithm,
    pub active_from: DateTime<Utc>,
    /// A PKCS#8 private key in PEM.
    #[serde(default)]
    pub private_key_file: Option<PathBuf>,
    /// A PKCS#8 private key in PEM, kept in the platform's secrets.
    #[serde(default)]
    pub private_key_secret: Option<SecretRef>,
}

impl KeyConfig {
    pub fn source(&self) -> Result<KeySource> {
        match (&self.private_key_file, &self.private_key_secret) {
            (Some(file), None) => Ok(KeySource::File(file.clone())),
            (None, Some(secret)) => Ok(KeySource::Secret(secret.clone())),
            _ => bail!(
                "Key {} must have exactly one of private_key_file and private_key_secret",
                self.kid
            ),
        }
    }
}

struct SigningKey {
    kid: String,
    alg: KeyAlgorithm,
    active_from: DateTime<Utc>,
    encoding: EncodingKey,
    public_key_der: Vec<u8>,
}

/// What the receiving side needs to verify a key's signatures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PublicKey {
    pub kid: String,
    pub alg: KeyAlgorithm,
    pub active_from: DateTime<Utc>,
    /// SubjectPublicKeyInfo in PEM.
    pub pem: String,
    /// SHA-256 of the SubjectPublicKeyInfo DER, in hexadecimal.
    pub sha256: String,
}

/// PEM with the line endings OpenSSL writes.
fn encode_pem(tag: &str, der: Vec<u8>) -> String {
    pem::encode_config(
        &pem::Pem::new(tag, der),
        pem::EncodeConfig::new().set_line_ending(pem::LineEnding::LF),
    )
}

#[derive(Default)]
pub struct KeyRing {
    keys: Vec<SigningKey>,
}

impl KeyRing {
    /// Reads every configured key from its source.
    pub async fn load(configs: &[KeyConfig], secrets: &SecretStore) -> Result<Self> {
        let mut ring = Self::default();
        for config in configs {
            let pem = match config.source()? {
                KeySource::File(file) => std::fs::read_to_string(&file)
                    .with_context(|| format!("Error reading key {}", file.display()))?,
                KeySource::Secret(secret) => secrets.read(&secret).await.with_context(|| {
                    format!("Error reading key {} from the secrets", config.kid)
                })?,
            };
            ring.add(&config.kid, config.alg, config.active_from, &pem)
                .with_context(|| format!("Error loading key {}", config.kid))?;
        }
        Ok(ring)
    }

    pub fn add(
        &mut self,
        kid: &str,
        alg: KeyAlgorithm,
        active_from: DateTime<Utc>,
        private_key_pem: &str,
    ) -> Result<()> {
        if self.keys.iter().any(|key| key.kid == kid) {
            bail!("Key ID {kid} is configured twice");
        }
        let parsed = pem::parse(private_key_pem).context("The key is not PEM")?;
        if parsed.tag() != PKCS8_PEM_TAG {
            bail!("The key must be PKCS#8 (-----BEGIN {PKCS8_PEM_TAG}-----)");
        }
        let (encoding, public_key_der) = match alg {
            KeyAlgorithm::RS256 => {
                let pair = aws_lc_rs::rsa::KeyPair::from_pkcs8(parsed.contents())
                    .map_err(|err| anyhow!("Not an RSA key: {err}"))?;
                let public =
                    AsDer::<aws_lc_rs::encoding::PublicKeyX509Der>::as_der(pair.public_key())
                        .map_err(|err| anyhow!("Error encoding the public key: {err}"))?;
                (
                    EncodingKey::from_rsa_pem(private_key_pem.as_bytes())?,
                    public.as_ref().to_vec(),
                )
            }
            KeyAlgorithm::ES256 => {
                let pair =
                    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, parsed.contents())
                        .map_err(|err| anyhow!("Not a P-256 key: {err}"))?;
                let public =
                    AsDer::<aws_lc_rs::encoding::PublicKeyX509Der>::as_der(pair.public_key())
                        .map_err(|err| anyhow!("Error encoding the public key: {err}"))?;
                (
                    EncodingKey::from_ec_pem(private_key_pem.as_bytes())?,
                    public.as_ref().to_vec(),
                )
            }
        };
        self.keys.push(SigningKey {
            kid: kid.to_string(),
            alg,
            active_from,
            encoding,
            public_key_der,
        });
        Ok(())
    }

    /// The newest key whose `active_from` is not after `now`.
    fn active(&self, now: DateTime<Utc>) -> Result<&SigningKey> {
        self.keys
            .iter()
            .filter(|key| key.active_from <= now)
            .max_by_key(|key| key.active_from)
            .ok_or_else(|| anyhow!("No signing key is active"))
    }

    pub fn jws_sign_at(
        &self,
        payload: &str,
        typ: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<String> {
        let key = self.active(now)?;
        let payload: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(payload).context("The payload to sign is not a JSON object")?;
        let mut header = Header::new(key.alg.into());
        header.typ = typ.map(str::to_string);
        header.kid = Some(key.kid.clone());
        Ok(jsonwebtoken::encode(&header, &payload, &key.encoding)?)
    }

    pub fn public_keys(&self) -> Vec<PublicKey> {
        self.keys
            .iter()
            .map(|key| PublicKey {
                kid: key.kid.clone(),
                alg: key.alg,
                active_from: key.active_from,
                pem: encode_pem(SPKI_PEM_TAG, key.public_key_der.clone()),
                sha256: Sha256::digest(&key.public_key_der)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect(),
            })
            .collect()
    }
}

impl Signer for KeyRing {
    fn jws_sign(&self, payload: &str, typ: Option<&str>) -> Result<String> {
        self.jws_sign_at(payload, typ, Utc::now())
    }
}

/// A new private key as PKCS#8 PEM.
pub fn generate_private_key(alg: KeyAlgorithm, rsa_size: KeySize) -> Result<String> {
    let der = match alg {
        KeyAlgorithm::RS256 => {
            let pair = aws_lc_rs::rsa::KeyPair::generate(rsa_size)
                .map_err(|err| anyhow!("Error generating an RSA key: {err}"))?;
            AsDer::<aws_lc_rs::encoding::Pkcs8V1Der>::as_der(&pair)
                .map_err(|err| anyhow!("Error encoding the key: {err}"))?
                .as_ref()
                .to_vec()
        }
        KeyAlgorithm::ES256 => EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING)
            .map_err(|err| anyhow!("Error generating a P-256 key: {err}"))?
            .to_pkcs8v1()
            .map_err(|err| anyhow!("Error encoding the key: {err}"))?
            .as_ref()
            .to_vec(),
    };
    Ok(encode_pem(PKCS8_PEM_TAG, der))
}

/// Keys generated for tests.
pub mod testing {
    use super::*;

    /// A new private key as PKCS#8 PEM, with a small RSA modulus to be quick.
    pub fn generate(alg: KeyAlgorithm) -> String {
        generate_private_key(alg, KeySize::Rsa2048).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use jsonwebtoken::{decode, decode_header, DecodingKey, Validation};

    fn verify(jws: &str, key: &PublicKey) -> serde_json::Value {
        let decoding = match key.alg {
            KeyAlgorithm::RS256 => DecodingKey::from_rsa_pem(key.pem.as_bytes()),
            KeyAlgorithm::ES256 => DecodingKey::from_ec_pem(key.pem.as_bytes()),
        }
        .unwrap();
        let mut validation = Validation::new(key.alg.into());
        validation.required_spec_claims.clear();
        validation.validate_exp = false;
        validation.validate_aud = false;
        decode::<serde_json::Value>(jws, &decoding, &validation)
            .unwrap()
            .claims
    }

    #[test]
    fn signatures_verify_with_the_exported_public_key() {
        for alg in [KeyAlgorithm::RS256, KeyAlgorithm::ES256] {
            let mut ring = KeyRing::default();
            ring.add("k1", alg, Utc::now(), &testing::generate(alg))
                .unwrap();
            let jws = ring.jws_sign(r#"{"a": 1}"#, Some("JWT")).unwrap();
            let header = decode_header(&jws).unwrap();
            assert_eq!(header.alg, Algorithm::from(alg));
            assert_eq!(header.kid.as_deref(), Some("k1"));
            assert_eq!(header.typ.as_deref(), Some("JWT"));
            let public = &ring.public_keys()[0];
            assert_eq!(verify(&jws, public), serde_json::json!({"a": 1}));
            assert_eq!(public.sha256.len(), 64);
            assert!(public.pem.starts_with("-----BEGIN PUBLIC KEY-----\n"));
            assert!(!public.pem.contains('\r'));
        }
    }

    #[test]
    fn the_newest_active_key_signs_and_a_future_key_waits() {
        let now = Utc::now();
        let mut ring = KeyRing::default();
        let alg = KeyAlgorithm::ES256;
        ring.add(
            "old",
            alg,
            now - Duration::days(30),
            &testing::generate(alg),
        )
        .unwrap();
        ring.add(
            "next",
            alg,
            now + Duration::hours(24),
            &testing::generate(alg),
        )
        .unwrap();
        let kid = |at| {
            decode_header(ring.jws_sign_at("{}", None, at).unwrap())
                .unwrap()
                .kid
                .unwrap()
        };
        assert_eq!(kid(now), "old");
        assert_eq!(kid(now + Duration::hours(23)), "old");
        assert_eq!(kid(now + Duration::hours(24)), "next");
        assert!(ring
            .jws_sign_at("{}", None, now - Duration::days(31))
            .is_err());
        assert_eq!(ring.public_keys().len(), 2);
    }

    #[test]
    fn refuses_what_it_cannot_sign_with() {
        let mut ring = KeyRing::default();
        assert!(ring.jws_sign("{}", None).is_err());
        let rsa = testing::generate(KeyAlgorithm::RS256);
        assert!(ring
            .add("k", KeyAlgorithm::ES256, Utc::now(), &rsa)
            .is_err());
        assert!(ring
            .add("k", KeyAlgorithm::RS256, Utc::now(), "not a key")
            .is_err());
        ring.add("k", KeyAlgorithm::RS256, Utc::now(), &rsa)
            .unwrap();
        assert!(ring
            .add("k", KeyAlgorithm::RS256, Utc::now(), &rsa)
            .is_err());
        assert!(ring.jws_sign("[1]", None).is_err());
    }

    fn key_config(sources: &str) -> KeyConfig {
        serde_json::from_str(&format!(
            r#"{{"kid": "k", "alg": "ES256", "active_from": "2026-01-01T00:00:00Z"{sources}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn a_key_has_exactly_one_source() {
        let tenant = Uuid::new_v4();
        let file = r#", "private_key_file": "/keys/k.pem""#;
        let secret = format!(r#", "private_key_secret": {{"tenant_id": "{tenant}", "key": "s"}}"#);
        assert_eq!(
            key_config(file).source().unwrap(),
            KeySource::File(PathBuf::from("/keys/k.pem"))
        );
        assert_eq!(
            key_config(&secret).source().unwrap(),
            KeySource::Secret(SecretRef {
                tenant_id: tenant,
                election_event_id: None,
                key: "s".to_string()
            })
        );
        assert!(key_config("").source().is_err());
        assert!(key_config(&format!("{file}{secret}")).source().is_err());
    }

    #[tokio::test]
    async fn a_key_in_the_secrets_needs_a_database() {
        let secret = format!(
            r#", "private_key_secret": {{"tenant_id": "{}", "key": "s"}}"#,
            Uuid::new_v4()
        );
        let error = KeyRing::load(&[key_config(&secret)], &SecretStore::unavailable())
            .await
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains("database"));
    }

    #[test]
    fn generated_keys_load_and_their_secret_names_differ_per_key() {
        for alg in [KeyAlgorithm::RS256, KeyAlgorithm::ES256] {
            let pem = generate_private_key(alg, KeySize::Rsa2048).unwrap();
            KeyRing::default().add("k", alg, Utc::now(), &pem).unwrap();
        }
        let (tenant, event) = (Uuid::new_v4(), Uuid::new_v4());
        let first = SecretRef::for_key(tenant, event, "plugin", "2026-01");
        let second = SecretRef::for_key(tenant, event, "plugin", "2026-02");
        assert_ne!(first.key, second.key);
        assert_eq!(first.election_event_id, Some(event));
    }
}
