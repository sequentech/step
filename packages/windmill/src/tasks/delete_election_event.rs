// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::election_event::delete_election_event as delete_election_event_postgres;
use crate::postgres::election_event::get_election_event_by_id_if_exist;
use crate::services::audit_log::AuditActor;
use crate::services::ballot_box_seal::refuse_sealed_event_delete;
use crate::services::tasks_execution::{
    update_complete_if_in_progress, update_fail_if_in_progress,
};
use crate::tasks::audit_log_outbox::kick_audit_log_outbox;
use crate::{
    services::{
        delete_election_event::{
            archive_protocol_boards, delete_election_event_related_documents,
            delete_keycloak_realm, find_election_event_deletion_refusal,
            retire_election_event_electoral_log, stage_election_event_deletion,
        },
        providers::transactions_provider::provide_hasura_transaction,
    },
    types::error::Result,
};
use anyhow::{anyhow, Result as AnyhowResult};
use celery::error::TaskError;
use celery::task::Task;
use futures::try_join;
use sequent_core::types::hasura::core::TasksExecution;
use tracing::{info, instrument, warn};

/// Deletes the event's documents and its Keycloak realm. Both succeed when
/// their target is already gone, so they can run again.
#[instrument(err)]
async fn delete_election_event_related_data(
    tenant_id: &str,
    election_event_id: &str,
    realm: &str,
) -> AnyhowResult<()> {
    let documents_future = delete_election_event_related_documents(tenant_id, election_event_id);
    let keycloak_future = delete_keycloak_realm(realm);
    try_join!(documents_future, keycloak_future)?;

    Ok(())
}

/// Deletes an election event.
///
/// The refusal checks, the tenant log's entry, the board archival and the
/// event's rows run in one short transaction, so nothing is removed from an
/// event that must not be deleted. Once it commits, the electoral-log
/// database is retired and the documents and realm are deleted; all three
/// can run again. A delete redelivered after the worker died finds the event
/// already gone, and the task marked as the one that deleted it, and runs only
/// those last steps. `retired_at` comes from the
/// task, so every run retires the database under the name the tenant log's
/// entry records.
#[instrument(err)]
async fn delete_election_event(
    tenant_id: String,
    election_event_id: String,
    realm: String,
    permission_labels: Vec<String>,
    deleted_by: Option<AuditActor>,
    task_id: String,
    retired_at: u64,
) -> AnyhowResult<()> {
    let tenant_id_cloned = tenant_id.clone();
    let election_event_id_cloned = election_event_id.clone();
    provide_hasura_transaction(|hasura_transaction| {
        Box::pin(async move {
            if let Some(refusal) = find_election_event_deletion_refusal(
                hasura_transaction,
                &tenant_id_cloned,
                &election_event_id_cloned,
                &permission_labels,
            )
            .await?
            {
                return Err(refusal.into());
            }

            if get_election_event_by_id_if_exist(
                hasura_transaction,
                &tenant_id_cloned,
                &election_event_id_cloned,
            )
            .await?
            .is_none()
            {
                // Only this task's own earlier run may skip to the cleanup: an
                // unknown or foreign event id is refused before anything is touched.
                if task_deleted_event_rows(hasura_transaction, &tenant_id_cloned, &task_id).await? {
                    info!("This task already deleted the election event's rows, finishing its cleanup");
                    return Ok(());
                }
                return Err(anyhow!("Election event not found"));
            }

            // The tenant log's entry is queued before anything is removed.
            stage_election_event_deletion(
                hasura_transaction,
                &tenant_id_cloned,
                &election_event_id_cloned,
                deleted_by.as_ref(),
                Some(&task_id),
                retired_at,
            )
            .await?;

            delete_election_event_in(
                hasura_transaction,
                &tenant_id_cloned,
                &election_event_id_cloned,
            )
            .await?;

            mark_event_rows_deleted(hasura_transaction, &tenant_id_cloned, &task_id).await
        })
    })
    .await?;

    kick_audit_log_outbox();
    // Retiring a database can't be rolled back, so it runs once the event's deletion
    // is committed. The database is kept, closed to connections, until it is erased
    // under the retention policy.
    let retired = retire_election_event_electoral_log(&tenant_id, &election_event_id, retired_at)
        .await
        .map_err(|err| {
            anyhow!("Error retiring the election event's electoral-log database: {err}")
        });
    let cleaned = delete_election_event_related_data(&tenant_id, &election_event_id, &realm)
        .await
        .map_err(|err| anyhow!("Error deleting the election event's documents or realm: {err}"));
    let error = match (retired, cleaned) {
        (Ok(()), Ok(())) => return Ok(()),
        (Err(err), Ok(())) | (Ok(()), Err(err)) => err.to_string(),
        (Err(retire_err), Err(clean_err)) => format!("{retire_err}; {clean_err}"),
    };
    Err(CleanupFailed(error).into())
}

/// A step after the event's deletion committed failed. Running the task again
/// finishes it, so it is retried; any other failure touched nothing and is not.
#[derive(Debug)]
struct CleanupFailed(String);

impl std::fmt::Display for CleanupFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CleanupFailed {}

/// The task's annotation that records, in the transaction that deleted them,
/// that this task deleted the event's rows.
const EVENT_ROWS_DELETED: &str = "event_rows_deleted";

/// Records on the task that it deleted the event's rows. It commits with the
/// deletion, so a redelivered task can tell its own finished deletion from an
/// event id that never existed.
async fn mark_event_rows_deleted(
    hasura_transaction: &deadpool_postgres::Transaction<'_>,
    tenant_id: &str,
    task_id: &str,
) -> AnyhowResult<()> {
    let updated = hasura_transaction
        .execute(
            "UPDATE sequent_backend.tasks_execution
             SET annotations = COALESCE(annotations, '{}'::jsonb) || jsonb_build_object($3::text, true)
             WHERE id = $1::text::uuid AND tenant_id = $2::text::uuid",
            &[&task_id, &tenant_id, &EVENT_ROWS_DELETED],
        )
        .await
        .map_err(|err| anyhow!("Error recording the deletion on the task: {err}"))?;
    if updated != 1 {
        return Err(anyhow!("The deletion's task {task_id} was not found"));
    }
    Ok(())
}

/// Whether this task already deleted the event's rows (see
/// [`mark_event_rows_deleted`]).
async fn task_deleted_event_rows(
    hasura_transaction: &deadpool_postgres::Transaction<'_>,
    tenant_id: &str,
    task_id: &str,
) -> AnyhowResult<bool> {
    let row = hasura_transaction
        .query_opt(
            "SELECT COALESCE((annotations ->> $3::text)::boolean, false)
             FROM sequent_backend.tasks_execution
             WHERE id = $1::text::uuid AND tenant_id = $2::text::uuid",
            &[&task_id, &tenant_id, &EVENT_ROWS_DELETED],
        )
        .await
        .map_err(|err| anyhow!("Error reading the deletion's task: {err}"))?;
    Ok(row.map(|row| row.get::<_, bool>(0)).unwrap_or(false))
}

/// Deletes the election event's rows in `hasura_transaction` and archives
/// its boards. An event with ballot box seals is refused first, before
/// anything is deleted (VOTE-FREEZE). Its documents and realm are deleted by
/// the caller once the transaction commits.
#[instrument(skip(hasura_transaction), err)]
pub async fn delete_election_event_in(
    hasura_transaction: &deadpool_postgres::Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> AnyhowResult<()> {
    // Hold the parent row so a concurrent ceremony cannot add metadata between
    // archival and the explicit child cleanup (foreign keys take KEY SHARE).
    hasura_transaction.query_one("SELECT id FROM sequent_backend.election_event WHERE tenant_id=$1::text::uuid AND id=$2::text::uuid FOR UPDATE", &[&tenant_id,&election_event_id]).await?;
    refuse_sealed_event_delete(hasura_transaction, tenant_id, election_event_id).await?;

    archive_protocol_boards(hasura_transaction, tenant_id, election_event_id)
        .await
        .map_err(|err| anyhow!("Error deleting election event from hasura db: {err}"))?;

    delete_election_event_postgres(hasura_transaction, tenant_id, election_event_id)
        .await
        .map_err(|err| anyhow!("Error deleting election event from postgres db: {err}"))?; // FIX APPLIED

    Ok(())
}

/// Acknowledged only after it runs: workers start without `--acks-late`,
/// so without this a worker killed mid-delete loses the message and the
/// task stays `IN_PROGRESS`. A cleanup that failed after the deletion
/// committed is retried by Celery with the same message (so the same mark and
/// `retired_at`), up to `max_retries` times, `min_retry_delay` seconds apart;
/// only the last attempt marks the task `FAILED`. A refused delete fails at
/// once. Running it again is safe, see [`delete_election_event`]. The task's
/// status is set only while it is in progress, so a duplicate delivery cannot
/// change how it ended.
#[instrument(skip(task), err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(bind = true, acks_late = true, max_retries = 4, min_retry_delay = 60)]
pub async fn delete_election_event_t(
    task: &Self,
    tenant_id: String,
    election_event_id: String,
    realm: String,
    task_execution: TasksExecution,
    permission_labels: Vec<String>,
    deleted_by: Option<AuditActor>,
) -> Result<()> {
    let res = delete_election_event(
        tenant_id,
        election_event_id,
        realm,
        permission_labels,
        deleted_by,
        task_execution.id.clone(),
        // The same on every delivery of this task.
        task_execution.created_at.timestamp().max(0) as u64,
    )
    .await;

    match res {
        Ok(()) => {
            update_complete_if_in_progress(&task_execution).await?;
        }
        Err(err) => {
            let error = format!("Error deleting election event: {err}");
            let retryable = err.downcast_ref::<CleanupFailed>().is_some();
            if retryable && task.request.retries < task.max_retries().unwrap_or(0) {
                warn!(retries = task.request.retries, "{error}, retrying");
                return Err(anyhow!(error).into());
            }
            update_fail_if_in_progress(&task_execution, &error).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::delete_election_event_t;
    use celery::task::Task;

    #[test]
    fn election_event_deletes_ack_only_after_execution() {
        assert_eq!(delete_election_event_t::DEFAULTS.acks_late, Some(true));
    }

    #[test]
    fn failed_election_event_cleanups_are_retried() {
        assert_eq!(delete_election_event_t::DEFAULTS.max_retries, Some(4));
        assert_eq!(delete_election_event_t::DEFAULTS.min_retry_delay, Some(60));
    }

    #[test]
    fn only_cleanup_failures_are_retryable() {
        let cleanup: anyhow::Error = super::CleanupFailed("realm".to_string()).into();
        assert!(cleanup.downcast_ref::<super::CleanupFailed>().is_some());
        let refused = anyhow::anyhow!("Election event not found");
        assert!(refused.downcast_ref::<super::CleanupFailed>().is_none());
    }
}
