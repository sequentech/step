// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::election::get_elections_ids;
use crate::postgres::election_event::delete_election_event as delete_election_event_postgres;
use crate::services::database::get_hasura_pool;
use crate::services::delete_election_event::delete_election_event_b3;
use crate::services::tasks_execution::{
    update_complete_if_in_progress, update_fail_if_in_progress,
};
use crate::{
    services::{
        delete_election_event::{
            delete_election_event_immudb, delete_election_event_related_documents,
            delete_keycloak_realm, find_election_event_deletion_refusal,
            ElectionEventDeletionRefusal,
        },
        providers::transactions_provider::provide_hasura_transaction,
    },
    types::error::Result,
};
use anyhow::{anyhow, Result as AnyhowResult};
use celery::error::TaskError;
use celery::task::Task;
use deadpool_postgres::Client as DbClient;
use futures::try_join;
use sequent_core::types::hasura::core::TasksExecution;
use tracing::{info, instrument, warn};

/// Deletes the event's data outside Postgres: the immudb database, the b3
/// boards, the S3 documents and the Keycloak realm. Each delete succeeds when
/// its target is already gone, so this can run again after a partial run.
#[instrument(err)]
async fn delete_election_event_related_data(
    tenant_id: &str,
    election_event_id: &str,
    realm: &str,
    election_ids: &Vec<String>,
) -> AnyhowResult<()> {
    let immudb_future = delete_election_event_immudb(tenant_id, election_event_id);
    let b3_future = delete_election_event_b3(tenant_id, election_event_id, election_ids);
    let documents_future = delete_election_event_related_documents(tenant_id, election_event_id);
    let keycloak_future = delete_keycloak_realm(realm);
    try_join!(immudb_future, b3_future, documents_future, keycloak_future)?;

    Ok(())
}

/// Refuses the delete if the event must not be deleted, before anything is
/// deleted, and reads the ids of the event's elections, which name its
/// election boards.
#[instrument(err)]
async fn check_and_read_election_ids(
    tenant_id: &str,
    election_event_id: &str,
    permission_labels: &[String],
) -> AnyhowResult<Vec<String>> {
    let mut db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| anyhow!("Error getting hasura client: {err}"))?;
    let hasura_transaction = db_client.transaction().await?;
    if let Some(refusal) = find_election_event_deletion_refusal(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        permission_labels,
    )
    .await?
    {
        return Err(refusal.into());
    }
    let election_ids = get_elections_ids(&hasura_transaction, tenant_id, election_event_id).await?;
    hasura_transaction.commit().await?;
    Ok(election_ids)
}

/// Deletes an election event in an order that can always be retried.
///
/// The data outside Postgres goes first, with no transaction open, and the
/// event's Postgres rows go last in a short transaction. If the worker dies
/// or a delete fails part-way, the event is still in Postgres: it is still
/// listed, so the delete can be run again (or the redelivered task runs
/// again), and the deletes that already happened succeed as no-ops.
/// Deleting the rows first would leave no way to find what is left.
#[instrument(err)]
async fn delete_election_event(
    tenant_id: String,
    election_event_id: String,
    realm: String,
    permission_labels: Vec<String>,
) -> AnyhowResult<()> {
    let election_ids =
        check_and_read_election_ids(&tenant_id, &election_event_id, &permission_labels).await?;

    delete_election_event_related_data(&tenant_id, &election_event_id, &realm, &election_ids)
        .await
        .map_err(|err| {
            anyhow!(
                "Error deleting related non-transactional data, the election event \
                 is still in the database and the delete can be retried: {err}"
            )
        })?;
    info!("Deleted the election event's data outside the database");

    provide_hasura_transaction(|hasura_transaction| {
        Box::pin(async move {
            delete_election_event_postgres(hasura_transaction, &tenant_id, &election_event_id)
                .await
                .map_err(|err| {
                    anyhow!(
                        "Error deleting election event from postgres db, its realm, boards \
                         and documents are already deleted and the delete can be retried: {err}"
                    )
                })
        })
    })
    .await
}

/// A refused delete fails at once: retrying cannot change why it was refused.
fn is_retryable(err: &anyhow::Error) -> bool {
    err.downcast_ref::<ElectionEventDeletionRefusal>().is_none()
}

/// Acknowledged only after it runs: workers start without `--acks-late`,
/// so without this a worker killed mid-delete loses the message and the
/// task stays `IN_PROGRESS`. A failed delete is retried by Celery with the
/// same message, up to `max_retries` times, `min_retry_delay` seconds apart;
/// only the last attempt marks the task `FAILED`. Running it again is safe,
/// see [`delete_election_event`]. The task's status is set only while it is
/// in progress, so a duplicate delivery cannot change how it ended.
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
) -> Result<()> {
    match delete_election_event(tenant_id, election_event_id, realm, permission_labels).await {
        Ok(()) => {
            update_complete_if_in_progress(&task_execution).await?;
        }
        Err(err) => {
            let error = format!("Error deleting election event: {err}");
            if is_retryable(&err) && task.request.retries < task.max_retries().unwrap_or(0) {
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
    use super::{delete_election_event_t, is_retryable};
    use crate::services::delete_election_event::ElectionEventDeletionRefusal;
    use anyhow::anyhow;
    use celery::task::Task;

    #[test]
    fn refused_election_event_deletes_are_not_retried() {
        assert!(!is_retryable(
            &ElectionEventDeletionRefusal::VotingInProgress.into()
        ));
        assert!(is_retryable(&anyhow!("error deleting immudb database")));
    }

    #[test]
    fn election_event_deletes_ack_only_after_execution() {
        assert_eq!(delete_election_event_t::DEFAULTS.acks_late, Some(true));
    }

    #[test]
    fn failed_election_event_deletes_are_retried() {
        assert_eq!(delete_election_event_t::DEFAULTS.max_retries, Some(4));
        assert_eq!(delete_election_event_t::DEFAULTS.min_retry_delay, Some(60));
    }
}
