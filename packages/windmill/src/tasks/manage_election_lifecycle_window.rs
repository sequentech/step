// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Scheduled lifecycle windows (VOTE-LIFECYCLE): a readiness test, final
//! testing or test voting window opens or closes for one election, or for
//! each election of the event when none is chosen, at the Post's local time. The scheduler only records the window's state in
//! `election.status.lifecycle_windows` and logs it; what a window enables
//! belongs to the readiness and test voting features.

use crate::postgres::election::{get_election_by_id, get_elections, update_election_voting_status};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::election_initialization::set_scheduled_event_annotation;
use crate::postgres::scheduled_event::*;
use crate::services::pg_lock::PgLock;
use crate::services::providers::transactions_provider::provide_hasura_transaction;
use crate::services::signing::actions::voting::SCHEDULER;
use crate::services::signing::log::{stage, Actor, LogScope, LogStep, SystemOutcome};
use crate::tasks::scheduled_events::{elections_with_own_row, fires_later};
use crate::types::error::Result;
use anyhow::{anyhow, Context, Result as AnyhowResult};
use celery::error::TaskError;
use chrono::{DateTime, Duration, Utc};
use deadpool_postgres::Transaction;
use electoral_log::messages::newtypes::SigningStatementKind;
use sequent_core::ballot::{ElectionStatus, LifecycleWindow, LifecycleWindowState};
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::date::ISO8601;
use sequent_core::types::hasura::core::Election;
use sequent_core::types::scheduled_event::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

/// The window a processor switches, and to what.
pub fn lifecycle_window(
    processor: &EventProcessors,
) -> Option<(LifecycleWindow, LifecycleWindowState)> {
    use LifecycleWindow::*;
    use LifecycleWindowState::*;
    match processor {
        EventProcessors::START_READINESS_TEST => Some((READINESS_TEST, OPEN)),
        EventProcessors::END_READINESS_TEST => Some((READINESS_TEST, CLOSED)),
        EventProcessors::START_FINAL_TESTING => Some((FINAL_TESTING, OPEN)),
        EventProcessors::END_FINAL_TESTING => Some((FINAL_TESTING, CLOSED)),
        EventProcessors::START_TEST_VOTING => Some((TEST_VOTING, OPEN)),
        EventProcessors::END_TEST_VOTING => Some((TEST_VOTING, CLOSED)),
        _ => None,
    }
}

/// The electoral log's sentence for a window change.
pub fn window_description(window: LifecycleWindow, state: LifecycleWindowState) -> String {
    let name = match window {
        LifecycleWindow::READINESS_TEST => "election readiness test",
        LifecycleWindow::FINAL_TESTING => "final testing and lockdown",
        LifecycleWindow::TEST_VOTING => "test voting",
    };
    let verb = match state {
        LifecycleWindowState::OPEN => "Opened",
        LifecycleWindowState::CLOSED => "Closed",
    };
    format!("{verb} the {name} window on schedule")
}

/// Sets the window in `status`; answers the state it had before.
pub fn set_window(
    status: &mut ElectionStatus,
    window: LifecycleWindow,
    state: LifecycleWindowState,
) -> Option<LifecycleWindowState> {
    status
        .lifecycle_windows
        .get_or_insert_with(BTreeMap::new)
        .insert(window, state)
}

/// A scheduled change applied to one election's window: what the
/// `lifecycle_window_change` table keeps as the last one, so a change
/// scheduled for an earlier time never overrides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowChange {
    /// The instant the change was scheduled for (not when it ran).
    pub scheduled_at: DateTime<Utc>,
    /// The scheduled event that made it.
    pub scheduled_event_id: String,
    pub state: LifecycleWindowState,
}

/// What a scheduled change does to one election's window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowDecision {
    /// The window changes from `previous`.
    Changed {
        previous: Option<LifecycleWindowState>,
    },
    /// The window already has the state; the change is recorded as the last.
    AlreadyInState,
    /// Another change that takes precedence was applied last: this one is
    /// stale (a retry of an older row, or the losing side of a tie) and
    /// does nothing.
    Superseded(WindowChange),
}

/// Whether `change`, by another row, takes precedence over `last`: it is
/// scheduled later or, at the same time, it closes a window `last` opened.
/// A close and an open at the same time thus end closed whichever task runs
/// first (the conservative outcome), never depending on execution order.
pub fn takes_precedence(change: &WindowChange, last: &WindowChange) -> bool {
    change.scheduled_at > last.scheduled_at
        || (change.scheduled_at == last.scheduled_at
            && change.state == LifecycleWindowState::CLOSED
            && last.state == LifecycleWindowState::OPEN)
}

/// Whether `last`, already applied, makes `change` stale. A retry of the
/// same row is never stale: it is harmless.
fn supersedes(last: &WindowChange, change: &WindowChange) -> bool {
    last.scheduled_event_id != change.scheduled_event_id && !takes_precedence(change, last)
}

/// Applies `change` to `window` of `status` unless another row's change that
/// takes precedence ([`takes_precedence`]) was applied last (`last`). Each
/// election and window is ordered on its own, by the scheduled time, never by
/// when a task happened to run. `status` is unchanged when the change is
/// superseded; otherwise `change` becomes the window's last change.
pub fn decide_window(
    status: &mut ElectionStatus,
    window: LifecycleWindow,
    last: Option<&WindowChange>,
    change: &WindowChange,
) -> WindowDecision {
    if let Some(last) = last.filter(|last| supersedes(last, change)) {
        return WindowDecision::Superseded(last.clone());
    }
    match set_window(status, window, change.state) {
        Some(previous) if previous == change.state => WindowDecision::AlreadyInState,
        previous => WindowDecision::Changed { previous },
    }
}

/// The last change applied to `window` of the election, if any.
async fn last_change(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_id: &str,
    window: LifecycleWindow,
) -> AnyhowResult<Option<WindowChange>> {
    let row = hasura_transaction
        .query_opt(
            "SELECT scheduled_at, scheduled_event_id::text, state
             FROM sequent_backend.lifecycle_window_change
             WHERE tenant_id = $1 AND election_id = $2 AND window_name = $3",
            &[
                &Uuid::parse_str(tenant_id)?,
                &Uuid::parse_str(election_id)?,
                &window.to_string(),
            ],
        )
        .await
        .with_context(|| "Error reading the last lifecycle window change")?;
    row.map(|row| -> AnyhowResult<WindowChange> {
        let state: String = row.try_get(2)?;
        Ok(WindowChange {
            scheduled_at: row.try_get(0)?,
            scheduled_event_id: row.try_get(1)?,
            state: state.parse()?,
        })
    })
    .transpose()
}

/// Records `change` as the last one applied to `window` of the election.
async fn record_change(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    window: LifecycleWindow,
    change: &WindowChange,
) -> AnyhowResult<()> {
    hasura_transaction
        .execute(
            "INSERT INTO sequent_backend.lifecycle_window_change
                 (tenant_id, election_event_id, election_id, window_name, state,
                  scheduled_at, scheduled_event_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (tenant_id, election_id, window_name) DO UPDATE
             SET election_event_id = EXCLUDED.election_event_id,
                 state = EXCLUDED.state,
                 scheduled_at = EXCLUDED.scheduled_at,
                 scheduled_event_id = EXCLUDED.scheduled_event_id",
            &[
                &Uuid::parse_str(tenant_id)?,
                &Uuid::parse_str(election_event_id)?,
                &Uuid::parse_str(election_id)?,
                &window.to_string(),
                &change.state.to_string(),
                &change.scheduled_at,
                &Uuid::parse_str(&change.scheduled_event_id)?,
            ],
        )
        .await
        .with_context(|| "Error recording the lifecycle window change")?;
    Ok(())
}

/// The instant the row is scheduled for, which orders its changes.
pub fn scheduled_at(scheduled_event: &ScheduledEvent) -> AnyhowResult<DateTime<Utc>> {
    let date = scheduled_event
        .cron_config
        .as_ref()
        .and_then(|cron| cron.scheduled_date.as_deref())
        .ok_or_else(|| anyhow!("The scheduled event has no scheduled date"))?;
    Ok(DateTime::parse_from_rfc3339(date)
        .with_context(|| format!("Unreadable scheduled date {date}"))?
        .with_timezone(&Utc))
}

/// The annotation naming the elections an event-wide window change could not
/// change at its scheduled time, and why. A retry of that time changes only
/// those elections, so one already changed is never changed again by a later
/// tick (for example after the window was closed in the meantime).
pub const FAILED_ELECTIONS_ANNOTATION: &str = "lifecycle_window_failed";

/// What [`FAILED_ELECTIONS_ANNOTATION`] keeps: the scheduled time that
/// failed, and the elections that failed it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FailedElections {
    pub scheduled_date: Option<String>,
    pub elections: Vec<FailedElection>,
}

/// One election an event-wide window change could not change.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FailedElection {
    pub election_id: String,
    pub error: String,
}

/// The elections an earlier attempt of the row's current time failed, if
/// there was one. An attempt of another time (the row was moved since) does
/// not narrow the new one.
pub fn failed_before(scheduled_event: &ScheduledEvent) -> AnyhowResult<Option<HashSet<String>>> {
    let Some(value) = scheduled_event
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.get(FAILED_ELECTIONS_ANNOTATION))
        .filter(|value| !value.is_null())
    else {
        return Ok(None);
    };
    let failed: FailedElections = serde_json::from_value(value.clone())
        .with_context(|| "Unreadable failed elections annotation")?;
    let scheduled_date = scheduled_event
        .cron_config
        .as_ref()
        .and_then(|cron| cron.scheduled_date.clone());
    Ok((failed.scheduled_date == scheduled_date).then(|| {
        failed
            .elections
            .into_iter()
            .map(|failed| failed.election_id)
            .collect()
    }))
}

/// The elections an event-wide window change applies to: the event's own
/// (never another event's), less those with an active row of their own for
/// the same change, which decides for them; on a retry, only those that
/// failed before.
pub fn event_wide_targets<'a>(
    elections: &'a [Election],
    election_event_id: &str,
    own_rows: &HashSet<String>,
    retry_only: Option<&HashSet<String>>,
) -> Vec<&'a Election> {
    elections
        .iter()
        .filter(|election| election.election_event_id == election_event_id)
        .filter(|election| !own_rows.contains(&election.id))
        .filter(|election| retry_only.map_or(true, |retry| retry.contains(&election.id)))
        .collect()
}

/// Runs `apply` for every target in turn. A failing target doesn't stop the
/// others; answers the ones that failed, with why.
pub async fn apply_each<'a, T, F, Fut>(targets: T, mut apply: F) -> Vec<FailedElection>
where
    T: IntoIterator<Item = &'a str>,
    F: FnMut(&'a str) -> Fut,
    Fut: std::future::Future<Output = AnyhowResult<()>>,
{
    let mut failed = Vec::new();
    for election_id in targets {
        if let Err(err) = apply(election_id).await {
            failed.push(FailedElection {
                election_id: election_id.to_owned(),
                error: format!("{err:#}"),
            });
        }
    }
    failed
}

const ELECTION_SAVEPOINT: &str = "lifecycle_window_election";

/// Changes the window of one election, in a savepoint so a failure leaves
/// the transaction usable for the other elections of an event-wide change.
async fn apply_in_savepoint(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    scheduled_event: &ScheduledEvent,
    window: LifecycleWindow,
    state: LifecycleWindowState,
    election_id: &str,
) -> AnyhowResult<()> {
    hasura_transaction
        .batch_execute(&format!("SAVEPOINT {ELECTION_SAVEPOINT}"))
        .await?;
    match apply_window(
        hasura_transaction,
        tenant_id,
        election_event_id,
        scheduled_event,
        window,
        state,
        election_id,
    )
    .await
    {
        Ok(()) => {
            hasura_transaction
                .batch_execute(&format!("RELEASE SAVEPOINT {ELECTION_SAVEPOINT}"))
                .await?;
            Ok(())
        }
        Err(err) => {
            hasura_transaction
                .batch_execute(&format!(
                    "ROLLBACK TO SAVEPOINT {ELECTION_SAVEPOINT}; RELEASE SAVEPOINT {ELECTION_SAVEPOINT}"
                ))
                .await?;
            Err(err)
        }
    }
}

/// Opens or closes `window` of one election, and logs it. A window already in
/// `state` is left alone and not logged again, so a retry is harmless.
async fn apply_window(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    scheduled_event: &ScheduledEvent,
    window: LifecycleWindow,
    state: LifecycleWindowState,
    election_id: &str,
) -> AnyhowResult<()> {
    let Some(election) = get_election_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_id,
    )
    .await
    .with_context(|| "Error obtaining election by id")?
    else {
        return Err(anyhow!("Election not found"));
    };
    let mut status: ElectionStatus = match election.status.clone() {
        Some(value) => deserialize_value(value)?,
        None => ElectionStatus::default(),
    };
    let change = WindowChange {
        scheduled_at: scheduled_at(scheduled_event)?,
        scheduled_event_id: scheduled_event.id.clone(),
        state,
    };
    let last = last_change(hasura_transaction, tenant_id, election_id, window).await?;
    let previous = match decide_window(&mut status, window, last.as_ref(), &change) {
        WindowDecision::Superseded(last) => {
            info!(
                "Skipping the {window} change of election {election_id} by {}: \
                 superseded by {} scheduled for {}",
                scheduled_event.id, last.scheduled_event_id, last.scheduled_at
            );
            return Ok(());
        }
        WindowDecision::AlreadyInState => {
            info!("The {window} window of election {election_id} is already {state}");
            // Only the record of the last change is written; nothing is logged.
            record_change(
                hasura_transaction,
                tenant_id,
                election_event_id,
                election_id,
                window,
                &change,
            )
            .await?;
            return Ok(());
        }
        WindowDecision::Changed { previous } => previous,
    };
    record_change(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_id,
        window,
        &change,
    )
    .await?;
    update_election_voting_status(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_id,
        serde_json::to_value(&status)?,
    )
    .await?;
    let cron = scheduled_event.cron_config.clone().unwrap_or_default();
    stage(
        hasura_transaction,
        &LogStep {
            kind: SigningStatementKind::LifecycleWindowChanged,
            user: Actor {
                user_id: SCHEDULER.to_owned(),
                username: SCHEDULER.to_owned(),
            },
            system: SystemOutcome::Info,
            scope: LogScope {
                tenant_id: Uuid::parse_str(tenant_id)?,
                election_event_id: Uuid::parse_str(election_event_id)?,
                election_id: Some(Uuid::parse_str(election_id)?),
                area_id: None,
            },
            description: window_description(window, state),
            details: json!({
                "window": window,
                "state": state,
                "previous": previous,
                "election_id": election_id,
                "scheduled_event_id": scheduled_event.id,
                "event_processor": scheduled_event.event_processor,
                "scheduled_date": cron.scheduled_date,
                "local": cron.local,
                "timezone": cron.timezone,
            }),
        },
    )
    .await?;
    Ok(())
}

/// Opens or closes the window of the row's election or, for a row without
/// one, of each of the event's elections. Answers the elections an
/// event-wide row could not change: they are kept on the row, which stays
/// due so a later tick retries them (and only them); the others are kept.
#[instrument(skip(hasura_transaction), err)]
pub async fn manage_election_lifecycle_window_wrapped(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    scheduled_event_id: &str,
    election_id: Option<&str>,
) -> AnyhowResult<Vec<FailedElection>> {
    // Re-read only after the editor's transaction has released the schedule.
    lock_scheduled_event(
        hasura_transaction,
        tenant_id,
        election_event_id,
        scheduled_event_id,
    )
    .await?;
    if get_election_event_by_id(hasura_transaction, tenant_id, election_event_id)
        .await?
        .is_archived
    {
        info!("Skipping scheduled transition {scheduled_event_id}: the event is archived");
        return Ok(vec![]);
    }

    let Some(scheduled_event) = find_scheduled_event_by_id(
        hasura_transaction,
        Some(tenant_id.to_owned()),
        Some(election_event_id.to_owned()),
        scheduled_event_id,
    )
    .await
    .with_context(|| "Error obtaining scheduled event by id")?
    else {
        return Err(anyhow!(
            "Can't find scheduled event with id: {scheduled_event_id}"
        ));
    };
    if fires_later(&scheduled_event, Utc::now()) {
        info!("Scheduled event {scheduled_event_id} was moved to a later time; it runs then");
        return Ok(vec![]);
    }
    // The task runs the scope the row had when it was queued; a row that no
    // longer has it waits for the tick that queues its current one.
    let row_election_id = scheduled_event
        .event_payload
        .as_ref()
        .and_then(|payload| payload.get("election_id"))
        .and_then(|target| target.as_str());
    if row_election_id != election_id {
        return Err(anyhow!(
            "The queued lifecycle window no longer has the scheduled event's election"
        ));
    }
    let Some((window, state)) = scheduled_event
        .event_processor
        .as_ref()
        .and_then(lifecycle_window)
    else {
        // Saving refuses these; one written another way is reported and
        // marked done so it doesn't run again.
        warn!(
            "Scheduled event {scheduled_event_id} ({:?}) isn't a lifecycle window",
            scheduled_event.event_processor
        );
        stop_scheduled_event(hasura_transaction, tenant_id, scheduled_event_id).await?;
        return Ok(vec![]);
    };

    let Some(election_id) = election_id else {
        return apply_event_wide(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &scheduled_event,
            window,
            state,
        )
        .await;
    };
    // The election's status is read and written below.
    lock_elections(
        hasura_transaction,
        tenant_id,
        election_event_id,
        Some(election_id),
    )
    .await?;
    apply_window(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &scheduled_event,
        window,
        state,
        election_id,
    )
    .await?;
    stop_scheduled_event(hasura_transaction, tenant_id, scheduled_event_id)
        .await
        .with_context(|| "Error stopping scheduled event")?;
    Ok(vec![])
}

/// The elections whose own row for `processor` is still to run (neither
/// stopped nor archived), as the scheduler sees active rows: such a row
/// decides for its election, so the event-wide change leaves it alone. A Post
/// row that already ran overrides nothing; whether the event-wide change is
/// newer than it is for the window's last change to decide.
pub fn live_overrides(
    rows: &[ScheduledEvent],
    tenant_id: &str,
    election_event_id: &str,
    processor: &EventProcessors,
) -> HashSet<String> {
    let live: Vec<ScheduledEvent> = rows
        .iter()
        .filter(|row| row.stopped_at.is_none() && row.archived_at.is_none())
        .cloned()
        .collect();
    elections_with_own_row(&live, tenant_id, election_event_id, processor)
}

/// An event-wide window change: each of the event's elections without a row
/// of its own changes as if it had been scheduled for it alone.
async fn apply_event_wide(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    scheduled_event: &ScheduledEvent,
    window: LifecycleWindow,
    state: LifecycleWindowState,
) -> AnyhowResult<Vec<FailedElection>> {
    let event_processor = scheduled_event
        .event_processor
        .clone()
        .ok_or_else(|| anyhow!("Missing event processor"))?;
    // Every election's status is read and written below.
    lock_elections(hasura_transaction, tenant_id, election_event_id, None).await?;
    let rows =
        find_scheduled_event_by_election_event_id(hasura_transaction, tenant_id, election_event_id)
            .await?;
    let own_rows = live_overrides(&rows, tenant_id, election_event_id, &event_processor);
    let retry_only = failed_before(scheduled_event)?;
    let elections = get_elections(hasura_transaction, tenant_id, election_event_id).await?;
    let targets = event_wide_targets(
        &elections,
        election_event_id,
        &own_rows,
        retry_only.as_ref(),
    );
    info!(
        "Changing the {window} window to {state} for {} elections of event {election_event_id}",
        targets.len()
    );
    // Collected before awaiting: a mapping closure held across the await
    // makes the task's future not general enough to be Send.
    let target_ids: Vec<&str> = targets
        .iter()
        .map(|election| election.id.as_str())
        .collect();
    let failed = apply_each(target_ids, |election_id| {
        apply_in_savepoint(
            hasura_transaction,
            tenant_id,
            election_event_id,
            scheduled_event,
            window,
            state,
            election_id,
        )
    })
    .await;

    let scheduled_event_uuid = Uuid::parse_str(&scheduled_event.id)?;
    if failed.is_empty() {
        set_scheduled_event_annotation(
            hasura_transaction,
            scheduled_event_uuid,
            FAILED_ELECTIONS_ANNOTATION,
            &serde_json::Value::Null,
        )
        .await?;
        stop_scheduled_event(hasura_transaction, tenant_id, &scheduled_event.id)
            .await
            .with_context(|| "Error stopping scheduled event")?;
    } else {
        // The row stays due: the next tick retries these elections only.
        set_scheduled_event_annotation(
            hasura_transaction,
            scheduled_event_uuid,
            FAILED_ELECTIONS_ANNOTATION,
            &serde_json::to_value(FailedElections {
                scheduled_date: scheduled_event
                    .cron_config
                    .as_ref()
                    .and_then(|cron| cron.scheduled_date.clone()),
                elections: failed.clone(),
            })?,
        )
        .await?;
    }
    Ok(failed)
}

/// What an event-wide change that failed for some elections reports, once
/// the others are saved.
pub fn partial_failure(scheduled_event_id: &str, failed: &[FailedElection]) -> Option<String> {
    (!failed.is_empty()).then(|| {
        let elections = failed
            .iter()
            .map(|failed| format!("{} ({})", failed.election_id, failed.error))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Scheduled event {scheduled_event_id} could not change the lifecycle window of {} election(s); it will be retried for them only: {elections}",
            failed.len()
        )
    })
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(time_limit = 10, max_retries = 0, expires = 30)]
pub async fn manage_election_lifecycle_window(
    tenant_id: String,
    election_event_id: String,
    scheduled_event_id: String,
    election_id: Option<String>,
) -> Result<()> {
    let lock: PgLock = PgLock::acquire(
        format!(
            "execute_manage_election_lifecycle_window-{}-{}-{}",
            tenant_id, election_event_id, scheduled_event_id
        ),
        Uuid::new_v4().to_string(),
        ISO8601::now() + Duration::seconds(120),
    )
    .await
    .with_context(|| "Error acquiring pglock")?;

    // The elections that failed are reported once the others are committed.
    let failed: Arc<Mutex<Vec<FailedElection>>> = Arc::default();
    let res = provide_hasura_transaction(|hasura_transaction| {
        let tenant_id = tenant_id.clone();
        let election_event_id = election_event_id.clone();
        let scheduled_event_id = scheduled_event_id.clone();
        let election_id = election_id.clone();
        let failed = failed.clone();
        Box::pin(async move {
            let outcome = manage_election_lifecycle_window_wrapped(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                &scheduled_event_id,
                election_id.as_deref(),
            )
            .await?;
            *failed.lock().map_err(|_| anyhow!("poisoned"))? = outcome;
            Ok(())
        })
    })
    .await;

    info!("result: {:?}", res);

    lock.release()
        .await
        .with_context(|| "Error releasing pglock")?;

    res?;
    let failed = failed.lock().map_err(|_| anyhow!("poisoned"))?.clone();
    if let Some(report) = partial_failure(&scheduled_event_id, &failed) {
        error!("{report}");
        return Err(anyhow!(report).into());
    }
    Ok(())
}

#[cfg(test)]
mod lifecycle_window_tests {
    use super::*;

    #[test]
    fn each_window_processor_opens_or_closes_its_window() {
        use LifecycleWindow::*;
        use LifecycleWindowState::*;
        for (processor, expected) in [
            (
                EventProcessors::START_READINESS_TEST,
                (READINESS_TEST, OPEN),
            ),
            (
                EventProcessors::END_READINESS_TEST,
                (READINESS_TEST, CLOSED),
            ),
            (EventProcessors::START_FINAL_TESTING, (FINAL_TESTING, OPEN)),
            (EventProcessors::END_FINAL_TESTING, (FINAL_TESTING, CLOSED)),
            (EventProcessors::START_TEST_VOTING, (TEST_VOTING, OPEN)),
            (EventProcessors::END_TEST_VOTING, (TEST_VOTING, CLOSED)),
        ] {
            assert_eq!(lifecycle_window(&processor), Some(expected));
        }
        assert_eq!(
            lifecycle_window(&EventProcessors::START_VOTING_PERIOD),
            None
        );
        assert_eq!(
            window_description(TEST_VOTING, OPEN),
            "Opened the test voting window on schedule"
        );
    }

    #[test]
    fn the_window_state_is_kept_in_the_status_and_survives_other_status_writes() {
        let mut status = ElectionStatus::default();
        assert_eq!(
            set_window(
                &mut status,
                LifecycleWindow::FINAL_TESTING,
                LifecycleWindowState::OPEN
            ),
            None
        );
        let value = serde_json::to_value(&status).unwrap();
        assert_eq!(value["lifecycle_windows"], json!({"FINAL_TESTING": "OPEN"}));
        // Another writer reads and writes the whole status.
        let mut reread: ElectionStatus = serde_json::from_value(value).unwrap();
        reread.allow_tally = sequent_core::ballot::AllowTallyStatus::ALLOWED;
        assert_eq!(
            serde_json::to_value(&reread).unwrap()["lifecycle_windows"],
            json!({"FINAL_TESTING": "OPEN"})
        );
        assert_eq!(
            set_window(
                &mut reread,
                LifecycleWindow::FINAL_TESTING,
                LifecycleWindowState::CLOSED
            ),
            Some(LifecycleWindowState::OPEN)
        );
        // Statuses written before the field existed read as no windows, and
        // are written back unchanged.
        let legacy: ElectionStatus =
            serde_json::from_value(json!({"voting_status": "OPEN"})).unwrap();
        assert_eq!(legacy.lifecycle_windows, None);
        assert!(serde_json::to_value(&legacy)
            .unwrap()
            .get("lifecycle_windows")
            .is_none());
    }

    const EVENT: &str = "event";

    fn election(id: &str, event: &str) -> Election {
        serde_json::from_value(json!({
            "id": id, "tenant_id": "tenant", "election_event_id": event,
        }))
        .unwrap()
    }

    fn ids(targets: Vec<&Election>) -> Vec<&str> {
        targets.into_iter().map(|e| e.id.as_str()).collect()
    }

    fn row(scheduled_date: &str, annotations: Option<serde_json::Value>) -> ScheduledEvent {
        ScheduledEvent {
            id: "row".into(),
            tenant_id: Some("tenant".into()),
            election_event_id: Some(EVENT.into()),
            created_at: None,
            stopped_at: None,
            archived_at: None,
            labels: None,
            annotations,
            event_processor: Some(EventProcessors::START_TEST_VOTING),
            cron_config: Some(CronConfig {
                scheduled_date: Some(scheduled_date.into()),
                ..Default::default()
            }),
            event_payload: Some(json!({"election_id": null})),
            task_id: None,
        }
    }

    #[test]
    fn an_event_wide_window_targets_every_election_of_its_own_event_only() {
        let elections = [
            election("a", EVENT),
            election("other-event", "another-event"),
            election("b", EVENT),
        ];
        assert_eq!(
            ids(event_wide_targets(&elections, EVENT, &HashSet::new(), None)),
            vec!["a", "b"]
        );
        // No elections: nothing to change.
        assert!(event_wide_targets(&[], EVENT, &HashSet::new(), None).is_empty());
        // A single election.
        assert_eq!(
            ids(event_wide_targets(
                &elections[..1],
                EVENT,
                &HashSet::new(),
                None
            )),
            vec!["a"]
        );
    }

    #[test]
    fn an_election_with_its_own_row_is_left_to_it() {
        let elections = [election("a", EVENT), election("b", EVENT)];
        let own = HashSet::from(["a".to_string()]);
        assert_eq!(
            ids(event_wide_targets(&elections, EVENT, &own, None)),
            vec!["b"]
        );
    }

    #[test]
    fn a_retry_changes_only_the_elections_that_failed() {
        let elections = [
            election("a", EVENT),
            election("b", EVENT),
            election("c", EVENT),
        ];
        let failed = HashSet::from(["b".to_string(), "other-event".to_string()]);
        assert_eq!(
            ids(event_wide_targets(
                &elections,
                EVENT,
                &HashSet::new(),
                Some(&failed)
            )),
            vec!["b"]
        );
    }

    #[test]
    fn failures_narrow_only_a_retry_of_the_same_time() {
        let at = "2028-03-01T09:00:00+08:00";
        let annotation = |date: &str| {
            Some(json!({
                FAILED_ELECTIONS_ANNOTATION: serde_json::to_value(FailedElections {
                    scheduled_date: Some(date.into()),
                    elections: vec![FailedElection {
                        election_id: "b".into(),
                        error: "boom".into(),
                    }],
                })
                .unwrap()
            }))
        };
        assert_eq!(
            failed_before(&row(at, annotation(at))).unwrap(),
            Some(HashSet::from(["b".to_string()]))
        );
        // The row was moved to another time since: every election runs.
        assert_eq!(
            failed_before(&row("2028-03-02T09:00:00+08:00", annotation(at))).unwrap(),
            None
        );
        // A first attempt, or one that succeeded.
        assert_eq!(failed_before(&row(at, None)).unwrap(), None);
        assert_eq!(
            failed_before(&row(at, Some(json!({FAILED_ELECTIONS_ANNOTATION: null})))).unwrap(),
            None
        );
        // An unreadable annotation fails closed rather than changing every election.
        assert!(failed_before(&row(at, Some(json!({FAILED_ELECTIONS_ANNOTATION: 1})))).is_err());
    }

    #[tokio::test]
    async fn one_failing_election_does_not_stop_the_others_and_is_reported() {
        let mut applied = Vec::new();
        let failed = apply_each(["a", "b", "c"], |election_id| {
            applied.push(election_id);
            async move {
                if election_id == "b" {
                    Err(anyhow!("unreadable status"))
                } else {
                    Ok(())
                }
            }
        })
        .await;
        assert_eq!(applied, vec!["a", "b", "c"]);
        assert_eq!(
            failed,
            vec![FailedElection {
                election_id: "b".into(),
                error: "unreadable status".into(),
            }]
        );
        let report = partial_failure("row", &failed).unwrap();
        assert!(report.contains("1 election(s)"), "{report}");
        assert!(report.contains("b (unreadable status)"), "{report}");
        assert_eq!(partial_failure("row", &[]), None);
    }

    #[test]
    fn a_window_already_in_its_state_is_unchanged_so_a_retry_is_harmless() {
        let mut status = ElectionStatus::default();
        set_window(
            &mut status,
            LifecycleWindow::TEST_VOTING,
            LifecycleWindowState::OPEN,
        );
        assert_eq!(
            set_window(
                &mut status,
                LifecycleWindow::TEST_VOTING,
                LifecycleWindowState::OPEN
            ),
            Some(LifecycleWindowState::OPEN)
        );
    }

    fn change(row: &str, at: &str, state: LifecycleWindowState) -> WindowChange {
        WindowChange {
            scheduled_at: DateTime::parse_from_rfc3339(at)
                .unwrap()
                .with_timezone(&Utc),
            scheduled_event_id: row.into(),
            state,
        }
    }

    /// One election as the task keeps it: its status, and the last change
    /// applied to each window (the `lifecycle_window_change` rows).
    #[derive(Default, Clone, Debug, PartialEq)]
    struct Post {
        status: ElectionStatus,
        last: BTreeMap<LifecycleWindow, WindowChange>,
    }

    impl Post {
        fn apply(&mut self, window: LifecycleWindow, change: WindowChange) -> WindowDecision {
            let last = self.last.get(&window).cloned();
            let decision = decide_window(&mut self.status, window, last.as_ref(), &change);
            if !matches!(decision, WindowDecision::Superseded(_)) {
                self.last.insert(window, change);
            }
            decision
        }

        fn window(&self, window: LifecycleWindow) -> Option<LifecycleWindowState> {
            self.status
                .lifecycle_windows
                .as_ref()
                .and_then(|windows| windows.get(&window).copied())
        }
    }

    const T1: &str = "2028-03-01T09:00:00+08:00";
    const T2: &str = "2028-03-05T09:00:00+08:00";

    #[test]
    fn a_stale_start_retried_after_a_newer_end_does_not_reopen_the_window() {
        use LifecycleWindow::TEST_VOTING;
        use LifecycleWindowState::*;
        // The event-wide START (t1) failed for this election; the newer END
        // (t2) then closes it.
        let mut post = Post::default();
        assert_eq!(
            post.apply(TEST_VOTING, change("end", T2, CLOSED)),
            WindowDecision::Changed { previous: None }
        );
        // The START's retry comes after: it is superseded and changes nothing.
        let before = post.clone();
        assert_eq!(
            post.apply(TEST_VOTING, change("start", T1, OPEN)),
            WindowDecision::Superseded(change("end", T2, CLOSED))
        );
        assert_eq!(post, before);
        assert_eq!(post.window(TEST_VOTING), Some(CLOSED));
    }

    #[test]
    fn a_stale_start_does_not_reopen_a_window_it_opened_and_a_newer_end_closed() {
        use LifecycleWindow::FINAL_TESTING;
        use LifecycleWindowState::*;
        let mut post = Post::default();
        post.apply(FINAL_TESTING, change("start", T1, OPEN));
        assert_eq!(
            post.apply(FINAL_TESTING, change("end", T2, CLOSED)),
            WindowDecision::Changed {
                previous: Some(OPEN)
            }
        );
        assert!(matches!(
            post.apply(FINAL_TESTING, change("start", T1, OPEN)),
            WindowDecision::Superseded(_)
        ));
        assert_eq!(post.window(FINAL_TESTING), Some(CLOSED));
    }

    #[test]
    fn each_election_and_each_window_is_ordered_on_its_own() {
        use LifecycleWindow::*;
        use LifecycleWindowState::*;
        // Election Y got the newer END; election X never did.
        let mut x = Post::default();
        let mut y = Post::default();
        y.apply(TEST_VOTING, change("end", T2, CLOSED));
        assert_eq!(
            x.apply(TEST_VOTING, change("start", T1, OPEN)),
            WindowDecision::Changed { previous: None }
        );
        assert_eq!(x.window(TEST_VOTING), Some(OPEN));
        assert_eq!(y.window(TEST_VOTING), Some(CLOSED));
        // A newer change of another window doesn't block this one.
        assert_eq!(
            y.apply(READINESS_TEST, change("readiness", T1, OPEN)),
            WindowDecision::Changed { previous: None }
        );
    }

    #[test]
    fn a_newer_change_and_a_retry_of_the_same_row_still_apply() {
        use LifecycleWindow::TEST_VOTING;
        use LifecycleWindowState::*;
        let mut post = Post::default();
        post.apply(TEST_VOTING, change("start", T1, OPEN));
        // The same row again (a retry): harmless, not superseded.
        assert_eq!(
            post.apply(TEST_VOTING, change("start", T1, OPEN)),
            WindowDecision::AlreadyInState
        );
        // Another row opening at the same time doesn't override it.
        assert!(matches!(
            post.apply(TEST_VOTING, change("start-2", T1, OPEN)),
            WindowDecision::Superseded(_)
        ));
        assert_eq!(
            post.apply(TEST_VOTING, change("end", T2, CLOSED)),
            WindowDecision::Changed {
                previous: Some(OPEN)
            }
        );
        // An already-closed window still records the newer change, so an
        // older one can't override it later.
        let t3 = "2028-03-06T09:00:00+08:00";
        assert_eq!(
            post.apply(TEST_VOTING, change("end-again", t3, CLOSED)),
            WindowDecision::AlreadyInState
        );
        assert!(matches!(
            post.apply(TEST_VOTING, change("start", T2, OPEN)),
            WindowDecision::Superseded(_)
        ));
    }

    #[test]
    fn the_order_is_the_scheduled_time_read_fail_closed() {
        assert_eq!(
            scheduled_at(&row(T1, None)).unwrap(),
            DateTime::parse_from_rfc3339(T1)
                .unwrap()
                .with_timezone(&Utc)
        );
        assert!(scheduled_at(&row("not a date", None)).is_err());
        let mut undated = row(T1, None);
        undated.cron_config = None;
        assert!(scheduled_at(&undated).is_err());
    }

    /// Runs `changes` in order on a fresh election; answers the window's state.
    fn run(changes: &[WindowChange]) -> Option<LifecycleWindowState> {
        let mut post = Post::default();
        for change in changes {
            post.apply(LifecycleWindow::TEST_VOTING, change.clone());
        }
        post.window(LifecycleWindow::TEST_VOTING)
    }

    #[test]
    fn an_open_and_a_close_at_the_same_time_end_closed_in_either_order() {
        use LifecycleWindowState::*;
        let open = change("start", T1, OPEN);
        let close = change("end", T1, CLOSED);
        assert_eq!(run(&[open.clone(), close.clone()]), Some(CLOSED));
        assert_eq!(run(&[close.clone(), open.clone()]), Some(CLOSED));
        // Stale retries of either side, in any order, still end closed.
        for order in [
            [open.clone(), close.clone(), open.clone(), close.clone()],
            [close.clone(), open.clone(), open.clone(), close.clone()],
            [open.clone(), close.clone(), close.clone(), open.clone()],
            [close.clone(), close.clone(), open.clone(), open.clone()],
        ] {
            assert_eq!(run(&order), Some(CLOSED), "{order:?}");
        }
        // The close takes over a window the open applied first.
        let mut post = Post::default();
        post.apply(LifecycleWindow::TEST_VOTING, open.clone());
        assert_eq!(
            post.apply(LifecycleWindow::TEST_VOTING, close.clone()),
            WindowDecision::Changed {
                previous: Some(OPEN)
            }
        );
        // The open's retry then does nothing.
        let before = post.clone();
        assert_eq!(
            post.apply(LifecycleWindow::TEST_VOTING, open),
            WindowDecision::Superseded(close)
        );
        assert_eq!(post, before);
    }

    #[test]
    fn a_tie_never_overrides_a_later_change_and_a_later_open_still_reopens() {
        use LifecycleWindowState::*;
        // A close at t1 retried after an open at t2 doesn't close it again.
        assert_eq!(
            run(&[change("start", T2, OPEN), change("end", T1, CLOSED)]),
            Some(OPEN)
        );
        // An open scheduled after an equal-time open and close reopens.
        assert_eq!(
            run(&[
                change("end", T1, CLOSED),
                change("start", T1, OPEN),
                change("reopen", T2, OPEN),
            ]),
            Some(OPEN)
        );
    }

    /// A Post's own row for the change, as saving one for the Post writes it.
    fn post_row(post: &str, stopped: bool) -> ScheduledEvent {
        let mut own = row(T1, None);
        own.id = format!("own-{post}");
        own.event_payload = Some(json!({ "election_id": post }));
        own.task_id = Some(generate_manage_date_task_name(
            "tenant",
            EVENT,
            Some(post),
            &EventProcessors::START_TEST_VOTING,
        ));
        own.stopped_at = stopped.then(Utc::now);
        own
    }

    #[test]
    fn only_a_post_row_still_to_run_overrides_the_event_wide_change() {
        let processor = EventProcessors::START_TEST_VOTING;
        let rows = [
            post_row("ran", true),
            post_row("live", false),
            row(T1, None),
        ];
        let overrides = live_overrides(&rows, "tenant", EVENT, &processor);
        assert_eq!(overrides, HashSet::from(["live".to_string()]));
        // An archived row overrides nothing either.
        let mut archived = post_row("archived", false);
        archived.archived_at = Some(Utc::now());
        let overrides = live_overrides(&[archived], "tenant", EVENT, &processor);
        assert!(overrides.is_empty());
    }
}
