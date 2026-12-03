// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The deferred TEST-election label check (meta#15602) against the migrated
//! schema. Each test runs the deferred check early with
//! `SET CONSTRAINTS ALL IMMEDIATE`, then rolls its transaction back.

#[path = "support/schema.rs"]
mod schema;

use deadpool_postgres::Transaction;
use serde_json::{json, Value};
use tokio_postgres::error::SqlState;
use tokio_postgres::types::ToSql;
use uuid::Uuid;

async fn execute(tx: &Transaction<'_>, sql: &str, params: &[&(dyn ToSql + Sync)]) {
    tx.execute(sql, params).await.unwrap();
}

/// A tenant and event with one area that has an official election labelled
/// `BANGKOK` and its TEST twin labelled `twin_label`. Returns the twin's id.
async fn post_with_twin(tx: &Transaction<'_>, twin_label: &str) -> Uuid {
    let (tenant, event, area) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    execute(
        tx,
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("tenant-{tenant}")],
    )
    .await;
    execute(
        tx,
        "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
         VALUES ($1, $2, 'RSA256')",
        &[&event, &tenant],
    )
    .await;
    execute(
        tx,
        "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
         VALUES ($1, $2, $3, 'Bangkok')",
        &[&area, &tenant, &event],
    )
    .await;
    let official = Uuid::new_v4();
    let twin = Uuid::new_v4();
    let elections: [(Uuid, &str, &str, Value); 2] = [
        (official, "BKK", "BANGKOK", json!({})),
        (
            twin,
            "BKK-TEST",
            twin_label,
            json!({"test_copy_of": official.to_string()}),
        ),
    ];
    for (election, external_id, label, annotations) in elections {
        execute(
            tx,
            "INSERT INTO sequent_backend.election
                 (id, tenant_id, election_event_id, external_id, permission_label, annotations)
             VALUES ($1, $2, $3, $4, $5, $6)",
            &[
                &election,
                &tenant,
                &event,
                &external_id,
                &label,
                &annotations,
            ],
        )
        .await;
        let contest = Uuid::new_v4();
        execute(
            tx,
            "INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
             VALUES ($1, $2, $3, $4)",
            &[&contest, &tenant, &event, &election],
        )
        .await;
        execute(
            tx,
            "INSERT INTO sequent_backend.area_contest
                 (id, tenant_id, election_event_id, area_id, contest_id)
             VALUES ($1, $2, $3, $4, $5)",
            &[&Uuid::new_v4(), &tenant, &event, &area, &contest],
        )
        .await;
    }
    twin
}

#[tokio::test]
async fn a_twin_with_its_posts_label_passes_the_check() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    post_with_twin(&tx, "BANGKOK").await;
    tx.batch_execute("SET CONSTRAINTS ALL IMMEDIATE")
        .await
        .unwrap();
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn a_twin_with_a_separate_test_label_is_refused_by_external_id() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    post_with_twin(&tx, "BANGKOK-TEST").await;
    let error = tx
        .batch_execute("SET CONSTRAINTS ALL IMMEDIATE")
        .await
        .unwrap_err();
    let db = error.as_db_error().expect("a database error");
    assert_eq!(db.code(), &SqlState::CHECK_VIOLATION, "{db:?}");
    let expected = "the TEST election 'BKK-TEST' carries permission label 'BANGKOK-TEST', \
                    but its Post's label is 'BANGKOK'";
    assert!(db.message().starts_with(expected), "{}", db.message());
}
