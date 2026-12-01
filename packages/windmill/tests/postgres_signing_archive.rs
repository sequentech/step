// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Archiving signing requests (sequentech/meta#15517): who may, which
//! requests, and one audit entry per change made, none for a repeat.

#[path = "support/member_keys.rs"]
mod member_keys;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/signing.rs"]
mod signing;

use deadpool_postgres::Transaction;
use serde_json::json;
use sequent_core::signing::{RequesterSigning, SigningAction, SigningRequestStatus};
use sequent_core::types::permissions::Permissions;
use signing::*;
use uuid::Uuid;
use windmill::services::audit_log::AuditActor;
use windmill::services::signing::archive::{set_archived, ArchiveChange, ArchiveOutcome};
use windmill::services::signing::guard::{GuardOutcome, GuardRequest, SigningDocument};
use windmill::services::signing::requests::cancel;
use windmill::services::signing::{SigningCaller, SigningError, SigningResult};

const ACTION: SigningAction = SigningAction::GenerateElectionReturns;

/// A request for the election returns of the world's Post and country.
fn returns(w: &World) -> GuardRequest {
    let mut scope = w.scope(ACTION);
    scope.area_id = Some(w.area);
    GuardRequest {
        action: ACTION,
        scope,
        subject: json!({
            "report_type": "election-returns",
            "document_sha256": sha("er"),
            "template_id": null,
        }),
        document: Some(SigningDocument {
            document_id: None,
            sha256: sha("er"),
        }),
        config_revision: None,
    }
}

/// Archives or restores `id` as `who`, committed.
async fn archive(
    w: &World,
    who: &SigningCaller,
    event: Uuid,
    id: Uuid,
    change: ArchiveChange,
) -> SigningResult<ArchiveOutcome> {
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let actor = AuditActor {
        user_id: Some(who.user_id.clone()),
        username: Some(who.username.clone()),
        role: None,
    };
    let result = set_archived(&tx, who, &actor, w.tenant, event, id, change).await;
    tx.commit().await.unwrap();
    result
}

/// The audit entries queued for the event.
async fn audit_entries(w: &World) -> i64 {
    let client = w.pool.get().await.unwrap();
    client
        .query_one(
            "SELECT count(*) FROM sequent_backend.audit_log_outbox
             WHERE tenant_id = $1 AND election_event_id = $2",
            &[&w.tenant, &w.event],
        )
        .await
        .unwrap()
        .get(0)
}

/// The request's archive columns.
async fn archived(w: &World, id: Uuid) -> (bool, Option<String>) {
    let client = w.pool.get().await.unwrap();
    let row = client
        .query_one(
            "SELECT archived_at IS NOT NULL, archived_by
             FROM sequent_backend.signing_request WHERE id = $1",
            &[&id],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1))
}

async fn cancelled(w: &World, operator: &SigningCaller, id: Uuid) {
    let mut client = w.pool.get().await.unwrap();
    let tx: Transaction<'_> = client.transaction().await.unwrap();
    cancel(&tx, operator, w.tenant, id, None).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn a_finished_request_is_archived_and_restored_once_each_by_an_operator_of_its_post() {
    let w = world("madrid-pe").await;
    w.rule(ACTION, 2, RequesterSigning::Allowed, None).await;
    let maria = w.signer("maria", ACTION);
    let id = match w.guard_request(&maria, &returns(&w), at(0)).await.unwrap() {
        GuardOutcome::SigningRequired(request) => request.id,
        GuardOutcome::Proceed => panic!("the rule needs signatures"),
    };
    let operator = caller(
        "ofov",
        &[Permissions::SIGNING_REQUESTS_CANCEL],
        &["madrid-pe"],
    );

    // A waiting request may still be signed: it can't be archived.
    assert!(matches!(
        archive(&w, &operator, w.event, id, ArchiveChange::Archive).await,
        Err(SigningError::Conflict(_))
    ));
    cancelled(&w, &operator, id).await;
    assert_eq!(w.request(id).await.status, SigningRequestStatus::Cancelled);
    let before = audit_entries(&w).await;

    // Who can't: a signer, an operator of another Post, another event.
    assert!(matches!(
        archive(&w, &maria, w.event, id, ArchiveChange::Archive).await,
        Err(SigningError::Forbidden(_))
    ));
    let elsewhere = caller(
        "other",
        &[Permissions::SIGNING_REQUESTS_CANCEL],
        &["tokyo-pe"],
    );
    assert!(matches!(
        archive(&w, &elsewhere, w.event, id, ArchiveChange::Archive).await,
        Err(SigningError::Forbidden(_))
    ));
    assert!(matches!(
        archive(&w, &operator, Uuid::new_v4(), id, ArchiveChange::Archive).await,
        Err(SigningError::NotFound(_))
    ));
    assert_eq!(archived(&w, id).await, (false, None));
    assert_eq!(audit_entries(&w).await, before);

    // Archived once, with one audit entry; a repeat changes and logs nothing.
    assert_eq!(
        archive(&w, &operator, w.event, id, ArchiveChange::Archive)
            .await
            .unwrap(),
        ArchiveOutcome::Changed
    );
    assert_eq!(archived(&w, id).await, (true, Some("ofov".to_string())));
    assert_eq!(audit_entries(&w).await, before + 1);
    assert_eq!(
        archive(&w, &operator, w.event, id, ArchiveChange::Archive)
            .await
            .unwrap(),
        ArchiveOutcome::Unchanged
    );
    assert_eq!(audit_entries(&w).await, before + 1);
    // The request itself is unchanged.
    assert_eq!(w.request(id).await.status, SigningRequestStatus::Cancelled);

    // Restored once, the same way.
    assert_eq!(
        archive(&w, &operator, w.event, id, ArchiveChange::Unarchive)
            .await
            .unwrap(),
        ArchiveOutcome::Changed
    );
    assert_eq!(archived(&w, id).await, (false, None));
    assert_eq!(audit_entries(&w).await, before + 2);
    assert_eq!(
        archive(&w, &operator, w.event, id, ArchiveChange::Unarchive)
            .await
            .unwrap(),
        ArchiveOutcome::Unchanged
    );
    assert_eq!(audit_entries(&w).await, before + 2);
}
