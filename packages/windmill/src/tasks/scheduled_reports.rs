// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::{
    claim_report_run, deactivate_report_schedule, get_all_active_reports,
    restore_report_last_document_time, update_report_last_document_time, Report, ReportType,
};
use crate::postgres::signing_report_release::report_awaits_signatures;
use crate::services::celery_app::get_celery_app;
use crate::services::database::get_hasura_pool;
use crate::services::reports::template_renderer::GenerateReportMode;
use crate::services::reports::template_time::{event_presentation, zone_or_utc};
use crate::services::signing::actions::reports::held_by_the_tally;
use crate::services::tasks_execution;
use crate::tasks::generate_report::generate_report;
use crate::types::error::Result;
use crate::types::tasks::ETasksExecution;
use anyhow::{anyhow, Context};
use celery::{error::TaskError, task::Signature, Celery};
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use chrono_tz::Tz;
use croner::Cron;
use deadpool_postgres::{Client as DbClient, Pool, Transaction};
use sequent_core::services::keycloak::{get_tenant_realm, KeycloakAdminClient};
use sequent_core::time_zones::primary_time_zone;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use std::collections::HashMap;
use std::future::Future;
use std::str::FromStr;
use strum_macros::Display;
use tracing::{error, event, info, instrument, warn, Level};
use uuid::Uuid;

/// The Keycloak state of the user a scheduled report runs as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledReportExecutor {
    pub enabled: bool,
    pub realm_roles: Vec<String>,
}

/// Whether a scheduled report may run, or why it may not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display)]
pub enum ScheduledReportAuthorization {
    #[strum(to_string = "authorized")]
    Authorized,
    #[strum(to_string = "the schedule's user does not exist in the tenant")]
    ExecutorNotFound,
    #[strum(to_string = "the schedule's user is disabled")]
    ExecutorDisabled,
    #[strum(to_string = "the schedule's user is not allowed to read reports")]
    MissingPermission,
    #[strum(to_string = "this report names voters and is never generated on a schedule")]
    NotSchedulable,
}

/// A scheduled report needs the same permission as generating it from the
/// Reports tab, held by its user at the time of each run. The list of voters
/// who voted is never scheduled: it names voters, and the Reports tab
/// generates it only for a user who may read them.
pub fn authorize_scheduled_report(
    report_type: &str,
    executor: Option<&ScheduledReportExecutor>,
) -> ScheduledReportAuthorization {
    if ReportType::from_str(report_type).is_ok_and(|kind| kind == ReportType::OV_WHO_VOTED) {
        return ScheduledReportAuthorization::NotSchedulable;
    }
    let Some(executor) = executor else {
        return ScheduledReportAuthorization::ExecutorNotFound;
    };
    if !executor.enabled {
        return ScheduledReportAuthorization::ExecutorDisabled;
    }
    let report_read = Permissions::REPORT_READ.to_string();
    if !executor.realm_roles.iter().any(|role| *role == report_read) {
        return ScheduledReportAuthorization::MissingPermission;
    }
    ScheduledReportAuthorization::Authorized
}

/// Looks up the schedule's user in the tenant realm. Returns `None` when the
/// username is empty or no user has it.
#[instrument(err)]
async fn get_scheduled_report_executor(
    tenant_id: &str,
    username: &str,
) -> anyhow::Result<Option<ScheduledReportExecutor>> {
    if username.is_empty() {
        return Ok(None);
    }
    let realm = get_tenant_realm(tenant_id);
    let keycloak = KeycloakAdminClient::new().await?;
    let users = keycloak
        .client
        .realm_users_get(
            &realm,
            Some(true),
            None,
            None,
            None,
            Some(true),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(username.to_string()),
        )
        .await
        .map_err(|err| anyhow!("Error looking up user: {err:?}"))?;
    let Some(user) = users.into_iter().find(|user| {
        user.username
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case(username))
    }) else {
        return Ok(None);
    };
    let user_id = user.id.ok_or_else(|| anyhow!("Keycloak user has no id"))?;
    let realm_roles = keycloak
        .client
        .realm_users_with_user_id_role_mappings_realm_composite_get(&realm, &user_id, Some(true))
        .await
        .map_err(|err| anyhow!("Error reading user roles: {err:?}"))?
        .into_iter()
        .filter_map(|role| role.name)
        .collect();
    Ok(Some(ScheduledReportExecutor {
        enabled: user.enabled.unwrap_or(false),
        realm_roles,
    }))
}

/// Turns off a schedule that failed its check and records a failed task. The
/// deactivation is committed first, so the task never reports a deactivation
/// that was rolled back.
#[instrument(skip(report), err)]
async fn deactivate_unauthorized_schedule(
    report: &Report,
    executer_username: &str,
    authorization: ScheduledReportAuthorization,
) -> anyhow::Result<()> {
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| anyhow!("Error getting hasura client: {err}"))?;
    let hasura_transaction = hasura_db_client.transaction().await?;
    let deactivated = deactivate_report_schedule(
        &hasura_transaction,
        &report.tenant_id,
        &report.id,
        executer_username,
    )
    .await?;
    hasura_transaction.commit().await?;
    if !deactivated {
        info!(
            "Scheduled report id={id} was changed since it was checked, leaving it as it is",
            id = report.id
        );
        return Ok(());
    }

    let task_execution = tasks_execution::post(
        &report.tenant_id,
        Some(report.election_event_id.as_str()),
        ETasksExecution::GENERATE_REPORT,
        executer_username,
    )
    .await?;
    tasks_execution::update_fail(
        &task_execution,
        &format!("Scheduled report deactivated: {authorization}"),
    )
    .await
}

/// Parse the next scheduled time for the report using the cron expression,
/// read in `zone` (the event's primary zone: "every day at 08:00" is 08:00
/// there, whatever the server's clock zone).
#[instrument(skip_all)]
pub fn get_next_scheduled_time(report: &Report, zone: Tz) -> Option<DateTime<Utc>> {
    let Some(cron_config) = report.cron_config.clone() else {
        return None;
    };
    info!("Cron config: {:?}", cron_config);
    let cron_expression = cron_config.cron_expression.clone();

    let schedule = match Cron::new(&cron_expression).parse() {
        Ok(schedule) => schedule,
        Err(err) => {
            error!(
                "Failed to parse cron expression for report id={id} and cron_expression={cron}: {err}",
                id=report.id, cron=cron_expression, err=err
            );
            return None; // Return early if there's a parsing error
        }
    };

    // TODO: This should NOT be a naive date
    let last_document_produced_date = match &cron_config.last_document_produced {
        Some(date_str) => parse_last_document_produced(date_str),
        None => Some(report.created_at),
    };

    info!(
        "last_document_produced_date: {:?}",
        last_document_produced_date
    );
    let last_run = match last_document_produced_date {
        Some(last_run) => last_run,
        None => {
            error!("No last run date found for report id {}", report.id);
            return None;
        }
    };
    // Get the next scheduled time after the last run
    let next_run = match schedule.find_next_occurrence(&last_run.with_timezone(&zone), false) {
        Ok(next_run) => next_run,
        Err(err) => {
            error!("Error finding next occurence: {err:?}");
            return None;
        }
    };

    info!("Next run: {:?}", next_run);
    return Some(next_run.with_timezone(&Utc));
}

/// The primary zone of each event that has an active report.
async fn report_zones(
    hasura_transaction: &Transaction<'_>,
    reports: &[Report],
) -> HashMap<(String, String), Tz> {
    let mut zones = HashMap::new();
    for report in reports {
        let key = (report.tenant_id.clone(), report.election_event_id.clone());
        if zones.contains_key(&key) {
            continue;
        }
        let zone = match get_election_event_by_id(hasura_transaction, &key.0, &key.1).await {
            Ok(event) => zone_or_utc(&primary_time_zone(Some(&event_presentation(
                event.presentation.as_ref(),
            )))),
            Err(err) => {
                error!(
                    "Error reading the zone of election event {}: {err:?}; scheduling its reports in UTC",
                    key.1
                );
                Tz::UTC
            }
        };
        zones.insert(key, zone);
    }
    zones
}

fn zone_of(zones: &HashMap<(String, String), Tz>, report: &Report) -> Tz {
    zones
        .get(&(report.tenant_id.clone(), report.election_event_id.clone()))
        .copied()
        .unwrap_or(Tz::UTC)
}

fn parse_last_document_produced(date_str: &str) -> Option<DateTime<Utc>> {
    let format = "%Y-%m-%dT%H:%M:%S%.f";
    match NaiveDateTime::parse_from_str(date_str, format) {
        Ok(naive_dt) => Some(naive_dt.and_utc()),
        Err(e) => {
            error!("Failed to parse last_document_produced '{date_str}': {e}");
            None
        }
    }
}

/// How long sending a report's task may take. A broker that stalls longer
/// fails the send, which puts the report's run back, instead of reaching the
/// tick's ten-second limit, which would cancel the tick in the middle of it.
const SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// The steps of scheduling a due report that write or send something.
pub trait ReportDispatch: Sync {
    /// Checks that the report may run now, and handles one that may not: a
    /// schedule whose user may no longer generate it is turned off, and a run
    /// that the tally holds or that a waiting signing request blocks is
    /// recorded as skipped. Returns whether the report may run.
    fn check(&self, report: &Report) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// Claims the report's run of `occurrence`: records the occurrence, or the
    /// current time when later, as its last document time, committed on its
    /// own, unless the report no longer has the time the tick read or another
    /// transaction holds its row. Returns the time recorded.
    fn claim_run(
        &self,
        report: &Report,
        occurrence: DateTime<Utc>,
    ) -> impl Future<Output = anyhow::Result<Option<String>>> + Send;

    /// Creates the task execution record of the report's generation.
    fn create_execution(
        &self,
        report: &Report,
        username: &str,
    ) -> impl Future<Output = anyhow::Result<TasksExecution>> + Send;

    /// Sends the report's `generate_report` task.
    fn send(
        &self,
        task: Signature<generate_report>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// Marks a task execution record failed.
    fn fail_execution(
        &self,
        task_execution: &TasksExecution,
        message: &str,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// Puts back the last document time that the run recorded as `recorded`
    /// replaced, unless another run was recorded since. Returns whether it was
    /// put back.
    fn restore_run(
        &self,
        report: &Report,
        recorded: &str,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;
}

/// Dispatches through the Hasura database and the Celery broker. Each step
/// takes a connection from the pool and returns it when done, so the tick
/// never holds one connection while it waits for another.
struct CeleryDispatch<'a> {
    celery_app: &'a Celery,
    pool: &'a Pool,
}

impl CeleryDispatch<'_> {
    async fn client(&self) -> anyhow::Result<DbClient> {
        self.pool
            .get()
            .await
            .map_err(|err| anyhow!("Error getting hasura client: {err}"))
    }
}

impl ReportDispatch for CeleryDispatch<'_> {
    async fn check(&self, report: &Report) -> anyhow::Result<bool> {
        let cron_config = report
            .cron_config
            .as_ref()
            .ok_or_else(|| anyhow!("Cron config not found"))?;

        let executor =
            match get_scheduled_report_executor(&report.tenant_id, &cron_config.executer_username)
                .await
            {
                Ok(executor) => executor,
                Err(err) => {
                    error!(
                        "Skipping scheduled report id={id}: its user could not be checked: {err:?}",
                        id = report.id
                    );
                    return Ok(false);
                }
            };
        let authorization = authorize_scheduled_report(&report.report_type, executor.as_ref());
        if authorization != ScheduledReportAuthorization::Authorized {
            warn!(
                "Deactivating scheduled report id={id}: {authorization}",
                id = report.id
            );
            if let Err(err) = deactivate_unauthorized_schedule(
                report,
                &cron_config.executer_username,
                authorization,
            )
            .await
            {
                error!(
                    "Error deactivating scheduled report id={id}: {err:?}",
                    id = report.id
                );
            }
            return Ok(false);
        }

        let tenant_id = Uuid::parse_str(&report.tenant_id).map_err(|e| anyhow!("{e}"))?;
        let election_event_id =
            Uuid::parse_str(&report.election_event_id).map_err(|e| anyhow!("{e}"))?;
        let report_id = Uuid::parse_str(&report.id).map_err(|e| anyhow!("{e}"))?;
        let mut hasura_db_client = self.client().await?;
        let hasura_transaction = hasura_db_client.transaction().await?;

        // A report the tally holds while its rule needs signatures is never
        // generated (nor mailed) on a schedule.
        let held_by_tally = match ReportType::from_str(&report.report_type) {
            Ok(report_type) => {
                held_by_the_tally(
                    &hasura_transaction,
                    tenant_id,
                    election_event_id,
                    &report_type,
                )
                .await?
            }
            Err(_) => false,
        };
        // A report whose signing request waits keeps that request: its
        // next run is skipped instead of replacing what is being signed.
        let awaits_signatures = !held_by_tally
            && report_awaits_signatures(
                &hasura_transaction,
                tenant_id,
                election_event_id,
                report_id,
            )
            .await?;

        if held_by_tally {
            info!(
                report_id = %report.id,
                "skipping a scheduled report the tally holds for its signatures"
            );
        } else if awaits_signatures {
            info!(report_id = %report.id, "skipping a report whose signing request waits");
        }
        let may_run = !held_by_tally && !awaits_signatures;
        if !may_run {
            update_report_last_document_time(&hasura_transaction, &report.tenant_id, &report.id)
                .await?;
        }
        hasura_transaction.commit().await?;
        Ok(may_run)
    }

    async fn claim_run(
        &self,
        report: &Report,
        occurrence: DateTime<Utc>,
    ) -> anyhow::Result<Option<String>> {
        claim_report_run(
            &self.client().await?,
            &report.tenant_id,
            &report.id,
            last_document_time(report),
            occurrence,
        )
        .await
    }

    async fn create_execution(
        &self,
        report: &Report,
        username: &str,
    ) -> anyhow::Result<TasksExecution> {
        tasks_execution::post(
            &report.tenant_id,
            Some(report.election_event_id.as_str()),
            ETasksExecution::GENERATE_REPORT,
            username,
        )
        .await
    }

    async fn send(&self, task: Signature<generate_report>) -> anyhow::Result<()> {
        tokio::time::timeout(SEND_TIMEOUT, self.celery_app.send_task(task))
            .await
            .map_err(|_elapsed| anyhow!("Timed out after {SEND_TIMEOUT:?}"))?
            .map(|_task| ())
            .map_err(|err| anyhow!("{err:?}"))
    }

    async fn fail_execution(
        &self,
        task_execution: &TasksExecution,
        message: &str,
    ) -> anyhow::Result<()> {
        tasks_execution::update_fail(task_execution, message).await
    }

    async fn restore_run(&self, report: &Report, recorded: &str) -> anyhow::Result<bool> {
        restore_report_last_document_time(
            &self.client().await?,
            &report.tenant_id,
            &report.id,
            recorded,
            last_document_time(report),
        )
        .await
    }
}

/// The last document time the tick read for a report.
fn last_document_time(report: &Report) -> Option<&str> {
    report
        .cron_config
        .as_ref()?
        .last_document_produced
        .as_deref()
}

/// Schedules a due report: checks it may run, claims its run, creates its task
/// execution record and sends its task. The claim is committed before the
/// task is sent, so that two ticks never send the same run. When the task
/// cannot be sent, its execution is marked failed and the run put back, so
/// that the next tick schedules the report again. Returns false for a report
/// that is skipped: one that may not run, or whose run was not claimed.
async fn schedule_report(
    report: &Report,
    datetime: DateTime<Utc>,
    dispatch: &impl ReportDispatch,
) -> Result<bool> {
    let cron_config = report
        .cron_config
        .clone()
        .ok_or_else(|| anyhow!("Cron config not found"))?;

    if !dispatch
        .check(report)
        .await
        .context("Error checking the report")?
    {
        return Ok(false);
    }

    let Some(recorded) = dispatch
        .claim_run(report, datetime)
        .await
        .context("Error claiming the report's run")?
    else {
        info!(
            "Report id={id} was claimed by another tick, is being changed or was removed, so it is skipped",
            id = report.id
        );
        return Ok(false);
    };

    let task_execution = match dispatch
        .create_execution(report, &cron_config.executer_username)
        .await
    {
        Ok(task_execution) => task_execution,
        Err(err) => {
            put_back_run(report, &recorded, dispatch).await;
            return Err(err.context("Error creating task execution record").into());
        }
    };

    let document_id = Uuid::new_v4().to_string();
    let task = generate_report::new(
        report.clone(),
        document_id,
        GenerateReportMode::REAL,
        cron_config.is_active,
        Some(task_execution.clone()),
        Some(cron_config.executer_username),
        None,
        false,
        None,
    )
    .with_eta(datetime)
    .with_expires_in(120);

    if let Err(err) = dispatch.send(task).await {
        if let Err(fail_err) = dispatch
            .fail_execution(
                &task_execution,
                "The scheduled report task could not be sent",
            )
            .await
        {
            error!(
                "Error marking task execution id={id} failed: {fail_err:?}",
                id = task_execution.id
            );
        }
        put_back_run(report, &recorded, dispatch).await;
        return Err(err.context("Error sending generate_report task").into());
    }

    event!(
        Level::INFO,
        "Scheduled report task with id: {id}",
        id = report.id
    );
    Ok(true)
}

/// Puts back the run of a report whose task was not sent. A failure is logged:
/// the run then stays recorded and the report waits for its next occurrence.
async fn put_back_run(report: &Report, recorded: &str, dispatch: &impl ReportDispatch) {
    match dispatch.restore_run(report, recorded).await {
        Ok(true) => {}
        Ok(false) => warn!(
            "Report id={id} recorded another run since, so its last document time is kept",
            id = report.id
        ),
        Err(err) => error!(
            "Error putting back the last document time of report id={id}: {err:?}",
            id = report.id
        ),
    }
}

/// Schedules each due report on its own, so that one that fails is logged and
/// the others are still scheduled. Returns how many failed.
async fn schedule_due_reports(
    due_reports: &[(&Report, DateTime<Utc>)],
    dispatch: &impl ReportDispatch,
) -> usize {
    let mut failed = 0;
    for (report, datetime) in due_reports {
        if let Err(err) = schedule_report(report, *datetime, dispatch).await {
            failed += 1;
            error!("Error scheduling report id={id}: {err:?}", id = report.id);
        }
    }
    failed
}

/// The Celery task for scheduling reports based on cron configuration.
#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(time_limit = 10, max_retries = 0, expires = 30)]
pub async fn scheduled_reports(rate_seconds: u64) -> Result<()> {
    // Get the Celery app for scheduling tasks
    let celery_app = get_celery_app().await;

    // Get the current time
    let now = Utc::now();
    let nsecs_later = now + Duration::seconds(rate_seconds as i64);

    let hasura_pool = get_hasura_pool().await;

    // Fetch all active reports from the database, with their events' zones
    let (active_reports, zones) = {
        let mut hasura_db_client: DbClient = hasura_pool
            .get()
            .await
            .map_err(|e| anyhow!("Error getting hasura client: {e}"))?;
        let hasura_transaction = hasura_db_client.transaction().await?;
        let active_reports = get_all_active_reports(&hasura_transaction)
            .await
            .map_err(|err| anyhow!("Error getting all active reports: {err:?}"))?;
        let zones = report_zones(&hasura_transaction, &active_reports).await;
        hasura_transaction
            .commit()
            .await
            .map_err(|err| anyhow!("Error committing hasura transaction: {err:?}"))?;
        (active_reports, zones)
    };
    info!("Found {len} active reports", len = active_reports.len());

    // Keep the reports that need to run now based on their cron configuration
    let to_be_run_now = active_reports
        .iter()
        .filter_map(|report| {
            let next_run = get_next_scheduled_time(report, zone_of(&zones, report))?;
            (next_run < nsecs_later).then_some((report, next_run))
        })
        .collect::<Vec<_>>();
    info!(
        "Found {num} reports to be run now",
        num = to_be_run_now.len()
    );

    let dispatch = CeleryDispatch {
        celery_app: &celery_app,
        pool: &hasura_pool,
    };
    let failed = schedule_due_reports(&to_be_run_now, &dispatch).await;
    if failed > 0 {
        warn!("{failed} scheduled reports failed this tick");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::database::hasura_test_pool;
    use chrono::{Local, TimeZone};
    use sequent_core::election_config::{EReportEncryption, ReportCronConfig};
    use sequent_core::types::hasura::extra::TasksExecutionStatus;
    use serde_json::{json, Value};
    use std::sync::Mutex;

    fn daily_at_eight(last_document_produced: &str) -> Report {
        Report {
            id: "report".to_string(),
            election_event_id: "event".to_string(),
            tenant_id: "tenant".to_string(),
            election_id: None,
            report_type: ReportType::PARTICIPATION_REPORT.to_string(),
            template_alias: None,
            encryption_policy: EReportEncryption::Unencrypted,
            cron_config: Some(ReportCronConfig {
                is_active: true,
                last_document_produced: Some(last_document_produced.to_string()),
                cron_expression: "0 8 * * *".to_string(),
                email_recipients: Vec::new(),
                executer_username: "admin".to_string(),
            }),
            created_at: Utc::now(),
            permission_label: None,
            copies: None,
            output_formats: None,
        }
    }

    #[test]
    fn a_report_without_a_cron_config_has_no_next_run() {
        let report = Report {
            cron_config: None,
            ..daily_at_eight("2028-04-07T23:00:00.000")
        };
        assert_eq!(get_next_scheduled_time(&report, Tz::UTC), None);
    }

    #[test]
    fn a_report_with_an_invalid_cron_expression_has_no_next_run() {
        let mut report = daily_at_eight("2028-04-07T23:00:00.000");
        report
            .cron_config
            .as_mut()
            .expect("a cron config")
            .cron_expression = "not a cron".to_string();
        assert_eq!(get_next_scheduled_time(&report, Tz::UTC), None);
    }

    #[test]
    fn a_report_with_an_unreadable_last_document_time_has_no_next_run() {
        let report = daily_at_eight("yesterday");
        assert_eq!(get_next_scheduled_time(&report, Tz::UTC), None);
    }

    #[test]
    fn a_report_never_produced_runs_after_its_creation() {
        let mut report = daily_at_eight("2028-04-07T23:00:00.000");
        report
            .cron_config
            .as_mut()
            .expect("a cron config")
            .last_document_produced = None;
        report.created_at = Utc.with_ymd_and_hms(2028, 4, 7, 23, 0, 0).unwrap();
        assert_eq!(
            get_next_scheduled_time(&report, Tz::UTC),
            Some(Utc.with_ymd_and_hms(2028, 4, 8, 8, 0, 0).unwrap())
        );
    }

    #[test]
    fn the_last_document_time_is_read_in_utc() {
        let expected = Utc.with_ymd_and_hms(2028, 4, 7, 23, 30, 15).unwrap();
        assert_eq!(
            parse_last_document_produced("2028-04-07T23:30:15.000"),
            Some(expected)
        );
        assert_eq!(parse_last_document_produced("2028-04-07 23:30"), None);
    }

    #[test]
    fn an_event_without_a_known_zone_is_scheduled_in_utc() {
        let report = daily_at_eight("2028-04-07T23:00:00.000");
        let mut zones = HashMap::new();
        assert_eq!(zone_of(&zones, &report), Tz::UTC);
        let manila: Tz = "Asia/Manila".parse().expect("a zone");
        zones.insert(
            (report.tenant_id.clone(), report.election_event_id.clone()),
            manila,
        );
        assert_eq!(zone_of(&zones, &report), manila);
    }

    #[tokio::test]
    async fn a_schedule_without_a_username_has_no_executor() {
        let executor = get_scheduled_report_executor("tenant", "")
            .await
            .expect("an empty username needs no lookup");
        assert_eq!(executor, None);
    }

    #[test]
    fn the_authorization_of_a_schedule_reads_as_a_reason() {
        assert_eq!(
            ScheduledReportAuthorization::Authorized.to_string(),
            "authorized"
        );
        assert_eq!(
            ScheduledReportAuthorization::ExecutorNotFound.to_string(),
            "the schedule's user does not exist in the tenant"
        );
        assert_eq!(
            ScheduledReportAuthorization::ExecutorDisabled.to_string(),
            "the schedule's user is disabled"
        );
        assert_eq!(
            ScheduledReportAuthorization::MissingPermission.to_string(),
            "the schedule's user is not allowed to read reports"
        );
    }

    #[test]
    fn the_cron_runs_at_the_wall_time_of_the_primary_zone() {
        // 23:00 UTC on 7 April: the next 08:00 depends on the zone.
        let report = daily_at_eight("2028-04-07T23:00:00.000");
        for primary in ["Asia/Manila", "Europe/Madrid", "UTC"] {
            let zone: Tz = primary.parse().unwrap();
            let next = get_next_scheduled_time(&report, zone).unwrap();
            let local = next.with_timezone(&zone);

            let expected_day = if zone.with_ymd_and_hms(2028, 4, 7, 8, 0, 0).unwrap()
                > Utc.with_ymd_and_hms(2028, 4, 7, 23, 0, 0).unwrap()
            {
                7
            } else {
                8
            };
            assert_eq!(
                next,
                zone.with_ymd_and_hms(2028, 4, expected_day, 8, 0, 0)
                    .unwrap()
                    .with_timezone(&Utc),
                "{primary}"
            );
            assert_eq!(local.format("%H:%M").to_string(), "08:00", "{primary}");
        }
    }

    fn due_report(id: &str) -> Report {
        Report {
            id: id.to_string(),
            ..daily_at_eight("2026-01-01T08:00:00.000000")
        }
    }

    fn execution(report: &Report, username: &str) -> TasksExecution {
        TasksExecution {
            id: format!("execution {}", report.id),
            tenant_id: report.tenant_id.clone(),
            election_event_id: Some(report.election_event_id.clone()),
            name: "Generate Report".to_string(),
            task_type: ETasksExecution::GENERATE_REPORT.to_string(),
            execution_status: TasksExecutionStatus::IN_PROGRESS.to_string(),
            created_at: Local::now(),
            start_at: None,
            end_at: None,
            annotations: None,
            labels: None,
            logs: None,
            progress: None,
            executed_by_user: username.to_string(),
        }
    }

    /// Records each step it is asked for, and fails the steps it is told to.
    /// Given a pool, it claims and puts back runs in that database.
    #[derive(Default)]
    struct FakeDispatch {
        refused: bool,
        claimed_elsewhere: bool,
        failing_claim: bool,
        failing_create: bool,
        failing_sends: Vec<usize>,
        pool: Option<Pool>,
        sends: Mutex<usize>,
        steps: Mutex<Vec<String>>,
    }

    impl FakeDispatch {
        fn step(&self, step: String) {
            self.steps.lock().unwrap().push(step);
        }

        fn steps(&self) -> Vec<String> {
            self.steps.lock().unwrap().clone()
        }
    }

    impl ReportDispatch for FakeDispatch {
        async fn check(&self, report: &Report) -> anyhow::Result<bool> {
            self.step(format!("check {}", report.id));
            Ok(!self.refused)
        }

        async fn claim_run(
            &self,
            report: &Report,
            occurrence: DateTime<Utc>,
        ) -> anyhow::Result<Option<String>> {
            self.step(format!("claim {}", report.id));
            if self.failing_claim {
                return Err(anyhow!("the database is unavailable"));
            }
            if self.claimed_elsewhere {
                return Ok(None);
            }
            let Some(pool) = &self.pool else {
                return Ok(Some("2026-01-02T08:00:00.000000".to_string()));
            };
            let client = pool.get().await.expect("a database connection");
            claim_report_run(
                &client,
                &report.tenant_id,
                &report.id,
                last_document_time(report),
                occurrence,
            )
            .await
        }

        async fn create_execution(
            &self,
            report: &Report,
            username: &str,
        ) -> anyhow::Result<TasksExecution> {
            self.step(format!("create {}", report.id));
            if self.failing_create {
                return Err(anyhow!("the database is unavailable"));
            }
            Ok(execution(report, username))
        }

        async fn send(&self, _task: Signature<generate_report>) -> anyhow::Result<()> {
            let send = {
                let mut sends = self.sends.lock().unwrap();
                *sends += 1;
                *sends
            };
            self.step(format!("send {send}"));
            if self.failing_sends.contains(&send) {
                return Err(anyhow!("the broker is unavailable"));
            }
            Ok(())
        }

        async fn fail_execution(
            &self,
            task_execution: &TasksExecution,
            _message: &str,
        ) -> anyhow::Result<()> {
            self.step(format!("fail {}", task_execution.id));
            Ok(())
        }

        async fn restore_run(&self, report: &Report, recorded: &str) -> anyhow::Result<bool> {
            self.step(format!("restore {}", report.id));
            let Some(pool) = &self.pool else {
                return Ok(true);
            };
            let client = pool.get().await.expect("a database connection");
            restore_report_last_document_time(
                &client,
                &report.tenant_id,
                &report.id,
                recorded,
                last_document_time(report),
            )
            .await
        }
    }

    #[tokio::test]
    async fn a_due_report_is_claimed_before_its_task_is_sent() {
        let dispatch = FakeDispatch::default();

        let scheduled = schedule_report(&due_report("a"), Utc::now(), &dispatch)
            .await
            .expect("the report is scheduled");

        assert!(scheduled);
        assert_eq!(
            dispatch.steps(),
            ["check a", "claim a", "create a", "send 1"]
        );
    }

    #[tokio::test]
    async fn a_report_that_may_not_run_is_not_claimed() {
        let dispatch = FakeDispatch {
            refused: true,
            ..FakeDispatch::default()
        };

        let scheduled = schedule_report(&due_report("a"), Utc::now(), &dispatch)
            .await
            .expect("the report is skipped");

        assert!(!scheduled);
        assert_eq!(dispatch.steps(), ["check a"]);
    }

    #[tokio::test]
    async fn a_report_whose_run_is_not_claimed_is_skipped() {
        let dispatch = FakeDispatch {
            claimed_elsewhere: true,
            ..FakeDispatch::default()
        };

        let scheduled = schedule_report(&due_report("a"), Utc::now(), &dispatch)
            .await
            .expect("the report is skipped");

        assert!(!scheduled);
        assert_eq!(dispatch.steps(), ["check a", "claim a"]);
    }

    #[tokio::test]
    async fn a_report_whose_run_cannot_be_claimed_is_not_sent() {
        let dispatch = FakeDispatch {
            failing_claim: true,
            ..FakeDispatch::default()
        };

        let scheduled = schedule_report(&due_report("a"), Utc::now(), &dispatch).await;

        assert!(scheduled.is_err());
        assert_eq!(dispatch.steps(), ["check a", "claim a"]);
    }

    #[tokio::test]
    async fn a_report_whose_execution_cannot_be_created_has_its_run_put_back() {
        let dispatch = FakeDispatch {
            failing_create: true,
            ..FakeDispatch::default()
        };

        let scheduled = schedule_report(&due_report("a"), Utc::now(), &dispatch).await;

        assert!(scheduled.is_err());
        assert_eq!(
            dispatch.steps(),
            ["check a", "claim a", "create a", "restore a"]
        );
    }

    #[tokio::test]
    async fn a_report_whose_task_cannot_be_sent_is_failed_and_its_run_put_back() {
        let dispatch = FakeDispatch {
            failing_sends: vec![1],
            ..FakeDispatch::default()
        };

        let scheduled = schedule_report(&due_report("a"), Utc::now(), &dispatch).await;

        assert!(scheduled.is_err());
        assert_eq!(
            dispatch.steps(),
            [
                "check a",
                "claim a",
                "create a",
                "send 1",
                "fail execution a",
                "restore a"
            ]
        );
    }

    #[tokio::test]
    async fn a_report_that_fails_does_not_stop_the_others() {
        let reports = [due_report("a"), due_report("b"), due_report("c")];
        let due = reports
            .iter()
            .map(|report| (report, Utc::now()))
            .collect::<Vec<_>>();
        let dispatch = FakeDispatch {
            failing_sends: vec![2],
            ..FakeDispatch::default()
        };

        let failed = schedule_due_reports(&due, &dispatch).await;

        assert_eq!(failed, 1);
        assert_eq!(
            dispatch.steps(),
            [
                "check a",
                "claim a",
                "create a",
                "send 1",
                "check b",
                "claim b",
                "create b",
                "send 2",
                "fail execution b",
                "restore b",
                "check c",
                "claim c",
                "create c",
                "send 3",
            ]
        );
    }

    // Against the migrated database named by `HASURA_DB__*`. Each test writes
    // its reports under a tenant of its own and deletes them at the end.
    const PREVIOUS: &str = "2026-01-01T08:00:00.000000";

    struct Tenant {
        pool: Pool,
        id: String,
        event: String,
    }

    impl Tenant {
        async fn new() -> Tenant {
            let tenant = Tenant {
                pool: hasura_test_pool(),
                id: Uuid::new_v4().to_string(),
                event: Uuid::new_v4().to_string(),
            };
            let client = tenant.pool.get().await.expect("a database connection");
            client
                .execute(
                    "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1::text::uuid, $1)",
                    &[&tenant.id],
                )
                .await
                .expect("a tenant");
            client
                    .execute(
                        "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
                         VALUES ($1::text::uuid, $2::text::uuid, 'RSA256')",
                        &[&tenant.event, &tenant.id],
                    )
                    .await
                    .expect("an election event");
            tenant
        }

        /// Writes an active daily report whose last document time is
        /// `previous`, and returns it as the tick reads it.
        async fn report(&self, previous: Option<&str>) -> Report {
            let id = Uuid::new_v4().to_string();
            let mut cron_config = json!({
                "is_active": true,
                "cron_expression": "0 8 * * *",
                "email_recipients": [],
                "executer_username": "admin",
            });
            if let Some(previous) = previous {
                cron_config["last_document_produced"] = Value::from(previous);
            }
            let mut client = self.pool.get().await.expect("a database connection");
            client
                .execute(
                    "INSERT INTO sequent_backend.report
                             (id, tenant_id, election_event_id, report_type, cron_config)
                         VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid,
                             'ELECTORAL_RESULTS', $4)",
                    &[&id, &self.id, &self.event, &cron_config],
                )
                .await
                .expect("a report");
            let transaction = client.transaction().await.expect("a transaction");
            get_all_active_reports(&transaction)
                .await
                .expect("the active reports")
                .into_iter()
                .find(|report| report.id == id)
                .expect("the report is active")
        }

        async fn last_document_time(&self, report: &Report) -> Option<String> {
            let client = self.pool.get().await.expect("a database connection");
            client
                .query_one(
                    "SELECT cron_config->>'last_document_produced'
                         FROM sequent_backend.report WHERE id = $1::text::uuid",
                    &[&report.id],
                )
                .await
                .expect("the report")
                .get(0)
        }

        async fn delete(self) {
            let client = self.pool.get().await.expect("a database connection");
            client
                .batch_execute(&format!(
                    "DELETE FROM sequent_backend.report WHERE tenant_id = '{id}';
                         DELETE FROM sequent_backend.election_event WHERE tenant_id = '{id}';
                         DELETE FROM sequent_backend.tenant WHERE id = '{id}';",
                    id = self.id
                ))
                .await
                .expect("the tenant's rows are deleted");
        }
    }

    #[tokio::test]
    async fn a_claim_records_the_run_as_the_last_document_time() {
        let tenant = Tenant::new().await;
        let report = tenant.report(Some(PREVIOUS)).await;
        let client = tenant.pool.get().await.expect("a database connection");

        let recorded = claim_report_run(
            &client,
            &tenant.id,
            &report.id,
            Some(PREVIOUS),
            an_hour_ago(),
        )
        .await
        .expect("the claim runs")
        .expect("the run is claimed");

        assert!(recorded.as_str() > PREVIOUS);
        assert_eq!(tenant.last_document_time(&report).await, Some(recorded));
        tenant.delete().await;
    }

    /// An occurrence that is already past, so a claim records the current time.
    fn an_hour_ago() -> DateTime<Utc> {
        Utc::now() - Duration::hours(1)
    }

    #[tokio::test]
    async fn a_claim_ahead_of_its_occurrence_records_the_occurrence_so_it_is_not_due_again() {
        let tenant = Tenant::new().await;
        let report = tenant.report(Some(PREVIOUS)).await;
        let client = tenant.pool.get().await.expect("a database connection");
        let occurrence = Utc::now() + Duration::hours(1);

        let recorded =
            claim_report_run(&client, &tenant.id, &report.id, Some(PREVIOUS), occurrence)
                .await
                .expect("the claim runs")
                .expect("the run is claimed");

        assert_eq!(
            recorded,
            occurrence.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
        );
        let mut claimed = report.clone();
        claimed
            .cron_config
            .as_mut()
            .expect("a schedule")
            .last_document_produced = Some(recorded);
        let next_run = get_next_scheduled_time(&claimed, Tz::UTC).expect("a next run");
        assert!(next_run > occurrence);
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_claim_is_skipped_once_another_tick_recorded_a_run() {
        let tenant = Tenant::new().await;
        let report = tenant.report(None).await;
        let client = tenant.pool.get().await.expect("a database connection");
        let first = claim_report_run(&client, &tenant.id, &report.id, None, an_hour_ago())
            .await
            .expect("the first claim runs");

        let second = claim_report_run(&client, &tenant.id, &report.id, None, an_hour_ago())
            .await
            .expect("the second claim runs");

        assert!(first.is_some());
        assert_eq!(second, None);
        assert_eq!(tenant.last_document_time(&report).await, first);
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_claim_is_skipped_without_waiting_while_the_report_is_locked() {
        let tenant = Tenant::new().await;
        let report = tenant.report(Some(PREVIOUS)).await;
        let mut holder = tenant.pool.get().await.expect("a database connection");
        let holding = holder.transaction().await.expect("a transaction");
        holding
            .execute(
                "SELECT 1 FROM sequent_backend.report WHERE id = $1::text::uuid FOR UPDATE",
                &[&report.id],
            )
            .await
            .expect("the report is locked");
        let client = tenant.pool.get().await.expect("a database connection");

        let while_locked = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            claim_report_run(
                &client,
                &tenant.id,
                &report.id,
                Some(PREVIOUS),
                an_hour_ago(),
            ),
        )
        .await
        .expect("the claim does not wait for the lock")
        .expect("the claim runs");
        holding.rollback().await.expect("the lock is released");
        let once_released = claim_report_run(
            &client,
            &tenant.id,
            &report.id,
            Some(PREVIOUS),
            an_hour_ago(),
        )
        .await
        .expect("the claim runs");

        assert_eq!(while_locked, None);
        assert!(once_released.is_some());
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_restore_puts_back_the_previous_time_unless_a_run_was_recorded_since() {
        let tenant = Tenant::new().await;
        let produced = tenant.report(Some(PREVIOUS)).await;
        let never_produced = tenant.report(None).await;
        let recorded_since = tenant.report(Some(PREVIOUS)).await;
        let client = tenant.pool.get().await.expect("a database connection");
        for report in [&produced, &never_produced, &recorded_since] {
            claim_report_run(
                &client,
                &tenant.id,
                &report.id,
                last_document_time(report),
                an_hour_ago(),
            )
            .await
            .expect("the claim runs")
            .expect("the run is claimed");
        }
        let produced_run = tenant.last_document_time(&produced).await.expect("a run");
        let never_produced_run = tenant
            .last_document_time(&never_produced)
            .await
            .expect("a run");

        let restored = [
            restore_report_last_document_time(
                &client,
                &tenant.id,
                &produced.id,
                &produced_run,
                Some(PREVIOUS),
            )
            .await
            .expect("the restore runs"),
            restore_report_last_document_time(
                &client,
                &tenant.id,
                &never_produced.id,
                &never_produced_run,
                None,
            )
            .await
            .expect("the restore runs"),
            restore_report_last_document_time(
                &client,
                &tenant.id,
                &recorded_since.id,
                "2026-01-02T08:00:00.000000",
                Some(PREVIOUS),
            )
            .await
            .expect("the restore runs"),
        ];

        assert_eq!(restored, [true, true, false]);
        assert_eq!(
            tenant.last_document_time(&produced).await.as_deref(),
            Some(PREVIOUS)
        );
        assert_eq!(tenant.last_document_time(&never_produced).await, None);
        assert!(tenant
            .last_document_time(&recorded_since)
            .await
            .is_some_and(|time| time.as_str() > PREVIOUS));
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_report_whose_task_is_not_sent_stays_due_while_the_others_are_scheduled() {
        let tenant = Tenant::new().await;
        let a = tenant.report(Some(PREVIOUS)).await;
        let b = tenant.report(None).await;
        let c = tenant.report(Some(PREVIOUS)).await;
        let due = [&a, &b, &c]
            .into_iter()
            .map(|report| (report, Utc::now()))
            .collect::<Vec<_>>();
        let dispatch = FakeDispatch {
            failing_sends: vec![2],
            pool: Some(tenant.pool.clone()),
            ..FakeDispatch::default()
        };

        let failed = schedule_due_reports(&due, &dispatch).await;

        assert_eq!(failed, 1);
        assert!(tenant
            .last_document_time(&a)
            .await
            .is_some_and(|time| time.as_str() > PREVIOUS));
        assert_eq!(tenant.last_document_time(&b).await, None);
        assert!(tenant
            .last_document_time(&c)
            .await
            .is_some_and(|time| time.as_str() > PREVIOUS));
        tenant.delete().await;
    }

    fn executor(enabled: bool, realm_roles: &[Permissions]) -> ScheduledReportExecutor {
        ScheduledReportExecutor {
            enabled,
            realm_roles: realm_roles.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn scheduled_report_runs_for_enabled_executor_with_report_read() {
        let executor = executor(true, &[Permissions::ADMIN_USER, Permissions::REPORT_READ]);
        assert_eq!(
            authorize_scheduled_report("ACTIVITY_LOGS", Some(&executor)),
            ScheduledReportAuthorization::Authorized
        );
    }

    #[test]
    fn scheduled_report_skipped_when_executor_missing() {
        assert_eq!(
            authorize_scheduled_report("ACTIVITY_LOGS", None),
            ScheduledReportAuthorization::ExecutorNotFound
        );
    }

    #[test]
    fn scheduled_report_skipped_when_executor_disabled() {
        let executor = executor(false, &[Permissions::REPORT_READ]);
        assert_eq!(
            authorize_scheduled_report("ACTIVITY_LOGS", Some(&executor)),
            ScheduledReportAuthorization::ExecutorDisabled
        );
    }

    #[test]
    fn the_list_of_voters_who_voted_is_never_scheduled() {
        // It names voters: a schedule would generate it without the
        // `report-generate` and `voter-read` checks of the Reports tab.
        // Rows written through the API or imported from release/9.0 can
        // carry a schedule; it is turned off, whoever runs it.
        let everything = executor(
            true,
            &[
                Permissions::REPORT_READ,
                Permissions::REPORT_GENERATE,
                Permissions::VOTER_READ,
            ],
        );
        assert_eq!(
            authorize_scheduled_report("OV_WHO_VOTED", Some(&everything)),
            ScheduledReportAuthorization::NotSchedulable
        );
        assert_eq!(
            authorize_scheduled_report("OV_WHO_VOTED", None),
            ScheduledReportAuthorization::NotSchedulable
        );
        assert_eq!(
            ScheduledReportAuthorization::NotSchedulable.to_string(),
            "this report names voters and is never generated on a schedule"
        );
        assert_eq!(
            authorize_scheduled_report("PARTICIPATION_REPORT", Some(&everything)),
            ScheduledReportAuthorization::Authorized
        );
    }

    #[test]
    fn scheduled_report_skipped_when_executor_lacks_report_read() {
        let executor = executor(true, &[Permissions::ADMIN_USER, Permissions::REPORT_WRITE]);
        assert_eq!(
            authorize_scheduled_report("ACTIVITY_LOGS", Some(&executor)),
            ScheduledReportAuthorization::MissingPermission
        );
    }
}
