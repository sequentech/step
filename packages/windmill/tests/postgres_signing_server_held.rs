// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Signatures with members' server-held keys: a member signs right after
//! signing in with their password and authenticator, their first signature
//! makes their key, the signature that completes the quorum runs the action
//! once, and every refusal is logged and signs nothing.

#[path = "support/schema.rs"]
mod schema;
#[path = "support/signing.rs"]
mod signing;

use anyhow::Context;
use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use openssl::bn::BigNumContext;
use openssl::ec::{EcGroup, EcKey, PointConversionForm};
use openssl::ecdsa::EcdsaSig;
use openssl::nid::Nid;
use openssl::pkey::Private;
use sequent_core::signing::{
    CertificateCheckId, RequesterSigning, SignatureAlgorithm, SigningAction, SigningRequestStatus,
};
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};
use signing::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;
use windmill::postgres::signing::SigningMemberKeyRow;
use windmill::services::signing::actions::voting::SealRecord;
use windmill::services::signing::approve::{
    approve_server_held, ApproveOutcome, ServerHeldInput, SigningServices,
};
use windmill::services::signing::guard::{GuardOutcome, GuardRequest, SigningDocument};
use windmill::services::signing::member_keys::{
    spki_sha256, verifies, MemberKeyPurpose, MemberKeyService, MemberLogin, NewMemberKey,
    MEMBER_LOGIN_MAX_AGE_SECONDS,
};
use windmill::services::signing::{InvalidReason, SigningCaller, SigningError, SigningResult};

const ACTION: SigningAction = SigningAction::CloseVoting;

fn p256() -> EcGroup {
    EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap()
}

fn point_of(key: &EcKey<Private>) -> Vec<u8> {
    let mut context = BigNumContext::new().unwrap();
    key.public_key()
        .to_bytes(&p256(), PointConversionForm::UNCOMPRESSED, &mut context)
        .unwrap()
}

/// ECDSA P-256 with SHA-256, as raw `r || s`.
fn raw_signature(key: &EcKey<Private>, message: &[u8]) -> Vec<u8> {
    let signature = EcdsaSig::sign(&openssl::sha::sha256(message), key).unwrap();
    let mut raw = signature.r().to_vec_padded(32).unwrap();
    raw.extend(signature.s().to_vec_padded(32).unwrap());
    raw
}

/// A signing service that keeps its keys in memory and records what it
/// was asked; a lying one answers with a key it never handed out.
#[derive(Default)]
struct FakeKeys {
    lying: bool,
    keys: Mutex<HashMap<Vec<u8>, EcKey<Private>>>,
    created: Mutex<Vec<String>>,
    signed: Mutex<Vec<(String, MemberKeyPurpose, Option<String>)>>,
}

impl FakeKeys {
    fn created(&self) -> Vec<String> {
        self.created.lock().unwrap().clone()
    }

    fn signed(&self) -> Vec<(String, MemberKeyPurpose, Option<String>)> {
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

fn signed_in(seconds_ago: i64, now: DateTime<Utc>) -> MemberLogin {
    MemberLogin {
        acr: Permissions::GOLD_MFA.to_string(),
        auth_time: Some(now - Duration::seconds(seconds_ago)),
    }
}

async fn sign(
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

/// The members' keys the tenant keeps: holder, point and wrapped key.
async fn member_keys(w: &World) -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let client = w.pool.get().await.unwrap();
    client
        .query(
            "SELECT user_id, public_point, wrapped_key FROM sequent_backend.signing_member_key
             WHERE tenant_id = $1 ORDER BY created_at",
            &[&w.tenant],
        )
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.get(0), row.get(1), row.get(2)))
        .collect()
}

async fn refusal_checks(w: &World) -> Vec<Value> {
    w.entries("SigningSignatureRefused")
        .await
        .into_iter()
        .map(|(_, details)| details["check"].clone())
        .collect()
}

fn executor() -> Arc<FakeExecutor> {
    Arc::new(FakeExecutor::new(
        ACTION,
        FakeBehaviour::Succeed(json!({"closed": true})),
    ))
}

#[tokio::test]
async fn server_held_signatures_fill_the_quorum_and_the_last_runs_the_action_once() {
    let w = world("madrid-pe").await;
    w.rule(ACTION, 2, RequesterSigning::NotAllowed, None).await;
    let executor = executor();
    let services = services(FakeVerifier::knowing(&[]), vec![executor.clone()]);
    let keys = FakeKeys::default();
    let requester = caller("operator", &[], &[&w.label]);
    let request = w.start(&requester, ACTION, subject(1), at(0)).await;
    let (maria, jose) = (w.signer("maria", ACTION), w.signer("jose", ACTION));

    let first = sign(
        &w,
        &services,
        &keys,
        &maria,
        request.id,
        signed_in(10, at(1)),
        at(1),
    )
    .await
    .unwrap();
    assert_eq!(
        (first.status, first.count, first.required),
        (SigningRequestStatus::Waiting, 1, 2)
    );
    assert!(executor.runs().is_empty());
    let jose_login = signed_in(MEMBER_LOGIN_MAX_AGE_SECONDS, at(2));
    let last = sign(&w, &services, &keys, &jose, request.id, jose_login, at(2))
        .await
        .unwrap();
    assert_eq!(
        (last.status, last.count),
        (SigningRequestStatus::Executed, 2)
    );
    assert_eq!(executor.runs(), vec![(request.id, 2)]);

    // Each member's first signature made their key, kept as the service
    // handed it out.
    let stored = member_keys(&w).await;
    let holders: Vec<&str> = stored.iter().map(|(user, ..)| user.as_str()).collect();
    assert_eq!(holders, ["maria", "jose"]);
    for (user, _, wrapped) in &stored {
        assert_eq!(wrapped, format!("wrapped for {user}").as_bytes());
    }
    assert_eq!(keys.created(), ["maria", "jose"]);
    let id = Some(request.id.to_string());
    assert_eq!(
        keys.signed(),
        [
            ("maria".to_string(), MemberKeyPurpose::Approval, id.clone()),
            ("jose".to_string(), MemberKeyPurpose::Approval, id),
        ]
    );

    // The signatures name their keys and carry no certificate.
    let payload = w.request(request.id).await.canonical_payload;
    let approvals = w.approvals(request.id).await;
    assert_eq!(approvals.len(), 2);
    for (user, point, _) in &stored {
        let approval = approvals.iter().find(|a| &a.user_id == user).unwrap();
        assert!(approval.is_server_held(), "{user}");
        assert_eq!(approval.certificate_id, None);
        assert_eq!(approval.certificate_pem, None);
        assert_eq!(approval.chain_pem, None);
        assert_eq!(approval.fingerprint_sha256, None);
        assert_eq!(approval.holder_sha256, None);
        assert_eq!(approval.revocation_status, None);
        assert_eq!(approval.algorithm, SignatureAlgorithm::EcdsaP256Sha256);
        assert_eq!(approval.spki_sha256, spki_sha256(point).unwrap());
        assert!(verifies(
            point,
            payload.as_bytes(),
            &approval.payload_signature
        ));
    }

    // The log says which key signed, with the signature, and no certificate.
    let entries = w.entries("SigningRequestSigned").await;
    assert_eq!(entries.len(), 2);
    for (user, details) in &entries {
        let approval = approvals
            .iter()
            .find(|a| Some(a.user_id.as_str()) == user.as_deref())
            .unwrap();
        assert_eq!(
            details["server_held_key"]["spki_sha256"],
            json!(approval.spki_sha256)
        );
        assert_eq!(
            details["signature"],
            json!(BASE64.encode(&approval.payload_signature))
        );
        assert_eq!(details["algorithm"], json!("ecdsa-p256-sha256"));
        assert_eq!(details.get("certificate"), None);
    }
    assert_eq!(
        w.steps().await,
        [
            "SigningRequestCreated",
            "SigningRequestSigned",
            "SigningRequestSigned",
            "SigningRequestCompleted",
            "SigningActionExecuted",
        ]
    );
    w.assert_two_entries_per_step().await;

    // A member's next signature uses the key they have.
    let next = w.start(&requester, ACTION, subject(2), at(3)).await;
    sign(
        &w,
        &services,
        &keys,
        &maria,
        next.id,
        signed_in(0, at(3)),
        at(3),
    )
    .await
    .unwrap();
    assert_eq!(keys.created(), ["maria", "jose"]);
    assert_eq!(member_keys(&w).await.len(), 2);
    let maria_first = approvals.iter().find(|a| a.user_id == "maria").unwrap();
    assert_eq!(
        w.approvals(next.id).await[0].member_key_id,
        maria_first.member_key_id
    );
}

#[tokio::test]
async fn the_seal_record_names_each_server_held_key_that_closed_voting() {
    let w = world("madrid-pe").await;
    w.rule(ACTION, 2, RequesterSigning::NotAllowed, None).await;
    let services = services(FakeVerifier::knowing(&[]), vec![executor()]);
    let keys = FakeKeys::default();
    let requester = caller("operator", &[], &[&w.label]);
    let request = w.start(&requester, ACTION, subject(1), at(0)).await;
    for (user, second) in [("maria", 1), ("jose", 2)] {
        let member = w.signer(user, ACTION);
        sign(
            &w,
            &services,
            &keys,
            &member,
            request.id,
            signed_in(10, at(second)),
            at(second),
        )
        .await
        .unwrap();
    }

    let approvals = w.approvals(request.id).await;
    let record = SealRecord::new(
        &w.request(request.id).await,
        &approvals,
        &json!({"channels": ["ONLINE"], "from": ["ONLINE=OPEN"]}),
        at(3),
    );
    let record = serde_json::to_value(&record).unwrap();
    let signatures = record["signatures"].as_array().unwrap();
    let named: Vec<(&str, &Value)> = signatures
        .iter()
        .map(|signature| {
            (
                signature["username"].as_str().unwrap(),
                &signature["key_sha256"],
            )
        })
        .collect();
    let key_of = |user: &str| {
        json!(
            approvals
                .iter()
                .find(|approval| approval.user_id == user)
                .unwrap()
                .spki_sha256
        )
    };
    assert_eq!(
        named,
        [
            ("maria-name", &key_of("maria")),
            ("jose-name", &key_of("jose"))
        ]
    );
    assert!(signatures
        .iter()
        .all(|signature| signature.get("certificate_sha256").is_none()));
}

#[tokio::test]
async fn refused_signatures_are_logged_and_sign_nothing() {
    let w = world("faculty-of-science").await;
    w.rule(ACTION, 2, RequesterSigning::NotAllowed, None).await;
    let executor = executor();
    let services = services(FakeVerifier::knowing(&[]), vec![executor.clone()]);
    let keys = FakeKeys::default();
    let request = w
        .start(
            &caller("operator", &[], &[&w.label]),
            ACTION,
            subject(1),
            at(0),
        )
        .await;
    let now = at(1);

    // Without a recent sign-in with password and authenticator.
    let logins = [
        (
            "ana",
            MemberLogin {
                acr: "1".into(),
                auth_time: Some(now),
            },
        ),
        ("luis", signed_in(MEMBER_LOGIN_MAX_AGE_SECONDS + 1, now)),
        (
            "eva",
            MemberLogin {
                acr: Permissions::GOLD_MFA.to_string(),
                auth_time: None,
            },
        ),
    ];
    for (user, login) in logins {
        let refused = sign(
            &w,
            &services,
            &keys,
            &w.signer(user, ACTION),
            request.id,
            login,
            now,
        )
        .await;
        assert!(
            matches!(
                refused,
                Err(SigningError::Invalid {
                    reason: InvalidReason::FreshLogin,
                    ..
                })
            ),
            "{user}: {refused:?}"
        );
    }
    // Without the action's sign permission.
    let outsider = caller("pablo", &[], &[&w.label]);
    let refused = sign(
        &w,
        &services,
        &keys,
        &outsider,
        request.id,
        signed_in(0, now),
        now,
    )
    .await;
    assert!(
        matches!(refused, Err(SigningError::Forbidden(_))),
        "{refused:?}"
    );
    // Twice.
    let maria = w.signer("maria", ACTION);
    sign(
        &w,
        &services,
        &keys,
        &maria,
        request.id,
        signed_in(0, now),
        now,
    )
    .await
    .unwrap();
    let again = sign(
        &w,
        &services,
        &keys,
        &maria,
        request.id,
        signed_in(0, now),
        now,
    )
    .await;
    assert!(
        matches!(
            again,
            Err(SigningError::Refused {
                check: CertificateCheckId::AlreadySigned,
                ..
            })
        ),
        "{again:?}"
    );
    // An action that also signs a document.
    let reports = SigningAction::GenerateReports;
    w.rule(reports, 1, RequesterSigning::NotAllowed, None).await;
    let started = w
        .guard_request(
            &caller("operator", &[], &[]),
            &GuardRequest {
                action: reports,
                scope: w.scope(reports),
                subject: json!({"report_type": "r", "document_sha256": sha("pdf"), "template_id": null}),
                document: Some(SigningDocument {
                    document_id: None,
                    sha256: sha("pdf"),
                }),
                config_revision: None,
            },
            now,
        )
        .await
        .unwrap();
    let GuardOutcome::SigningRequired(pdf) = started else {
        panic!("{started:?}")
    };
    let refused = sign(
        &w,
        &services,
        &keys,
        &w.signer("maria", reports),
        pdf.id,
        signed_in(0, now),
        now,
    )
    .await;
    assert!(
        matches!(
            refused,
            Err(SigningError::Invalid {
                reason: InvalidReason::Document,
                ..
            })
        ),
        "{refused:?}"
    );

    assert_eq!(
        refusal_checks(&w).await,
        [
            "fresh-login",
            "fresh-login",
            "fresh-login",
            "forbidden",
            "already-signed",
            "document"
        ]
    );
    w.assert_two_entries_per_step().await;
    // Only Maria's one signature made a key and signed.
    assert_eq!(keys.created(), ["maria"]);
    assert_eq!(keys.signed().len(), 1);
    let approvals = w.approvals(request.id).await;
    assert_eq!(approvals.len(), 1);
    assert_eq!(approvals[0].user_id, "maria");
    assert!(w.approvals(pdf.id).await.is_empty());
    assert!(executor.runs().is_empty());
}

#[tokio::test]
async fn a_signature_that_does_not_verify_under_the_members_key_records_nothing() {
    let w = world("madrid-pe").await;
    w.rule(ACTION, 1, RequesterSigning::NotAllowed, None).await;
    let executor = executor();
    let services = services(FakeVerifier::knowing(&[]), vec![executor.clone()]);
    let lying = FakeKeys {
        lying: true,
        ..FakeKeys::default()
    };
    let request = w
        .start(
            &caller("operator", &[], &[&w.label]),
            ACTION,
            subject(1),
            at(0),
        )
        .await;
    let maria = w.signer("maria", ACTION);
    let failed = sign(
        &w,
        &services,
        &lying,
        &maria,
        request.id,
        signed_in(0, at(1)),
        at(1),
    )
    .await;
    assert!(
        matches!(failed, Err(SigningError::Internal(_))),
        "{failed:?}"
    );
    assert_eq!(lying.signed().len(), 1);
    assert!(w.approvals(request.id).await.is_empty());
    assert!(member_keys(&w).await.is_empty());
    assert_eq!(w.steps().await, ["SigningRequestCreated"]);
    assert!(executor.runs().is_empty());
    assert_eq!(
        w.request(request.id).await.status,
        SigningRequestStatus::Waiting
    );
}
