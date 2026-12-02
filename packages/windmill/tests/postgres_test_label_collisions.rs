// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A package's ERT test twins may share their permission label only with
//! other test twins of the tenant (meta#15555), against the migrated schema.
//! Every test writes its own rows in a transaction and rolls it back.

#[path = "support/schema.rs"]
mod schema;

use deadpool_postgres::Transaction;
use serde_json::{json, Value};
use uuid::Uuid;
use windmill::postgres::election::{get_label_holders, LabelHolder};

async fn new_tenant(tx: &Transaction<'_>) -> Uuid {
    let tenant = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("tenant-{tenant}")],
    )
    .await
    .unwrap();
    tenant
}

async fn new_event(tx: &Transaction<'_>, tenant: &Uuid) -> Uuid {
    let event = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
         VALUES ($1, $2, 'RSA256')",
        &[&event, tenant],
    )
    .await
    .unwrap();
    event
}

async fn election(tx: &Transaction<'_>, tenant: &Uuid, event: &Uuid, label: &str, notes: Value) {
    tx.execute(
        "INSERT INTO sequent_backend.election
         (id, tenant_id, election_event_id, permission_label, annotations)
         VALUES ($1, $2, $3, $4, $5)",
        &[&Uuid::new_v4(), tenant, event, &label, &notes],
    )
    .await
    .unwrap();
}

fn labels(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

#[tokio::test]
async fn existing_records_outside_the_twins_scope_are_collisions() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = new_tenant(&tx).await;
    let own = new_event(&tx, &tenant).await;
    let other = new_event(&tx, &tenant).await;
    // An official or legacy election of another event already holds the label.
    election(&tx, &tenant, &other, "BANGKOK-TEST", json!({})).await;
    election(&tx, &tenant, &other, "HONGKONG-TEST", Value::Null).await;
    // Named like a twin, but not one: a blank test_copy_of is no twin.
    let blank = json!({"test_copy_of": " "});
    election(&tx, &tenant, &other, "PARIS-TEST", blank).await;
    // Postgres' btrim keeps a tab that Rust's trim drops: still no twin.
    let tab = json!({"test_copy_of": "\t"});
    election(&tx, &tenant, &other, "ROME-TEST", tab).await;
    // Another event's test twin of the same Post shares the TEST scope.
    let twin = json!({"test_copy_of": "e1"});
    election(&tx, &tenant, &other, "CANBERRA-TEST", twin).await;
    // The package's own events are replaced by the import.
    election(&tx, &tenant, &own, "MELBOURNE-TEST", json!({})).await;
    // Another tenant's elections are never seen.
    let elsewhere = new_tenant(&tx).await;
    let foreign = new_event(&tx, &elsewhere).await;
    election(&tx, &elsewhere, &foreign, "TOKYO-TEST", json!({})).await;

    let wanted = labels(&[
        "BANGKOK-TEST",
        "CANBERRA-TEST",
        "HONGKONG-TEST",
        "MELBOURNE-TEST",
        "PARIS-TEST",
        "ROME-TEST",
        "TOKYO-TEST",
    ]);
    let tenant_id = tenant.to_string();
    let own_events = vec![own.to_string()];
    let not_twins = LabelHolder::NotTestTwin;
    let collisions = get_label_holders(&tx, &tenant_id, &wanted, &own_events, not_twins)
        .await
        .unwrap();
    let other = other.to_string();
    assert_eq!(
        collisions,
        vec![
            ("BANGKOK-TEST".to_string(), other.clone()),
            ("HONGKONG-TEST".to_string(), other.clone()),
            ("PARIS-TEST".to_string(), other.clone()),
            ("ROME-TEST".to_string(), other),
        ]
    );
    // A package without labelled twins checks nothing.
    let none = get_label_holders(&tx, &tenant_id, &[], &[], not_twins)
        .await
        .unwrap();
    assert!(none.is_empty());
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn an_existing_twins_test_label_is_held_against_official_elections() {
    let mut client = schema::pool().await.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = new_tenant(&tx).await;
    let own = new_event(&tx, &tenant).await;
    let other = new_event(&tx, &tenant).await;
    // Another event's twin already carries the TEST label.
    let twin = json!({"test_copy_of": "e1"});
    election(&tx, &tenant, &other, "BANGKOK-TEST", twin.clone()).await;
    // A legacy official election of the same name is no twin.
    election(&tx, &tenant, &other, "PARIS-TEST", json!({})).await;
    // The package's own events are replaced by the import.
    election(&tx, &tenant, &own, "MELBOURNE-TEST", twin.clone()).await;
    // Another tenant's twins are never seen.
    let elsewhere = new_tenant(&tx).await;
    let foreign = new_event(&tx, &elsewhere).await;
    election(&tx, &elsewhere, &foreign, "TOKYO-TEST", twin).await;

    let wanted = labels(&[
        "BANGKOK-TEST",
        "MELBOURNE-TEST",
        "PARIS-TEST",
        "TOKYO-TEST",
    ]);
    let tenant_id = tenant.to_string();
    let own_events = vec![own.to_string()];
    let twins = LabelHolder::TestTwin;
    let held = get_label_holders(&tx, &tenant_id, &wanted, &own_events, twins)
        .await
        .unwrap();
    let other = other.to_string();
    assert_eq!(held, vec![("BANGKOK-TEST".to_string(), other)]);
    tx.rollback().await.unwrap();
}
