// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Members' signing keys that a signing service holds for them. The
//! platform keeps each key only as the service handed it out, wrapped, with
//! its public point ([`SigningMemberKeyRow`]). The service signs with it
//! when the platform asks, and the platform checks every signature against
//! the member's point before it uses it.
//!
//! A member signs with their key only right after a `gold-mfa` step-up
//! sign-in ([`MemberLogin`]).

use super::log::Actor;
use super::server_keys::{ServerKey, P256_POINT_BYTES};
use super::staff_certificates::cancel_for_revocation;
use super::{SigningError, SigningResult};
use crate::postgres::signing::{
    disable_signing_member_key, get_signing_member_key, insert_signing_member_key,
    lock_signing_event, lock_signing_member_key_for_update, waiting_requests_signed_by_member_key,
    SigningMemberKeyRow, SigningRequestRow,
};
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use openssl::bn::{BigNum, BigNumContext};
use openssl::ec::{EcGroup, EcKey, EcPoint};
use openssl::ecdsa::EcdsaSig;
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::{PKey, Public};
use openssl::sign::Verifier;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::signing::MemberKeyStatus;
use sequent_core::types::permissions::Permissions;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use strum_macros::Display;
use uuid::Uuid;

/// The signing service's URL.
pub const SIGNING_HSM_URL: &str = "SIGNING_HSM_URL";
/// The PEM file of the CA that issued the signing service's certificate.
pub const SIGNING_HSM_CA: &str = "SIGNING_HSM_CA";
/// The PEM file of the platform's client certificate.
pub const SIGNING_HSM_CLIENT_CERT: &str = "SIGNING_HSM_CLIENT_CERT";
/// The PEM file of the platform's PKCS#8 client key.
pub const SIGNING_HSM_CLIENT_KEY: &str = "SIGNING_HSM_CLIENT_KEY";

/// The names of the settings that give an HSM service's URL and the files of
/// its CA and of the platform's client certificate and key.
pub struct HsmServiceSettings {
    pub url: &'static str,
    pub ca: &'static str,
    pub client_cert: &'static str,
    pub client_key: &'static str,
}

/// The settings of the service that holds the members' signing keys.
pub const SIGNING_HSM: HsmServiceSettings = HsmServiceSettings {
    url: SIGNING_HSM_URL,
    ca: SIGNING_HSM_CA,
    client_cert: SIGNING_HSM_CLIENT_CERT,
    client_key: SIGNING_HSM_CLIENT_KEY,
};

const CREATE_PATH: &str = "/v1/member-keys/create";
const SIGN_PATH: &str = "/v1/member-keys/sign";
const DESCRIBE_PATH: &str = "/v1/keys/describe";
const KEY_SIGN_PATH: &str = "/v1/sign";
/// A tenant's staff certificate issuer key is this prefix and the tenant's
/// id.
pub const STAFF_CA_KEY_PREFIX: &str = "staff-ca/";
/// What the issuer key signs, as the signing service names it: a staff
/// certificate, or its own.
pub const STAFF_CERTIFICATE_PURPOSE: &str = "staff-certificate";
/// The state of the key version that signs.
const ACTIVE_KEY_VERSION: &str = "active";
const SERVICE_TIMEOUT: Duration = Duration::from_secs(30);
/// The length of a raw `r || s` P-256 signature.
const RAW_SIGNATURE_BYTES: usize = 64;

/// How long after signing in a member may sign with their server-held key.
pub const MEMBER_LOGIN_MAX_AGE_SECONDS: i64 = 300;
/// How far ahead of the server's clock a sign-in may seem to be.
pub const MEMBER_LOGIN_MAX_SKEW_SECONDS: i64 = 30;

/// What a member's key signs, as the signing service names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display)]
pub enum MemberKeyPurpose {
    /// A signing request's canonical payload.
    #[strum(serialize = "step-signing-approval")]
    Approval,
    /// A document the approved payload names by its SHA-256: a
    /// transmission's EML, or CMS signed attributes binding a PDF revision.
    #[strum(serialize = "step-signing-document")]
    Document,
    /// A PKCS#10 request for the member's own key.
    #[strum(serialize = "staff-certificate-request")]
    StaffCertificateRequest,
}

/// A member's new key, as the signing service handed it out.
#[derive(Clone, PartialEq, Eq)]
pub struct NewMemberKey {
    /// Uncompressed SEC1 P-256 point.
    pub public_point: Vec<u8>,
    pub wrapped_key: Vec<u8>,
}

/// The tenant's staff certificate issuer key, as the signing service
/// describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IssuerKey {
    /// The active version.
    pub version: u32,
    /// The active version's uncompressed SEC1 P-256 point.
    pub point: [u8; P256_POINT_BYTES],
}

/// A member's step-up token, as their sign-in to sign issued it: the
/// signing service certifies their key only with it.
#[derive(Clone, PartialEq, Eq)]
pub struct StepUpToken(String);

impl StepUpToken {
    pub fn new(token: impl Into<String>) -> Self {
        StepUpToken(token.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for StepUpToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StepUpToken(<redacted>)")
    }
}

/// The signing service that holds members' keys, and each tenant's staff
/// certificate issuer key that certifies them.
#[async_trait]
pub trait MemberKeyService: Send + Sync {
    /// Makes a key for `member`, which the service hands out wrapped.
    async fn create(&self, member: &str) -> Result<NewMemberKey>;

    /// ECDSA P-256 with SHA-256 of `message` by `key`, as raw `r || s`.
    async fn sign(
        &self,
        member: &str,
        purpose: MemberKeyPurpose,
        key: &SigningMemberKeyRow,
        message: &[u8],
        request_id: Option<&str>,
    ) -> Result<Vec<u8>>;

    /// The tenant's staff certificate issuer key.
    async fn issuer_key(&self, tenant_id: Uuid) -> Result<IssuerKey>;

    /// ECDSA P-256 with SHA-256 of a DER TBS certificate by `issuer`, as raw
    /// `r || s`. A member's certificate is signed only with the member's
    /// step-up token; the issuer's own, without one.
    async fn sign_certificate(
        &self,
        tenant_id: Uuid,
        issuer: &IssuerKey,
        tbs_certificate: &[u8],
        token: Option<&StepUpToken>,
    ) -> Result<Vec<u8>>;
}

/// The member's sign-in, as their token states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberLogin {
    pub acr: String,
    pub auth_time: Option<DateTime<Utc>>,
}

/// Why a sign-in doesn't let its member sign with their server-held key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display)]
#[strum(serialize_all = "kebab-case")]
pub enum LoginRefusal {
    /// Not signed in again at `gold-mfa`.
    NotMultiFactor,
    /// Signed in too long ago, or at a time still to come.
    Stale,
}

impl MemberLogin {
    pub fn from_claims(claims: &JwtClaims) -> Self {
        MemberLogin {
            acr: claims.acr.clone(),
            auth_time: claims
                .auth_time
                .and_then(|seconds| DateTime::<Utc>::from_timestamp(seconds, 0)),
        }
    }

    /// Whether the member signed in again at `gold-mfa` at most
    /// [`MEMBER_LOGIN_MAX_AGE_SECONDS`] before `now`.
    pub fn check(&self, now: DateTime<Utc>) -> Result<(), LoginRefusal> {
        if self.acr != Permissions::GOLD_MFA.to_string() {
            return Err(LoginRefusal::NotMultiFactor);
        }
        let auth_time = self.auth_time.ok_or(LoginRefusal::Stale)?;
        let age = (now - auth_time).num_seconds();
        if (-MEMBER_LOGIN_MAX_SKEW_SECONDS..=MEMBER_LOGIN_MAX_AGE_SECONDS).contains(&age) {
            Ok(())
        } else {
            Err(LoginRefusal::Stale)
        }
    }
}

fn public_key(point: &[u8]) -> Result<PKey<Public>> {
    if point.len() != P256_POINT_BYTES || point[0] != 0x04 {
        bail!("not an uncompressed P-256 point");
    }
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1)?;
    let mut context = BigNumContext::new()?;
    let point = EcPoint::from_bytes(&group, point, &mut context)?;
    let key = EcKey::from_public_key(&group, &point)?;
    key.check_key()?;
    Ok(PKey::from_ec_key(key)?)
}

/// Hex SHA-256 of the DER SubjectPublicKeyInfo of a P-256 point.
pub fn spki_sha256(point: &[u8]) -> Result<String> {
    let der = public_key(point)?.public_key_to_der()?;
    Ok(hex::encode(Sha256::digest(der)))
}

/// The DER ECDSA-Sig-Value of a raw `r || s` P-256 signature.
pub fn raw_to_der(raw: &[u8]) -> Result<Vec<u8>> {
    if raw.len() != RAW_SIGNATURE_BYTES {
        bail!("a P-256 signature of {} bytes", raw.len());
    }
    let (r, s) = raw.split_at(RAW_SIGNATURE_BYTES / 2);
    let signature =
        EcdsaSig::from_private_components(BigNum::from_slice(r)?, BigNum::from_slice(s)?)?;
    Ok(signature.to_der()?)
}

/// Whether `der` is `point`'s ECDSA P-256 signature of SHA-256 of `message`.
pub fn verifies(point: &[u8], message: &[u8], der: &[u8]) -> bool {
    let verified = || -> Result<bool> {
        let key = public_key(point)?;
        let mut verifier = Verifier::new(MessageDigest::sha256(), &key)?;
        verifier.update(message)?;
        Ok(verifier.verify(der)?)
    };
    verified().unwrap_or(false)
}

/// `key`'s DER signature of `message`, returned only once it verifies under
/// the member's point.
pub async fn sign_checked(
    service: &dyn MemberKeyService,
    member: &str,
    purpose: MemberKeyPurpose,
    key: &SigningMemberKeyRow,
    message: &[u8],
    request_id: Option<&str>,
) -> Result<Vec<u8>> {
    let raw = service
        .sign(member, purpose, key, message, request_id)
        .await?;
    let der = raw_to_der(&raw)?;
    if !verifies(&key.public_point, message, &der) {
        bail!("the signing service's signature does not verify under the member's key");
    }
    Ok(der)
}

/// `member`'s key in the tenant: the one stored, or a new one that `service`
/// makes and the platform stores.
pub async fn member_key(
    transaction: &Transaction<'_>,
    service: &dyn MemberKeyService,
    tenant_id: Uuid,
    member: &str,
) -> SigningResult<SigningMemberKeyRow> {
    if let Some(key) = get_signing_member_key(transaction, tenant_id, member).await? {
        return Ok(key);
    }
    let NewMemberKey {
        public_point,
        wrapped_key,
    } = service.create(member).await?;
    let spki = spki_sha256(&public_point)?;
    let inserted = insert_signing_member_key(
        transaction,
        tenant_id,
        member,
        &public_point,
        &spki,
        &wrapped_key,
    )
    .await?;
    match inserted {
        Some(key) => Ok(key),
        // Another signature made their key first.
        None => get_signing_member_key(transaction, tenant_id, member)
            .await?
            .ok_or_else(|| {
                SigningError::Conflict("The member's key changed while signing.".into())
            }),
    }
}

/// The longest reason an officer gives for disabling a member's key.
pub const MAX_DISABLE_REASON_CHARS: usize = 500;

/// What disabling a member's key did.
#[derive(Debug, Clone, PartialEq)]
pub enum DisableOutcome {
    /// Disabled now, with the waiting requests that counted its signatures
    /// and were cancelled.
    Disabled {
        key: SigningMemberKeyRow,
        cancelled_requests: Vec<SigningRequestRow>,
    },
    /// The member has no key in the tenant.
    NotFound,
    AlreadyDisabled(SigningMemberKeyRow),
}

/// Disables `member`'s server-held key: it signs nothing more, and each
/// waiting request that counts one of its signatures is cancelled, as for
/// a revoked certificate. The signing lock of every event with such a
/// request is taken before the key's row lock: when the key turns out to
/// have signed in another event meanwhile, the locks are taken again, in a
/// new savepoint, with that event too.
pub async fn disable_member_key(
    hasura_transaction: &mut Transaction<'_>,
    tenant_id: Uuid,
    member: &Actor,
    reason: &str,
    officer: &Actor,
    officer_name: Option<&str>,
) -> Result<DisableOutcome> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > MAX_DISABLE_REASON_CHARS {
        bail!("disabling a key needs a reason of at most {MAX_DISABLE_REASON_CHARS} characters");
    }
    let Some(target) =
        get_signing_member_key(hasura_transaction, tenant_id, &member.user_id).await?
    else {
        return Ok(DisableOutcome::NotFound);
    };
    let mut events: BTreeSet<Uuid> =
        waiting_requests_signed_by_member_key(hasura_transaction, tenant_id, target.id)
            .await?
            .into_iter()
            .map(|(event, _)| event)
            .collect();
    // Each round locks more events than the last, so this ends.
    loop {
        let savepoint = hasura_transaction
            .savepoint("disable_member_key")
            .await
            .context("Error starting the savepoint that disables the key")?;
        for event in &events {
            lock_signing_event(&savepoint, tenant_id, *event).await?;
        }
        let Some(current) =
            lock_signing_member_key_for_update(&savepoint, tenant_id, &member.user_id).await?
        else {
            return Ok(DisableOutcome::NotFound);
        };
        if current.status != MemberKeyStatus::Active {
            return Ok(DisableOutcome::AlreadyDisabled(current));
        }
        let signed =
            waiting_requests_signed_by_member_key(&savepoint, tenant_id, current.id).await?;
        if signed.iter().any(|(event, _)| !events.contains(event)) {
            savepoint
                .rollback()
                .await
                .context("Error releasing the locks to take them again")?;
            events.extend(signed.into_iter().map(|(event, _)| event));
            continue;
        }
        let key = disable_signing_member_key(
            &savepoint,
            tenant_id,
            current.id,
            &officer.user_id,
            officer_name,
            reason,
        )
        .await?
        .ok_or_else(|| anyhow!("The member's key changed while it was disabled"))?;
        let cause = format!(
            "the server-held key of {} that signed it was disabled",
            member.username
        );
        let mut cancelled_requests = vec![];
        for (event, request_id) in signed {
            if let Some(request) =
                cancel_for_revocation(&savepoint, tenant_id, event, request_id, officer, &cause)
                    .await?
            {
                cancelled_requests.push(request);
            }
        }
        savepoint
            .commit()
            .await
            .context("Error keeping the disabled key")?;
        return Ok(DisableOutcome::Disabled {
            key,
            cancelled_requests,
        });
    }
}

/// A member's key as a [`ServerKey`] that signs for one purpose.
pub struct MemberServerKey {
    service: Arc<dyn MemberKeyService>,
    member: String,
    key: SigningMemberKeyRow,
    point: [u8; P256_POINT_BYTES],
    purpose: MemberKeyPurpose,
    request_id: Option<String>,
}

impl MemberServerKey {
    pub fn new(
        service: Arc<dyn MemberKeyService>,
        member: &str,
        key: SigningMemberKeyRow,
        purpose: MemberKeyPurpose,
        request_id: Option<String>,
    ) -> Result<Self> {
        let point = key
            .public_point
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("the member's key is not a P-256 point"))?;
        Ok(MemberServerKey {
            service,
            member: member.to_owned(),
            key,
            point,
            purpose,
            request_id,
        })
    }
}

#[async_trait]
impl ServerKey for MemberServerKey {
    fn public_point(&self) -> [u8; P256_POINT_BYTES] {
        self.point
    }

    async fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        sign_checked(
            self.service.as_ref(),
            &self.member,
            self.purpose,
            &self.key,
            message,
            self.request_id.as_deref(),
        )
        .await
    }
}

#[derive(Serialize)]
struct CreateBody<'a> {
    member: &'a str,
}

#[derive(Deserialize)]
struct CreatedBody {
    public_key: String,
    wrapped: String,
}

#[derive(Serialize)]
struct SignBody<'a> {
    member: &'a str,
    purpose: String,
    public_key: String,
    wrapped: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<&'a str>,
}

#[derive(Deserialize)]
struct SignedBody {
    signature: String,
}

#[derive(Serialize)]
struct KeyRefBody {
    key_id: String,
}

#[derive(Deserialize)]
struct KeyVersionBody {
    version: u32,
    state: String,
    /// Hex of the uncompressed P-256 point.
    public_key: String,
}

#[derive(Deserialize)]
struct KeyRecordBody {
    versions: Vec<KeyVersionBody>,
}

#[derive(Serialize)]
struct KeySignBody<'a> {
    key_id: String,
    purpose: &'a str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    official_token: Option<&'a str>,
    key_version: u32,
}

fn issuer_key_id(tenant_id: Uuid) -> String {
    format!("{STAFF_CA_KEY_PREFIX}{tenant_id}")
}

/// The signing service over HTTPS, with the platform's client certificate.
pub struct HttpMemberKeyService {
    base: String,
    client: reqwest::Client,
}

impl HttpMemberKeyService {
    /// The service [`SIGNING_HSM_URL`] names, or `None` when it is unset
    /// or blank.
    pub fn from_env() -> Result<Option<Self>> {
        Self::from_settings(&SIGNING_HSM)
    }

    /// The service `settings.url` names, or `None` when it is unset or
    /// blank.
    pub fn from_settings(settings: &HsmServiceSettings) -> Result<Option<Self>> {
        let url_name = settings.url;
        let Some(url) = std::env::var(url_name)
            .ok()
            .filter(|url| !url.trim().is_empty())
        else {
            return Ok(None);
        };
        let base = reqwest::Url::parse(&url).with_context(|| format!("{url_name} is not a URL"))?;
        if base.scheme() != "https" {
            bail!("{url_name} is not an https URL");
        }
        let read = |name: &str| -> Result<Vec<u8>> {
            let path = std::env::var(name).with_context(|| format!("{name} is not set"))?;
            std::fs::read(&path).with_context(|| format!("Error reading {name}"))
        };
        let roots = reqwest::Certificate::from_pem_bundle(&read(settings.ca)?)
            .context("Error reading the signing service's CA")?;
        if roots.is_empty() {
            bail!("{} has no certificates", settings.ca);
        }
        let mut identity = read(settings.client_cert)?;
        identity.push(b'\n');
        identity.extend(read(settings.client_key)?);
        let identity = reqwest::Identity::from_pem(&identity)
            .map_err(|_| anyhow!("the client certificate and key cannot be used"))?;
        let mut builder = reqwest::Client::builder()
            .use_rustls_tls()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .tls_built_in_root_certs(false)
            .identity(identity)
            .timeout(SERVICE_TIMEOUT);
        for root in roots {
            builder = builder.add_root_certificate(root);
        }
        let client = builder
            .build()
            .context("Error making the signing service's client")?;
        Ok(Some(HttpMemberKeyService {
            base: url.trim_end_matches('/').to_owned(),
            client,
        }))
    }

    pub(crate) async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T> {
        let response = self
            .client
            .post(format!("{}{path}", self.base))
            .json(body)
            .send()
            .await
            .map_err(|error| {
                anyhow!(
                    "the signing service did not answer: {}",
                    error.without_url()
                )
            })?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            bail!("the signing service refused ({status}): {text}");
        }
        response
            .json()
            .await
            .context("the signing service's answer is unreadable")
    }
}

#[async_trait]
impl MemberKeyService for HttpMemberKeyService {
    async fn create(&self, member: &str) -> Result<NewMemberKey> {
        let created: CreatedBody = self.post(CREATE_PATH, &CreateBody { member }).await?;
        Ok(NewMemberKey {
            public_point: BASE64.decode(created.public_key).context("public_key")?,
            wrapped_key: BASE64.decode(created.wrapped).context("wrapped")?,
        })
    }

    async fn sign(
        &self,
        member: &str,
        purpose: MemberKeyPurpose,
        key: &SigningMemberKeyRow,
        message: &[u8],
        request_id: Option<&str>,
    ) -> Result<Vec<u8>> {
        let body = SignBody {
            member,
            purpose: purpose.to_string(),
            public_key: BASE64.encode(&key.public_point),
            wrapped: BASE64.encode(&key.wrapped_key),
            message: BASE64.encode(message),
            request_id,
        };
        let signed: SignedBody = self.post(SIGN_PATH, &body).await?;
        BASE64.decode(signed.signature).context("signature")
    }

    async fn issuer_key(&self, tenant_id: Uuid) -> Result<IssuerKey> {
        let record: KeyRecordBody = self
            .post(
                DESCRIBE_PATH,
                &KeyRefBody {
                    key_id: issuer_key_id(tenant_id),
                },
            )
            .await?;
        let active = record
            .versions
            .into_iter()
            .filter(|version| version.state == ACTIVE_KEY_VERSION)
            .max_by_key(|version| version.version)
            .ok_or_else(|| anyhow!("the tenant's issuer key has no active version"))?;
        let point = hex::decode(&active.public_key)
            .ok()
            .and_then(|point| <[u8; P256_POINT_BYTES]>::try_from(point).ok())
            .ok_or_else(|| anyhow!("the tenant's issuer key is not a P-256 point"))?;
        Ok(IssuerKey {
            version: active.version,
            point,
        })
    }

    async fn sign_certificate(
        &self,
        tenant_id: Uuid,
        issuer: &IssuerKey,
        tbs_certificate: &[u8],
        token: Option<&StepUpToken>,
    ) -> Result<Vec<u8>> {
        let body = KeySignBody {
            key_id: issuer_key_id(tenant_id),
            purpose: STAFF_CERTIFICATE_PURPOSE,
            message: BASE64.encode(tbs_certificate),
            official_token: token.map(StepUpToken::as_str),
            key_version: issuer.version,
        };
        let signed: SignedBody = self.post(KEY_SIGN_PATH, &body).await?;
        BASE64.decode(signed.signature).context("signature")
    }
}

static HTTP_SERVICE: OnceLock<Arc<HttpMemberKeyService>> = OnceLock::new();

/// The signing service the environment names, made once; `None` when the
/// environment names none.
pub fn configured_service() -> Result<Option<Arc<dyn MemberKeyService>>> {
    if let Some(service) = HTTP_SERVICE.get() {
        return Ok(Some(service.clone()));
    }
    let Some(service) = HttpMemberKeyService::from_env()? else {
        return Ok(None);
    };
    Ok(Some(HTTP_SERVICE.get_or_init(|| Arc::new(service)).clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;
    use openssl::ec::PointConversionForm;
    use openssl::pkey::Private;
    use openssl::sign::Signer;

    fn keypair() -> (EcKey<Private>, Vec<u8>) {
        let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
        let key = EcKey::generate(&group).unwrap();
        let mut context = BigNumContext::new().unwrap();
        let point = key
            .public_key()
            .to_bytes(&group, PointConversionForm::UNCOMPRESSED, &mut context)
            .unwrap();
        (key, point)
    }

    fn der_signature(key: &EcKey<Private>, message: &[u8]) -> Vec<u8> {
        let pkey = PKey::from_ec_key(key.clone()).unwrap();
        let mut signer = Signer::new(MessageDigest::sha256(), &pkey).unwrap();
        signer.update(message).unwrap();
        signer.sign_to_vec().unwrap()
    }

    fn raw_of(der: &[u8]) -> Vec<u8> {
        let signature = EcdsaSig::from_der(der).unwrap();
        let mut raw = signature.r().to_vec_padded(32).unwrap();
        raw.extend(signature.s().to_vec_padded(32).unwrap());
        raw
    }

    #[test]
    fn a_raw_signature_verifies_as_der_under_its_point_only() {
        let (key, point) = keypair();
        let (_, other) = keypair();
        let message = b"canonical payload";
        let raw = raw_of(&der_signature(&key, message));
        let der = raw_to_der(&raw).unwrap();
        assert!(verifies(&point, message, &der));
        assert!(!verifies(&other, message, &der));
        assert!(!verifies(&point, b"another payload", &der));
        assert!(!verifies(&point[..33], message, &der));
        assert!(raw_to_der(&raw[..63]).is_err());
        assert!(raw_to_der(&[]).is_err());
    }

    #[test]
    fn a_points_spki_hash_is_its_der_keys() {
        let (key, point) = keypair();
        let der = PKey::from_ec_key(key).unwrap().public_key_to_der().unwrap();
        assert_eq!(
            spki_sha256(&point).unwrap(),
            hex::encode(Sha256::digest(der))
        );
        let mut off_curve = point.clone();
        off_curve[64] ^= 1;
        assert!(spki_sha256(&off_curve).is_err());
        assert!(spki_sha256(&point[..64]).is_err());
    }

    fn login(acr: &str, age: Option<i64>, now: DateTime<Utc>) -> MemberLogin {
        MemberLogin {
            acr: acr.to_owned(),
            auth_time: age.map(|seconds| now - ChronoDuration::seconds(seconds)),
        }
    }

    #[test]
    fn only_a_recent_gold_mfa_sign_in_signs() {
        let now = Utc::now();
        let gold = Permissions::GOLD_MFA.to_string();
        for age in [
            0,
            1,
            MEMBER_LOGIN_MAX_AGE_SECONDS,
            -MEMBER_LOGIN_MAX_SKEW_SECONDS,
        ] {
            assert_eq!(login(&gold, Some(age), now).check(now), Ok(()), "{age}");
        }
        let refused = [
            (login("1", Some(0), now), LoginRefusal::NotMultiFactor),
            (login("", Some(0), now), LoginRefusal::NotMultiFactor),
            (login(&gold, None, now), LoginRefusal::Stale),
            (
                login(&gold, Some(MEMBER_LOGIN_MAX_AGE_SECONDS + 1), now),
                LoginRefusal::Stale,
            ),
            (
                login(&gold, Some(-MEMBER_LOGIN_MAX_SKEW_SECONDS - 1), now),
                LoginRefusal::Stale,
            ),
        ];
        for (login, refusal) in refused {
            assert_eq!(login.check(now), Err(refusal), "{login:?}");
        }
    }

    struct Fake {
        key: EcKey<Private>,
        point: Vec<u8>,
        answer_with_another_key: bool,
        asked: std::sync::Mutex<Vec<MemberKeyPurpose>>,
    }

    impl Fake {
        fn new(key: EcKey<Private>, point: &[u8], answer_with_another_key: bool) -> Self {
            Fake {
                key,
                point: point.to_vec(),
                answer_with_another_key,
                asked: Default::default(),
            }
        }
    }

    #[async_trait]
    impl MemberKeyService for Fake {
        async fn create(&self, _member: &str) -> Result<NewMemberKey> {
            Ok(NewMemberKey {
                public_point: self.point.clone(),
                wrapped_key: vec![1, 2, 3],
            })
        }

        async fn sign(
            &self,
            _member: &str,
            purpose: MemberKeyPurpose,
            _key: &SigningMemberKeyRow,
            message: &[u8],
            _request_id: Option<&str>,
        ) -> Result<Vec<u8>> {
            self.asked.lock().unwrap().push(purpose);
            let key = if self.answer_with_another_key {
                keypair().0
            } else {
                self.key.clone()
            };
            Ok(raw_of(&der_signature(&key, message)))
        }

        async fn issuer_key(&self, _tenant_id: Uuid) -> Result<IssuerKey> {
            bail!("no issuer key")
        }

        async fn sign_certificate(
            &self,
            _tenant_id: Uuid,
            _issuer: &IssuerKey,
            _tbs_certificate: &[u8],
            _token: Option<&StepUpToken>,
        ) -> Result<Vec<u8>> {
            bail!("no issuer key")
        }
    }

    fn row(point: &[u8]) -> SigningMemberKeyRow {
        SigningMemberKeyRow {
            id: uuid::Uuid::new_v4(),
            tenant_id: uuid::Uuid::new_v4(),
            user_id: "member".into(),
            public_point: point.to_vec(),
            spki_sha256: spki_sha256(point).unwrap(),
            wrapped_key: vec![1, 2, 3],
            created_at: Utc::now(),
            status: MemberKeyStatus::Active,
            disabled_at: None,
            disabled_by: None,
            disabled_by_name: None,
            disabled_reason: None,
            certificate: None,
        }
    }

    #[test]
    fn purposes_are_named_as_the_signing_service_names_them() {
        let names = [
            (MemberKeyPurpose::Approval, "step-signing-approval"),
            (MemberKeyPurpose::Document, "step-signing-document"),
            (
                MemberKeyPurpose::StaffCertificateRequest,
                "staff-certificate-request",
            ),
        ];
        for (purpose, name) in names {
            assert_eq!(purpose.to_string(), name);
        }
    }

    #[tokio::test]
    async fn a_member_key_signs_as_a_server_key_only_with_its_own_signature() {
        let (key, point) = keypair();
        let honest = Arc::new(Fake::new(key.clone(), &point, false));
        for purpose in [
            MemberKeyPurpose::Document,
            MemberKeyPurpose::StaffCertificateRequest,
        ] {
            let server_key =
                MemberServerKey::new(honest.clone(), "member", row(&point), purpose, None).unwrap();
            assert_eq!(server_key.public_point().to_vec(), point);
            let der = server_key.sign(b"signed attributes").await.unwrap();
            assert!(verifies(&point, b"signed attributes", &der));
        }
        assert_eq!(
            *honest.asked.lock().unwrap(),
            vec![
                MemberKeyPurpose::Document,
                MemberKeyPurpose::StaffCertificateRequest
            ]
        );

        let lying = Fake::new(key, &point, true);
        let refused = sign_checked(
            &lying,
            "member",
            MemberKeyPurpose::Approval,
            &row(&point),
            b"payload",
            None,
        )
        .await;
        assert!(refused.is_err());
        let mut short = row(&point);
        short.public_point.truncate(33);
        assert!(MemberServerKey::new(
            Arc::new(lying),
            "member",
            short,
            MemberKeyPurpose::Document,
            None
        )
        .is_err());
    }
}
