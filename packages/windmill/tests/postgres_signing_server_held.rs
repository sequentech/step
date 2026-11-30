// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Signatures with members' server-held keys: a member signs right after
//! a `gold-mfa` step-up sign-in, their first signature
//! makes their key, the signature that completes the quorum runs the action
//! once, and every refusal is logged and signs nothing. A document action's
//! payload names its document's SHA-256, checked against the stored bytes
//! before anyone signs, and a transmission's EML is signed too. A disabled
//! key signs nothing more, and the waiting requests it signed end.

#[path = "support/member_keys.rs"]
mod member_keys;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/signing.rs"]
mod signing;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use member_keys::{sign_server_held as sign, signed_in, FakeKeys};
use sequent_core::signing::{
    CancelReason, CertificateCheckId, DocumentKind, MemberKeyStatus, RequesterSigning,
    SignatureAlgorithm, SigningAction, SigningRequestStatus,
};
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};
use signing::*;
use std::sync::Arc;
use windmill::services::audit_log::{act_for, AuditActor, AuditOrigin};
use windmill::services::signing::actions::voting::SealRecord;
use windmill::services::signing::guard::{
    GuardOutcome, GuardRequest, SigningDocument, SigningRequestSummary,
};
use windmill::services::signing::log::Actor;
use windmill::services::signing::member_keys::{
    disable_member_key, spki_sha256, verifies, DisableOutcome, MemberKeyPurpose, MemberLogin,
    MAX_DISABLE_REASON_CHARS, MEMBER_LOGIN_MAX_AGE_SECONDS,
};
use windmill::services::signing::{InvalidReason, SigningError};

const ACTION: SigningAction = SigningAction::CloseVoting;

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

    // Without a recent `gold-mfa` sign-in.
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

/// A request of `action`, whose document is the bytes the document side
/// holds (`b"document"`) when `document` is `"document"`.
async fn start_with_document(
    w: &World,
    action: SigningAction,
    document: &str,
) -> SigningRequestSummary {
    let field = match action.document() {
        DocumentKind::Pdf => "document_sha256",
        DocumentKind::Eml => "eml_sha256",
        DocumentKind::NoDocument => panic!("{action} signs no document"),
    };
    let started = w
        .guard_request(
            &caller("operator", &[], &[&w.label]),
            &GuardRequest {
                action,
                scope: w.scope(action),
                subject: json!({ field: sha(document) }),
                document: Some(SigningDocument {
                    document_id: None,
                    sha256: sha(document),
                }),
                config_revision: None,
            },
            at(0),
        )
        .await
        .unwrap();
    let GuardOutcome::SigningRequired(started) = started else {
        panic!("{started:?}")
    };
    started
}

const DOCUMENT_ACTIONS: [SigningAction; 3] = [
    SigningAction::GenerateReports,
    SigningAction::GenerateElectionReturns,
    SigningAction::TransmitResults,
];

#[tokio::test]
async fn server_held_keys_sign_a_document_by_its_hash_and_a_transmission_its_eml() {
    for action in DOCUMENT_ACTIONS {
        let w = world("madrid-pe").await;
        w.rule(action, 2, RequesterSigning::NotAllowed, None).await;
        let executor = Arc::new(FakeExecutor::new(
            action,
            FakeBehaviour::Succeed(json!({"released": true})),
        ));
        let services =
            services_taking_documents(FakeVerifier::knowing(&[]), vec![executor.clone()]);
        let keys = FakeKeys::default();
        let request = start_with_document(&w, action, "document").await;
        let payload = w.request(request.id).await.canonical_payload;
        assert!(payload.contains(&sha("document")), "{action}: {payload}");

        for (user, second) in [("maria", 1), ("jose", 2)] {
            sign(
                &w,
                &services,
                &keys,
                &w.signer(user, action),
                request.id,
                signed_in(0, at(second)),
                at(second),
            )
            .await
            .unwrap();
        }
        assert_eq!(executor.runs(), vec![(request.id, 2)], "{action}");
        assert_eq!(
            w.request(request.id).await.status,
            SigningRequestStatus::Executed
        );

        // The payload signature covers the document's hash; a transmission's
        // EML is signed as it is, by the same key.
        let eml = action.document() == DocumentKind::Eml;
        let id = Some(request.id.to_string());
        let mut expected = vec![];
        for user in ["maria", "jose"] {
            expected.push((user.to_string(), MemberKeyPurpose::Approval, id.clone()));
            if eml {
                expected.push((user.to_string(), MemberKeyPurpose::Document, id.clone()));
            }
        }
        assert_eq!(keys.signed(), expected, "{action}");
        let stored = member_keys(&w).await;
        let approvals = w.approvals(request.id).await;
        for (user, point, _) in &stored {
            let approval = approvals.iter().find(|a| &a.user_id == user).unwrap();
            assert!(approval.is_server_held());
            assert_eq!(approval.pdf_cms, None);
            assert!(verifies(
                point,
                payload.as_bytes(),
                &approval.payload_signature
            ));
            match &approval.document_signature {
                Some(signature) => {
                    assert!(eml, "{action}");
                    assert!(verifies(point, b"document", signature));
                    // A changed byte is not what the key signed.
                    assert!(!verifies(point, b"documenT", signature));
                }
                None => assert!(!eml, "{action}"),
            }
        }

        // The log names the document each key signed.
        for (user, details) in w.entries("SigningRequestSigned").await {
            let approval = approvals
                .iter()
                .find(|a| Some(a.user_id.as_str()) == user.as_deref())
                .unwrap();
            let logged = if eml {
                json!({
                    "kind": "eml",
                    "sha256": sha("document"),
                    "signature": approval.document_signature.as_deref().map(|s| BASE64.encode(s)),
                })
            } else {
                json!({"kind": "pdf", "sha256": sha("document")})
            };
            assert_eq!(details["document_signature"], logged, "{action}");
        }
        w.assert_two_entries_per_step().await;
    }
}

#[tokio::test]
async fn a_document_that_is_not_the_one_its_request_names_signs_nothing() {
    for action in DOCUMENT_ACTIONS {
        let w = world("faculty-of-science").await;
        w.rule(action, 1, RequesterSigning::NotAllowed, None).await;
        let executor = Arc::new(FakeExecutor::new(action, FakeBehaviour::Succeed(json!({}))));
        let services =
            services_taking_documents(FakeVerifier::knowing(&[]), vec![executor.clone()]);
        let keys = FakeKeys::default();
        // The document side holds other bytes than the request names.
        let request = start_with_document(&w, action, "the document as signed").await;
        let refused = sign(
            &w,
            &services,
            &keys,
            &w.signer("maria", action),
            request.id,
            signed_in(0, at(1)),
            at(1),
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
            "{action}: {refused:?}"
        );
        assert_eq!(refusal_checks(&w).await, ["document"], "{action}");
        assert!(keys.created().is_empty() && keys.signed().is_empty());
        assert!(w.approvals(request.id).await.is_empty());
        assert!(executor.runs().is_empty());
        assert_eq!(
            w.request(request.id).await.status,
            SigningRequestStatus::Waiting
        );
    }
}

#[tokio::test]
async fn certificates_and_server_held_keys_do_not_sign_the_same_pdf() {
    let action = SigningAction::GenerateElectionReturns;
    let w = world("madrid-pe").await;
    w.rule(action, 3, RequesterSigning::NotAllowed, None).await;
    let certificate = cert("ana", "ana", "ana");
    w.register("ana", &certificate, None).await;
    let services = services_taking_documents(FakeVerifier::knowing(&[&certificate]), vec![]);
    let keys = FakeKeys::default();

    // A PDF a certificate signed takes no server-held signature.
    let by_certificate = start_with_document(&w, action, "document").await;
    w.sign(
        &services,
        &w.signer("ana", action),
        by_certificate.id,
        &certificate,
        at(1),
    )
    .await
    .unwrap();
    let refused = sign(
        &w,
        &services,
        &keys,
        &w.signer("maria", action),
        by_certificate.id,
        signed_in(0, at(2)),
        at(2),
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
    assert!(keys.signed().is_empty());

    // Nor one a server-held key signed, a certificate's.
    let w = world("faculty-of-science").await;
    w.rule(action, 3, RequesterSigning::NotAllowed, None).await;
    w.register("ana", &certificate, None).await;
    let by_key = start_with_document(&w, action, "document").await;
    sign(
        &w,
        &services,
        &keys,
        &w.signer("maria", action),
        by_key.id,
        signed_in(0, at(1)),
        at(1),
    )
    .await
    .unwrap();
    let refused = w
        .sign(
            &services,
            &w.signer("ana", action),
            by_key.id,
            &certificate,
            at(2),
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
    let approvals = w.approvals(by_key.id).await;
    assert_eq!(approvals.len(), 1);
    assert!(approvals[0].is_server_held());
    assert_eq!(refusal_checks(&w).await, ["document"]);
}

/// An officer disables `member`'s key, as the officer's change.
async fn disable(w: &World, member: &str, reason: &str) -> anyhow::Result<DisableOutcome> {
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    act_for(
        &tx,
        &AuditActor {
            user_id: Some("officer".into()),
            username: Some("officer-name".into()),
            role: None,
        },
        AuditOrigin::Harvest,
        w.tenant,
    )
    .await
    .unwrap();
    let outcome = disable_member_key(
        &tx,
        w.tenant,
        &Actor {
            user_id: member.into(),
            username: format!("{member}-name"),
        },
        reason,
        &Actor {
            user_id: "officer".into(),
            username: "officer-name".into(),
        },
        Some("Officer Display"),
    )
    .await;
    if outcome.is_ok() {
        tx.commit().await.unwrap();
    }
    outcome
}

#[tokio::test]
async fn a_disabled_key_signs_nothing_more_and_ends_the_requests_it_signed() {
    let w = world("madrid-pe").await;
    w.rule(ACTION, 2, RequesterSigning::NotAllowed, None).await;
    let executor = executor();
    let services = services(FakeVerifier::knowing(&[]), vec![executor.clone()]);
    let keys = FakeKeys::default();
    let requester = caller("operator", &[], &[&w.label]);
    let signed = w.start(&requester, ACTION, subject(1), at(0)).await;
    // Another request, of another scope, that Maria didn't sign.
    let mut elsewhere = w.scope(ACTION);
    elsewhere.subject_key = Some("elsewhere".into());
    let GuardOutcome::SigningRequired(unsigned) = w
        .guard_request(
            &requester,
            &GuardRequest {
                action: ACTION,
                scope: elsewhere,
                subject: subject(2),
                document: None,
                config_revision: None,
            },
            at(0),
        )
        .await
        .unwrap()
    else {
        panic!("no request")
    };
    let maria = w.signer("maria", ACTION);
    sign(
        &w,
        &services,
        &keys,
        &maria,
        signed.id,
        signed_in(0, at(1)),
        at(1),
    )
    .await
    .unwrap();

    // Disabling needs a reason, and a key.
    let too_long = "x".repeat(MAX_DISABLE_REASON_CHARS + 1);
    for reason in ["", "   ", too_long.as_str()] {
        assert!(disable(&w, "maria", reason).await.is_err(), "{reason:?}");
    }
    assert_eq!(
        disable(&w, "nobody", "Left the board").await.unwrap(),
        DisableOutcome::NotFound
    );
    assert_eq!(
        member_keys(&w).await.len(),
        1,
        "only maria's first signature made a key"
    );

    let DisableOutcome::Disabled {
        key,
        cancelled_requests,
    } = disable(&w, "maria", "  Left the board  ").await.unwrap()
    else {
        panic!("not disabled")
    };
    assert_eq!(key.user_id, "maria");
    assert_eq!(key.status, MemberKeyStatus::Disabled);
    assert!(key.disabled_at.is_some());
    assert_eq!(key.disabled_by.as_deref(), Some("officer"));
    assert_eq!(key.disabled_by_name.as_deref(), Some("Officer Display"));
    assert_eq!(key.disabled_reason.as_deref(), Some("Left the board"));
    let cancelled: Vec<_> = cancelled_requests.iter().map(|r| r.id).collect();
    assert_eq!(cancelled, [signed.id]);
    let row = w.request(signed.id).await;
    assert_eq!(
        (row.status, row.cancel_reason, row.cancelled_by.as_deref()),
        (
            SigningRequestStatus::Cancelled,
            Some(CancelReason::CertificateRevoked),
            Some("officer")
        )
    );
    let entries = w.entries("SigningRequestCancelled").await;
    assert_eq!(entries.len(), 1);
    let approval = &w.approvals(signed.id).await[0];
    assert_eq!(
        entries[0].1["voided_approvals"],
        json!([{
            "approval_id": approval.id,
            "user_id": "maria",
            "username": "maria-name",
            "fingerprint": null,
            "server_held_key": {"spki_sha256": approval.spki_sha256},
        }])
    );
    assert_eq!(
        w.request(unsigned.id).await.status,
        SigningRequestStatus::Waiting
    );
    assert!(matches!(
        disable(&w, "maria", "Again").await.unwrap(),
        DisableOutcome::AlreadyDisabled(_)
    ));
    // The officer's change is in the tenant's log, once; making the key was not.
    let changes: Vec<(Option<String>, Value)> = w
        .pool
        .get()
        .await
        .unwrap()
        .query(
            "SELECT user_id, details FROM sequent_backend.audit_log_outbox
             WHERE tenant_id = $1 AND details->'object'->>'type' = 'signing_member_key'",
            &[&w.tenant],
        )
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].0.as_deref(), Some("officer"));
    let status = changes[0].1["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|change| change["path"] == "status")
        .cloned();
    assert_eq!(
        status,
        Some(json!({"path": "status", "old": "active", "new": "disabled"}))
    );

    // The disabled key signs nothing more.
    let refused = sign(
        &w,
        &services,
        &keys,
        &maria,
        unsigned.id,
        signed_in(0, at(2)),
        at(2),
    )
    .await;
    assert!(
        matches!(
            refused,
            Err(SigningError::Refused {
                check: CertificateCheckId::NotRevoked,
                ..
            })
        ),
        "{refused:?}"
    );
    assert_eq!(keys.signed().len(), 1);
    assert_eq!(keys.created(), ["maria"]);
    assert!(w.approvals(unsigned.id).await.is_empty());
    assert_eq!(refusal_checks(&w).await, ["not-revoked"]);
    assert!(executor.runs().is_empty());
    w.assert_two_entries_per_step().await;
}

#[tokio::test]
async fn a_disabled_key_of_a_counted_signature_cancels_the_request() {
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
    sign(
        &w,
        &services,
        &keys,
        &w.signer("maria", ACTION),
        request.id,
        signed_in(0, at(1)),
        at(1),
    )
    .await
    .unwrap();
    // Disabled after it signed, while the request still waits.
    w.execute(
        "UPDATE sequent_backend.signing_member_key
         SET status = 'disabled', disabled_at = now(), disabled_by = 'officer',
             disabled_by_name = 'Officer Display', disabled_reason = 'Lost'
         WHERE tenant_id = $1 AND user_id = 'maria'",
        &[&w.tenant],
    )
    .await;

    let refused = sign(
        &w,
        &services,
        &keys,
        &w.signer("jose", ACTION),
        request.id,
        signed_in(0, at(2)),
        at(2),
    )
    .await;
    assert!(
        matches!(
            refused,
            Err(SigningError::Closed {
                status: SigningRequestStatus::Cancelled,
                ..
            })
        ),
        "{refused:?}"
    );
    let row = w.request(request.id).await;
    assert_eq!(
        (row.status, row.cancel_reason, row.cancelled_by.as_deref()),
        (
            SigningRequestStatus::Cancelled,
            Some(CancelReason::CertificateRevoked),
            Some("officer")
        )
    );
    // José's key was never made, and nothing ran.
    assert_eq!(keys.created(), ["maria"]);
    assert_eq!(w.approvals(request.id).await.len(), 1);
    assert!(executor.runs().is_empty());
    let cancelled = w.entries("SigningRequestCancelled").await;
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0].0.as_deref(), Some("officer"));
    w.assert_two_entries_per_step().await;
}
