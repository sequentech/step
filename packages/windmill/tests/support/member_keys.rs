// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Members' server-held keys in the signing tests: a key service that keeps
//! its keys and each tenant's issuer key in memory, a `gold-mfa` sign-in
//! and a server-held signature.
//! A test that includes it (`#[path = "support/member_keys.rs"] mod
//! member_keys;`) includes `signing` too.

#![allow(dead_code)]

use super::signing::World;
use anyhow::Context;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use openssl::bn::BigNumContext;
use openssl::ec::{EcGroup, EcKey, PointConversionForm};
use openssl::ecdsa::EcdsaSig;
use openssl::nid::Nid;
use openssl::pkey::Private;
use openssl::x509::X509;
use sequent_core::types::permissions::Permissions;
use std::collections::HashMap;
use std::sync::Mutex;
use uuid::Uuid;
use windmill::postgres::signing::{MemberKeyCertificate, SigningMemberKeyRow};
use windmill::services::signing::approve::{
    approve_server_held, ApproveOutcome, ServerHeldInput, SigningServices,
};
use windmill::services::signing::member_keys::{
    IssuerKey, MemberKeyPurpose, MemberKeyService, MemberLogin, NewMemberKey, StepUpToken,
};
use windmill::services::signing::server_keys::P256_POINT_BYTES;
use windmill::services::signing::{SigningCaller, SigningResult};

pub fn p256() -> EcGroup {
    EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap()
}

pub fn point_of(key: &EcKey<Private>) -> Vec<u8> {
    let mut context = BigNumContext::new().unwrap();
    key.public_key()
        .to_bytes(&p256(), PointConversionForm::UNCOMPRESSED, &mut context)
        .unwrap()
}

/// ECDSA P-256 with SHA-256, as raw `r || s`.
pub fn raw_signature(key: &EcKey<Private>, message: &[u8]) -> Vec<u8> {
    let signature = EcdsaSig::sign(&openssl::sha::sha256(message), key).unwrap();
    let mut raw = signature.r().to_vec_padded(32).unwrap();
    raw.extend(signature.s().to_vec_padded(32).unwrap());
    raw
}

/// The issuer key version the fake signing service makes.
pub const ISSUER_VERSION: u32 = 1;

/// A signing service that keeps its keys in memory and records what it
/// was asked; a lying one answers with a key it never handed out, and a
/// lying issuer signs certificates with a key that isn't the issuer's.
#[derive(Default)]
pub struct FakeKeys {
    pub lying: bool,
    pub lying_issuer: bool,
    pub keys: Mutex<HashMap<Vec<u8>, EcKey<Private>>>,
    pub created: Mutex<Vec<String>>,
    pub signed: Mutex<Vec<(String, MemberKeyPurpose, Option<String>)>>,
    pub issuers: Mutex<HashMap<Uuid, EcKey<Private>>>,
    /// Each certificate an issuer key signed: its tenant and the step-up
    /// token it came with.
    pub certified: Mutex<Vec<(Uuid, Option<String>)>>,
}

impl FakeKeys {
    pub fn created(&self) -> Vec<String> {
        self.created.lock().unwrap().clone()
    }

    pub fn signed(&self) -> Vec<(String, MemberKeyPurpose, Option<String>)> {
        self.signed.lock().unwrap().clone()
    }

    pub fn certified(&self) -> Vec<(Uuid, Option<String>)> {
        self.certified.lock().unwrap().clone()
    }

    /// The tenant's issuer key, made on first use.
    fn issuer(&self, tenant_id: Uuid) -> anyhow::Result<EcKey<Private>> {
        let mut issuers = self.issuers.lock().unwrap();
        if let Some(key) = issuers.get(&tenant_id) {
            return Ok(key.clone());
        }
        let key = EcKey::generate(&p256())?;
        issuers.insert(tenant_id, key.clone());
        Ok(key)
    }
}

#[async_trait]
impl MemberKeyService for FakeKeys {
    async fn create(&self, member: &str) -> anyhow::Result<NewMemberKey> {
        let key = EcKey::generate(&p256())?;
        let public_point = point_of(&key);
        self.keys.lock().unwrap().insert(public_point.clone(), key);
        self.created.lock().unwrap().push(member.to_owned());
        Ok(NewMemberKey {
            public_point,
            wrapped_key: format!("wrapped for {member}").into_bytes(),
        })
    }

    async fn sign(
        &self,
        member: &str,
        purpose: MemberKeyPurpose,
        key: &SigningMemberKeyRow,
        message: &[u8],
        request_id: Option<&str>,
    ) -> anyhow::Result<Vec<u8>> {
        self.signed.lock().unwrap().push((
            member.to_owned(),
            purpose,
            request_id.map(str::to_owned),
        ));
        let signer = if self.lying {
            EcKey::generate(&p256())?
        } else {
            self.keys
                .lock()
                .unwrap()
                .get(&key.public_point)
                .cloned()
                .context("not a key of this service")?
        };
        Ok(raw_signature(&signer, message))
    }

    async fn issuer_key(&self, tenant_id: Uuid) -> anyhow::Result<IssuerKey> {
        let point = point_of(&self.issuer(tenant_id)?);
        Ok(IssuerKey {
            version: ISSUER_VERSION,
            point: <[u8; P256_POINT_BYTES]>::try_from(point.as_slice())?,
        })
    }

    async fn sign_certificate(
        &self,
        tenant_id: Uuid,
        issuer: &IssuerKey,
        tbs_certificate: &[u8],
        token: Option<&StepUpToken>,
    ) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(
            issuer.version == ISSUER_VERSION,
            "not the issuer key's version"
        );
        self.certified
            .lock()
            .unwrap()
            .push((tenant_id, token.map(|token| token.as_str().to_owned())));
        let signer = if self.lying_issuer {
            EcKey::generate(&p256())?
        } else {
            self.issuer(tenant_id)?
        };
        Ok(raw_signature(&signer, tbs_certificate))
    }
}

/// The staff certificate of `point`, the key of member `user` (their user
/// id), checked against its chain: the tenant's self-signed issuer signed
/// it, for at most 1830 days, and names the member by their user id.
/// Returns the certificate.
pub fn check_member_certificate(
    certificate: &MemberKeyCertificate,
    user: &str,
    point: &[u8],
) -> X509 {
    let chain = X509::stack_from_pem(certificate.chain_pem.as_bytes()).unwrap();
    assert_eq!(chain.len(), 2, "the certificate and its issuer's");
    let member = X509::from_pem(certificate.pem.as_bytes()).unwrap();
    assert_eq!(chain[0].to_der().unwrap(), member.to_der().unwrap());
    let issuer = &chain[1];
    assert!(
        issuer.verify(&issuer.public_key().unwrap()).unwrap(),
        "self-signed"
    );
    assert!(
        member.verify(&issuer.public_key().unwrap()).unwrap(),
        "issued by it"
    );
    assert_eq!(
        hex::encode(openssl::sha::sha256(&member.to_der().unwrap())),
        certificate.fingerprint_sha256
    );
    let serials: Vec<String> = member
        .subject_name()
        .entries_by_nid(Nid::SERIALNUMBER)
        .map(|entry| entry.data().as_utf8().unwrap().to_string())
        .collect();
    assert_eq!(serials, [user]);
    let key = member.public_key().unwrap().ec_key().unwrap();
    let mut context = BigNumContext::new().unwrap();
    let certified = key
        .public_key()
        .to_bytes(&p256(), PointConversionForm::UNCOMPRESSED, &mut context)
        .unwrap();
    assert_eq!(certified, point);
    let validity = member.not_before().diff(member.not_after()).unwrap();
    assert!(validity.days > 0 && validity.days <= 1830, "{validity:?}");
    member
}

/// Whether `der` is the ECDSA signature of `message` by `certificate`'s key.
pub fn signed_by(certificate: &X509, message: &[u8], der: &[u8]) -> bool {
    let key = certificate.public_key().unwrap();
    let mut verifier =
        openssl::sign::Verifier::new(openssl::hash::MessageDigest::sha256(), &key).unwrap();
    verifier.update(message).unwrap();
    verifier.verify(der).unwrap_or(false)
}

/// The step-up token `caller` signs with in these tests.
pub fn step_up_token(caller: &SigningCaller) -> String {
    format!("step-up of {}", caller.user_id)
}

/// A `gold-mfa` sign-in `seconds_ago` before `now`.
pub fn signed_in(seconds_ago: i64, now: DateTime<Utc>) -> MemberLogin {
    MemberLogin {
        acr: Permissions::GOLD_MFA.to_string(),
        auth_time: Some(now - Duration::seconds(seconds_ago)),
    }
}

/// The trustee server an SBEI member's step-up token names.
pub const MEMBER_TRUSTEE: &str = "sbei-p1-1";

/// `caller` signs `request_id` with their server-held key, their step-up
/// token naming their trustee server.
pub async fn sign_server_held(
    w: &World,
    services: &SigningServices,
    keys: &dyn MemberKeyService,
    caller: &SigningCaller,
    request_id: Uuid,
    login: MemberLogin,
    now: DateTime<Utc>,
) -> SigningResult<ApproveOutcome> {
    let member = SigningCaller {
        trustee: Some(MEMBER_TRUSTEE.to_owned()),
        ..caller.clone()
    };
    sign_server_held_as(w, services, keys, &member, request_id, login, now).await
}

/// `caller` signs `request_id` with their server-held key, with only the
/// claims their token has.
pub async fn sign_server_held_as(
    w: &World,
    services: &SigningServices,
    keys: &dyn MemberKeyService,
    caller: &SigningCaller,
    request_id: Uuid,
    login: MemberLogin,
    now: DateTime<Utc>,
) -> SigningResult<ApproveOutcome> {
    let mut client = w.pool.get().await.unwrap();
    approve_server_held(
        &mut client,
        services,
        keys,
        caller,
        w.tenant,
        &ServerHeldInput {
            request_id,
            login,
            official_token: StepUpToken::new(step_up_token(caller)),
        },
        now,
    )
    .await
}
