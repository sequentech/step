// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! An election event import's Keycloak realms, kept in step with its
//! database transaction (sequentech/meta#15549).
//!
//! The import creates each event's realm (`tenant-<tenant>-event-<event>`)
//! before it writes the event row, in a transaction that Keycloak is not part
//! of. When that transaction fails or rolls back, the rows are gone but the
//! realms stay, and a package's deterministic event ids make the next import
//! of the same package meet them. So:
//!
//! - a failed import deletes the realms that it created: those of its events
//!   that had no realm before it started and still have no event row
//!   ([`discard_created_realms`]);
//! - a package Apply recreates a realm left without its event by a run that
//!   could not clean up after itself (a stopped worker): it deletes that realm
//!   before the import, which then creates it fresh
//!   ([`recreate_orphan_realms`]).
//!
//! Only realms that `parse_realm` reads as this tenant's realm of that event
//! are touched, and only while no election event row with that id exists in
//! any tenant. The event id's import lock is held meanwhile, so an import of
//! the same id that is still running is waited for, never undone.

use crate::postgres::election_event::{election_event_id_exists, lock_election_event_id};
use crate::services::database::get_hasura_pool;
use crate::services::jwks::remove_realm_jwks;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Client as DbClient;
use keycloak::KeycloakTokenSupplier;
use sequent_core::services::keycloak::{
    get_event_realm, parse_realm, KeycloakAdminClient, PubKeycloakAdmin,
};
use std::collections::{BTreeMap, BTreeSet};
use tracing::{info, warn};

/// The realm of `event_id` in `tenant_id`, once both are UUIDs and
/// `parse_realm` reads the name back as exactly that tenant and event.
pub fn owned_event_realm(tenant_id: &str, event_id: &str) -> Result<String> {
    uuid::Uuid::parse_str(tenant_id).with_context(|| format!("tenant id {tenant_id}"))?;
    uuid::Uuid::parse_str(event_id).with_context(|| format!("election event id {event_id}"))?;
    let realm = get_event_realm(tenant_id, event_id);
    match parse_realm(&realm) {
        Some((tenant, Some(event))) if tenant == tenant_id && event == event_id => Ok(realm),
        _ => Err(anyhow!(
            "realm {realm} is not tenant {tenant_id}'s realm of event {event_id}"
        )),
    }
}

/// Whether `realm` exists in Keycloak. Anything but found or not found is an
/// error, never taken for either.
pub async fn realm_exists(client: &PubKeycloakAdmin, realm: &str) -> Result<bool> {
    let response = client
        .client
        .get(format!("{}/admin/realms/{realm}", client.url))
        .bearer_auth(client.token_supplier.get(&client.url).await?)
        .send()
        .await?;
    match response.status().as_u16() {
        200..=299 => Ok(true),
        404 => Ok(false),
        status => Err(anyhow!("GET realm {realm}: HTTP {status}")),
    }
}

/// Deletes `realm`. A realm that is already gone is deleted.
pub async fn delete_realm(client: &PubKeycloakAdmin, realm: &str) -> Result<()> {
    let response = client
        .client
        .delete(format!("{}/admin/realms/{realm}", client.url))
        .bearer_auth(client.token_supplier.get(&client.url).await?)
        .send()
        .await?;
    match response.status().as_u16() {
        200..=299 | 404 => Ok(()),
        status => Err(anyhow!("DELETE realm {realm}: HTTP {status}")),
    }
}

/// Which of an import's events had a realm before it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealmsBefore {
    tenant_id: String,
    existed: BTreeMap<String, bool>,
}

impl RealmsBefore {
    /// Reads, for each of `event_ids`, whether its realm exists now.
    pub async fn read(
        client: &PubKeycloakAdmin,
        tenant_id: &str,
        event_ids: &[String],
    ) -> Result<Self> {
        let mut existed = BTreeMap::new();
        for event_id in event_ids {
            let realm = owned_event_realm(tenant_id, event_id)?;
            existed.insert(event_id.clone(), realm_exists(client, &realm).await?);
        }
        Ok(Self {
            tenant_id: tenant_id.to_string(),
            existed,
        })
    }

    pub fn tenant_id(&self) -> &str {
        &self.tenant_id
    }

    /// The events that had no realm: any realm of theirs found afterwards
    /// was created by this import, or by one of the same id that the import
    /// lock makes wait for or finish first.
    pub fn absent(&self) -> Vec<String> {
        self.existed
            .iter()
            .filter(|(_, existed)| !**existed)
            .map(|(event_id, _)| event_id.clone())
            .collect()
    }
}

/// Of `event_ids`, the realms in `tenant_id` that exist in Keycloak while
/// their event has no row (`rows` are the ids that have one).
pub async fn realms_without_events(
    client: &PubKeycloakAdmin,
    tenant_id: &str,
    event_ids: &[String],
    rows: &BTreeSet<String>,
) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for event_id in event_ids {
        if rows.contains(event_id) {
            continue;
        }
        let realm = owned_event_realm(tenant_id, event_id)?;
        if realm_exists(client, &realm).await? {
            found.push(realm);
        }
    }
    Ok(found)
}

/// Locks each of `event_ids` for the transaction's life, as an import of it
/// does, and returns those with an election event row in any tenant.
async fn lock_and_read_rows(
    transaction: &deadpool_postgres::Transaction<'_>,
    event_ids: &[String],
) -> Result<BTreeSet<String>> {
    let mut rows = BTreeSet::new();
    for event_id in event_ids {
        lock_election_event_id(transaction, event_id).await?;
        if election_event_id_exists(transaction, event_id).await? {
            rows.insert(event_id.clone());
        }
    }
    Ok(rows)
}

/// Removes the realm's keys from the published JWKS, then the realm.
async fn discard(client: &PubKeycloakAdmin, realm: &str) -> Result<()> {
    if let Err(error) = remove_realm_jwks(realm).await {
        warn!("Could not remove the JWKS keys of realm {realm}: {error:?}");
    }
    delete_realm(client, realm).await
}

/// Of the realms of `before`'s events that had none before the import, those
/// that exist while their event has no row: what a failed import created. The
/// event ids stay locked until `transaction` ends.
pub async fn created_realms_in(
    transaction: &deadpool_postgres::Transaction<'_>,
    client: &PubKeycloakAdmin,
    before: &RealmsBefore,
) -> Result<Vec<String>> {
    let candidates = before.absent();
    let rows = lock_and_read_rows(transaction, &candidates).await?;
    realms_without_events(client, before.tenant_id(), &candidates, &rows).await
}

/// After an import of `before`'s events failed: deletes the realms it
/// created ([`created_realms_in`]). Returns the realms deleted.
pub async fn discard_created_realms(before: &RealmsBefore) -> Result<Vec<String>> {
    if before.absent().is_empty() {
        return Ok(vec![]);
    }
    let mut db: DbClient = get_hasura_pool().await.get().await?;
    let transaction = db.transaction().await?;
    let client = KeycloakAdminClient::pub_new().await?;
    let realms = created_realms_in(&transaction, &client, before).await?;
    for realm in &realms {
        discard(&client, realm).await?;
        info!("Deleted realm {realm}, created by an import that did not complete");
    }
    transaction.commit().await?;
    Ok(realms)
}

/// Of a package's events `event_ids` (its deterministic ids on this tenant),
/// the realms that exist without an event row: left by an earlier run that
/// stopped part-way. The event ids stay locked until `transaction` ends.
///
/// The events are created together, so when any of them has a row, here or
/// in another tenant, nothing is returned and the run is refused: a preview
/// showed none of them, and that row is not this import's to settle.
pub async fn orphan_realms_in(
    transaction: &deadpool_postgres::Transaction<'_>,
    client: &PubKeycloakAdmin,
    tenant_id: &str,
    event_ids: &[String],
) -> Result<Vec<String>> {
    let rows = lock_and_read_rows(transaction, event_ids).await?;
    if !rows.is_empty() {
        return Err(anyhow!(
            "election event(s) {} already exist; nothing was applied, preview again",
            rows.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    realms_without_events(client, tenant_id, event_ids, &rows).await
}

/// Before a package's events are imported: deletes the realms that an
/// earlier run left without their events ([`orphan_realms_in`]), so the import
/// creates them fresh rather than adopting stale configuration. Returns the
/// realms deleted.
pub async fn recreate_orphan_realms(tenant_id: &str, event_ids: &[String]) -> Result<Vec<String>> {
    let mut db: DbClient = get_hasura_pool().await.get().await?;
    let transaction = db.transaction().await?;
    let client = KeycloakAdminClient::pub_new().await?;
    let realms = orphan_realms_in(&transaction, &client, tenant_id, event_ids).await?;
    for realm in &realms {
        discard(&client, realm).await?;
        info!("Deleted realm {realm}, left without its event by an earlier import");
    }
    transaction.commit().await?;
    Ok(realms)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT: &str = "11111111-1111-4111-8111-111111111111";
    const EVENT: &str = "22222222-2222-4222-8222-222222222222";

    #[test]
    fn only_a_tenants_own_event_realm_is_named() {
        assert_eq!(
            owned_event_realm(TENANT, EVENT).unwrap(),
            format!("tenant-{TENANT}-event-{EVENT}")
        );
        for (tenant, event) in [
            ("", EVENT),
            (TENANT, ""),
            ("step", EVENT),
            (TENANT, "x-event-y"),
            (TENANT, "../master"),
            (&format!("{TENANT}-event-{EVENT}") as &str, EVENT),
        ] {
            assert!(
                owned_event_realm(tenant, event).is_err(),
                "{tenant} / {event}"
            );
        }
    }

    #[test]
    fn only_the_events_without_a_realm_before_are_candidates() {
        let before = RealmsBefore {
            tenant_id: TENANT.into(),
            existed: BTreeMap::from([("a".into(), true), ("b".into(), false)]),
        };
        assert_eq!(before.absent(), vec!["b".to_string()]);
    }
}
