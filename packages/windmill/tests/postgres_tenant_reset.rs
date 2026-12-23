// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A tenant reset returns the tenant's Postgres rows to the baseline taken
//! before its first configuration package, and touches no other tenant.
//!
//! Needs the PostgreSQL server `HASURA_DB__*` names; every test rolls back.

#[path = "support/schema.rs"]
mod schema;

use deadpool_postgres::Transaction;
use protocol_board::TrusteeSecrets;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::ceremonies::TrusteeKeysCustody;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;
use windmill::postgres::tenant::allow_configuration_signing_change;
use windmill::postgres::tenant_reset::apply_runs;
use windmill::postgres::tenant_reset::{
    allow_tenant_reset, capture_new_tenant_rows, capture_rows, capture_tenant_row,
    claim_application, claim_reset, delete_tenant_rows, get_baseline, hold_against_reset,
    lifecycle_state, lock_tenant, operator_provisioned_tables, other_tenants, purge_tenant_rows,
    reset_tenant_row, restore_rows, restore_tenant_row, save_baseline, set_lifecycle_state,
    tenant_tables, try_application_lock, ApplicationClaim, Baseline, LifecycleState, TableRole,
    NOT_RESTORED_TABLES, PLUGIN_TABLES, PRESERVED_TABLES, TENANT_LOG_TABLES,
};
use windmill::postgres::trusted_write::trusted_write;
use windmill::services::tenant_reset::{
    forget_deleted_tenants, pending_deleted_tenants, preview_in, record_baseline,
    record_deleted_tenants, settle_unfinished_tenants, DeletedTenant, Manifest, Refusal,
    DELETED_TENANTS_ANNOTATION, ERASE_BALLOTS_PHRASE,
};
use windmill::services::trustee_registration::{
    register_trustee_keys, TrusteeKeysError, TrusteeKeysRegistration,
};

const TRUST: &str =
    r#"{"policy": "required", "package_roots": "", "staff_roots": "", "required_approvals": 2}"#;

async fn tenant(tx: &Transaction<'_>, slug: &str) -> Uuid {
    let id = Uuid::new_v4();
    allow_configuration_signing_change(tx, &id.to_string())
        .await
        .unwrap();
    let settings: Value = json!({
        "theme": "dark",
        "configuration_signing": serde_json::from_str::<Value>(TRUST).unwrap(),
    });
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug, annotations, settings) \
         VALUES ($1, $2, $3, $4)",
        &[
            &id,
            &format!("{slug}-{id}"),
            &json!({"css": "before"}),
            &settings,
        ],
    )
    .await
    .unwrap();
    tx.execute(
        "SELECT set_config('sequent.configuration_signing_tenant', '', true)",
        &[],
    )
    .await
    .unwrap();
    id
}

/// What an installer seeds before any package: a trustee, a secret and a
/// tenant-level document.
async fn seed(tx: &Transaction<'_>, tenant: Uuid) {
    tx.execute(
        "INSERT INTO sequent_backend.trustee (tenant_id, name, public_key) VALUES ($1, 'seeded', 'pk-seeded')",
        &[&tenant],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.secret (tenant_id, key, value) VALUES ($1, $2, '\\x0102')",
        &[&tenant, &format!("seeded-{tenant}")],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.document (tenant_id, name) VALUES ($1, 'logo.png')",
        &[&tenant],
    )
    .await
    .unwrap();
}

/// A staged upload: its document, staging row and messaging credentials.
async fn stage(tx: &Transaction<'_>, tenant: Uuid) {
    let document: Uuid = tx
        .query_one(
            "INSERT INTO sequent_backend.document (tenant_id, name) VALUES ($1, 'delivery.zip') RETURNING id",
            &[&tenant],
        )
        .await
        .unwrap()
        .get(0);
    tx.execute(
        "INSERT INTO sequent_backend.configuration_package_staging (tenant_id, document_id) VALUES ($1, $2)",
        &[&tenant, &document],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.secret (tenant_id, key, value) VALUES ($1, $2, '\\x03')",
        &[
            &tenant,
            &format!("configuration-package-staging-{document}-messaging-credentials"),
        ],
    )
    .await
    .unwrap();
}

/// What an Apply and later use leave: an event, package history, a roster,
/// tasks, more trustees, entries for the tenant and the event log.
async fn import(tx: &Transaction<'_>, tenant: Uuid) -> Uuid {
    let event = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol) VALUES ($1, $2, 'RSA')",
        &[&event, &tenant],
    )
    .await
    .unwrap();
    // Its guard lets a sealing row go only with its event.
    tx.execute(
        "INSERT INTO sequent_backend.cast_vote_sealing_required (tenant_id, election_event_id) VALUES ($1, $2)",
        &[&tenant, &event],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.configuration_package (tenant_id, election_event_id, external_id, \
         revision, manifest_sha256, manifest, signer_subject, signer_serial, signer_fingerprint, approvers) \
         VALUES ($1, $2, 'pkg', 1, repeat('a', 64), '{}', 's', '1', 'f', '[]')",
        &[&tenant, &event],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.managed_webauthn_roster (tenant_id, roster_json, sha256, generation, activated_by) \
         VALUES ($1, '{}', repeat('b', 64), 1, 'admin')",
        &[&tenant],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.tasks_execution (tenant_id, name, type, execution_status, executed_by_user) \
         VALUES ($1, 'apply', 'APPLY_CONFIGURATION_PACKAGE', 'SUCCESS', 'admin')",
        &[&tenant],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.trustee (tenant_id, name, public_key) VALUES ($1, 'imported', 'pk-imported')",
        &[&tenant],
    )
    .await
    .unwrap();
    tx.execute(
        "UPDATE sequent_backend.trustee SET public_key = 'pk-changed' WHERE tenant_id = $1 AND name = 'seeded'",
        &[&tenant],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.document (tenant_id, election_event_id, name) VALUES ($1, $2, 'ballot.pdf')",
        &[&tenant, &event],
    )
    .await
    .unwrap();
    for event_id in [None, Some(event)] {
        tx.execute(
            "INSERT INTO sequent_backend.audit_log_outbox (tenant_id, election_event_id, statement_kind, \
             event_type, log_type, description, details) VALUES ($1, $2, 'AdminChange', 'USER', 'INFO', 'd', '{}')",
            &[&tenant, &event_id],
        )
        .await
        .unwrap();
    }
    tx.execute(
        "UPDATE sequent_backend.tenant SET annotations = '{\"css\": \"after\"}', \
         settings = settings || '{\"theme\": \"light\", \"imported\": true}' WHERE id = $1",
        &[&tenant],
    )
    .await
    .unwrap();
    event
}

/// Every row the tenant has, per table, as sorted JSON (for comparisons).
async fn snapshot(tx: &Transaction<'_>, tenant: Uuid) -> BTreeMap<String, Vec<String>> {
    let mut all = BTreeMap::new();
    for table in tenant_tables(tx).await.unwrap() {
        let sql = format!(
            "SELECT to_jsonb(r)::text FROM sequent_backend.\"{}\" r WHERE tenant_id = $1",
            table.name
        );
        let mut rows: Vec<String> = tx
            .query(sql.as_str(), &[&tenant])
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
        rows.sort();
        if !rows.is_empty() {
            all.insert(table.name, rows);
        }
    }
    all
}

async fn take_baseline(tx: &Transaction<'_>, tenant: Uuid) {
    let id = tenant.to_string();
    let baseline = Baseline {
        tenant_row: capture_tenant_row(tx, &id).await.unwrap(),
        rows: capture_rows(tx, &id).await.unwrap(),
        realm: json!({}),
    };
    assert!(save_baseline(tx, &id, &baseline, None).await.unwrap());
    assert!(
        !save_baseline(tx, &id, &Baseline::default(), None)
            .await
            .unwrap(),
        "a second baseline replaced the first"
    );
}

async fn reset(tx: &Transaction<'_>, tenant: Uuid, keep_task: Option<Uuid>) {
    let id = tenant.to_string();
    claim_reset(tx, &id, false).await.unwrap();
    allow_tenant_reset(tx, &id).await.unwrap();
    let baseline = get_baseline(tx, &id).await.unwrap().unwrap();
    purge_tenant_rows(tx, &id, keep_task).await.unwrap();
    restore_rows(tx, &id, &baseline.rows).await.unwrap();
    restore_tenant_row(tx, &id, &baseline.tenant_row)
        .await
        .unwrap();
    set_lifecycle_state(tx, &id, LifecycleState::Active)
        .await
        .unwrap();
    tx.execute("SELECT set_config('sequent.tenant_reset', '', true)", &[])
        .await
        .unwrap();
}

async fn count(tx: &Transaction<'_>, sql: &str, tenant: Uuid) -> i64 {
    tx.query_one(sql, &[&tenant]).await.unwrap().get(0)
}

#[tokio::test]
async fn the_lists_name_tenant_tables() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let tables = tenant_tables(&tx).await.unwrap();
    for (name, _) in PRESERVED_TABLES
        .iter()
        .chain(TENANT_LOG_TABLES)
        .chain(NOT_RESTORED_TABLES)
        .chain(PLUGIN_TABLES)
    {
        assert!(
            tables.iter().any(|t| t.name == *name),
            "{name} is listed but has no tenant_id column"
        );
    }
    // Parents come before the tables that reference them.
    let position = |name: &str| tables.iter().position(|t| t.name == name).unwrap();
    assert!(position("election_event") < position("election"));
    assert!(position("document") < position("configuration_package_staging"));
    assert_eq!(
        tables
            .iter()
            .find(|t| t.name == "managed_webauthn_roster")
            .unwrap()
            .role,
        TableRole::NotRestored
    );
}

#[tokio::test]
async fn a_reset_returns_to_the_baseline() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();

    let target = tenant(&tx, "target").await;
    let other = tenant(&tx, "other").await;
    seed(&tx, target).await;
    seed(&tx, other).await;
    // The baseline is taken at the first upload, after its staging rows
    // exist in the retry case; they must not become part of it.
    stage(&tx, target).await;
    let before_stage_rows = {
        let mut rows = snapshot(&tx, target).await;
        rows.remove("configuration_package_staging");
        rows
    };
    take_baseline(&tx, target).await;

    import(&tx, target).await;
    import(&tx, other).await;
    let other_before = snapshot(&tx, other).await;

    // Package trust changes after the baseline: the reset keeps the new one.
    allow_configuration_signing_change(&tx, &target.to_string())
        .await
        .unwrap();
    tx.execute(
        "UPDATE sequent_backend.tenant SET settings = jsonb_set(settings, \
         '{configuration_signing,required_approvals}', '3') WHERE id = $1",
        &[&target],
    )
    .await
    .unwrap();
    tx.execute(
        "SELECT set_config('sequent.configuration_signing_tenant', '', true)",
        &[],
    )
    .await
    .unwrap();

    // The reset's own task row survives.
    let task: Uuid = tx
        .query_one(
            "INSERT INTO sequent_backend.tasks_execution (tenant_id, name, type, execution_status, executed_by_user) \
             VALUES ($1, 'reset', 'RESET_TENANT', 'IN_PROGRESS', 'admin') RETURNING id",
            &[&target],
        )
        .await
        .unwrap()
        .get(0);

    reset(&tx, target, Some(task)).await;

    let after = snapshot(&tx, target).await;
    let restored: BTreeMap<_, _> = after
        .iter()
        .filter(|(table, _)| {
            !matches!(
                table.as_str(),
                "tasks_execution" | "audit_log_outbox" | "tenant_reset_baseline"
            )
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let expected: BTreeMap<_, _> = before_stage_rows
        .into_iter()
        .map(|(table, rows)| {
            let rows = rows
                .into_iter()
                .filter(|row| {
                    !row.contains("delivery.zip") && !row.contains("configuration-package-staging-")
                })
                .collect::<Vec<_>>();
            (table, rows)
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect();
    assert_eq!(restored, expected, "rows differ from the baseline");

    assert_eq!(
        count(
            &tx,
            "SELECT count(*) FROM sequent_backend.tasks_execution WHERE tenant_id = $1",
            target
        )
        .await,
        1
    );
    // The application history a re-import consults is gone.
    assert_eq!(
        count(
            &tx,
            "SELECT count(*) FROM sequent_backend.tasks_execution WHERE tenant_id = $1 \
             AND type = 'APPLY_CONFIGURATION_PACKAGE'",
            target
        )
        .await,
        0
    );
    // The tenant log keeps its tenant-level entry and loses the event's.
    assert_eq!(
        count(
            &tx,
            "SELECT count(*) FROM sequent_backend.audit_log_outbox WHERE tenant_id = $1 AND election_event_id IS NULL",
            target
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &tx,
            "SELECT count(*) FROM sequent_backend.audit_log_outbox WHERE tenant_id = $1 AND election_event_id IS NOT NULL",
            target
        )
        .await,
        0
    );

    let row = tx
        .query_one(
            "SELECT annotations, settings, EXISTS (SELECT 1 FROM sequent_backend.tenant_reset_state \
             WHERE tenant_id = $1) FROM sequent_backend.tenant WHERE id = $1",
            &[&target],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, Value>(0), json!({"css": "before"}));
    let settings: Value = row.get(1);
    assert_eq!(settings["theme"], "dark");
    assert!(settings.get("imported").is_none());
    assert_eq!(settings["configuration_signing"]["required_approvals"], 3);
    assert!(!row.get::<_, bool>(2), "the tenant is still resetting");
    assert_eq!(
        count(
            &tx,
            "SELECT count(*) FROM sequent_backend.cast_vote_sealing_required WHERE tenant_id = $1",
            target
        )
        .await,
        0
    );

    assert_eq!(
        snapshot(&tx, other).await,
        other_before,
        "another tenant changed"
    );

    // A second reset from the same baseline gives the same rows.
    reset(&tx, target, Some(task)).await;
    assert_eq!(snapshot(&tx, target).await, after);
}

/// A tenant with no baseline goes back to what a newly created tenant has:
/// the default tenant record with its signing trust, and of its rows only
/// its log's key and the tenant-level entries of its kept log.
#[tokio::test]
async fn a_tenant_without_a_baseline_is_reset_to_a_new_tenant() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();

    // What tenant creation writes.
    let new = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug, is_active) VALUES ($1, $2, true)",
        &[&new, &format!("new-{new}")],
    )
    .await
    .unwrap();

    let old = tenant(&tx, "no-baseline").await;
    let id = old.to_string();
    // Its log's key, made under another environment slug than today's, and
    // a secret named like the log key of another tenant.
    let log_key = format!("boards/otherenvtenant{}/protocol-manager", old.simple());
    for key in [
        log_key.clone(),
        format!("boards/testtenant{}/protocol-manager", new.simple()),
    ] {
        tx.execute(
            "INSERT INTO sequent_backend.secret (tenant_id, key, value) VALUES ($1, $2, '\\x0a0b')",
            &[&old, &key],
        )
        .await
        .unwrap();
    }
    seed(&tx, old).await;
    stage(&tx, old).await;
    import(&tx, old).await;
    tx.execute(
        "UPDATE sequent_backend.tenant SET labels = '{\"imported\": true}', \
         voting_channels = '{\"online\": false}' WHERE id = $1",
        &[&old],
    )
    .await
    .unwrap();
    assert!(get_baseline(&tx, &id).await.unwrap().is_none());

    claim_reset(&tx, &id, false).await.unwrap();
    allow_tenant_reset(&tx, &id).await.unwrap();
    let rows = capture_new_tenant_rows(&tx, &id).await.unwrap();
    purge_tenant_rows(&tx, &id, None).await.unwrap();
    restore_rows(&tx, &id, &rows).await.unwrap();
    reset_tenant_row(&tx, &id).await.unwrap();
    set_lifecycle_state(&tx, &id, LifecycleState::Active)
        .await
        .unwrap();

    let fields = "SELECT labels, annotations, voting_channels, is_active \
                  FROM sequent_backend.tenant WHERE id = $1";
    let reset = tx.query_one(fields, &[&old]).await.unwrap();
    let created = tx.query_one(fields, &[&new]).await.unwrap();
    for column in 0..3 {
        assert_eq!(
            reset.get::<_, Option<Value>>(column),
            created.get::<_, Option<Value>>(column),
            "tenant column {column}"
        );
    }
    // Kept as it was: `tenant` makes it inactive.
    assert!(!reset.get::<_, bool>(3));
    let settings: Value = tx
        .query_one(
            "SELECT settings FROM sequent_backend.tenant WHERE id = $1",
            &[&old],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(
        settings,
        json!({"configuration_signing": serde_json::from_str::<Value>(TRUST).unwrap()})
    );

    let left = snapshot(&tx, old).await;
    assert_eq!(
        left.keys().cloned().collect::<Vec<_>>(),
        ["audit_log_outbox", "secret"]
    );
    let secrets: Vec<String> = tx
        .query(
            "SELECT key FROM sequent_backend.secret WHERE tenant_id = $1",
            &[&old],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(secrets, [log_key]);
    assert_eq!(
        count(
            &tx,
            "SELECT count(*) FROM sequent_backend.audit_log_outbox \
             WHERE tenant_id = $1 AND election_event_id IS NOT NULL",
            old
        )
        .await,
        0
    );
}

#[tokio::test]
async fn a_resetting_tenant_takes_no_new_rows_but_its_reset() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let target = tenant(&tx, "target").await;
    let other = tenant(&tx, "other").await;
    set_lifecycle_state(&tx, &target.to_string(), LifecycleState::Resetting)
        .await
        .unwrap();

    let insert = "INSERT INTO sequent_backend.trustee (tenant_id, name) VALUES ($1, 'late')";
    tx.execute("SAVEPOINT s", &[]).await.unwrap();
    let refused = tx.execute(insert, &[&target]).await;
    tx.execute("ROLLBACK TO SAVEPOINT s", &[]).await.unwrap();
    let message = refused
        .expect_err("an insert into a resetting tenant was allowed")
        .as_db_error()
        .map(|e| e.message().to_string())
        .unwrap_or_default();
    assert!(message.contains("is being reset"), "{message}");

    // A new reset task is let in: running the reset again finishes it.
    tx.execute(
        "INSERT INTO sequent_backend.tasks_execution (tenant_id, name, type, execution_status, executed_by_user) \
         VALUES ($1, 'reset', 'RESET_TENANT', 'IN_PROGRESS', 'admin')",
        &[&target],
    )
    .await
    .unwrap();
    tx.execute("SAVEPOINT s", &[]).await.unwrap();
    assert!(tx
        .execute(
            "INSERT INTO sequent_backend.tasks_execution (tenant_id, name, type, execution_status, executed_by_user) \
             VALUES ($1, 'export', 'EXPORT_TENANT_CONFIG', 'IN_PROGRESS', 'admin')",
            &[&target],
        )
        .await
        .is_err());
    tx.execute("ROLLBACK TO SAVEPOINT s", &[]).await.unwrap();

    // Allowing another tenant's reset doesn't open this one.
    allow_tenant_reset(&tx, &other.to_string()).await.unwrap();
    tx.execute("SAVEPOINT s", &[]).await.unwrap();
    assert!(tx.execute(insert, &[&target]).await.is_err());
    tx.execute("ROLLBACK TO SAVEPOINT s", &[]).await.unwrap();
    tx.execute(insert, &[&other]).await.unwrap();

    allow_tenant_reset(&tx, &target.to_string()).await.unwrap();
    tx.execute(insert, &[&target]).await.unwrap();
}

#[tokio::test]
async fn a_super_admin_reset_refuses_new_tenants_until_it_finishes() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let admin = tenant(&tx, "admin").await;
    let id = admin.to_string();

    claim_reset(&tx, &id, true).await.unwrap();
    tx.execute("SAVEPOINT s", &[]).await.unwrap();
    let late = Uuid::new_v4();
    allow_configuration_signing_change(&tx, &late.to_string())
        .await
        .unwrap();
    let refused = tx
        .execute(
            "INSERT INTO sequent_backend.tenant (id, slug, settings) VALUES ($1, $2, $3)",
            &[
                &late,
                &format!("late-{late}"),
                &json!({"configuration_signing": serde_json::from_str::<Value>(TRUST).unwrap()}),
            ],
        )
        .await;
    tx.execute("ROLLBACK TO SAVEPOINT s", &[]).await.unwrap();
    let message = refused
        .expect_err("a tenant was created during the super-admin reset")
        .as_db_error()
        .map(|e| e.message().to_string())
        .unwrap_or_default();
    assert!(
        message.contains("administration tenant is being reset"),
        "{message}"
    );

    set_lifecycle_state(&tx, &id, LifecycleState::Active)
        .await
        .unwrap();
    tenant(&tx, "after").await;
}

#[tokio::test]
async fn kept_rows_go_only_in_their_tenants_reset() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let target = tenant(&tx, "target").await;
    let other = tenant(&tx, "other").await;
    let event = import(&tx, target).await;
    // monitoring_event refuses deletes by design.
    tx.execute(
        "INSERT INTO sequent_backend.monitoring_event (tenant_id, election_event_id) VALUES ($1, $2)",
        &[&target, &event],
    )
    .await
    .unwrap();

    for allowed in [None, Some(other)] {
        if let Some(tenant) = allowed {
            allow_tenant_reset(&tx, &tenant.to_string()).await.unwrap();
        }
        tx.execute("SAVEPOINT s", &[]).await.unwrap();
        let purged = purge_tenant_rows(&tx, &target.to_string(), None).await;
        tx.execute("ROLLBACK TO SAVEPOINT s", &[]).await.unwrap();
        assert!(
            purged.is_err(),
            "kept rows deleted with permission {allowed:?}"
        );
    }

    allow_tenant_reset(&tx, &target.to_string()).await.unwrap();
    let counts = purge_tenant_rows(&tx, &target.to_string(), None)
        .await
        .unwrap();
    assert_eq!(counts.get("monitoring_event"), Some(&1));
}

/// A tally's provenance refuses DELETE outside the cascade from what it
/// describes, but goes in its own tenant's reset, which deletes it while
/// its results event is still there.
#[tokio::test]
async fn tally_provenance_goes_only_in_its_tenants_reset() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let target = tenant(&tx, "target").await;
    let other = tenant(&tx, "other").await;
    let event = import(&tx, target).await;
    let (results, session, post) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    tx.execute(
        "INSERT INTO sequent_backend.results_event (id, tenant_id, election_event_id) \
         VALUES ($1, $2, $3)",
        &[&results, &target, &event],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.tally_results_provenance \
         (tenant_id, election_event_id, results_event_id, tally_session_id, election_ids) \
         VALUES ($1, $2, $3, $4, ARRAY[$5::uuid])",
        &[&target, &event, &results, &session, &post],
    )
    .await
    .unwrap();
    let document: Uuid = tx
        .query_one(
            "INSERT INTO sequent_backend.document (tenant_id, election_event_id, name) \
             VALUES ($1, $2, 'results.db') RETURNING id",
            &[&target, &event],
        )
        .await
        .unwrap()
        .get(0);
    tx.execute(
        "INSERT INTO sequent_backend.tally_document_provenance \
         (document_id, tenant_id, election_event_id, results_event_id) \
         VALUES ($1, $2, $3, $4)",
        &[&document, &target, &event, &results],
    )
    .await
    .unwrap();

    for allowed in [None, Some(other)] {
        if let Some(tenant) = allowed {
            allow_tenant_reset(&tx, &tenant.to_string()).await.unwrap();
        }
        for table in ["tally_document_provenance", "tally_results_provenance"] {
            tx.execute("SAVEPOINT s", &[]).await.unwrap();
            let sql = format!("DELETE FROM sequent_backend.{table} WHERE tenant_id = $1");
            let deleted = tx.execute(sql.as_str(), &[&target]).await;
            tx.execute("ROLLBACK TO SAVEPOINT s", &[]).await.unwrap();
            assert!(
                deleted.is_err(),
                "{table} deleted with permission {allowed:?}"
            );
        }
    }

    allow_tenant_reset(&tx, &target.to_string()).await.unwrap();
    let counts = purge_tenant_rows(&tx, &target.to_string(), None)
        .await
        .unwrap();
    assert_eq!(counts.get("tally_results_provenance"), Some(&1));
    assert_eq!(counts.get("tally_document_provenance"), Some(&1));
}

#[tokio::test]
async fn the_baseline_lock_waits_for_an_event_being_written() {
    let pool = schema::pool().await;
    let mut setup = pool.get().await.unwrap();
    let tx = setup.transaction().await.unwrap();
    let target = tenant(&tx, "racing").await;
    tx.commit().await.unwrap();

    // An event insert passed the guard and has not committed yet.
    let mut writer = pool.get().await.unwrap();
    let writing = writer.transaction().await.unwrap();
    writing
        .execute(
            "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol) \
             VALUES ($1, $2, 'RSA')",
            &[&Uuid::new_v4(), &target],
        )
        .await
        .unwrap();

    // The baseline's lock can't be taken until it ends, so the check after
    // it sees the event.
    let mut capture = pool.get().await.unwrap();
    let capturing = capture.transaction().await.unwrap();
    capturing
        .batch_execute("SET LOCAL lock_timeout = '300ms'")
        .await
        .unwrap();
    let blocked = lock_tenant(&capturing, &target.to_string()).await;
    assert!(
        blocked.is_err(),
        "the lock did not wait for the event insert"
    );
    capturing.rollback().await.unwrap();
    writing.rollback().await.unwrap();

    let capturing = capture.transaction().await.unwrap();
    lock_tenant(&capturing, &target.to_string()).await.unwrap();
    capturing.rollback().await.unwrap();
}

/// A tenant on its own committed transaction, for tests across connections.
async fn committed_tenant(pool: &deadpool_postgres::Pool, slug: &str) -> Uuid {
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let id = tenant(&tx, slug).await;
    tx.commit().await.unwrap();
    id
}

async fn finish_reset(pool: &deadpool_postgres::Pool, tenant: Uuid) {
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    set_lifecycle_state(&tx, &tenant.to_string(), LifecycleState::Active)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn an_apply_queued_behind_a_reset_does_not_start() {
    let pool = schema::pool().await;
    let target = committed_tenant(&pool, "queued").await;
    let id = target.to_string();

    // The reset's claim holds the Apply lock: an Apply can't start.
    let mut resetter = pool.get().await.unwrap();
    let claiming = resetter.transaction().await.unwrap();
    lock_tenant(&claiming, &id).await.unwrap();
    assert!(try_application_lock(&claiming, &id).await.unwrap());
    claim_reset(&claiming, &id, false).await.unwrap();
    let mut applier = pool.get().await.unwrap();
    let applying = applier.transaction().await.unwrap();
    assert_eq!(
        claim_application(&applying, &id).await.unwrap(),
        ApplicationClaim::Busy
    );
    applying.rollback().await.unwrap();

    // The claim committed and the reset goes on without the lock: the
    // queued Apply gets the lock and finds the reset.
    claiming.commit().await.unwrap();
    let applying = applier.transaction().await.unwrap();
    assert_eq!(
        claim_application(&applying, &id).await.unwrap(),
        ApplicationClaim::Resetting
    );
    applying.rollback().await.unwrap();

    finish_reset(&pool, target).await;
    let applying = applier.transaction().await.unwrap();
    assert_eq!(
        claim_application(&applying, &id).await.unwrap(),
        ApplicationClaim::Claimed
    );
    applying.rollback().await.unwrap();
}

#[tokio::test]
async fn a_reset_claim_waits_for_a_ballot_being_accepted() {
    let pool = schema::pool().await;
    let target = committed_tenant(&pool, "voting").await;
    let id = target.to_string();

    // A ballot passed its status check and is not stored yet.
    let mut voter = pool.get().await.unwrap();
    let accepting = voter.transaction().await.unwrap();
    assert!(!hold_against_reset(&accepting, &id).await.unwrap());

    // The reset can't claim the tenant until it is stored.
    let mut resetter = pool.get().await.unwrap();
    let claiming = resetter.transaction().await.unwrap();
    claiming
        .batch_execute("SET LOCAL lock_timeout = '300ms'")
        .await
        .unwrap();
    assert!(
        claim_reset(&claiming, &id, false).await.is_err(),
        "the reset claimed the tenant while a ballot was being accepted"
    );
    claiming.rollback().await.unwrap();

    // Stored: the reset claims it, and the next ballot is refused.
    accepting.commit().await.unwrap();
    let claiming = resetter.transaction().await.unwrap();
    claim_reset(&claiming, &id, false).await.unwrap();
    claiming.commit().await.unwrap();
    let accepting = voter.transaction().await.unwrap();
    assert!(hold_against_reset(&accepting, &id).await.unwrap());
    accepting.rollback().await.unwrap();

    finish_reset(&pool, target).await;
}

/// The claims of the HSM runner of trustee `carol` of `tenant`.
fn runner_claims(tenant: Uuid) -> JwtClaims {
    serde_json::from_value(json!({
        "exp": 0, "iat": 0, "jti": "fixture", "iss": "fixture", "sub": "runner",
        "typ": "Bearer", "azp": "trustee-runner-carol", "acr": "1",
        "allowed-origins": [], "scope": "", "email_verified": false, "trustee": "carol",
        "https://hasura.io/jwt/claims": {
            "x-hasura-default-role": "trustee-ceremony",
            "x-hasura-allowed-roles": ["trustee-ceremony"],
            "x-hasura-tenant-id": tenant.to_string(),
            "x-hasura-user-id": "runner"
        }
    }))
    .unwrap()
}

fn fresh_keys() -> TrusteeKeysRegistration {
    let public = TrusteeSecrets::generate().public_keys().unwrap();
    TrusteeKeysRegistration {
        signing_public_key: public.signing_public_key,
        share_encryption_public_key: public.share_encryption_public_key,
        keys_custody: TrusteeKeysCustody::HSM_SEALED,
    }
}

/// A runner's registration and a tenant reset. The registration takes the
/// reset fence before the trustee lock and rows: a reset's claim waits for a
/// registration in progress, and a registration while the tenant is
/// RESETTING is refused and writes nothing. The reset restores the older
/// row, empties the runner's key binding and keeps its ownership marker;
/// deleting the tenant deletes both.
#[tokio::test]
async fn a_trustee_registration_is_fenced_by_a_reset() {
    let pool = schema::pool().await;
    let target = committed_tenant(&pool, "registering").await;
    let id = target.to_string();
    let claims = runner_claims(target);
    let mut runner = pool.get().await.unwrap();
    let mut resetter = pool.get().await.unwrap();

    // The runner registers, then the baseline is taken.
    let older = fresh_keys();
    let registering = runner.transaction().await.unwrap();
    let carol = register_trustee_keys(&registering, &claims, older.clone())
        .await
        .unwrap()
        .trustee_id;
    registering.commit().await.unwrap();
    let baseline = resetter.transaction().await.unwrap();
    take_baseline(&baseline, target).await;
    baseline.commit().await.unwrap();

    // A registration of newer keys is in progress: the claim waits for it.
    let newer = fresh_keys();
    let registering = runner.transaction().await.unwrap();
    register_trustee_keys(&registering, &claims, newer.clone())
        .await
        .unwrap();
    let claiming = resetter.transaction().await.unwrap();
    claiming
        .batch_execute("SET LOCAL lock_timeout = '300ms'")
        .await
        .unwrap();
    assert!(
        claim_reset(&claiming, &id, false).await.is_err(),
        "the reset claimed the tenant while a registration was in progress"
    );
    claiming.rollback().await.unwrap();
    registering.commit().await.unwrap();

    // Claimed: a registration is refused before it writes anything.
    let claiming = resetter.transaction().await.unwrap();
    claim_reset(&claiming, &id, false).await.unwrap();
    claiming.commit().await.unwrap();
    let registering = runner.transaction().await.unwrap();
    let error = register_trustee_keys(&registering, &claims, fresh_keys())
        .await
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<TrusteeKeysError>(),
        Some(&TrusteeKeysError::TenantResetting)
    );
    registering.rollback().await.unwrap();

    // The reset: the older row is back, the binding is gone, the marker
    // stays.
    let resetting = resetter.transaction().await.unwrap();
    reset(&resetting, target, None).await;
    resetting.commit().await.unwrap();
    let tx = resetter.transaction().await.unwrap();
    let row = tx
        .query_one(
            "SELECT id::text, public_key FROM sequent_backend.trustee \
             WHERE tenant_id = $1 AND name = 'carol'",
            &[&target],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>(0), carol);
    assert_eq!(row.get::<_, String>(1), older.signing_public_key);
    let bindings = "SELECT count(*) FROM sequent_backend.trustee_runner_binding \
                    WHERE tenant_id = $1";
    let identities = "SELECT count(*) FROM sequent_backend.trustee_runner_identity \
                      WHERE tenant_id = $1 AND trustee_name = 'carol'";
    assert_eq!(count(&tx, bindings, target).await, 0);
    assert_eq!(count(&tx, identities, target).await, 1);
    tx.rollback().await.unwrap();

    // Deleting the tenant deletes the marker too.
    let deleting = resetter.transaction().await.unwrap();
    allow_tenant_reset(&deleting, &id).await.unwrap();
    assert!(operator_provisioned_tables(&deleting, &id)
        .await
        .unwrap()
        .is_empty());
    delete_tenant_rows(&deleting, &id).await.unwrap();
    assert_eq!(count(&deleting, identities, target).await, 0);
    deleting.rollback().await.unwrap();
}

#[tokio::test]
async fn an_event_committed_during_the_baseline_capture_stops_it() {
    let pool = schema::pool().await;
    let target = committed_tenant(&pool, "capturing").await;
    let id = target.to_string();

    // An event insert passed the guard and has not committed yet.
    let mut writer = pool.get().await.unwrap();
    let writing = writer.transaction().await.unwrap();
    writing
        .execute(
            "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol) \
             VALUES ($1, $2, 'RSA')",
            &[&Uuid::new_v4(), &target],
        )
        .await
        .unwrap();

    // The capture's final check waits for it.
    let capture = {
        let pool = pool.clone();
        let id = id.clone();
        tokio::spawn(async move {
            let mut client = pool.get().await.unwrap();
            let tx = client.transaction().await.unwrap();
            let saved = record_baseline(&tx, &id, json!({}), None).await.unwrap();
            tx.commit().await.unwrap();
            saved
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(
        !capture.is_finished(),
        "the capture did not wait for the event"
    );
    writing.commit().await.unwrap();

    assert!(
        !capture.await.unwrap(),
        "a baseline was saved with an event"
    );
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    assert!(get_baseline(&tx, &id).await.unwrap().is_none());
}

#[tokio::test]
async fn a_preview_says_why_a_reset_is_refused() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();

    // Nothing imported yet: no baseline is needed.
    let fresh = tenant(&tx, "preview-fresh").await;
    let preview = preview_in(&tx, &fresh.to_string(), false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert!(!preview.has_baseline && preview.baseline_captured_at.is_none());
    assert_eq!(preview.refusals, vec![Refusal::NothingToReset]);

    // Imported before resets existed: it goes back to a new tenant's state.
    let old = tenant(&tx, "preview-old").await;
    import(&tx, old).await;
    let preview = preview_in(&tx, &old.to_string(), false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert!(!preview.has_baseline);
    assert_eq!(preview.refusals, vec![]);

    let tenant = tenant(&tx, "preview").await;
    let id = tenant.to_string();
    seed(&tx, tenant).await;
    take_baseline(&tx, tenant).await;
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert!(preview.has_baseline && preview.baseline_captured_at.is_some());
    assert_eq!(preview.refusals, vec![Refusal::NothingToReset]);

    let event = import(&tx, tenant).await;
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(preview.refusals, vec![], "an imported tenant resets");
    assert!(!preview.resetting);
    assert_eq!(preview.erase_ballots_phrase, ERASE_BALLOTS_PHRASE);
    let events: Vec<String> = preview
        .election_events
        .iter()
        .map(|e| e.id.clone())
        .collect();
    assert_eq!(events, vec![event.to_string()]);
    assert_eq!(preview.rows.get("election_event"), Some(&1));
    assert_eq!(preview.rows.get("trustee"), Some(&2));

    // Ballots in the event databases.
    let preview = preview_in(&tx, &id, false, 3, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(preview.cast_ballots, 3);
    assert!(matches!(
        preview.refusals.as_slice(),
        [Refusal::Ballots {
            cast: 3,
            sealed: 0,
            ..
        }]
    ));

    // Another task of the tenant running.
    let task: Uuid = tx
        .query_one(
            "INSERT INTO sequent_backend.tasks_execution (tenant_id, name, type, execution_status, executed_by_user) \
             VALUES ($1, 'export', 'EXPORT_ELECTION_EVENT', 'IN_PROGRESS', 'admin') RETURNING id",
            &[&tenant],
        )
        .await
        .unwrap()
        .get(0);
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(
        preview.refusals,
        vec![Refusal::TaskRunning {
            task_id: task.to_string(),
            name: "export".into()
        }]
    );
    tx.execute(
        "UPDATE sequent_backend.tasks_execution SET execution_status = 'SUCCESS' WHERE id = $1",
        &[&task],
    )
    .await
    .unwrap();

    // Voting open, then the event locked down.
    trusted_write(&tx).await.unwrap();
    tx.execute(
        "UPDATE sequent_backend.election_event SET status = '{\"voting_status\": \"OPEN\"}' WHERE id = $1",
        &[&event],
    )
    .await
    .unwrap();
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    // Open in the event itself, not in one of its elections.
    assert!(matches!(
        preview.refusals.as_slice(),
        [Refusal::VotingOpen {
            election_event_id,
            election_event: Some(named),
            elections,
        }] if *election_event_id == event.to_string()
            && named.id == event.to_string()
            && elections.is_empty()
    ));
    tx.execute(
        "UPDATE sequent_backend.election_event SET presentation = '{\"locked_down\": \"locked-down\"}' WHERE id = $1",
        &[&event],
    )
    .await
    .unwrap();
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert!(matches!(
        preview.refusals.as_slice(),
        [Refusal::LockedDown {
            election_event_id,
            election_event: Some(named),
        }] if *election_event_id == event.to_string() && named.id == event.to_string()
    ));

    // An unfinished reset can always be run again.
    set_lifecycle_state(&tx, &id, LifecycleState::Resetting)
        .await
        .unwrap();
    assert!(
        preview_in(&tx, &id, false, 0, &BTreeMap::new())
            .await
            .unwrap()
            .resetting
    );
}

#[tokio::test]
async fn a_super_admin_reset_deletes_every_row_of_the_tenants_it_deletes() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let kept = tenant(&tx, "kept").await;
    seed(&tx, kept).await;
    import(&tx, kept).await;
    let kept_before = snapshot(&tx, kept).await;

    let gone = tenant(&tx, "gone").await;
    let id = gone.to_string();
    seed(&tx, gone).await;
    stage(&tx, gone).await;
    take_baseline(&tx, gone).await;
    import(&tx, gone).await;
    // Rows a reset keeps: its own task and the tenant-level log rows.
    tx.execute(
        "INSERT INTO sequent_backend.tasks_execution (tenant_id, name, type, execution_status, executed_by_user) \
         VALUES ($1, 'reset', 'RESET_TENANT', 'SUCCESS', 'admin')",
        &[&gone],
    )
    .await
    .unwrap();
    assert!(other_tenants(&tx, &kept.to_string(), false)
        .await
        .unwrap()
        .contains(&(gone, format!("gone-{gone}"))));

    claim_reset(&tx, &id, false).await.unwrap();
    allow_tenant_reset(&tx, &id).await.unwrap();
    let counts = delete_tenant_rows(&tx, &id).await.unwrap();
    assert_eq!(counts.get("election_event"), Some(&1));
    assert_eq!(counts.get("tasks_execution"), Some(&2));
    assert_eq!(counts.get("tenant_reset_baseline"), Some(&1));
    assert_eq!(snapshot(&tx, gone).await, BTreeMap::new());
    assert_eq!(
        count(
            &tx,
            "SELECT count(*) FROM sequent_backend.tenant WHERE id = $1",
            gone
        )
        .await,
        0
    );
    assert!(!other_tenants(&tx, &kept.to_string(), false)
        .await
        .unwrap()
        .iter()
        .any(|(other, _)| *other == gone));
    // Another tenant is untouched, and a second run deletes nothing.
    assert_eq!(snapshot(&tx, kept).await, kept_before);
    assert!(delete_tenant_rows(&tx, &id).await.unwrap().is_empty());
}

#[tokio::test]
async fn operator_provisioned_rows_keep_a_tenant_from_being_deleted() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let provisioned = tenant(&tx, "provisioned").await;
    let id = provisioned.to_string();
    take_baseline(&tx, provisioned).await;
    assert!(operator_provisioned_tables(&tx, &id)
        .await
        .unwrap()
        .is_empty());
    tx.execute(
        "INSERT INTO sequent_backend.operational_signing_required_tenant (tenant_id) VALUES ($1)",
        &[&provisioned],
    )
    .await
    .unwrap();
    // The reset's own rows (its baseline and state) don't count.
    claim_reset(&tx, &id, false).await.unwrap();
    assert_eq!(
        operator_provisioned_tables(&tx, &id).await.unwrap(),
        ["operational_signing_required_tenant"]
    );
}

#[tokio::test]
async fn a_super_admin_preview_lists_the_other_tenants_it_may_delete() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let admin = tenant(&tx, "super-admin").await;
    let admin_id = admin.to_string();
    seed(&tx, admin).await;
    take_baseline(&tx, admin).await;
    let other = tenant(&tx, "other").await;
    let other_id = other.to_string();
    import(&tx, other).await;

    // One whose event databases can't be read now.
    let unread = tenant(&tx, "unread").await;
    let unread_id = unread.to_string();
    let casts = BTreeMap::from([(other_id.clone(), Some(2)), (unread_id.clone(), None)]);
    let preview = preview_in(&tx, &admin_id, true, 0, &casts).await.unwrap();

    assert!(!preview.other_tenants.iter().any(|t| t.id == admin_id));
    let listed = preview
        .other_tenants
        .iter()
        .find(|t| t.id == other_id)
        .expect("the other tenant is listed");
    assert_eq!(listed.slug, format!("other-{other}"));
    assert_eq!(listed.election_events.len(), 1);
    assert_eq!(listed.cast_ballots, 2);
    assert!(listed.rows > 0);
    // Why it can't be deleted is its own: it stops the reset only if the
    // admin chooses to delete it.
    assert!(matches!(
        listed.refusals.as_slice(),
        [Refusal::Ballots {
            cast: 2,
            sealed: 0,
            ..
        }]
    ));
    assert!(!preview
        .refusals
        .iter()
        .any(|refusal| matches!(refusal, Refusal::OtherTenant { .. })));
    // Nothing was imported here: keeping the other tenants, there is nothing
    // to reset (choosing one to delete is something).
    assert!(preview.refusals.contains(&Refusal::NothingToReset));
    // Ballots that can't be counted stop only that tenant's deletion; the
    // preview still lists every tenant.
    let unread = preview
        .other_tenants
        .iter()
        .find(|t| t.id == unread_id)
        .expect("the unreadable tenant is listed");
    assert_eq!(unread.refusals, [Refusal::BallotsUnknown]);

    // Not the super-admin tenant: no other tenant is listed.
    let preview = preview_in(&tx, &admin_id, false, 0, &casts).await.unwrap();
    assert!(preview.other_tenants.is_empty());
}

#[tokio::test]
async fn running_a_reset_again_deletes_only_the_tenants_chosen_again() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let admin = tenant(&tx, "admin").await;
    // An earlier attempt moved these to RESETTING and failed before reaching
    // their rows; "own" was already being reset on its own.
    let unticked = tenant(&tx, "unticked").await;
    let ticked = tenant(&tx, "ticked").await;
    let own = tenant(&tx, "own").await;
    for other in [unticked, ticked, own] {
        claim_reset(&tx, &other.to_string(), false).await.unwrap();
    }
    // Its rows went in the earlier attempt.
    let gone = Uuid::new_v4();
    let deleted = |id: Uuid, claimed: bool| DeletedTenant {
        tenant_id: id.to_string(),
        slug: format!("slug-{id}"),
        manifest: Manifest::default(),
        claimed,
    };
    let recorded = json!({
        DELETED_TENANTS_ANNOTATION: [
            deleted(unticked, true),
            deleted(ticked, true),
            deleted(own, false),
            deleted(gone, true),
        ],
    });
    tx.execute(
        "INSERT INTO sequent_backend.tasks_execution \
         (tenant_id, name, type, execution_status, executed_by_user, annotations) \
         VALUES ($1, 'reset', 'RESET_TENANT', 'FAILED', 'admin', $2)",
        &[&admin, &recorded],
    )
    .await
    .unwrap();

    let chosen = [ticked.to_string()].into();
    let still: Vec<String> = settle_unfinished_tenants(&tx, &admin, &chosen)
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.tenant_id)
        .collect();
    assert_eq!(still, [ticked.to_string(), gone.to_string()]);
    // The unticked tenant is released; another reset's tenant stays as it
    // was.
    for (other, state) in [
        (unticked, LifecycleState::Active),
        (ticked, LifecycleState::Resetting),
        (own, LifecycleState::Resetting),
    ] {
        assert_eq!(
            lifecycle_state(&tx, &other.to_string()).await.unwrap(),
            state
        );
    }

    // Once the reset is over, a later one inherits none of them.
    forget_deleted_tenants(&tx, &admin, None).await.unwrap();
    assert!(settle_unfinished_tenants(&tx, &admin, &Default::default())
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        lifecycle_state(&tx, &own.to_string()).await.unwrap(),
        LifecycleState::Resetting
    );
}

/// CodeRabbit on step#4563: an attempt that released a tenant and failed
/// before finishing left the older attempt's record of claiming it. Saving a
/// claim clears the older records in its transaction, so the released
/// tenant's own reset is not changed back to ACTIVE by a later attempt.
#[tokio::test]
async fn a_tenant_released_by_a_claim_is_recorded_nowhere() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let admin = tenant(&tx, "admin-claims").await;
    let beta = tenant(&tx, "beta").await;
    let gone = Uuid::new_v4();
    claim_reset(&tx, &beta.to_string(), false).await.unwrap();
    let deleted = |id: Uuid, claimed: bool| DeletedTenant {
        tenant_id: id.to_string(),
        slug: format!("slug-{id}"),
        manifest: Manifest::default(),
        claimed,
    };
    // Attempt A claimed beta and deleted the rows of another tenant, then
    // failed.
    let recorded = json!({
        DELETED_TENANTS_ANNOTATION: [deleted(beta, true), deleted(gone, true)],
    });
    tx.execute(
        "INSERT INTO sequent_backend.tasks_execution \
         (tenant_id, name, type, execution_status, executed_by_user, annotations) \
         VALUES ($1, 'reset', 'RESET_TENANT', 'FAILED', 'admin', $2)",
        &[&admin, &recorded],
    )
    .await
    .unwrap();
    let pending: Vec<String> = pending_deleted_tenants(&tx, &admin)
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.tenant_id)
        .collect();
    assert_eq!(pending, [gone.to_string()]);

    // Attempt B leaves beta unticked: the claim releases it and saves what
    // it still deletes.
    let b: Uuid = tx
        .query_one(
            "INSERT INTO sequent_backend.tasks_execution \
             (tenant_id, name, type, execution_status, executed_by_user) \
             VALUES ($1, 'reset', 'RESET_TENANT', 'IN_PROGRESS', 'admin') RETURNING id",
            &[&admin],
        )
        .await
        .unwrap()
        .get(0);
    let kept = settle_unfinished_tenants(&tx, &admin, &Default::default())
        .await
        .unwrap();
    record_deleted_tenants(&tx, &admin, &b, &kept)
        .await
        .unwrap();
    assert_eq!(
        lifecycle_state(&tx, &beta.to_string()).await.unwrap(),
        LifecycleState::Active
    );

    // B fails too, and beta's own reset starts. A later attempt finishes the
    // tenant whose rows went, and leaves beta's reset as it is.
    claim_reset(&tx, &beta.to_string(), false).await.unwrap();
    let still: Vec<String> = settle_unfinished_tenants(&tx, &admin, &Default::default())
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.tenant_id)
        .collect();
    assert_eq!(still, [gone.to_string()]);
    assert_eq!(
        lifecycle_state(&tx, &beta.to_string()).await.unwrap(),
        LifecycleState::Resetting
    );
}

/// A configuration package run of the tenant in `mode`, as the task row
/// keeps it, stopped with `status`.
async fn package_run(tx: &Transaction<'_>, tenant: Uuid, mode: &str, status: &str) -> Uuid {
    let task = Uuid::new_v4();
    let annotations = json!({
        "claimed": true,
        "application": {"mode": mode, "outcome": "failed", "tenantId": tenant.to_string()},
    });
    tx.execute(
        "INSERT INTO sequent_backend.tasks_execution \
         (id, tenant_id, name, type, execution_status, executed_by_user, annotations) \
         VALUES ($1, $2, 'Apply configuration package', 'APPLY_CONFIGURATION_PACKAGE', $3, 'admin', $4)",
        &[&task, &tenant, &status, &annotations],
    )
    .await
    .unwrap();
    task
}

/// sequentech/meta#15545: an Apply that stopped part-way writes no package
/// row, and of a package's official, final-test and ERT events it may have
/// written only some, or none (their realms are made first, in Keycloak).
/// That is still something to reset, and the reset leaves none of it.
#[tokio::test]
async fn a_reset_removes_what_a_part_way_import_left() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();

    let target = tenant(&tx, "part-way").await;
    let other = tenant(&tx, "part-way-other").await;
    let id = target.to_string();
    seed(&tx, target).await;
    take_baseline(&tx, target).await;
    let before = snapshot(&tx, target).await;

    // A Preview changes nothing: still nothing to reset.
    package_run(&tx, target, "preview", "SUCCESS").await;
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(preview.refusals, vec![Refusal::NothingToReset]);
    assert!(preview.leftovers.is_empty());

    // The Apply stopped after its trustee section, before any event row:
    // only its realms (in Keycloak) and its task row are left.
    let run = package_run(&tx, target, "apply", "FAILED").await;
    tx.execute(
        "INSERT INTO sequent_backend.trustee (tenant_id, name, public_key) VALUES ($1, 'part-way', 'pk')",
        &[&target],
    )
    .await
    .unwrap();
    assert_eq!(apply_runs(&tx, &id).await.unwrap(), vec![run.to_string()]);
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(preview.refusals, vec![], "a part-way import resets");
    assert!(preview.election_events.is_empty());
    assert_eq!(preview.leftovers.apply_runs, vec![run.to_string()]);

    // The half-created triple: official 'test' and final-test 'test-tfl'
    // exist, ERT 'test-ert' is missing.
    for external_id in ["test", "test-tfl"] {
        tx.execute(
            "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, external_id) \
             VALUES ($1, $2, 'RSA', $3)",
            &[&Uuid::new_v4(), &target, &external_id],
        )
        .await
        .unwrap();
    }
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(preview.refusals, vec![]);
    assert_eq!(preview.election_events.len(), 2);

    // Another tenant's part-way import is not this reset's.
    let other_run = package_run(&tx, other, "apply", "FAILED").await;

    reset(&tx, target, None).await;
    assert_eq!(snapshot(&tx, target).await, before, "back to the baseline");
    assert_eq!(
        count(
            &tx,
            "SELECT count(*) FROM sequent_backend.election_event WHERE tenant_id = $1",
            target
        )
        .await,
        0
    );
    assert!(
        apply_runs(&tx, &id).await.unwrap().is_empty(),
        "no unfinished run is left"
    );
    assert_eq!(
        apply_runs(&tx, &other.to_string()).await.unwrap(),
        vec![other_run.to_string()]
    );
    let preview = preview_in(&tx, &id, false, 0, &BTreeMap::new())
        .await
        .unwrap();
    assert_eq!(preview.refusals, vec![Refusal::NothingToReset]);
}

/// A plugin turned on for `tenant`, with one record (a project) and the
/// history entry its creation left.
async fn plugin_with_project(tx: &Transaction<'_>, tenant: Uuid, plugin: &str) -> Uuid {
    tx.execute(
        "INSERT INTO sequent_backend.plugin_tenant (tenant_id, plugin_id, state, data_version, version, updated_by) \
         VALUES ($1, $2, 'enabled', 1, 1, 'admin') \
         ON CONFLICT (tenant_id, plugin_id) DO UPDATE SET state = 'enabled'",
        &[&tenant, &plugin],
    )
    .await
    .unwrap();
    let project = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.plugin_record (tenant_id, plugin_id, id, kind, data, updated_by, updated_by_name) \
         VALUES ($1, $2, $3, 'project', '{\"name\": \"Plan\"}', 'admin', 'admin')",
        &[&tenant, &plugin, &project],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.plugin_record (tenant_id, plugin_id, id, kind, parent_id, data, updated_by, updated_by_name) \
         VALUES ($1, $2, $3, 'task', $4, '{\"title\": \"Voting\", \"source\": \"voting-period/e1\"}', 'admin', 'admin')",
        &[&tenant, &plugin, &Uuid::new_v4(), &project],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.plugin_record_event (tenant_id, plugin_id, record_id, action, actor, actor_name) \
         VALUES ($1, $2, $3, 'import-schedule', 'admin', 'admin')",
        &[&tenant, &plugin, &project],
    )
    .await
    .unwrap();
    project
}

async fn plugin_rows(tx: &Transaction<'_>, tenant: Uuid, plugin: &str) -> (String, i64, i64) {
    let row = tx
        .query_one(
            "SELECT t.state, \
               (SELECT count(*) FROM sequent_backend.plugin_record r WHERE r.tenant_id = $1 AND r.plugin_id = $2), \
               (SELECT count(*) FROM sequent_backend.plugin_record_event e WHERE e.tenant_id = $1 AND e.plugin_id = $2) \
             FROM sequent_backend.plugin_tenant t WHERE t.tenant_id = $1 AND t.plugin_id = $2",
            &[&tenant, &plugin],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1), row.get(2))
}

#[tokio::test]
async fn the_projects_reset_helper_needs_the_approved_reset_of_exactly_that_tenant() {
    use windmill::postgres::tenant_reset::reset_projects;
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let target = tenant(&tx, "projects-guard").await;
    let other = tenant(&tx, "projects-guard-other").await;
    plugin_with_project(&tx, target, "projects").await;
    let before = plugin_rows(&tx, target, "projects").await;
    // Not approved at all, then approved for another tenant: refused, and
    // nothing read or changed.
    tx.execute("SAVEPOINT unapproved", &[]).await.unwrap();
    assert!(reset_projects(&tx, target).await.is_err());
    tx.execute("ROLLBACK TO SAVEPOINT unapproved", &[])
        .await
        .unwrap();
    allow_tenant_reset(&tx, &other.to_string()).await.unwrap();
    tx.execute("SAVEPOINT other", &[]).await.unwrap();
    assert!(reset_projects(&tx, target).await.is_err());
    tx.execute("ROLLBACK TO SAVEPOINT other", &[])
        .await
        .unwrap();
    assert_eq!(plugin_rows(&tx, target, "projects").await, before);
    // The approved reset of this tenant runs it.
    allow_tenant_reset(&tx, &target.to_string()).await.unwrap();
    assert_eq!(
        reset_projects(&tx, target).await.unwrap().records_deleted,
        2
    );
    assert_eq!(plugin_rows(&tx, target, "projects").await.0, "disabled");
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn a_reset_clears_projects_even_from_a_baseline_taken_with_them_on() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let target = tenant(&tx, "projects").await;
    let other = tenant(&tx, "projects-other").await;
    seed(&tx, target).await;
    // Projects were on, with a plan, before the first package: the baseline
    // is captured like that, and must not bring them back.
    plugin_with_project(&tx, target, "projects").await;
    // Another plugin of the same tenant, and another tenant's Projects.
    plugin_with_project(&tx, target, "other-plugin").await;
    plugin_with_project(&tx, other, "projects").await;
    take_baseline(&tx, target).await;
    let baseline = get_baseline(&tx, &target.to_string())
        .await
        .unwrap()
        .unwrap();
    for table in ["plugin_tenant", "plugin_record", "plugin_record_event"] {
        assert!(
            !baseline.rows.contains_key(table),
            "{table} is never captured into a baseline"
        );
    }
    // The package's import adds to the plan.
    plugin_with_project(&tx, target, "projects").await;
    let other_before = plugin_rows(&tx, other, "projects").await;
    let other_plugin_before = plugin_rows(&tx, target, "other-plugin").await;
    let (_, _, history_before) = plugin_rows(&tx, target, "projects").await;

    reset(&tx, target, None).await;
    let (state, records, history) = plugin_rows(&tx, target, "projects").await;
    assert_eq!(state, "disabled");
    assert_eq!(records, 0, "the plan, its tasks and their sources are gone");
    assert_eq!(history, history_before + 1, "history kept, the reset added");
    assert_eq!(
        plugin_rows(&tx, target, "other-plugin").await,
        other_plugin_before
    );
    assert_eq!(plugin_rows(&tx, other, "projects").await, other_before);

    // A baseline from before this release, holding plugin rows, restores
    // none of them either.
    let old_baseline: Value = json!([{
        "tenant_id": target, "plugin_id": "projects", "state": "enabled",
        "data_version": 1, "version": 9, "settings": {}, "updated_by": "old",
        "updated_at": "2026-01-01T00:00:00Z"
    }]);
    let mut rows = serde_json::Map::new();
    rows.insert("plugin_tenant".into(), old_baseline);
    allow_tenant_reset(&tx, &target.to_string()).await.unwrap();
    restore_rows(&tx, &target.to_string(), &rows).await.unwrap();
    assert_eq!(plugin_rows(&tx, target, "projects").await.0, "disabled");

    // Imported again after the reset: one fresh plan, no duplicate.
    plugin_with_project(&tx, target, "projects").await;
    reset(&tx, target, None).await;
    let (state, records, history) = plugin_rows(&tx, target, "projects").await;
    assert_eq!((state.as_str(), records), ("disabled", 0));
    assert_eq!(history, history_before + 3);
}

#[tokio::test]
async fn deleting_a_whole_tenant_still_deletes_its_plugin_rows() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let gone = tenant(&tx, "plugin-gone").await;
    let kept = tenant(&tx, "plugin-kept").await;
    plugin_with_project(&tx, gone, "projects").await;
    plugin_with_project(&tx, kept, "projects").await;
    let kept_before = plugin_rows(&tx, kept, "projects").await;
    let id = gone.to_string();
    // Plugin rows are not operator-provisioned: they don't keep a tenant.
    assert!(operator_provisioned_tables(&tx, &id)
        .await
        .unwrap()
        .is_empty());
    claim_reset(&tx, &id, false).await.unwrap();
    allow_tenant_reset(&tx, &id).await.unwrap();
    delete_tenant_rows(&tx, &id).await.unwrap();
    assert_eq!(snapshot(&tx, gone).await, BTreeMap::new());
    assert_eq!(plugin_rows(&tx, kept, "projects").await, kept_before);
}
