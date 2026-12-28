// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::tally_results_publication::{
    mark_publication_failed, set_publication_finalization_error,
};
use crate::services::providers::transactions_provider::provide_hasura_transaction;
use crate::services::results_publication::{
    dispatch_results_website_events, finalize_results_website_publication,
    publish_results_website_artifacts,
};
use crate::services::tasks_execution::{update_complete, update_fail};
use crate::types::error::Result;
use anyhow::anyhow;
use celery::error::TaskError;
use sequent_core::types::hasura::core::TasksExecution;
use std::sync::{Arc, Mutex};
use tracing::{error, instrument};

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 2)]
pub async fn publish_results_website_task(
    tenant_id: String,
    election_event_id: String,
    publication_id: String,
    user_id: String,
    username: Option<String>,
    task_execution: TasksExecution,
) -> Result<()> {
    let publish_result = provide_hasura_transaction(|hasura_transaction| {
        let tenant_id = tenant_id.clone();
        let election_event_id = election_event_id.clone();
        let publication_id = publication_id.clone();
        Box::pin(async move {
            publish_results_website_artifacts(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                &publication_id,
            )
            .await
        })
    })
    .await;

    let artifacts_published = publish_result.is_ok();
    // The entries of what finalizing takes offline, published once it commits.
    let log_events = Arc::new(Mutex::new(Vec::new()));
    let result = match publish_result {
        Ok(()) => {
            let finalized_events = log_events.clone();
            provide_hasura_transaction(|hasura_transaction| {
                let tenant_id = tenant_id.clone();
                let election_event_id = election_event_id.clone();
                let publication_id = publication_id.clone();
                let user_id = user_id.clone();
                let username = username.clone();
                Box::pin(async move {
                    let events = finalize_results_website_publication(
                        hasura_transaction,
                        &tenant_id,
                        &election_event_id,
                        &publication_id,
                        &user_id,
                        username,
                    )
                    .await?;
                    finalized_events
                        .lock()
                        .map_err(|_| anyhow!("Electoral log events lock poisoned"))?
                        .extend(events);
                    Ok(())
                })
            })
            .await
        }
        Err(err) => Err(err),
    };

    match result {
        Ok(_) => {
            if let Ok(mut events) = log_events.lock() {
                dispatch_results_website_events(std::mem::take(&mut *events));
            }
            let _res = update_complete(&task_execution, Some(publication_id.clone())).await;
            Ok(())
        }
        Err(err) => {
            let err_str = format!("Error publishing results website: {err:?}");
            let _res = update_fail(&task_execution, &err_str).await;
            let publication_update_result = provide_hasura_transaction(|hasura_transaction| {
                let tenant_id = tenant_id.clone();
                let election_event_id = election_event_id.clone();
                let publication_id = publication_id.clone();
                let err_str = err_str.clone();
                Box::pin(async move {
                    if artifacts_published {
                        set_publication_finalization_error(
                            hasura_transaction,
                            &tenant_id,
                            &election_event_id,
                            &publication_id,
                            Some(&err_str),
                        )
                        .await
                    } else {
                        mark_publication_failed(
                            hasura_transaction,
                            &tenant_id,
                            &election_event_id,
                            &publication_id,
                            &err_str,
                        )
                        .await
                    }
                })
            })
            .await;
            if let Err(update_error) = publication_update_result {
                error!(
                    error = ?update_error,
                    publication_id,
                    "Failed to persist results publication error"
                );
            }
            Err(err_str.into())
        }
    }
}
