// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Members' server-held keys in the signing tests: a key service that keeps
//! its keys in memory, a `gold-mfa` sign-in and a server-held signature.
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
use sequent_core::types::permissions::Permissions;
use std::collections::HashMap;
use std::sync::Mutex;
use uuid::Uuid;
use windmill::postgres::signing::SigningMemberKeyRow;
use windmill::services::signing::approve::{
    approve_server_held, ApproveOutcome, ServerHeldInput, SigningServices,
};
use windmill::services::signing::member_keys::{
    MemberKeyPurpose, MemberKeyService, MemberLogin, NewMemberKey,
};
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

/// A signing service that keeps its keys in memory and records what it
/// was asked; a lying one answers with a key it never handed out.
#[derive(Default)]
pub struct FakeKeys {
    pub lying: bool,
    pub keys: Mutex<HashMap<Vec<u8>, EcKey<Private>>>,
    pub created: Mutex<Vec<String>>,
    pub signed: Mutex<Vec<(String, MemberKeyPurpose, Option<String>)>>,
}

impl FakeKeys {
    pub fn created(&self) -> Vec<String> {
        self.created.lock().unwrap().clone()
    }

    pub fn signed(&self) -> Vec<(String, MemberKeyPurpose, Option<String>)> {
        self.signed.lock().unwrap().clone()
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
}

/// A `gold-mfa` sign-in `seconds_ago` before `now`.
pub fn signed_in(seconds_ago: i64, now: DateTime<Utc>) -> MemberLogin {
    MemberLogin {
        acr: Permissions::GOLD_MFA.to_string(),
        auth_time: Some(now - Duration::seconds(seconds_ago)),
    }
}

/// `caller` signs `request_id` with their server-held key.
pub async fn sign_server_held(
    w: &World,
    services: &SigningServices,
    keys: &FakeKeys,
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
        &ServerHeldInput { request_id, login },
        now,
    )
    .await
}
