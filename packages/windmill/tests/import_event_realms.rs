// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! An import's event realms against a local Keycloak stand-in
//! (sequentech/meta#15549): a failed import leaves no realm it created, and
//! a re-import over a realm left without its event recreates that realm.

#[path = "support/fake_realms.rs"]
mod fake_realms;

use fake_realms::FakeKeycloak;
use sequent_core::services::keycloak::get_event_realm;
use std::collections::BTreeSet;
use windmill::services::import::configuration_package_sections::{
    paired_event_changes, EventState, PairedEvent,
};
use windmill::services::import::event_realms::{
    delete_realm, realm_exists, realms_without_events, RealmsBefore,
};

const TENANT: &str = "11111111-1111-4111-8111-111111111111";
const OTHER_TENANT: &str = "99999999-9999-4999-8999-999999999999";
const OFFICIAL: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const FINAL_TEST: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const ERT: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";

fn ids(events: &[&str]) -> Vec<String> {
    events.iter().map(|e| e.to_string()).collect()
}

/// An import of the official event with its final-test and ERT companions
/// creates their realms, then its transaction rolls back. What it deletes is
/// what `discard_created_realms` deletes once the rows are read under the
/// event ids' locks: the realms it created and nothing else.
#[tokio::test]
async fn a_failed_import_leaves_no_realm_it_created() {
    // The ERT realm was there before the run (and still has no event row):
    // not this run's to delete. Another tenant's realm of the same event id
    // is never this tenant's.
    let ert_before = get_event_realm(TENANT, ERT);
    let other_tenant = get_event_realm(OTHER_TENANT, OFFICIAL);
    let tenant_realm = format!("tenant-{TENANT}");
    let keycloak = FakeKeycloak::start([
        ert_before.clone(),
        other_tenant.clone(),
        tenant_realm.clone(),
    ]);
    let client = keycloak.client();
    let events = ids(&[OFFICIAL, FINAL_TEST, ERT]);

    let before = RealmsBefore::read(&client, TENANT, &events).await.unwrap();
    assert_eq!(before.absent(), ids(&[OFFICIAL, FINAL_TEST]));

    // The import got as far as the official and final-test realms.
    keycloak.create(get_event_realm(TENANT, OFFICIAL));
    keycloak.create(get_event_realm(TENANT, FINAL_TEST));

    // Rolled back: no rows.
    let doomed = realms_without_events(&client, TENANT, &before.absent(), &BTreeSet::new())
        .await
        .unwrap();
    assert_eq!(
        doomed,
        vec![
            get_event_realm(TENANT, OFFICIAL),
            get_event_realm(TENANT, FINAL_TEST)
        ]
    );
    for realm in &doomed {
        delete_realm(&client, realm).await.unwrap();
    }
    assert_eq!(
        keycloak.names(),
        BTreeSet::from([ert_before, other_tenant, tenant_realm])
    );
    // Deleting again is a no-op.
    delete_realm(&client, &doomed[0]).await.unwrap();
}

/// A realm whose event row exists by the time the failed run cleans up
/// belongs to an import of the same id that committed: it stays.
#[tokio::test]
async fn a_realm_whose_event_was_committed_is_kept() {
    let keycloak = FakeKeycloak::start([]);
    let client = keycloak.client();
    let events = ids(&[OFFICIAL, FINAL_TEST]);
    let before = RealmsBefore::read(&client, TENANT, &events).await.unwrap();
    keycloak.create(get_event_realm(TENANT, OFFICIAL));
    keycloak.create(get_event_realm(TENANT, FINAL_TEST));

    let committed = BTreeSet::from([OFFICIAL.to_string()]);
    let doomed = realms_without_events(&client, TENANT, &before.absent(), &committed)
        .await
        .unwrap();
    assert_eq!(doomed, vec![get_event_realm(TENANT, FINAL_TEST)]);
}

/// The rc.46 case: a run stopped after creating the official and final-test
/// realms, with no event rows. The preview no longer refuses the package,
/// the Apply deletes the two realms, and the import then finds none of the
/// three, as on a first import.
#[tokio::test]
async fn a_reimport_over_an_orphan_realm_recreates_it() {
    let official = get_event_realm(TENANT, OFFICIAL);
    let final_test = get_event_realm(TENANT, FINAL_TEST);
    let other_tenant = get_event_realm(OTHER_TENANT, FINAL_TEST);
    let keycloak =
        FakeKeycloak::start([official.clone(), final_test.clone(), other_tenant.clone()]);
    let client = keycloak.client();
    let events = ids(&[OFFICIAL, FINAL_TEST, ERT]);

    // Preview: what the target holds of each event.
    let mut paired = Vec::new();
    for (event_id, role) in [
        (OFFICIAL, "official"),
        (FINAL_TEST, "final-test"),
        (ERT, "ert"),
    ] {
        let realm = get_event_realm(TENANT, event_id);
        paired.push(PairedEvent {
            event_id: event_id.to_string(),
            external_id: format!("ov-{role}"),
            role,
            state: if realm_exists(&client, &realm).await.unwrap() {
                EventState::RealmOnly
            } else {
                EventState::Absent
            },
            census: None,
        });
    }
    let census = BTreeSet::from(["v1".to_string()]);
    let preview = paired_event_changes(&paired, &census, vec![]);
    assert!(preview.blockers.is_empty(), "{:?}", preview.blockers);
    assert!(preview.needs_apply);

    // Apply: no event rows, so the orphan realms are deleted.
    let orphans = realms_without_events(&client, TENANT, &events, &BTreeSet::new())
        .await
        .unwrap();
    assert_eq!(orphans, vec![official.clone(), final_test.clone()]);
    for realm in &orphans {
        delete_realm(&client, realm).await.unwrap();
    }
    assert_eq!(keycloak.names(), BTreeSet::from([other_tenant.clone()]));

    // The import starts as a first one would, so its own compensation covers
    // all three realms it creates.
    let before = RealmsBefore::read(&client, TENANT, &events).await.unwrap();
    assert_eq!(before.absent(), events);
    for event_id in &events {
        keycloak.create(get_event_realm(TENANT, event_id));
    }
    assert_eq!(keycloak.names().len(), 4);
}
