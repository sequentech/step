// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::election_event::delete_election_event as delete_election_event_postgres;
use crate::services::audit_log::AuditActor;
use crate::services::ballot_box_seal::refuse_sealed_event_delete;
use crate::services::custom_url::delete_election_event_custom_urls;
use crate::services::tasks_execution::{update_complete, update_fail};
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
use futures::join;
use sequent_core::types::hasura::core::TasksExecution;
use std::time::Duration;
use tracing::instrument;

/// The election event's data outside the database: its files, its realm
/// and its custom URLs. It is removed once the event's deletion is
/// committed, so that a deletion that rolls back keeps all of it.
#[instrument(err)]
async fn delete_election_event_related_data(
    tenant_id: &str,
    election_event_id: &str,
    realm: &str,
) -> AnyhowResult<()> {
    let (documents, keycloak, custom_urls) = join!(
        with_retries(|| delete_election_event_related_documents(tenant_id, election_event_id)),
        with_retries(|| delete_keycloak_realm(realm)),
        with_retries(|| async move {
            delete_election_event_custom_urls(tenant_id, election_event_id)
                .await
                .map(|_| ())
        }),
    );
    all_done(vec![
        ("files", documents),
        ("realm", keycloak),
        ("custom URLs", custom_urls),
    ])
}

/// Waits between attempts of a step after the event's deletion committed:
/// the event can't be deleted again, so a passing outage of S3, Keycloak or
/// Cloudflare must not leave its data behind.
const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(10)];

/// Runs `step`, again after each of `RETRY_DELAYS` while it fails. Every
/// step is idempotent.
async fn with_retries<F, Fut>(step: F) -> AnyhowResult<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = AnyhowResult<()>>,
{
    retry_after(&RETRY_DELAYS, step).await
}

/// Runs `step`, again after each of `delays` while it fails.
async fn retry_after<F, Fut>(delays: &[Duration], mut step: F) -> AnyhowResult<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = AnyhowResult<()>>,
{
    for delay in delays {
        match step().await {
            Ok(()) => return Ok(()),
            Err(error) => {
                tracing::warn!("Retrying after a failed cleanup step: {error:#}");
                tokio::time::sleep(*delay).await;
            }
        }
    }
    step().await
}

/// Ok when every step succeeded, else one error naming each step that failed.
fn all_done(steps: Vec<(&str, AnyhowResult<()>)>) -> AnyhowResult<()> {
    let failures: Vec<String> = steps
        .into_iter()
        .filter_map(|(step, result)| result.err().map(|err| format!("{step}: {err:#}")))
        .collect();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(anyhow!(failures.join("; ")))
    }
}

#[instrument(err)]
async fn delete_election_event(
    tenant_id: String,
    election_event_id: String,
    realm: String,
    permission_labels: Vec<String>,
    deleted_by: Option<AuditActor>,
    task_id: String,
) -> AnyhowResult<()> {
    let tenant_id_cloned = tenant_id.clone();
    let election_event_id_cloned = election_event_id.clone();
    // Names the retired log database, in the tenant log's entry and on the server.
    let retired_at = electoral_log::timestamp();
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
            .await
        })
    })
    .await?;

    kick_audit_log_outbox();
    // The event is gone and can't be deleted again, so each step below runs
    // whatever happens to the others, and the task reports every failure.
    let related = delete_election_event_related_data(&tenant_id, &election_event_id, &realm).await;
    // Retiring a database can't be rolled back, so it runs once the event's deletion
    // is committed. The database is kept, closed to connections, until it is erased
    // under the retention policy.
    let retired = with_retries(|| {
        retire_election_event_electoral_log(&tenant_id, &election_event_id, retired_at)
    })
    .await;
    all_done(vec![
        ("non-transactional data", related),
        ("electoral-log database", retired),
    ])
}

/// Deletes the election event in `hasura_transaction`, and archives its
/// boards. An event with ballot box seals is refused first, before anything
/// is deleted (VOTE-FREEZE). Its files, realm and custom URLs go once the
/// transaction commits (`delete_election_event_related_data`).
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
        .map_err(|err| anyhow!("Error deleting election event from postgres db: {err}"))?;

    Ok(())
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task]
pub async fn delete_election_event_t(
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
    )
    .await;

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
    use super::*;

    const NO_WAIT: [Duration; 2] = [Duration::ZERO; 2];

    #[tokio::test]
    async fn a_cleanup_step_is_tried_again_after_a_passing_failure() {
        let mut calls = 0;
        let result = retry_after(&NO_WAIT, || {
            calls += 1;
            let attempt = calls;
            async move {
                if attempt < 3 {
                    Err(anyhow!("Cloudflare 503"))
                } else {
                    Ok(())
                }
            }
        })
        .await;
        assert!(result.is_ok());
        assert_eq!(calls, 3);

        let mut calls = 0;
        let result = retry_after(&NO_WAIT, || {
            calls += 1;
            async { Err::<(), _>(anyhow!("still down")) }
        })
        .await;
        assert_eq!(result.unwrap_err().to_string(), "still down");
        assert_eq!(calls, 3);
    }

    #[test]
    fn every_failed_step_is_reported_and_none_hides_another() {
        assert!(all_done(vec![("files", Ok(())), ("realm", Ok(()))]).is_ok());
        let error = all_done(vec![
            ("files", Err(anyhow!("S3 down"))),
            ("realm", Ok(())),
            ("custom URLs", Err(anyhow!("Cloudflare 503"))),
        ])
        .unwrap_err()
        .to_string();
        assert_eq!(error, "files: S3 down; custom URLs: Cloudflare 503");
    }
}
