// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The signing keys of a tenant's vote notifications. A key has an
//! `active_from`: the newest key whose time has come signs, so a new key can
//! be configured, and its public key handed over, ahead of its first use.
//! The operator creates the key pair outside the platform and imports the
//! private key, which is kept in the platform's secrets
//! (`sequent_backend.secret`, encrypted with the master secret of the
//! configured secrets backend), under a name made of the tenant and the key
//! ID.

use crate::services::vault;
use anyhow::{anyhow, bail, Context, Result};
use aws_lc_rs::encoding::AsDer;
use aws_lc_rs::error::KeyRejected;
use aws_lc_rs::signature::KeyPair as _;
use base64::engine::general_purpose;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use strum_macros::{Display, EnumString};
use tracing::{instrument, warn};
use uuid::Uuid;
use x509_parser::pem::parse_x509_pem;

const PKCS8_PEM_TAG: &str = "PRIVATE KEY";
const PKCS1_PEM_TAG: &str = "RSA PRIVATE KEY";
const SPKI_PEM_TAG: &str = "PUBLIC KEY";
const SECRET_KEY_PREFIX: &str = "vote_notification_signing_key";
/// The smallest RSA modulus accepted, in bits.
const MIN_RSA_BITS: usize = 2048;
/// How the RSA library names the size limits it refuses keys for.
const REJECTED_TOO_SMALL: &str = "TooSmall";
const REJECTED_TOO_LARGE: &str = "TooLarge";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString)]
pub enum KeyAlgorithm {
    RS256,
}

impl From<KeyAlgorithm> for Algorithm {
    fn from(algorithm: KeyAlgorithm) -> Self {
        match algorithm {
            KeyAlgorithm::RS256 => Algorithm::RS256,
        }
    }
}

/// A key as the tenant's settings name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyConfig {
    pub kid: String,
    pub alg: KeyAlgorithm,
    pub active_from: DateTime<Utc>,
}

/// The name of the secret that holds the private key `kid` of a tenant.
/// Secret names are unique across the platform.
pub(super) fn secret_name(tenant_id: &Uuid, kid: &str) -> String {
    format!("{SECRET_KEY_PREFIX}-{tenant_id}-{kid}")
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

/// Characters in a line of PEM.
const PEM_LINE_LENGTH: usize = 64;

/// PEM as OpenSSL writes it.
fn encode_pem(tag: &str, der: &[u8]) -> String {
    let encoded = general_purpose::STANDARD.encode(der);
    let mut pem = format!("-----BEGIN {tag}-----\n");
    for line in encoded.as_bytes().chunks(PEM_LINE_LENGTH) {
        pem.push_str(&String::from_utf8_lossy(line));
        pem.push('\n');
    }
    pem.push_str(&format!("-----END {tag}-----\n"));
    pem
}

/// The tag and the contents of a PEM text. The error never quotes the text.
fn parse_pem(pem: &str) -> Result<(String, Vec<u8>)> {
    let (_, parsed) = parse_x509_pem(pem.as_bytes()).map_err(|_| anyhow!("The key is not PEM"))?;
    Ok((parsed.label, parsed.contents))
}

#[derive(Default)]
pub(super) struct KeyRing {
    keys: Vec<SigningKey>,
}

impl KeyRing {
    /// Reads the configured keys of the tenant from the secrets. A key that
    /// cannot be read is left out with a warning, so that a key entry added
    /// before its key is imported, a mistyped `kid` or a removed secret does
    /// not stop the other keys from signing: signing fails only when no
    /// active key was read.
    #[instrument(skip(transaction, configs))]
    pub(super) async fn load(
        transaction: &Transaction<'_>,
        tenant_id: &Uuid,
        configs: &[KeyConfig],
    ) -> Self {
        let mut ring = Self::default();
        for config in configs {
            if let Err(err) = ring.load_key(transaction, tenant_id, config).await {
                warn!(kid = %config.kid, "Vote notification key left out: {err:#}");
            }
        }
        ring
    }

    /// Reads the keys of settings that are about to be saved. A key that
    /// cannot be read is an error unless `stored`, the keys saved before, has
    /// it: a key that has lost its secret is left out, as in [`Self::load`],
    /// and stops neither the other settings from being changed nor the
    /// notifications from being turned off. A key ID used twice is always an
    /// error.
    #[instrument(skip(transaction, configs, stored), err)]
    pub(super) async fn load_to_save(
        transaction: &Transaction<'_>,
        tenant_id: &Uuid,
        configs: &[KeyConfig],
        stored: &[KeyConfig],
    ) -> Result<Self> {
        let mut ring = Self::default();
        let mut kids = HashSet::new();
        for config in configs {
            if !kids.insert(&config.kid) {
                bail!("Key ID {} is configured twice", config.kid);
            }
            match ring.load_key(transaction, tenant_id, config).await {
                Err(err) if stored.contains(config) => {
                    warn!(kid = %config.kid, "Vote notification key left out: {err:#}");
                }
                loaded => loaded.with_context(|| format!("Error loading key {}", config.kid))?,
            }
        }
        Ok(ring)
    }

    async fn load_key(
        &mut self,
        transaction: &Transaction<'_>,
        tenant_id: &Uuid,
        config: &KeyConfig,
    ) -> Result<()> {
        let pem = vault::read_secret(
            transaction,
            &tenant_id.to_string(),
            None,
            &secret_name(tenant_id, &config.kid),
        )
        .await
        .context("Error reading the key from the secrets")?
        .ok_or_else(|| anyhow!("The key is not in the secrets"))?;
        self.add(&config.kid, config.alg, config.active_from, &pem)
    }

    fn add(
        &mut self,
        kid: &str,
        alg: KeyAlgorithm,
        active_from: DateTime<Utc>,
        private_key_pem: &str,
    ) -> Result<()> {
        if self.keys.iter().any(|key| key.kid == kid) {
            bail!("Key ID {kid} is configured twice");
        }
        let (tag, contents) = parse_pem(private_key_pem)?;
        if tag != PKCS8_PEM_TAG {
            bail!("The key must be PKCS#8 (-----BEGIN {PKCS8_PEM_TAG}-----)");
        }
        let (encoding, public_key_der) = match alg {
            KeyAlgorithm::RS256 => {
                let pair = aws_lc_rs::rsa::KeyPair::from_pkcs8(&contents)
                    .map_err(|err| anyhow!("Not an RSA key: {err}"))?;
                let public =
                    AsDer::<aws_lc_rs::encoding::PublicKeyX509Der>::as_der(pair.public_key())
                        .map_err(|err| anyhow!("Error encoding the public key: {err}"))?;
                (
                    EncodingKey::from_rsa_pem(private_key_pem.as_bytes())?,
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

    fn jws_sign_at(&self, payload: &str, typ: Option<&str>, now: DateTime<Utc>) -> Result<String> {
        let key = self.active(now)?;
        let payload: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(payload).context("The payload to sign is not a JSON object")?;
        let mut header = Header::new(key.alg.into());
        header.typ = typ.map(str::to_string);
        header.kid = Some(key.kid.clone());
        Ok(jsonwebtoken::encode(&header, &payload, &key.encoding)?)
    }

    /// A compact JWS of `payload`, a JSON object, signed with the active key.
    pub(super) fn jws_sign(&self, payload: &str, typ: Option<&str>) -> Result<String> {
        self.jws_sign_at(payload, typ, Utc::now())
    }

    pub(super) fn public_keys(&self) -> Vec<PublicKey> {
        self.keys
            .iter()
            .map(|key| PublicKey {
                kid: key.kid.clone(),
                alg: key.alg,
                active_from: key.active_from,
                pem: encode_pem(SPKI_PEM_TAG, &key.public_key_der),
                sha256: hex::encode(Sha256::digest(&key.public_key_der)),
            })
            .collect()
    }
}

/// A private key to import, held as the PKCS#8 PEM the secrets store. Its
/// `Debug` does not show the key.
pub struct PrivateKey {
    pkcs8_pem: String,
}

impl std::fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrivateKey(..)")
    }
}

/// Why the RSA library refused a key, without the key.
fn rejected(error: KeyRejected) -> anyhow::Error {
    match error.description_() {
        REJECTED_TOO_SMALL => anyhow!("The RSA key must have at least {MIN_RSA_BITS} bits"),
        REJECTED_TOO_LARGE => anyhow!("The RSA key is too large"),
        reason => anyhow!("Not an RSA private key ({reason})"),
    }
}

impl PrivateKey {
    /// Reads a private key in PEM: PKCS#8 (`BEGIN PRIVATE KEY`) or, for RSA,
    /// PKCS#1 (`BEGIN RSA PRIVATE KEY`). An RSA key must have at least
    /// 2048 bits. Errors never quote the key.
    pub fn from_pem(alg: KeyAlgorithm, pem: &str) -> Result<Self> {
        let (tag, contents) = parse_pem(pem)?;
        let der = match alg {
            KeyAlgorithm::RS256 => {
                let pair = match tag.as_str() {
                    PKCS8_PEM_TAG => aws_lc_rs::rsa::KeyPair::from_pkcs8(&contents),
                    PKCS1_PEM_TAG => aws_lc_rs::rsa::KeyPair::from_der(&contents),
                    tag => bail!(
                        "The key must be PKCS#8 (-----BEGIN {PKCS8_PEM_TAG}-----) or \
                         PKCS#1 (-----BEGIN {PKCS1_PEM_TAG}-----), not {tag}"
                    ),
                }
                .map_err(rejected)?;
                AsDer::<aws_lc_rs::encoding::Pkcs8V1Der>::as_der(&pair)
                    .map_err(|err| anyhow!("Error encoding the key: {err}"))?
                    .as_ref()
                    .to_vec()
            }
        };
        Ok(Self {
            pkcs8_pem: encode_pem(PKCS8_PEM_TAG, &der),
        })
    }

    /// The public key of this private key under the entry `config`.
    fn public_key(&self, config: &KeyConfig) -> Result<PublicKey> {
        let mut ring = KeyRing::default();
        ring.add(&config.kid, config.alg, config.active_from, &self.pkcs8_pem)?;
        ring.public_keys()
            .pop()
            .ok_or_else(|| anyhow!("The key was not loaded"))
    }
}

/// Whether the tenant already has a private key called `kid`.
#[instrument(skip(transaction), err)]
pub async fn exists(transaction: &Transaction<'_>, tenant_id: &Uuid, kid: &str) -> Result<bool> {
    let secret = vault::read_secret(
        transaction,
        &tenant_id.to_string(),
        None,
        &secret_name(tenant_id, kid),
    )
    .await
    .with_context(|| format!("Error reading key {kid} from the secrets"))?;
    Ok(secret.is_some())
}

/// Stores `key`, the private key `config` names, in the secrets and returns
/// its public key. The secrets refuse a name they already hold, so a signing
/// key is never replaced under the same key ID.
#[instrument(skip(transaction, config, key), fields(kid = %config.kid), err)]
pub async fn store(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    config: &KeyConfig,
    key: &PrivateKey,
) -> Result<PublicKey> {
    let public_key = key.public_key(config)?;
    vault::save_secret(
        transaction,
        &tenant_id.to_string(),
        None,
        &secret_name(tenant_id, &config.kid),
        &key.pkcs8_pem,
    )
    .await
    .with_context(|| format!("Error storing key {} in the secrets", config.kid))?;
    Ok(public_key)
}

/// Keys generated for tests.
#[cfg(test)]
pub(super) mod testing {
    use super::*;

    /// A new private key as PKCS#8 PEM, with the smallest RSA modulus
    /// accepted to be quick.
    pub fn generate(alg: KeyAlgorithm) -> String {
        let der = match alg {
            KeyAlgorithm::RS256 => {
                let pair =
                    aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048).unwrap();
                AsDer::<aws_lc_rs::encoding::Pkcs8V1Der>::as_der(&pair)
                    .unwrap()
                    .as_ref()
                    .to_vec()
            }
        };
        encode_pem(PKCS8_PEM_TAG, &der)
    }

    /// A new private key, read as an import reads it.
    pub fn private_key(alg: KeyAlgorithm) -> PrivateKey {
        PrivateKey::from_pem(alg, &generate(alg)).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use jsonwebtoken::{decode, decode_header, DecodingKey, Validation};
    use openssl::ec::{EcGroup, EcKey};
    use openssl::nid::Nid;
    use openssl::pkey::PKey;
    use openssl::rsa::Rsa;

    fn verify(jws: &str, key: &PublicKey) -> serde_json::Value {
        let decoding = DecodingKey::from_rsa_pem(key.pem.as_bytes()).unwrap();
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
        for alg in [KeyAlgorithm::RS256] {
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
        let alg = KeyAlgorithm::RS256;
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
            .add("k", KeyAlgorithm::RS256, Utc::now(), "not a key")
            .is_err());
        ring.add("k", KeyAlgorithm::RS256, Utc::now(), &rsa)
            .unwrap();
        assert!(ring
            .add("k", KeyAlgorithm::RS256, Utc::now(), &rsa)
            .is_err());
        assert!(ring.jws_sign("[1]", None).is_err());
    }

    #[test]
    fn secret_names_differ_per_key_and_tenant() {
        let tenant = Uuid::new_v4();
        assert_ne!(
            secret_name(&tenant, "2026-01"),
            secret_name(&tenant, "2026-02")
        );
        assert_ne!(secret_name(&tenant, "k"), secret_name(&Uuid::new_v4(), "k"));
    }

    fn config() -> KeyConfig {
        KeyConfig {
            kid: "k".to_string(),
            alg: KeyAlgorithm::RS256,
            active_from: Utc::now(),
        }
    }

    fn import(pem: &[u8]) -> Result<PrivateKey> {
        PrivateKey::from_pem(KeyAlgorithm::RS256, std::str::from_utf8(pem).unwrap())
    }

    fn error(pem: &[u8]) -> String {
        format!("{:#}", import(pem).unwrap_err())
    }

    #[test]
    fn imports_an_rsa_key_in_pkcs8_or_pkcs1_and_reports_its_public_key() {
        let rsa = Rsa::generate(3072).unwrap();
        let pkey = PKey::from_rsa(rsa.clone()).unwrap();
        let spki = pkey.public_key_to_der().unwrap();
        for pem in [
            pkey.private_key_to_pem_pkcs8().unwrap(),
            rsa.private_key_to_pem().unwrap(),
        ] {
            let key = import(&pem).unwrap();
            assert!(key.pkcs8_pem.starts_with("-----BEGIN PRIVATE KEY-----\n"));
            let public = key.public_key(&config()).unwrap();
            assert_eq!(
                public.pem.as_bytes(),
                pkey.public_key_to_pem().unwrap().as_slice()
            );
            assert_eq!(public.sha256, hex::encode(Sha256::digest(&spki)));
            let mut ring = KeyRing::default();
            ring.add("k", KeyAlgorithm::RS256, Utc::now(), &key.pkcs8_pem)
                .unwrap();
            assert_eq!(
                verify(&ring.jws_sign(r#"{"a": 1}"#, None).unwrap(), &public),
                serde_json::json!({"a": 1})
            );
        }
    }

    #[test]
    fn refuses_what_is_not_an_rsa_key_of_2048_bits_or_more() {
        assert_eq!(error(b"not a key"), "The key is not PEM");
        assert!(
            error(b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n")
                .starts_with("Not an RSA private key")
        );

        let ec =
            EcKey::generate(&EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap()).unwrap();
        assert!(error(
            &PKey::from_ec_key(ec.clone())
                .unwrap()
                .private_key_to_pem_pkcs8()
                .unwrap()
        )
        .starts_with("Not an RSA private key"));
        assert!(error(&ec.private_key_to_pem().unwrap()).contains("not EC PRIVATE KEY"));

        let small = Rsa::generate(1024).unwrap();
        for pem in [
            PKey::from_rsa(small.clone())
                .unwrap()
                .private_key_to_pem_pkcs8()
                .unwrap(),
            small.private_key_to_pem().unwrap(),
        ] {
            assert_eq!(error(&pem), "The RSA key must have at least 2048 bits");
        }

        let public = PKey::from_rsa(Rsa::generate(2048).unwrap())
            .unwrap()
            .public_key_to_pem()
            .unwrap();
        assert!(error(&public).contains("not PUBLIC KEY"));
    }

    #[test]
    fn errors_and_debug_never_show_the_key() {
        let pem = testing::generate(KeyAlgorithm::RS256);
        let body: String = pem.lines().nth(1).unwrap().to_string();
        let key = import(pem.as_bytes()).unwrap();
        assert_eq!(format!("{key:?}"), "PrivateKey(..)");
        let broken = pem.replace(&body, &body[..body.len() / 2]);
        let message = format!("{:#}", import(broken.as_bytes()).unwrap_err());
        assert!(!message.contains(&body[..16]), "{message}");
    }
}
