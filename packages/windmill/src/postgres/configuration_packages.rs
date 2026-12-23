// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Imported configuration packages and the revocation lists a tenant has
//! seen.

use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::election_config::companion::CompanionRole;
use sequent_core::election_config::manifest::Manifest;
use sequent_core::election_config::package_verify::{LastImport, VerifiedPackage};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sha2::{Digest, Sha256};
use tracing::instrument;

/// Names the advisory lock that serializes a tenant's package imports.
const IMPORT_LOCK_NAMESPACE: &str = "configuration-package-import";

/// Holds the tenant's other package imports back until this transaction
/// ends, so the revocation lists and the last revision an import reads are
/// the ones every earlier import left.
#[instrument(skip(hasura_transaction), err)]
pub async fn lock_imports(hasura_transaction: &Transaction<'_>, tenant_id: &str) -> Result<()> {
    let lock_key = import_lock_key(tenant_id)?;
    hasura_transaction
        .query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
            &[&lock_key],
        )
        .await
        .context("could not lock the tenant's configuration package imports")?;
    Ok(())
}

/// The key of a tenant's package-application claim, which the
/// apply_configuration_package task holds for its whole run.
pub fn application_lock_key(tenant_id: &str) -> String {
    match parse_uuid_v4(tenant_id) {
        Ok(tenant) => format!("package-application:{tenant}"),
        Err(_) => format!("package-application:{tenant_id}"),
    }
}

/// Takes, until the transaction ends, both locks that package work on the
/// tenant holds: the application claim and the import lock. Returns false,
/// taking neither, when either is held, so whoever asks can refuse instead
/// of changing what a running application or import trusts.
#[instrument(skip(hasura_transaction), err)]
pub async fn try_lock_package_work(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
) -> Result<bool> {
    let locked: bool = hasura_transaction
        .query_one(
            "SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0))
                AND pg_try_advisory_xact_lock(hashtextextended($2, 0))",
            &[
                &application_lock_key(tenant_id),
                &import_lock_key(tenant_id)?,
            ],
        )
        .await
        .context("could not check the tenant's package work")?
        .get(0);
    Ok(locked)
}

pub(crate) fn import_lock_key(tenant_id: &str) -> Result<String> {
    Ok(format!(
        "{IMPORT_LOCK_NAMESPACE}:{}",
        parse_uuid_v4(tenant_id)?
    ))
}

/// The same lock as [`lock_imports`], held on a connection of its own until
/// the value is dropped. The connection is taken out of the pool and closes
/// with it, so the lock (its transaction's) never outlives the holder, not
/// even on a panic, and never returns to the pool held.
pub struct ImportsHeld(#[allow(dead_code)] deadpool_postgres::ClientWrapper);

#[instrument(skip(pool), err)]
pub async fn hold_imports(pool: &deadpool_postgres::Pool, tenant_id: &str) -> Result<ImportsHeld> {
    let lock_key = import_lock_key(tenant_id)?;
    let client = deadpool_postgres::Object::take(
        pool.get()
            .await
            .context("could not get a connection to hold the tenant's package imports")?,
    );
    client.batch_execute("BEGIN").await?;
    client
        .query_one(
            "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
            &[&lock_key],
        )
        .await
        .context("could not lock the tenant's configuration package imports")?;
    Ok(ImportsHeld(client))
}

/// The newest package imported for a configuration.
#[instrument(skip(hasura_transaction), err)]
pub async fn last_import(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    external_id: &str,
) -> Result<Option<LastImport>> {
    let row = hasura_transaction
        .query_opt(
            "SELECT revision, manifest_sha256 FROM sequent_backend.configuration_package
             WHERE tenant_id = $1 AND external_id = $2
             ORDER BY revision DESC LIMIT 1",
            &[&parse_uuid_v4(tenant_id)?, &external_id],
        )
        .await?;
    Ok(row.map(|row| LastImport {
        revision: row.get::<_, i64>(0) as u64,
        manifest_sha256: row.get(1),
    }))
}

/// Records a verified package as imported into `election_event_id`, under
/// `external_id`: the configuration's own, or a companion's for the event a
/// package creates beside it. The manifest is stored as it was signed.
#[instrument(skip(hasura_transaction, package), err)]
pub async fn record_import(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    package: &VerifiedPackage,
    external_id: &str,
) -> Result<()> {
    let revision = i64::try_from(package.manifest.configuration.revision)
        .context("the revision is out of range")?;
    hasura_transaction
        .execute(
            "INSERT INTO sequent_backend.configuration_package
                (tenant_id, election_event_id, external_id, revision, manifest_sha256, manifest,
                 signer_subject, signer_serial, signer_fingerprint, approvers)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &external_id,
                &revision,
                &package.manifest_sha256,
                &serde_json::to_value(&package.manifest)?,
                &package.signer.subject,
                &package.signer.serial,
                &package.signer.fingerprint_sha256,
                &serde_json::to_value(&package.approvers)?,
            ],
        )
        .await
        .context("could not record the imported configuration package")?;
    Ok(())
}

/// The manifest of the package an election event was imported from, and
/// its digest, if it was imported from one.
#[instrument(skip(hasura_transaction), err)]
pub async fn manifest_of_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<(Manifest, String)>> {
    let row = hasura_transaction
        .query_opt(
            "SELECT manifest, manifest_sha256 FROM sequent_backend.configuration_package
             WHERE tenant_id = $1 AND election_event_id = $2
             ORDER BY revision DESC LIMIT 1",
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await?;
    row.map(|row| -> Result<(Manifest, String)> {
        Ok((serde_json::from_value(row.get(0))?, row.get(1)))
    })
    .transpose()
}

/// The companion role an election event was imported as, if it was: its
/// newest package is recorded under the external id of a companion that
/// package declares, rather than under the configuration's own.
#[instrument(skip(hasura_transaction), err)]
pub async fn companion_role_of_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<CompanionRole>> {
    let row = hasura_transaction
        .query_opt(
            "SELECT external_id, manifest FROM sequent_backend.configuration_package
             WHERE tenant_id = $1 AND election_event_id = $2
             ORDER BY revision DESC LIMIT 1",
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let recorded: String = row.get(0);
    let manifest: Manifest = serde_json::from_value(row.get(1))?;
    Ok(companion_role(&manifest, &recorded))
}

/// The role of the companion recorded under `recorded`, among those
/// `manifest` declares; none for the configuration's own event.
pub fn companion_role(manifest: &Manifest, recorded: &str) -> Option<CompanionRole> {
    manifest
        .content
        .companion_events
        .iter()
        .find(|companion| companion.external_id == recorded)
        .map(|companion| companion.role)
}

/// Every revocation list the tenant has seen, DER.
#[instrument(skip(hasura_transaction), err)]
pub async fn revocation_lists(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
) -> Result<Vec<Vec<u8>>> {
    Ok(hasura_transaction
        .query(
            "SELECT der FROM sequent_backend.configuration_revocation_list WHERE tenant_id = $1",
            &[&parse_uuid_v4(tenant_id)?],
        )
        .await?
        .into_iter()
        .map(|row| row.get(0))
        .collect())
}

/// Keeps revocation lists (DER) so they apply to every later import.
#[instrument(skip(hasura_transaction, lists), err)]
pub async fn remember_revocation_lists(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    lists: &[Vec<u8>],
) -> Result<()> {
    let tenant = parse_uuid_v4(tenant_id)?;
    for der in lists {
        let sha256 = hex::encode(Sha256::digest(der));
        hasura_transaction
            .execute(
                "INSERT INTO sequent_backend.configuration_revocation_list (tenant_id, sha256, der)
                 VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                &[&tenant, &sha256, der],
            )
            .await?;
    }
    Ok(())
}

/// The newest package imported for a configuration, with the event it was
/// imported into.
#[instrument(skip(hasura_transaction), err)]
pub async fn last_import_with_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    external_id: &str,
) -> Result<Option<(LastImport, String)>> {
    let row = hasura_transaction
        .query_opt(
            "SELECT revision, manifest_sha256, election_event_id FROM sequent_backend.configuration_package
             WHERE tenant_id = $1 AND external_id = $2
             ORDER BY revision DESC LIMIT 1",
            &[&parse_uuid_v4(tenant_id)?, &external_id],
        )
        .await?;
    Ok(row.map(|row| {
        (
            LastImport {
                revision: row.get::<_, i64>(0) as u64,
                manifest_sha256: row.get(1),
            },
            row.get::<_, uuid::Uuid>(2).to_string(),
        )
    }))
}
