// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::election::get_elections_ids;
use crate::postgres::election_event::delete_election_event as delete_election_event_postgres;
use crate::services::database::get_hasura_pool;
use crate::services::delete_election_event::delete_election_event_b3;
use crate::services::tasks_execution::{update_complete, update_fail};
use crate::{
    services::{
        delete_election_event::{
            delete_election_event_immudb, delete_election_event_related_documents,
            delete_keycloak_realm,
        },
        providers::transactions_provider::provide_hasura_transaction,
    },
    types::error::Result,
};
use anyhow::{anyhow, Result as AnyhowResult};
use celery::error::TaskError;
use deadpool_postgres::Client as DbClient;
use futures::try_join;
use sequent_core::types::hasura::core::TasksExecution;
use tracing::{info, instrument};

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

/// Reads the ids of the event's elections, which name its election boards.
#[instrument(err)]
async fn read_election_ids(tenant_id: &str, election_event_id: &str) -> AnyhowResult<Vec<String>> {
    let mut db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| anyhow!("Error getting hasura client: {err}"))?;
    let hasura_transaction = db_client.transaction().await?;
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
) -> AnyhowResult<()> {
    let election_ids = read_election_ids(&tenant_id, &election_event_id)
        .await
        .map_err(|err| anyhow!("Error reading the election event's elections: {err}"))?;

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

/// Acknowledged only after it runs: workers start without `--acks-late`,
/// so without this a worker killed mid-delete loses the message and the
/// task stays `IN_PROGRESS`. Running it again is safe, see
/// [`delete_election_event`].
#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(acks_late = true)]
pub async fn delete_election_event_t(
    tenant_id: String,
    election_event_id: String,
    realm: String,
    task_execution: TasksExecution,
) -> Result<()> {
    let res = delete_election_event(tenant_id, election_event_id, realm).await;

    let _ = match res {
        Ok(_) => {
            update_complete(&task_execution, None).await?;
        }
        Err(err) => {
            let error = format!("Error deleting election event: {err}");
            update_fail(&task_execution, &error).await?;
        }
    };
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
}
