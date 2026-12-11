// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::database::get_hasura_pool;
use crate::services::vote_notifications::delivery::Deliverer;
use crate::services::voter_event_outbox::relay_configured_voter_events;
use crate::types::error::Result;
use celery::error::TaskError;
use std::time::Duration;
use tracing::instrument;

/// Longest one delivery task keeps claiming notifications. Shorter than the
/// task's expiry, so tasks do not queue behind one another.
const DELIVERY_BUDGET: Duration = Duration::from_secs(20);

/// Resolves the voter events that accepted votes left in the voter event
/// outbox, storing the vote notifications they produce.
#[instrument(skip_all, err)]
#[wrap_map_err::wrap_map_err(TaskError)]
// A long expiry: a worker may take this task late, behind a long run of
// another task of its queue, and an expired task is acknowledged without
// running. It still bounds what waits when the queue has no consumer for a
// while: without it every task sent meanwhile runs when one returns. A late
// or overlapping relay finds nothing to do or takes other rows under their
// locks.
#[celery::task(max_retries = 0, expires = 120)]
pub async fn relay_voter_event_outbox() -> Result<()> {
    relay_configured_voter_events().await?;
    Ok(())
}

/// Sends the vote notifications that are due. It calls services outside the
/// platform, so it runs on the communication queue, away from the relays.
#[instrument(skip_all, err)]
#[wrap_map_err::wrap_map_err(TaskError)]
// A task taken late is dropped: the next one finds the same notifications.
#[celery::task(max_retries = 0, expires = 30)]
pub async fn deliver_vote_notifications() -> Result<()> {
    let pool = get_hasura_pool().await;
    Deliverer::new((*pool).clone())?
        .run_for(DELIVERY_BUDGET)
        .await?;
    Ok(())
}
