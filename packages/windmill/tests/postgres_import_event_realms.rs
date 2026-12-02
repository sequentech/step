// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Which event realms an import deletes, read under the event ids' import
//! locks against the database and a local Keycloak stand-in
//! (sequentech/meta#15549): never the realm of an event whose row exists,
//! in this tenant or another.
//!
//! Needs the PostgreSQL server `HASURA_DB__*` names; every test rolls back.

#[path = "support/fake_realms.rs"]
mod fake_realms;
#[path = "support/schema.rs"]
mod schema;

use deadpool_postgres::Transaction;
use fake_realms::FakeKeycloak;
use sequent_core::services::keycloak::get_event_realm;
use std::collections::BTreeSet;
use uuid::Uuid;
use windmill::services::import::event_realms::{created_realms_in, orphan_realms_in, RealmsBefore};

async fn tenant(tx: &Transaction<'_>) -> String {
    let tenant = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("tenant-{tenant}")],
    )
    .await
    .unwrap();
    tenant.to_string()
}

async fn event_row(tx: &Transaction<'_>, tenant: &str, event: &str) {
    tx.execute(
        "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
         VALUES ($1, $2, 'RSA256')",
        &[
            &Uuid::parse_str(event).unwrap(),
            &Uuid::parse_str(tenant).unwrap(),
        ],
    )
    .await
    .unwrap();
}

fn new_ids(count: usize) -> Vec<String> {
    (0..count).map(|_| Uuid::new_v4().to_string()).collect()
}

/// A failed import created three realms; one of its event ids has a row by
/// the time it cleans up (an import of the same id that committed). Only the
/// other two realms are deleted.
#[tokio::test]
async fn a_failed_import_deletes_only_the_realms_of_events_without_rows() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx).await;
    let events = new_ids(3);
    let keycloak = FakeKeycloak::start([]);
    let admin = keycloak.client();

    let before = RealmsBefore::read(&admin, &tenant, &events).await.unwrap();
    for event in &events {
        keycloak.create(get_event_realm(&tenant, event));
    }
    event_row(&tx, &tenant, &events[1]).await;

    let created = created_realms_in(&tx, &admin, &before).await.unwrap();
    assert_eq!(
        created.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            get_event_realm(&tenant, &events[0]),
            get_event_realm(&tenant, &events[2]),
        ])
    );
    tx.rollback().await.unwrap();
}

/// A re-import over realms left without their events: they are recreated
/// while no event has a row; with any of the package's events present, here
/// or in another tenant, nothing is touched and the Apply is refused.
#[tokio::test]
async fn orphan_realms_are_recreated_only_while_no_event_row_exists() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tenant = tenant(&tx).await;
    let events = new_ids(3);
    let orphans = [
        get_event_realm(&tenant, &events[0]),
        get_event_realm(&tenant, &events[1]),
    ];
    let keycloak = FakeKeycloak::start(orphans.clone());
    let admin = keycloak.client();

    let found = orphan_realms_in(&tx, &admin, &tenant, &events)
        .await
        .unwrap();
    assert_eq!(found, orphans.to_vec());

    // The ERT event's id has a row in another tenant: refused.
    let other = self::tenant(&tx).await;
    event_row(&tx, &other, &events[2]).await;
    let refused = orphan_realms_in(&tx, &admin, &tenant, &events)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains(&events[2]), "{refused}");
    assert!(refused.contains("already exist"), "{refused}");
    assert_eq!(keycloak.names().len(), 2, "nothing was deleted");
    tx.rollback().await.unwrap();
}
