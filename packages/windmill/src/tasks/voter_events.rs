// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::voter_event_outbox::relay_configured_voter_events;
use crate::types::error::Result;
use celery::error::TaskError;
use tracing::instrument;

/// Publishes the voter events that accepted votes left in the voter event
/// outbox to the voter events queue.
#[instrument(skip_all, err)]
#[wrap_map_err::wrap_map_err(TaskError)]
// No expiry: a worker may take this task late, and an expired task is
// acknowledged without running. A late or overlapping relay finds nothing to
// do or takes other rows under their locks.
#[celery::task(max_retries = 0)]
pub async fn relay_voter_event_outbox() -> Result<()> {
    relay_configured_voter_events().await?;
    Ok(())
}
