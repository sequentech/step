// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Records the starting point, what a reset returns a tenant to, of every
//! tenant that has none and is still as it was created: those made before
//! starting points existed, and the tenant seeded at install, which isn't
//! created through `insert_tenant`.
//!
//! Beat sends the task once, whenever it starts.

use crate::services::tenant_reset::{enabled, record_starting_points};
use crate::tasks::migrate_realm_permissions::retry_countdown;
use celery::task::{Task, TaskResult};
use tracing::{error, info, instrument};

#[instrument(skip(task))]
#[celery::task(bind = true, max_retries = 5)]
pub async fn record_tenant_starting_points(task: &Self) -> TaskResult<()> {
    if !enabled() {
        return Ok(());
    }
    match record_starting_points().await {
        Ok(recorded) => {
            info!(?recorded, "Recorded the starting points of tenants");
            Ok(())
        }
        Err(err) => {
            let retries = task.request().retries;
            error!(retries, "Recording starting points failed: {err:?}");
            task.retry_with_countdown(retry_countdown(retries))
        }
    }
}
