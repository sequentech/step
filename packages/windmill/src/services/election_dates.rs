// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Saving a scheduled date (VOTE-LIFECYCLE §5). A date is entered as a wall
//! time in a zone; the server resolves it with the tz database, stores the
//! wall time, the zone and the instant, and answers with the warnings the
//! row deserves (DST, the 30-day voting window, the final testing lead time).
//! Warnings never block a save.

use crate::postgres::election::*;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::scheduled_event::*;
use crate::services::election_event_status::get_election_event_status;
use crate::services::signing::log::Actor;
use crate::services::time_zones::{local_in, parse_local, parse_zone, resolve_local, Resolved};
use crate::services::{election_event_dates, enrollment_windows, scheduled_outcome};
use anyhow::{anyhow, Result};
use chrono::{DateTime, Duration, NaiveDateTime, SecondsFormat, Timelike, Utc};
use chrono_tz::Tz;
use deadpool_postgres::Transaction;
use sequent_core::ballot::VotingStatusChannel;
use sequent_core::ballot::{
    ElectionEventPresentation, ElectionEventStatus, ElectionPresentation, PeriodDates,
    StringifiedPeriodDates,
};
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::time_zones::{effective_time_zone, DEFAULT_TIME_ZONE};
use sequent_core::types::hasura::core::Election;
use sequent_core::types::scheduled_event::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::str::FromStr;
use tracing::{instrument, warn};

/// How many local calendar days each Post's voting window covers (V.18, 5.1.1).
pub const VOTING_WINDOW_DAYS: i64 = 30;
/// How long before a Post's voting opens its final testing starts, at least (2.8.2).
pub const FINAL_TESTING_LEAD_DAYS: i64 = 7;

pub const WARNING_DST_GAP: &str = "dst-gap";
pub const WARNING_DST_OVERLAP: &str = "dst-overlap";
pub const WARNING_VOTING_WINDOW_DAYS: &str = "voting-window-days";
pub const WARNING_FINAL_TESTING_LEAD_TIME: &str = "final-testing-lead-time";
pub const WARNING_CLOSE_BEFORE_OPEN: &str = "close-before-open";
pub const WARNING_SHORT_LAST_DAY: &str = "short-last-day";
pub const WARNING_SIGNED_TRANSITION_TOO_SOON: &str = "signed-transition-too-soon";
/// A last local voting day shorter than this many hours is noted. How the
/// 30-day rule applies to Posts far west of the primary zone is the
/// election authority's decision (ticket D4); the check only warns.
pub const SHORT_LAST_DAY_HOURS: i64 = 12;
/// A scheduled opening or closing of voting that needs signatures must be at
/// least this far ahead when saved, so the signers can cover it before the
/// scheduler fires it. Anything sooner is refused at fire time anyway.
pub const SIGNED_TRANSITION_MIN_LEAD_MINUTES: i64 = 10;

/// The date as the form sends it: a wall time and its zone, or (older
/// clients) an instant with an offset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduleInput {
    pub local_date_time: Option<String>,
    pub time_zone: Option<String>,
    pub scheduled_date: Option<String>,
}

/// A note on a saved row; it never blocks the save. `message_key` is an
/// i18n key and `params` its placeholders.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScheduleWarning {
    pub code: String,
    pub election_id: Option<String>,
    pub message_key: String,
    pub params: Map<String, Value>,
}

/// What a save answers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SavedSchedule {
    /// The stored instant (RFC 3339, UTC), `None` when the date was removed.
    pub scheduled_date: Option<String>,
    pub warnings: Vec<ScheduleWarning>,
}

/// A date the server refuses (the request is wrong, not the server).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidSchedule(pub String);

impl std::fmt::Display for InvalidSchedule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidSchedule {}

fn invalid(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(InvalidSchedule(message.into()))
}

/// An instant as the scheduler and the database CHECK read it.
pub fn instant_text(instant: DateTime<Utc>) -> String {
    instant.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// A wall time as the forms show it: `YYYY-MM-DDTHH:MM` (seconds only when set).
pub fn wall_text(local: NaiveDateTime) -> String {
    if local.second() == 0 {
        local.format("%Y-%m-%dT%H:%M").to_string()
    } else {
        local.format("%Y-%m-%dT%H:%M:%S").to_string()
    }
}

/// An instant with an offset; a date without one is refused, since the
/// scheduler can't tell when it would run.
pub fn parse_instant(date: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(date.trim())
        .map(|date| date.with_timezone(&Utc))
        .map_err(|_| {
            invalid(format!(
                "Invalid scheduled date {date:?}: it needs a date, a time and an offset (RFC 3339)"
            ))
        })
}

fn non_empty(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn params(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(key, value)| (key.to_string(), value.clone()))
        .collect()
}

/// The cron config to store for `input`, and its DST warnings. `None` means
/// the date was cleared. `default_zone` is the row's zone (§3), used when
/// the input names none.
pub fn resolve_schedule(
    input: &ScheduleInput,
    default_zone: &str,
    election_id: Option<&str>,
) -> Result<Option<(CronConfig, Vec<ScheduleWarning>)>> {
    let zone_name = non_empty(&input.time_zone).unwrap_or(default_zone);
    let zone: Tz =
        parse_zone(zone_name).map_err(|_| invalid(format!("Unknown timezone: {zone_name}")))?;
    let mut warnings = vec![];
    let (instant, local) = if let Some(local_text) = non_empty(&input.local_date_time) {
        let local = parse_local(local_text).map_err(|err| invalid(err.to_string()))?;
        let resolved = resolve_local(local, zone);
        match resolved {
            Resolved::Exact(_) => {}
            Resolved::Gap { shifted } => warnings.push(ScheduleWarning {
                code: WARNING_DST_GAP.into(),
                election_id: election_id.map(str::to_owned),
                message_key: "timezones.gap".into(),
                params: params(&[
                    ("local", json!(wall_text(local))),
                    ("shifted_local", json!(wall_text(local_in(zone, shifted)))),
                    ("time_zone", json!(zone.name())),
                    ("instant", json!(instant_text(shifted))),
                ]),
            }),
            Resolved::Overlap { first, second } => warnings.push(ScheduleWarning {
                code: WARNING_DST_OVERLAP.into(),
                election_id: election_id.map(str::to_owned),
                message_key: "timezones.overlap".into(),
                params: params(&[
                    ("local", json!(wall_text(local))),
                    ("time_zone", json!(zone.name())),
                    ("instant", json!(instant_text(first))),
                    ("second_instant", json!(instant_text(second))),
                ]),
            }),
        }
        // A wall time in a gap is saved as the shifted time the preview
        // shows, so it round-trips (design §1).
        let saved_local = match resolved {
            Resolved::Gap { shifted } => local_in(zone, shifted),
            _ => local,
        };
        (resolved.instant(), saved_local)
    } else if let Some(date) = non_empty(&input.scheduled_date) {
        // Older clients send the instant only; keep its wall time in the
        // row's zone so a tz database update can recompute it.
        let instant = parse_instant(date)?;
        (instant, local_in(zone, instant))
    } else {
        return Ok(None);
    };
    Ok(Some((
        CronConfig {
            cron: None,
            scheduled_date: Some(instant_text(instant)),
            local: Some(wall_text(local)),
            timezone: Some(zone.name().to_owned()),
        },
        warnings,
    )))
}

/// A Post and the zone its schedule is in.
#[derive(Debug, Clone, PartialEq)]
pub struct PostZone {
    pub election_id: String,
    pub zone: Tz,
}

fn zone_or_utc(name: &str) -> Tz {
    parse_zone(name).unwrap_or_else(|_| {
        warn!("Unknown timezone {name:?}; using {DEFAULT_TIME_ZONE}");
        Tz::UTC
    })
}

/// The zone of each election, by the §3 rule.
pub fn post_zones(
    event: Option<&ElectionEventPresentation>,
    elections: &[Election],
) -> Vec<PostZone> {
    elections
        .iter()
        .map(|election| PostZone {
            election_id: election.id.clone(),
            zone: zone_or_utc(&effective_time_zone(
                event,
                election.get_presentation().as_ref(),
            )),
        })
        .collect()
}

fn scheduled_instant(
    events: &[ScheduledEvent],
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    processor: &EventProcessors,
) -> Option<DateTime<Utc>> {
    stored_instant(
        events,
        tenant_id,
        election_event_id,
        Some(election_id),
        processor,
    )
}

fn stored_instant(
    events: &[ScheduledEvent],
    tenant_id: &str,
    election_event_id: &str,
    election_id: Option<&str>,
    processor: &EventProcessors,
) -> Option<DateTime<Utc>> {
    let task_id =
        generate_manage_date_task_name(tenant_id, election_event_id, election_id, processor);
    events
        .iter()
        .find(|event| {
            event.archived_at.is_none() && event.task_id.as_deref() == Some(task_id.as_str())
        })
        .and_then(|event| event.cron_config.as_ref())
        .and_then(|cron| cron.scheduled_date.as_deref())
        .and_then(|date| DateTime::parse_from_rfc3339(date).ok())
        .map(|date| date.with_timezone(&Utc))
}

/// The local calendar dates a voting window `[start, end)` touches.
pub fn voting_window_days(zone: Tz, start: DateTime<Utc>, end: DateTime<Utc>) -> i64 {
    let first = local_in(zone, start).date();
    let last = local_in(zone, end - Duration::seconds(1)).date();
    (last - first).num_days() + 1
}

/// The whole hours of voting on the last local voting day of `[start, end)`.
pub fn last_day_hours(zone: Tz, start: DateTime<Utc>, end: DateTime<Utc>) -> i64 {
    let last_day = local_in(zone, end - Duration::seconds(1)).date();
    let day_start = local_in(zone, start).max(last_day.and_hms_opt(0, 0, 0).unwrap_or_default());
    (local_in(zone, end) - day_start).num_hours()
}

/// The 30-day rule and the final testing lead time for `posts`, from the
/// event's active schedule (`events`). The voting window of a Post is its
/// opening and its own close, or the event-wide close.
pub fn rule_warnings(
    tenant_id: &str,
    election_event_id: &str,
    events: &[ScheduledEvent],
    posts: &[PostZone],
) -> Vec<ScheduleWarning> {
    let parse = |date: Option<String>| {
        date.and_then(|date| DateTime::parse_from_rfc3339(&date).ok())
            .map(|date| date.with_timezone(&Utc))
    };
    let active: Vec<ScheduledEvent> = events
        .iter()
        .filter(|event| event.archived_at.is_none())
        .cloned()
        .collect();
    let mut warnings = vec![];
    for post in posts {
        let zone = post.zone;
        let dates = generate_voting_period_dates(
            active.clone(),
            tenant_id,
            election_event_id,
            Some(&post.election_id),
        )
        .unwrap_or_default();
        let start = parse(dates.start_date);
        let end = parse(dates.end_date);
        if let (Some(start), Some(end)) = (start, end) {
            if end <= start {
                warnings.push(ScheduleWarning {
                    code: WARNING_CLOSE_BEFORE_OPEN.into(),
                    election_id: Some(post.election_id.clone()),
                    message_key: "eventsScreen.warning.closeBeforeOpen".into(),
                    params: params(&[
                        ("start_local", json!(wall_text(local_in(zone, start)))),
                        ("end_local", json!(wall_text(local_in(zone, end)))),
                        ("time_zone", json!(zone.name())),
                    ]),
                });
            } else {
                let days = voting_window_days(zone, start, end);
                if days != VOTING_WINDOW_DAYS {
                    warnings.push(ScheduleWarning {
                        code: WARNING_VOTING_WINDOW_DAYS.into(),
                        election_id: Some(post.election_id.clone()),
                        message_key: "eventsScreen.warning.votingWindowDays".into(),
                        params: params(&[
                            ("days", json!(days)),
                            ("expected", json!(VOTING_WINDOW_DAYS)),
                            ("start_local", json!(wall_text(local_in(zone, start)))),
                            ("end_local", json!(wall_text(local_in(zone, end)))),
                            ("time_zone", json!(zone.name())),
                        ]),
                    });
                }
                let hours = last_day_hours(zone, start, end);
                if hours < SHORT_LAST_DAY_HOURS {
                    warnings.push(ScheduleWarning {
                        code: WARNING_SHORT_LAST_DAY.into(),
                        election_id: Some(post.election_id.clone()),
                        message_key: "eventsScreen.warning.shortLastDay".into(),
                        params: params(&[
                            ("hours", json!(hours)),
                            ("minimum_hours", json!(SHORT_LAST_DAY_HOURS)),
                            ("end_local", json!(wall_text(local_in(zone, end)))),
                            ("time_zone", json!(zone.name())),
                        ]),
                    });
                }
            }
        }
        let final_testing = scheduled_instant(
            &active,
            tenant_id,
            election_event_id,
            &post.election_id,
            &EventProcessors::START_FINAL_TESTING,
        );
        if let (Some(final_testing), Some(start)) = (final_testing, start) {
            // Both wall times in the Post's zone, as the rule reads them.
            let lead = local_in(zone, start) - local_in(zone, final_testing);
            if lead < Duration::days(FINAL_TESTING_LEAD_DAYS) {
                warnings.push(ScheduleWarning {
                    code: WARNING_FINAL_TESTING_LEAD_TIME.into(),
                    election_id: Some(post.election_id.clone()),
                    message_key: "eventsScreen.warning.finalTestingLeadTime".into(),
                    params: params(&[
                        ("minimum_days", json!(FINAL_TESTING_LEAD_DAYS)),
                        ("lead_hours", json!(lead.num_hours())),
                        (
                            "final_testing_local",
                            json!(wall_text(local_in(zone, final_testing))),
                        ),
                        (
                            "voting_start_local",
                            json!(wall_text(local_in(zone, start))),
                        ),
                        ("time_zone", json!(zone.name())),
                    ]),
                });
            }
        }
    }
    warnings
}

fn checks_voting_rules(processor: &EventProcessors) -> bool {
    matches!(
        processor,
        EventProcessors::START_VOTING_PERIOD
            | EventProcessors::END_VOTING_PERIOD
            | EventProcessors::START_FINAL_TESTING
    )
}

/// Lockdown freezes the event's setup only: an admin can still open, stop,
/// close or extend voting while it is locked down.
pub(crate) fn is_voting_window_processor(processor: &EventProcessors) -> bool {
    matches!(
        processor,
        EventProcessors::START_VOTING_PERIOD
            | EventProcessors::END_VOTING_PERIOD
            | EventProcessors::ALLOW_VOTING_PERIOD_END
    )
}

/// The note for an opening or closing of voting saved at `at` that is in
/// the past or less than [`SIGNED_TRANSITION_MIN_LEAD_MINUTES`] away, when
/// it changed (`previous` is the stored instant; re-saving it unchanged is
/// fine). Only used when the transition needs signatures: the scheduler may
/// fire it before anyone can sign. The save still goes through (meta#15875);
/// the admin gets a warning to use the signed action if it doesn't run.
pub fn too_soon_to_sign_warning(
    processor: &EventProcessors,
    at: DateTime<Utc>,
    previous: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<String> {
    let action = match processor {
        EventProcessors::START_VOTING_PERIOD => "Open voting",
        EventProcessors::END_VOTING_PERIOD => "Close voting",
        _ => return None,
    };
    if previous == Some(at) || at >= now + Duration::minutes(SIGNED_TRANSITION_MIN_LEAD_MINUTES) {
        return None;
    }
    let when = if at <= now {
        "is in the past".to_string()
    } else {
        format!("is less than {SIGNED_TRANSITION_MIN_LEAD_MINUTES} minutes away")
    };
    Some(format!(
        "This time ({}) {when}: it needs signatures, and the scheduler may run it before \
         they can cover it. If it doesn't run, use the signed {action} action.",
        instant_text(at)
    ))
}

/// How far in the past a lockdown date may be and still count as "now":
/// the portal's "Lock down now" / "End lockdown now" send the browser's now.
const LOCKDOWN_NOW_GRACE_SECS: i64 = 120;

fn schedule_presentation(value: Option<Value>) -> Result<Option<ElectionEventPresentation>> {
    value.map(deserialize_value).transpose().map_err(|err| {
        warn!("Unreadable election event presentation: {err}");
        invalid("Cannot verify lockdown because the election event presentation is unreadable.")
    })
}

/// Bulk schedule mutations have no exception during lockdown.
pub(crate) async fn require_unlocked_schedule(
    tx: &Transaction<'_>,
    tenant_id: &str,
    event_id: &str,
) -> Result<()> {
    let event = get_election_event_by_id(tx, tenant_id, event_id).await?;
    if schedule_presentation(event.presentation)?.and_then(|p| p.locked_down)
        == Some(sequent_core::ballot::LockedDown::LOCKED_DOWN)
    {
        return Err(invalid(
            "The election event is locked down. Its schedule is read-only.",
        ));
    }
    Ok(())
}

/// Saves (or, with an empty date, archives) the scheduled date of
/// `event_processor` for the election (or the whole event), and answers with
/// the stored instant and the warnings. Refusals are [`InvalidSchedule`].
#[instrument(skip(hasura_transaction), err)]
pub async fn save_schedule(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: Option<&str>,
    event_processor: &EventProcessors,
    input: &ScheduleInput,
    voting_channels: Option<Vec<VotingStatusChannel>>,
    actor: &Actor,
) -> Result<SavedSchedule> {
    if is_lockdown_processor(event_processor) && election_id.is_some() {
        return Err(invalid(
            "A lockdown schedule must apply to the whole election event.",
        ));
    }
    crate::postgres::scheduled_event::lock_scheduling_event(
        hasura_transaction,
        tenant_id,
        election_event_id,
    )
    .await?;
    let event = get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let event_presentation = schedule_presentation(event.presentation)?;
    let locked = event_presentation
        .as_ref()
        .and_then(|p| p.locked_down.as_ref())
        == Some(&sequent_core::ballot::LockedDown::LOCKED_DOWN);
    if locked
        && (event.is_archived
            || !(event_processor == &EventProcessors::END_LOCKDOWN_PERIOD
                || is_voting_window_processor(event_processor)))
    {
        return Err(invalid(
            "The election event is locked down. Its schedule is read-only.",
        ));
    }
    let elections = get_elections(hasura_transaction, tenant_id, election_event_id).await?;
    let election = match election_id {
        Some(id) => Some(
            elections
                .iter()
                .find(|election| election.id == id)
                .ok_or_else(|| invalid(format!("Election {id} not found")))?,
        ),
        None => None,
    };
    let election_presentation: Option<ElectionPresentation> =
        election.and_then(|election| election.get_presentation());
    let default_zone =
        effective_time_zone(event_presentation.as_ref(), election_presentation.as_ref());

    let (cron_config, mut warnings) = match resolve_schedule(input, &default_zone, election_id)? {
        Some((cron_config, warnings)) => (Some(cron_config), warnings),
        None => (None, vec![]),
    };
    let scheduled_date = cron_config
        .as_ref()
        .and_then(|cron| cron.scheduled_date.clone());

    // A signed transition saved in the past or too soon gets a warning below,
    // once the signing rules are known (VOTE-LIFECYCLE; the import paths
    // don't go through here).
    let too_soon = match (
        scheduled_outcome::transition_action(&event_processor.to_string()),
        scheduled_date.as_deref(),
    ) {
        (Some(_), Some(date)) => {
            let at = parse_instant(date)?;
            let events = find_scheduled_event_by_election_event_id(
                hasura_transaction,
                tenant_id,
                election_event_id,
            )
            .await?;
            let previous = stored_instant(
                &events,
                tenant_id,
                election_event_id,
                election_id,
                event_processor,
            );
            too_soon_to_sign_warning(event_processor, at, previous, Utc::now())
        }
        _ => None,
    };

    match election_id {
        None if is_lockdown_processor(event_processor) => {
            if let Some(cron) = cron_config {
                let rows = find_scheduled_event_by_election_event_id_and_event_processor(
                    hasura_transaction,
                    tenant_id,
                    election_event_id,
                    &event_processor.to_string(),
                )
                .await?;
                let mut pending = rows.iter().filter(|row| row.stopped_at.is_none());
                let current = pending.next();
                if pending.next().is_some()
                    || current.is_some_and(|row| pending_lockdown_time(row).is_none())
                {
                    return Err(invalid(
                        "Cannot change an ambiguous or invalid lockdown schedule.",
                    ));
                }
                if let Some(at) = scheduled_date.as_deref().map(parse_instant).transpose()? {
                    let counterpart = match event_processor {
                        EventProcessors::START_LOCKDOWN_PERIOD => {
                            EventProcessors::END_LOCKDOWN_PERIOD
                        }
                        _ => EventProcessors::START_LOCKDOWN_PERIOD,
                    };
                    let others = find_scheduled_event_by_election_event_id_and_event_processor(
                        hasura_transaction,
                        tenant_id,
                        election_event_id,
                        &counterpart.to_string(),
                    )
                    .await?;
                    let other_times: Vec<_> =
                        others.iter().filter_map(pending_lockdown_time).collect();
                    if let Some(refusal) = lockdown_order_refusal(event_processor, at, &other_times)
                    {
                        return Err(invalid(refusal));
                    }
                }
                if (locked || (current.is_none() && !rows.is_empty()))
                    && !scheduled_date
                        .as_deref()
                        .map(parse_instant)
                        .transpose()?
                        .is_some_and(|at| {
                            at > Utc::now() - chrono::Duration::seconds(LOCKDOWN_NOW_GRACE_SECS)
                        })
                {
                    return Err(invalid("Choose a future date for the lockdown schedule."));
                }
                if let Some(row) = current.filter(|_| !locked) {
                    update_scheduled_event(hasura_transaction, tenant_id, &row.id, cron, None)
                        .await?;
                } else {
                    if let Some(row) = current {
                        archive_scheduled_event(hasura_transaction, tenant_id, &row.id).await?;
                    }
                    let task = generate_manage_date_task_name(
                        tenant_id,
                        election_event_id,
                        None,
                        event_processor,
                    );
                    insert_scheduled_event(
                        hasura_transaction,
                        tenant_id,
                        election_event_id,
                        event_processor.clone(),
                        &task,
                        cron,
                        json!({"election_id": null}),
                    )
                    .await?;
                }
            } else {
                // Cancellation cannot change lockdown state. Disarm all matching pending
                // occurrences, even legacy rows we cannot safely run or deserialize.
                let archived = archive_pending_lockdown_schedules(
                    hasura_transaction,
                    tenant_id,
                    election_event_id,
                    event_processor,
                )
                .await?;
                if archived == 0 {
                    return Err(invalid("There is no pending lockdown schedule to cancel."));
                }
            }
        }
        Some(id) => {
            manage_dates(
                hasura_transaction,
                tenant_id,
                election_event_id,
                id,
                cron_config,
                &event_processor.to_string(),
                voting_channels,
            )
            .await?
        }
        None => {
            election_event_dates::manage_dates(
                hasura_transaction,
                tenant_id,
                election_event_id,
                cron_config,
                &event_processor.to_string(),
                voting_channels,
            )
            .await?
        }
    }

    if checks_voting_rules(event_processor) {
        let events = find_scheduled_event_by_election_event_id(
            hasura_transaction,
            tenant_id,
            election_event_id,
        )
        .await?;
        let posts: Vec<PostZone> = post_zones(event_presentation.as_ref(), &elections)
            .into_iter()
            .filter(|post| election_id.map_or(true, |id| post.election_id == id))
            .collect();
        warnings.extend(rule_warnings(tenant_id, election_event_id, &events, &posts));
    }

    if !locked {
        scheduled_outcome::recompute_predictions(
            hasura_transaction,
            tenant_id,
            election_event_id,
            actor,
        )
        .await?;
    }

    // Saved anyway (meta#15875): the admin is told to use the signed action
    // if the scheduler can't run it.
    if let (Some(note), Some(action)) = (
        too_soon,
        scheduled_outcome::transition_action(&event_processor.to_string()),
    ) {
        if let (Ok(tenant), Ok(event)) = (
            uuid::Uuid::parse_str(tenant_id),
            uuid::Uuid::parse_str(election_event_id),
        ) {
            let post = election_id.and_then(|id| uuid::Uuid::parse_str(id).ok());
            let state =
                scheduled_outcome::EventState::read(hasura_transaction, tenant, event).await?;
            if state.needs_signatures(action, post) {
                warn!("Signed voting transition saved in the past or too soon: {note}");
                warnings.push(ScheduleWarning {
                    code: WARNING_SIGNED_TRANSITION_TOO_SOON.into(),
                    election_id: election_id.map(str::to_owned),
                    message_key: "lifecycle.input.pastVotingTime".into(),
                    params: params(&[
                        ("minutes", json!(SIGNED_TRANSITION_MIN_LEAD_MINUTES)),
                        (
                            "action_key",
                            json!(match event_processor {
                                EventProcessors::END_VOTING_PERIOD => {
                                    "signing.actions.close-voting.label"
                                }
                                _ => "signing.actions.open-voting.label",
                            }),
                        ),
                    ]),
                });
            }
        }
    }

    Ok(SavedSchedule {
        scheduled_date,
        warnings,
    })
}

#[instrument(skip(hasura_transaction), err)]
pub async fn manage_dates(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    cron_config: Option<CronConfig>,
    event_processor: &str,
    voting_channels: Option<Vec<VotingStatusChannel>>,
) -> Result<()> {
    let found_election = get_election_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        election_id,
    )
    .await
    .map_err(|e| anyhow!("election not found: {e:?}"))?;

    let Some(_election) = found_election else {
        return Err(anyhow!("Election not found"));
    };

    let event_processor_val: EventProcessors = EventProcessors::from_str(&event_processor)
        .map_err(|err| {
            anyhow!("Error mapping {event_processor:?} into an EventProcessor: {err:?}")
        })?;

    let task_id = generate_manage_date_task_name(
        tenant_id,
        election_event_id,
        Some(election_id),
        &event_processor_val,
    );

    let old_scheduled_event_opt =
        find_scheduled_event_by_task_id(hasura_transaction, tenant_id, election_event_id, &task_id)
            .await
            .map_err(|e| anyhow!("scheduled event by task id not found: {e:?}"))?;

    // if there's an schedule date, we have to either insert or create this
    if let Some(cron_config) = cron_config {
        match old_scheduled_event_opt {
            Some(old_scheduled_event) if old_scheduled_event.archived_at.is_none() => {
                update_scheduled_event(
                    hasura_transaction,
                    tenant_id,
                    &old_scheduled_event.id,
                    cron_config,
                    voting_channels.as_ref(),
                )
                .await
                .map_err(|e| anyhow!("error updating scheduled event: {e:?}"))?;
            }
            _ => {
                let payload = ManageElectionDatePayload {
                    election_id: Some(election_id.to_string()),
                    voting_channels,
                };

                insert_scheduled_event(
                    hasura_transaction,
                    tenant_id,
                    election_event_id,
                    event_processor_val,
                    &task_id,
                    cron_config,
                    serde_json::to_value(payload)
                        .map_err(|e| anyhow!("error deserializing payload: {e:?}"))?,
                )
                .await
                .map_err(|e| anyhow!("error inserting scheduled event: {e:?}"))?;
            }
        };
    } else {
        // Archive previous task if the date is set to null and we found some
        // task
        if let Some(old_scheduled_event) = old_scheduled_event_opt {
            archive_scheduled_event(hasura_transaction, tenant_id, &old_scheduled_event.id)
                .await
                .map_err(|e| anyhow!("error archiving scheduled event: {e:?}"))?;
        }
    }

    Ok(())
}

#[instrument(err, skip_all)]
pub fn get_election_dates(
    election: &Election,
    scheduled_events: Vec<ScheduledEvent>,
) -> Result<StringifiedPeriodDates> {
    let status: ElectionEventStatus =
        get_election_event_status(election.status.clone()).unwrap_or_default();
    let period_dates: PeriodDates = status.voting_period_dates;
    let mut dates = period_dates.to_string_fields();

    if let Ok(scheduled_event_dates) = prepare_scheduled_dates(scheduled_events, Some(&election.id))
    {
        dates.scheduled_event_dates = Some(scheduled_event_dates);
    }

    Ok(dates)
}

/// Apply authenticated current deadline metadata to report/notification data.
/// Never call this while constructing an artifact whose bytes were signed.
/// A known null removes a live deadline that the lifecycle policy refuses.
pub fn apply_display_voting_close(
    dates: &mut StringifiedPeriodDates,
    close: Option<&DisplayVotingClose>,
) {
    if let Some(close) = close {
        let entry = dates
            .scheduled_event_dates
            .get_or_insert_with(Default::default)
            .entry(EventProcessors::END_VOTING_PERIOD.to_string())
            .or_default();
        entry.scheduled_at = close.scheduled_at.clone();
        entry.timezone = close.timezone.clone();
    }
}

/// The refusal when a lockdown start at `at` is not before every pending end,
/// or an end at `at` is not after every pending start (`others`).
pub(crate) fn lockdown_order_refusal(
    event_processor: &EventProcessors,
    at: DateTime<Utc>,
    others: &[DateTime<Utc>],
) -> Option<&'static str> {
    let out_of_order = match event_processor {
        EventProcessors::START_LOCKDOWN_PERIOD => others.iter().any(|end| *end <= at),
        EventProcessors::END_LOCKDOWN_PERIOD => others.iter().any(|start| at <= *start),
        _ => false,
    };
    out_of_order.then_some("The lockdown must end after it starts.")
}

#[cfg(test)]
#[path = "election_dates_tests.rs"]
mod election_dates_tests;
