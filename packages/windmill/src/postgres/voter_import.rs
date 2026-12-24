// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Completed voter imports reuse the durable audit outbox. The same row is
//! their receipt and the source of their signed electoral-log entry.

use crate::postgres::audit_log_outbox::NewAuditLogEntry;
use crate::postgres::tasks_execution::{append_logs_sql, merge_task_execution_annotations};
use crate::services::audit_log::{stage_entry, AuditActor};
use crate::services::task_audit;
use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use electoral_log::messages::newtypes::AuditStatementKind;
use electoral_log::messages::statement::{StatementEventType, StatementLogType};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::voter_import::VotersImportedEvidence;
use serde_json::json;

/// Serializes imports with one another and with the readiness snapshot. The
/// Hasura lock is kept through the Keycloak commit and the receipt commit.
pub async fn lock_voter_imports(tx: &Transaction<'_>, tenant: &str, event: &str) -> Result<()> {
    let lock_key = format!(
        "voter-import:{}:{}",
        parse_uuid_v4(tenant)?,
        parse_uuid_v4(event)?
    );
    tx.query_one(
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        &[&lock_key],
    )
    .await?;
    Ok(())
}

/// Newest completed import, including an uncertified one. Never select the
/// newest *valid* import: that could conceal a later unverified census.
pub async fn latest_voter_import(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
) -> Result<Option<VotersImportedEvidence>> {
    // Strict evidence only: a rehearsal-only receipt (an ERT census imported
    // from its signed package) is never an event's independent certification.
    tx.query_opt(
        "SELECT details FROM sequent_backend.audit_log_outbox
         WHERE tenant_id = $1 AND election_event_id = $2 AND statement_kind = 'VotersImported'
           AND NOT (details ? 'rehearsal')
         ORDER BY seq DESC LIMIT 1",
        &[&parse_uuid_v4(tenant)?, &parse_uuid_v4(event)?],
    )
    .await?
    .map(|row| serde_json::from_value(row.get(0)).context("Invalid completed voter-import receipt"))
    .transpose()
}

/// The newest rehearsal-only receipt of the event, with its signed scope:
/// what only the read-only Official vs ERT rehearsal may read, and only once
/// [`crate::services::readiness::rehearsal_receipt_binds`] binds it to the
/// event, its package and its roster.
pub async fn latest_rehearsal_voter_import(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
) -> Result<Option<(VotersImportedEvidence, serde_json::Value)>> {
    tx.query_opt(
        "SELECT details FROM sequent_backend.audit_log_outbox
         WHERE tenant_id = $1 AND election_event_id = $2 AND statement_kind = 'VotersImported'
           AND details ? 'rehearsal'
         ORDER BY seq DESC LIMIT 1",
        &[&parse_uuid_v4(tenant)?, &parse_uuid_v4(event)?],
    )
    .await?
    .map(
        |row| -> Result<(VotersImportedEvidence, serde_json::Value)> {
            let details: serde_json::Value = row.get(0);
            let scope = details["rehearsal"].clone();
            let evidence = serde_json::from_value(details)
                .context("Invalid rehearsal voter-import receipt")?;
            Ok((evidence, scope))
        },
    )
    .transpose()
}

/// Called only after the Keycloak transaction committed. The receipt, its
/// delivery request and task completion are committed by the caller together.
pub async fn record_voter_import(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
    task_id: &str,
    actor: Option<&AuditActor>,
    evidence: VotersImportedEvidence,
) -> Result<VotersImportedEvidence> {
    let evidence = stage_voter_import_receipt(tx, tenant, event, actor, None, evidence).await?;
    merge_task_execution_annotations(
        tx,
        tenant,
        task_id,
        &json!({
            "document_id": evidence.document_id,
            "voter_import_receipt": evidence,
        }),
    )
    .await?;
    Ok(evidence)
}

/// The signed `VotersImported` receipt of one event's census, staged in `tx`
/// for delivery: what readiness reads as the event's own census evidence.
/// Called only after the Keycloak transaction committed, so a receipt never
/// names voters that were rolled back; the caller commits it with the rest
/// of the import, or not at all.
///
/// `rehearsal` marks a rehearsal-only receipt, inside the signed statement:
/// strict production readiness never reads one (see [`latest_voter_import`]).
pub async fn stage_voter_import_receipt(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
    actor: Option<&AuditActor>,
    rehearsal: Option<&serde_json::Value>,
    mut evidence: VotersImportedEvidence,
) -> Result<VotersImportedEvidence> {
    let actor = actor.cloned().unwrap_or_default();
    // Actor columns support filtering, but only details_json is inside the
    // signed statement. Preserve attribution there through ID finalization.
    let mut details = serde_json::to_value(&evidence)?;
    details["actor"] = serde_json::to_value(&actor)?;
    if let Some(scope) = rehearsal {
        details["rehearsal"] = scope.clone();
    }
    let id = stage_entry(
        tx,
        &NewAuditLogEntry {
            target: task_audit::target(tenant, Some(event))?,
            statement_kind: AuditStatementKind::VotersImported,
            event_type: if actor.user_id.is_some() {
                StatementEventType::USER
            } else {
                StatementEventType::SYSTEM
            },
            log_type: StatementLogType::INFO,
            user_id: actor.user_id,
            username: actor.username,
            election_id: None,
            area_id: None,
            description: format!(
                "Imported {} voters",
                evidence.counts_by_area.values().sum::<u64>()
            ),
            details: details.clone(),
        },
    )
    .await?;
    evidence.import_id = id.to_string();
    details["import_id"] = json!(evidence.import_id);
    tx.execute(
        "UPDATE sequent_backend.audit_log_outbox SET details = $1 WHERE id = $2",
        &[&details, &id],
    )
    .await?;
    Ok(evidence)
}

/// Complete the task inside the receipt's transaction. A retry can then see
/// completion before attempting to insert the same voters a second time.
pub async fn complete_import_task(tx: &Transaction<'_>, tenant: &str, task_id: &str) -> Result<()> {
    let changed = tx.execute(
        "UPDATE sequent_backend.tasks_execution SET execution_status = 'SUCCESS', end_at = now()
         WHERE tenant_id = $1 AND id = $2",
        &[&parse_uuid_v4(tenant)?, &parse_uuid_v4(task_id)?],
    ).await?;
    anyhow::ensure!(changed == 1, "Import task execution no longer exists");
    Ok(())
}

/// Only an active task may fail. A late or mismatched replay must preserve
/// successful receipts and the original reason of failed/cancelled tasks.
pub async fn fail_import_task(
    tx: &Transaction<'_>,
    tenant: &str,
    event: Option<&str>,
    task_id: &str,
    logs: serde_json::Value,
    annotations: serde_json::Value,
) -> Result<bool> {
    let event = event
        .filter(|id| !id.is_empty())
        .map(parse_uuid_v4)
        .transpose()?;
    let changed = tx
        .execute(
            &format!(
                "UPDATE sequent_backend.tasks_execution
         SET execution_status = 'FAILED', end_at = now(), logs = {},
             annotations = COALESCE(annotations, '{{}}'::jsonb) || $2::jsonb
         WHERE tenant_id = $3 AND id = $4 AND election_event_id IS NOT DISTINCT FROM $5
             AND type = 'IMPORT_USERS' AND execution_status = 'IN_PROGRESS'",
                append_logs_sql("$1")
            ),
            &[
                &logs,
                &annotations,
                &parse_uuid_v4(tenant)?,
                &parse_uuid_v4(task_id)?,
                &event,
            ],
        )
        .await?;
    Ok(changed == 1)
}
