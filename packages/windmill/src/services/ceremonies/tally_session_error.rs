// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::lock::lock_if_held;
use crate::postgres::tally_session_execution::get_tally_session_executions;
use crate::postgres::tally_session_execution::insert_tally_session_execution;
use crate::services::database::get_hasura_pool;
use crate::services::pg_lock::PgLock;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Client as DbClient;
use deadpool_postgres::Transaction;
use sequent_core::services::date::ISO8601;
use sequent_core::types::ceremonies::Log;
use tracing::{instrument, warn};

use super::tally_ceremony::get_tally_ceremony_status;

/// Logs `error` in the session as a new execution row, unless another run took
/// the session's `lock` over: the session is that run's to write by then.
#[instrument(err, skip(lock))]
pub async fn handle_tally_session_error(
    error: &str,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    lock: &PgLock,
) -> Result<()> {
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .with_context(|| "Error acquiring hasura connection pool")?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .with_context(|| "Error acquiring hasura transaction")?;

    if !lock_if_held(&hasura_transaction, &lock.key, &lock.value).await? {
        warn!("Leaving tally session {tally_session_id} as it is: another run took its lock over");
        return Ok(());
    }

    let session = crate::postgres::tally_session::get_tally_session_by_id(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    if super::result_readiness::uses_readiness_policy(session.annotations.as_ref())
        && super::result_readiness::is_numerically_complete(&session)
    {
        // A failure in a late job must not replace the completed result head.
        return Ok(());
    }

    let executions = get_tally_session_executions(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;

    let Some(last_execution) = executions.first() else {
        tracing::error!("No successful executions, skipping");
        return Ok(());
    };
    let mut status = get_tally_ceremony_status(last_execution.status.clone())?;

    let mut new_logs = status.logs.clone();
    let now = ISO8601::now();
    let new_log = Log {
        created_date: ISO8601::to_string(&now),
        log_text: error.to_string(),
    };
    let mut last_log = new_logs.pop().unwrap_or(new_log.clone());
    if last_log.log_text == error.to_string() {
        last_log.created_date = ISO8601::to_string(&now);
        new_logs.push(last_log);
    } else {
        new_logs.push(last_log);
        new_logs.push(new_log);
    }
    status.logs = new_logs;

    insert_tally_session_execution(
        &hasura_transaction,
        tenant_id,
        election_event_id,
        last_execution.current_message_id,
        tally_session_id,
        Some(status),
        last_execution.results_event_id.clone(),
        last_execution.session_ids.clone(),
        None,
        // Carried forward with the rest of the previous row. An error is not
        // the run happening, so it must not consume a pending reason: writing
        // NORMAL here would drop a recount that failed once and stop it ever
        // being retried, which is the silent loss this reason exists to
        // prevent.
        last_execution.run_reason(),
    )
    .await?;

    hasura_transaction
        .commit()
        .await
        .with_context(|| "error comitting transaction")?;

    Ok(())
}
