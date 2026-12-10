// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::reports::{
    claim_report_run, deactivate_report_schedule, finish_report_run, get_all_active_reports,
    record_report_run_execution, restore_report_run, restore_unsent_report_runs,
    update_report_last_document_time, Report, ReportType,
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
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::services::keycloak::{get_tenant_realm, KeycloakAdminClient};
use sequent_core::time_zones::primary_time_zone;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use std::collections::HashMap;
use std::future::Future;
use std::str::FromStr;
use std::sync::Arc;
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
#[instrument]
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

    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|e| anyhow!("Error getting hasura client: {e}"))?;

    let mut hasura_transaction = hasura_db_client.transaction().await?;

    restore_unsent_runs(&mut hasura_transaction).await?;

    // Fetch all active reports from the database
    let active_reports = get_all_active_reports(&hasura_transaction)
        .await
        .map_err(|err| anyhow!("Error getting all active reports: {err:?}"))?;
    info!("Found {len} active reports", len = active_reports.len());
    let zones = report_zones(&hasura_transaction, &active_reports).await;

    // Filter out reports that need to run now based on their cron configuration
    let to_be_run_now = active_reports
        .iter()
        .filter(|report| {
            let Some(formatted_date) = get_next_scheduled_time(&report, zone_of(&zones, report))
            else {
                return false;
            };
            formatted_date < nsecs_later
        })
        .collect::<Vec<_>>();
    info!(
        "Found {num} reports to be run now",
        num = to_be_run_now.len()
    );

    // Schedule the task for each report that needs to run
    let dispatch = SenderDispatch {
        sender: &celery_app,
    };
    let scheduling = CeleryReportScheduling {
        dispatch: &dispatch,
        zones: &zones,
    };
    schedule_due_reports(hasura_transaction, &to_be_run_now, &scheduling, &dispatch).await?;

    Ok(())
}

/// Prepares one due report inside `hasura_transaction`, as each tick of
/// `scheduled_reports` does for every due report. Returns None for a report
/// that is skipped this tick.
pub trait ReportScheduling: Sync {
    fn schedule(
        &self,
        hasura_transaction: &Transaction<'_>,
        report: &Report,
    ) -> impl Future<Output = Result<Option<PreparedReport>>> + Send;
}

/// Prepares a due report's `generate_report` task, reading its cron in the
/// primary zone of its event.
struct CeleryReportScheduling<'a, D: ReportDispatch> {
    dispatch: &'a D,
    zones: &'a HashMap<(String, String), Tz>,
}

/// Where the `generate_report` tasks of the due reports are sent.
pub trait GenerateReportSender: Sync {
    fn send(
        &self,
        task: Signature<generate_report>,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;
}

impl GenerateReportSender for Arc<Celery> {
    async fn send(&self, task: Signature<generate_report>) -> anyhow::Result<()> {
        self.send_task(task)
            .await
            .map(|_task| ())
            .map_err(|err| anyhow!("Error sending generate_report task: {err:?}"))
    }
}

impl<D: ReportDispatch> ReportScheduling for CeleryReportScheduling<'_, D> {
    async fn schedule(
        &self,
        hasura_transaction: &Transaction<'_>,
        report: &Report,
    ) -> Result<Option<PreparedReport>> {
        let Some(datetime) = get_next_scheduled_time(report, zone_of(self.zones, report)) else {
            return Ok(None);
        };

        let cron_config = report
            .cron_config
            .clone()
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
                    return Ok(None);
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
            return Ok(None);
        }

        // A report the tally holds while its rule needs signatures is never
        // generated (nor mailed) on a schedule.
        if let Ok(report_type) = ReportType::from_str(&report.report_type) {
            if held_by_the_tally(
                hasura_transaction,
                Uuid::parse_str(&report.tenant_id).map_err(|e| anyhow!("{e}"))?,
                Uuid::parse_str(&report.election_event_id).map_err(|e| anyhow!("{e}"))?,
                &report_type,
            )
            .await?
            {
                info!(
                    report_id = %report.id,
                    "skipping a scheduled report the tally holds for its signatures"
                );
                update_report_last_document_time(hasura_transaction, &report.tenant_id, &report.id)
                    .await?;
                return Ok(None);
            }
        }
        // A report whose signing request waits keeps that request: its
        // next run is skipped instead of replacing what is being signed.
        if report_awaits_signatures(
            hasura_transaction,
            Uuid::parse_str(&report.tenant_id).map_err(|e| anyhow!("{e}"))?,
            Uuid::parse_str(&report.election_event_id).map_err(|e| anyhow!("{e}"))?,
            Uuid::parse_str(&report.id).map_err(|e| anyhow!("{e}"))?,
        )
        .await?
        {
            info!(report_id = %report.id, "skipping a report whose signing request waits");
            update_report_last_document_time(hasura_transaction, &report.tenant_id, &report.id)
                .await?;
            return Ok(None);
        }

        prepare_report(hasura_transaction, report, datetime, self.dispatch).await
    }
}

/// A due report whose run is claimed and whose task execution record is
/// created, in the tick's transaction. Its task is sent only once that
/// transaction commits; until then the report holds a `pending_dispatch`
/// marker, so a run whose task is never sent is undone by a later tick.
pub struct PreparedReport {
    run: PreparedRun,
    task_execution: TasksExecution,
    task: Signature<generate_report>,
}

/// The run a prepared report recorded.
pub struct PreparedRun {
    tenant_id: String,
    report_id: String,
    recorded: String,
}

/// How old a `pending_dispatch` marker must be before a tick undoes its run.
/// A tick ends within its ten-second time limit, so a marker this old belongs
/// to one that crashed or was cancelled before sending.
const UNSENT_RUN_AFTER_SECONDS: i64 = 60;

/// The steps of scheduling a due report that happen outside the tick's
/// transaction.
pub trait ReportDispatch: Sync {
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

    /// Removes the `pending_dispatch` marker of a run whose task was sent, in
    /// a transaction of its own.
    fn finish_run(&self, run: &PreparedRun) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// Undoes a run whose task was not sent, in a transaction of its own. A
    /// run left undone here is undone by a later tick.
    fn restore_run(&self, run: &PreparedRun) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// Dispatches through a `GenerateReportSender` and the Hasura database pool.
struct SenderDispatch<'a, S: GenerateReportSender> {
    sender: &'a S,
}

impl<S: GenerateReportSender> ReportDispatch for SenderDispatch<'_, S> {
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
        self.sender.send(task).await
    }

    async fn fail_execution(
        &self,
        task_execution: &TasksExecution,
        message: &str,
    ) -> anyhow::Result<()> {
        tasks_execution::update_fail(task_execution, message).await
    }

    async fn finish_run(&self, run: &PreparedRun) -> anyhow::Result<()> {
        let mut client = get_hasura_pool()
            .await
            .get()
            .await
            .map_err(|err| anyhow!("Error getting hasura client: {err}"))?;
        finish_run(&mut client, run).await
    }

    async fn restore_run(&self, run: &PreparedRun) -> anyhow::Result<()> {
        let mut client = get_hasura_pool()
            .await
            .get()
            .await
            .map_err(|err| anyhow!("Error getting hasura client: {err}"))?;
        put_back_run(&mut client, run).await
    }
}

/// Removes the `pending_dispatch` marker of a run whose task was sent.
async fn finish_run(client: &mut DbClient, run: &PreparedRun) -> anyhow::Result<()> {
    let transaction = client.transaction().await?;
    finish_report_run(&transaction, &run.tenant_id, &run.report_id, &run.recorded).await?;
    transaction.commit().await?;
    Ok(())
}

/// Undoes a run whose task was not sent, unless another run was recorded
/// since.
async fn put_back_run(client: &mut DbClient, run: &PreparedRun) -> anyhow::Result<()> {
    let transaction = client.transaction().await?;
    let restored =
        restore_report_run(&transaction, &run.tenant_id, &run.report_id, &run.recorded).await?;
    transaction.commit().await?;
    if !restored {
        warn!(
            "Report id={id} has a run recorded since, so its last document time is kept",
            id = run.report_id
        );
    }
    Ok(())
}

/// Undoes, in a savepoint, the runs of earlier ticks whose tasks were never
/// sent, so that their reports are due again. A failure is logged and rolled
/// back, and does not stop the tick.
async fn restore_unsent_runs(hasura_transaction: &mut Transaction<'_>) -> Result<()> {
    let savepoint = hasura_transaction
        .transaction()
        .await
        .context("Error creating savepoint")?;
    match restore_unsent_report_runs(&savepoint, UNSENT_RUN_AFTER_SECONDS).await {
        Ok(ids) => {
            if !ids.is_empty() {
                warn!("Undid the unsent runs of reports {ids:?}, which are due again");
            }
            savepoint
                .commit()
                .await
                .context("Error releasing savepoint")?;
        }
        Err(err) => {
            error!("Error undoing unsent report runs: {err:?}");
            savepoint
                .rollback()
                .await
                .context("Error rolling back savepoint")?;
        }
    }
    Ok(())
}

/// Prepares a due report in its savepoint: claims its run, creates its task
/// execution record, names it in the run's marker and builds its task, which is
/// not sent yet. Returns None
/// for a report whose run another tick claimed since it was read.
async fn prepare_report(
    savepoint: &Transaction<'_>,
    report: &Report,
    datetime: DateTime<Utc>,
    dispatch: &impl ReportDispatch,
) -> Result<Option<PreparedReport>> {
    let cron_config = report
        .cron_config
        .clone()
        .ok_or_else(|| anyhow!("Cron config not found"))?;

    let Some(recorded) = claim_report_run(
        savepoint,
        &report.tenant_id,
        &report.id,
        cron_config.last_document_produced.as_deref(),
    )
    .await
    .context("Error updating report last document time")?
    else {
        info!(
            "Report id={id} was claimed by another tick or removed, so it is skipped",
            id = report.id
        );
        return Ok(None);
    };

    let task_execution = dispatch
        .create_execution(report, &cron_config.executer_username)
        .await
        .context("Error creating task execution record")?;

    if let Err(err) = record_report_run_execution(
        savepoint,
        &report.tenant_id,
        &report.id,
        &recorded,
        &task_execution.id,
    )
    .await
    {
        if let Err(fail_err) = dispatch
            .fail_execution(
                &task_execution,
                "The scheduled report task could not be prepared",
            )
            .await
        {
            error!(
                "Error marking task execution id={id} failed: {fail_err:?}",
                id = task_execution.id
            );
        }
        return Err(err
            .context("Error recording the run's task execution")
            .into());
    }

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

    Ok(Some(PreparedReport {
        run: PreparedRun {
            tenant_id: report.tenant_id.clone(),
            report_id: report.id.clone(),
            recorded,
        },
        task_execution,
        task,
    }))
}

/// Sends a prepared report's task and removes its run's marker. When it cannot
/// be sent, its execution is marked failed and its run undone, so that the
/// next tick schedules it again.
async fn send_prepared(prepared: PreparedReport, dispatch: &impl ReportDispatch) -> Result<()> {
    let PreparedReport {
        run,
        task_execution,
        task,
    } = prepared;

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
        if let Err(restore_err) = dispatch.restore_run(&run).await {
            error!(
                "Error putting back the last document time of report id={id}: {restore_err:?}",
                id = run.report_id
            );
        }
        return Err(err.context("Error sending generate_report task").into());
    }

    if let Err(finish_err) = dispatch.finish_run(&run).await {
        error!(
            "Error finishing the run of report id={id}, whose task was sent: {finish_err:?}",
            id = run.report_id
        );
    }

    event!(
        Level::INFO,
        "Scheduled report task with id: {id}",
        id = run.report_id
    );
    Ok(())
}

/// Prepares every due report in a savepoint of its own, into `prepared`. A
/// report that cannot be prepared is logged and rolled back to its savepoint,
/// so that the other due reports are still prepared and keep their last
/// document time. Returns how many failed.
pub async fn prepare_due_reports(
    hasura_transaction: &mut Transaction<'_>,
    reports: &[&Report],
    scheduling: &impl ReportScheduling,
    prepared: &mut Vec<PreparedReport>,
) -> Result<usize> {
    let mut failed = 0;
    for report in reports {
        let savepoint = hasura_transaction
            .transaction()
            .await
            .context("Error creating savepoint")?;
        match scheduling.schedule(&savepoint, report).await {
            Ok(report) => {
                prepared.extend(report);
                savepoint
                    .commit()
                    .await
                    .context("Error releasing savepoint")?;
            }
            Err(err) => {
                failed += 1;
                error!("Error scheduling report id={id}: {err:?}", id = report.id);
                savepoint
                    .rollback()
                    .await
                    .context("Error rolling back savepoint")?;
            }
        }
    }
    Ok(failed)
}

/// Schedules the due reports: prepares each in a savepoint of its own, commits
/// the tick's transaction, and only then sends their tasks. A tick whose
/// transaction does not commit sends nothing, marks the executions it created
/// failed, and leaves its reports due for the next tick, so no report is sent
/// twice. A run whose task is never sent, because the tick crashes or is
/// cancelled after the commit, keeps its `pending_dispatch` marker and is
/// undone by a later tick. Returns how many reports failed.
pub async fn schedule_due_reports(
    mut hasura_transaction: Transaction<'_>,
    reports: &[&Report],
    scheduling: &impl ReportScheduling,
    dispatch: &impl ReportDispatch,
) -> Result<usize> {
    let mut prepared = Vec::new();
    let committed: Result<usize> = match prepare_due_reports(
        &mut hasura_transaction,
        reports,
        scheduling,
        &mut prepared,
    )
    .await
    {
        Ok(failed) => hasura_transaction
            .commit()
            .await
            .map(|()| failed)
            .context("Error committing hasura transaction")
            .map_err(Into::into),
        Err(err) => {
            if let Err(rollback_err) = hasura_transaction.rollback().await {
                error!("Error rolling back hasura transaction: {rollback_err:?}");
            }
            Err(err)
        }
    };

    let mut failed = match committed {
        Ok(failed) => failed,
        Err(err) => {
            for report in &prepared {
                if let Err(fail_err) = dispatch
                    .fail_execution(
                        &report.task_execution,
                        "The scheduled report was not recorded, so its task was not sent",
                    )
                    .await
                {
                    error!(
                        "Error marking task execution id={id} failed: {fail_err:?}",
                        id = report.task_execution.id
                    );
                }
            }
            return Err(err);
        }
    };

    for report in prepared {
        let id = report.run.report_id.clone();
        if let Err(err) = send_prepared(report, dispatch).await {
            failed += 1;
            error!("Error scheduling report id={id}: {err:?}");
        }
    }
    if failed > 0 {
        warn!("{failed} scheduled reports failed this tick");
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};
    use deadpool_postgres::Pool;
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

    /// Records each report it schedules in the `scheduled` table. A report
    /// whose id starts with "failing" then runs a statement that fails, which
    /// aborts the transaction until its savepoint is rolled back.
    struct RecordingScheduling;

    impl ReportScheduling for RecordingScheduling {
        async fn schedule(
            &self,
            hasura_transaction: &Transaction<'_>,
            report: &Report,
        ) -> Result<Option<PreparedReport>> {
            hasura_transaction
                .execute(
                    "INSERT INTO scheduled (report_id) VALUES ($1)",
                    &[&report.id],
                )
                .await
                .expect("the transaction is usable for every report");
            if report.id.starts_with("failing") {
                let error = hasura_transaction
                    .batch_execute("SELECT 1 / 0")
                    .await
                    .expect_err("a division by zero");
                return Err(anyhow::Error::from(error).into());
            }
            if report.id.starts_with("aborting") {
                hasura_transaction
                    .batch_execute("SELECT 1 / 0")
                    .await
                    .expect_err("a division by zero");
            }
            Ok(None)
        }
    }

    async fn test_client() -> deadpool_postgres::Object {
        crate::services::database::hasura_test_pool()
            .get()
            .await
            .expect("a test database connection")
    }

    #[tokio::test]
    async fn a_report_without_a_cron_config_is_not_sent() {
        let mut client = test_client().await;
        let transaction = client.transaction().await.expect("a transaction");
        let report = Report {
            cron_config: None,
            ..daily_at_eight("2028-04-07T23:00:00.000")
        };
        let zones = HashMap::new();
        let dispatch = FakeDispatch::default();
        let scheduling = CeleryReportScheduling {
            dispatch: &dispatch,
            zones: &zones,
        };

        let prepared = scheduling
            .schedule(&transaction, &report)
            .await
            .expect("a report without a next run is skipped");

        assert!(prepared.is_none());
        assert!(dispatch.steps().is_empty());
        transaction.rollback().await.expect("a rollback");
    }

    #[tokio::test]
    async fn a_transaction_that_cannot_open_a_savepoint_fails_the_tick() {
        let mut client = test_client().await;
        let mut transaction = client.transaction().await.expect("a transaction");
        transaction
            .batch_execute("SELECT 1 / 0")
            .await
            .expect_err("a division by zero aborts the transaction");
        let report = daily_at_eight("2028-04-07T23:00:00.000");

        let error = prepare_due_reports(
            &mut transaction,
            &[&report],
            &RecordingScheduling,
            &mut Vec::new(),
        )
        .await
        .expect_err("no savepoint can be created");

        assert!(format!("{error:?}").contains("Error creating savepoint"));
        transaction.rollback().await.expect("a rollback");
    }

    #[tokio::test]
    async fn a_report_that_aborts_the_transaction_fails_the_tick() {
        let mut client = test_client().await;
        let mut transaction = client.transaction().await.expect("a transaction");
        transaction
            .batch_execute(
                "CREATE TEMPORARY TABLE scheduled (n serial, report_id text) ON COMMIT DROP",
            )
            .await
            .expect("a table for the scheduled reports");
        let report = Report {
            id: "aborting".to_string(),
            ..daily_at_eight("2028-04-07T23:00:00.000")
        };

        let error = prepare_due_reports(
            &mut transaction,
            &[&report],
            &RecordingScheduling,
            &mut Vec::new(),
        )
        .await
        .expect_err("the savepoint cannot be released");

        assert!(format!("{error:?}").contains("Error releasing savepoint"));
        transaction.rollback().await.expect("a rollback");
    }

    #[tokio::test]
    async fn a_report_that_cannot_be_scheduled_is_rolled_back_alone() {
        let mut client = test_client().await;
        let mut transaction = client.transaction().await.expect("a transaction");
        transaction
            .batch_execute(
                "CREATE TEMPORARY TABLE scheduled (n serial, report_id text) ON COMMIT DROP",
            )
            .await
            .expect("a table for the scheduled reports");
        let reports = ["first", "failing", "third", "failing-too", "last"].map(|id| Report {
            id: id.to_string(),
            ..daily_at_eight("2028-04-07T23:00:00.000")
        });
        let due: Vec<&Report> = reports.iter().collect();

        let failed = prepare_due_reports(
            &mut transaction,
            &due,
            &RecordingScheduling,
            &mut Vec::new(),
        )
        .await
        .expect("the failures do not stop the tick");

        assert_eq!(failed, 2);
        let scheduled: Vec<String> = transaction
            .query("SELECT report_id FROM scheduled ORDER BY n", &[])
            .await
            .expect("the scheduled reports")
            .iter()
            .map(|row| row.get(0))
            .collect();
        assert_eq!(scheduled, ["first", "third", "last"]);
        transaction.rollback().await.expect("a rollback");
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
            executed_by_user: username.to_string(),
        }
    }

    fn prepared(report: &Report) -> PreparedReport {
        let task_execution = execution(report, "admin");
        PreparedReport {
            run: PreparedRun {
                tenant_id: report.tenant_id.clone(),
                report_id: report.id.clone(),
                recorded: "2026-01-01T08:00:00.000000".to_string(),
            },
            task: generate_report::new(
                report.clone(),
                "document".to_string(),
                GenerateReportMode::REAL,
                true,
                Some(task_execution.clone()),
                Some("admin".to_string()),
                None,
                false,
                None,
            ),
            task_execution,
        }
    }

    /// Records each step it is asked for, and fails the sends it is told to.
    /// Given a pool, it finishes and undoes runs in that database.
    #[derive(Default)]
    struct FakeDispatch {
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
        async fn create_execution(
            &self,
            report: &Report,
            username: &str,
        ) -> anyhow::Result<TasksExecution> {
            self.step(format!("create {}", report.id));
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
                return Err(anyhow!("the broker is down"));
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

        async fn finish_run(&self, run: &PreparedRun) -> anyhow::Result<()> {
            self.step(format!("finish {}", run.report_id));
            if let Some(pool) = &self.pool {
                let mut client = pool.get().await.expect("a database connection");
                finish_run(&mut client, run)
                    .await
                    .expect("the run is finished");
            }
            Ok(())
        }

        async fn restore_run(&self, run: &PreparedRun) -> anyhow::Result<()> {
            self.step(format!("restore {}", run.report_id));
            if let Some(pool) = &self.pool {
                let mut client = pool.get().await.expect("a database connection");
                put_back_run(&mut client, run)
                    .await
                    .expect("the run is undone");
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_prepared_report_is_sent_and_its_run_finished() {
        let dispatch = FakeDispatch::default();

        send_prepared(
            prepared(&daily_at_eight("2028-04-07T23:00:00.000")),
            &dispatch,
        )
        .await
        .expect("the task is sent");

        assert_eq!(dispatch.steps(), ["send 1", "finish report"]);
    }

    #[tokio::test]
    async fn a_prepared_report_that_cannot_be_sent_is_failed_and_its_run_put_back() {
        let dispatch = FakeDispatch {
            failing_sends: vec![1],
            ..FakeDispatch::default()
        };

        let error = send_prepared(
            prepared(&daily_at_eight("2028-04-07T23:00:00.000")),
            &dispatch,
        )
        .await
        .expect_err("the task cannot be sent");

        assert!(format!("{error:?}").contains("Error sending generate_report task"));
        assert_eq!(
            dispatch.steps(),
            ["send 1", "fail execution report", "restore report"]
        );
    }

    /// Prepares every report it is given, as `CeleryReportScheduling` does
    /// for a due report that runs.
    struct PreparingScheduling<'a> {
        dispatch: &'a FakeDispatch,
    }

    impl ReportScheduling for PreparingScheduling<'_> {
        async fn schedule(
            &self,
            hasura_transaction: &Transaction<'_>,
            report: &Report,
        ) -> Result<Option<PreparedReport>> {
            prepare_report(hasura_transaction, report, Utc::now(), self.dispatch).await
        }
    }

    const PREVIOUS: &str = "2026-01-01T08:00:00.000000";

    /// A tenant and election event whose reports a test commits, deleted
    /// again at the end of the test.
    struct Tenant {
        pool: Pool,
        id: String,
        event: String,
    }

    impl Tenant {
        async fn new() -> Tenant {
            let tenant = Tenant {
                pool: crate::services::database::hasura_test_pool(),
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

        /// Writes an active daily report with this `cron_config` on top
        /// of the schedule, and returns it as the tick reads it.
        async fn report_with(&self, extra: Value) -> Report {
            let id = Uuid::new_v4().to_string();
            let mut cron_config = json!({
                "is_active": true,
                "cron_expression": "0 8 * * *",
                "email_recipients": [],
                "executer_username": "admin",
            });
            for (key, value) in extra.as_object().expect("an object") {
                cron_config[key] = value.clone();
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

        /// An active daily report whose last document time is `previous`.
        async fn report(&self, previous: Option<&str>) -> Report {
            match previous {
                Some(previous) => {
                    self.report_with(json!({"last_document_produced": previous}))
                        .await
                }
                None => self.report_with(json!({})).await,
            }
        }

        async fn cron_config(&self, report: &Report) -> Value {
            let client = self.pool.get().await.expect("a database connection");
            client
                .query_one(
                    "SELECT cron_config FROM sequent_backend.report
                     WHERE id = $1::text::uuid",
                    &[&report.id],
                )
                .await
                .expect("the report")
                .get(0)
        }

        async fn last_document_time(&self, report: &Report) -> Option<String> {
            self.cron_config(report).await["last_document_produced"]
                .as_str()
                .map(str::to_string)
        }

        async fn pending_dispatch(&self, report: &Report) -> Value {
            self.cron_config(report).await["pending_dispatch"].clone()
        }

        async fn set_cron_config(&self, report: &Report, extra: Value) {
            let client = self.pool.get().await.expect("a database connection");
            client
                .execute(
                    "UPDATE sequent_backend.report SET cron_config = cron_config || $2
                     WHERE id = $1::text::uuid",
                    &[&report.id, &extra],
                )
                .await
                .expect("the report is updated");
        }

        /// A task execution of this tenant in `status`, whose id it returns.
        async fn task_execution(&self, status: TasksExecutionStatus) -> String {
            let id = Uuid::new_v4().to_string();
            let client = self.pool.get().await.expect("a database connection");
            client
                .execute(
                    "INSERT INTO sequent_backend.tasks_execution (id, tenant_id,
                         election_event_id, name, type, execution_status, executed_by_user)
                     VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid,
                         'Generate Report', $4, $5, 'admin')",
                    &[
                        &id,
                        &self.id,
                        &self.event,
                        &ETasksExecution::GENERATE_REPORT.to_string(),
                        &status.to_string(),
                    ],
                )
                .await
                .expect("a task execution");
            id
        }

        /// The status and log texts of a task execution.
        async fn task_execution_state(&self, id: &str) -> (String, Vec<String>) {
            let client = self.pool.get().await.expect("a database connection");
            let row = client
                .query_one(
                    "SELECT execution_status, COALESCE(logs::jsonb, '[]'::jsonb)
                     FROM sequent_backend.tasks_execution WHERE id = $1::text::uuid",
                    &[&id],
                )
                .await
                .expect("the task execution");
            let logs: Value = row.get(1);
            let texts = logs
                .as_array()
                .expect("a log array")
                .iter()
                .map(|log| log["log_text"].as_str().expect("a log text").to_string())
                .collect();
            (row.get(0), texts)
        }

        async fn delete(self) {
            let client = self.pool.get().await.expect("a database connection");
            client
                .batch_execute(&format!(
                    "DELETE FROM sequent_backend.report WHERE tenant_id = '{id}';
                     DELETE FROM sequent_backend.tasks_execution WHERE tenant_id = '{id}';
                     DELETE FROM sequent_backend.election_event WHERE tenant_id = '{id}';
                     DELETE FROM sequent_backend.tenant WHERE id = '{id}';",
                    id = self.id
                ))
                .await
                .expect("the tenant's rows are deleted");
        }
    }

    #[tokio::test]
    async fn tasks_are_sent_after_the_commit_and_an_unsent_report_stays_due() {
        let tenant = Tenant::new().await;
        let a = tenant.report(Some(PREVIOUS)).await;
        let b = tenant.report(Some(PREVIOUS)).await;
        let c = tenant.report(None).await;
        let dispatch = FakeDispatch {
            failing_sends: vec![2],
            pool: Some(tenant.pool.clone()),
            ..FakeDispatch::default()
        };
        let scheduling = PreparingScheduling {
            dispatch: &dispatch,
        };
        let mut client = tenant.pool.get().await.expect("a database connection");
        let transaction = client.transaction().await.expect("a transaction");

        let failed = schedule_due_reports(transaction, &[&a, &b, &c], &scheduling, &dispatch)
            .await
            .expect("the tick completes");

        assert_eq!(failed, 1);
        assert_eq!(
            dispatch.steps(),
            [
                format!("create {}", a.id),
                format!("create {}", b.id),
                format!("create {}", c.id),
                "send 1".to_string(),
                format!("finish {}", a.id),
                "send 2".to_string(),
                format!("fail execution {}", b.id),
                format!("restore {}", b.id),
                "send 3".to_string(),
                format!("finish {}", c.id),
            ]
        );
        let a_time = tenant.last_document_time(&a).await;
        assert!(a_time.is_some_and(|time| time.as_str() > PREVIOUS));
        assert_eq!(
            tenant.last_document_time(&b).await.as_deref(),
            Some(PREVIOUS)
        );
        assert!(tenant.last_document_time(&c).await.is_some());
        for report in [&a, &b, &c] {
            assert_eq!(tenant.pending_dispatch(report).await, Value::Null);
        }
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_report_never_produced_that_is_not_sent_has_no_last_document_time() {
        let tenant = Tenant::new().await;
        let report = tenant.report(None).await;
        let dispatch = FakeDispatch {
            failing_sends: vec![1],
            pool: Some(tenant.pool.clone()),
            ..FakeDispatch::default()
        };
        let scheduling = PreparingScheduling {
            dispatch: &dispatch,
        };
        let mut client = tenant.pool.get().await.expect("a database connection");
        let transaction = client.transaction().await.expect("a transaction");

        let failed = schedule_due_reports(transaction, &[&report], &scheduling, &dispatch)
            .await
            .expect("the tick completes");

        assert_eq!(failed, 1);
        assert_eq!(tenant.last_document_time(&report).await, None);
        assert_eq!(tenant.pending_dispatch(&report).await, Value::Null);
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_run_whose_task_is_never_sent_keeps_its_marker() {
        let tenant = Tenant::new().await;
        let report = tenant.report(Some(PREVIOUS)).await;
        let dispatch = FakeDispatch::default();
        let scheduling = PreparingScheduling {
            dispatch: &dispatch,
        };
        let mut client = tenant.pool.get().await.expect("a database connection");
        let mut transaction = client.transaction().await.expect("a transaction");
        let mut prepared = Vec::new();

        // The tick commits, then is cancelled before it sends anything.
        prepare_due_reports(&mut transaction, &[&report], &scheduling, &mut prepared)
            .await
            .expect("the report is prepared");
        transaction.commit().await.expect("a commit");

        let recorded = tenant.last_document_time(&report).await;
        assert!(recorded.as_deref().is_some_and(|time| time > PREVIOUS));
        assert_eq!(
            tenant.pending_dispatch(&report).await,
            json!({
                "previous": PREVIOUS,
                "recorded": recorded,
                "task_execution_id": format!("execution {}", report.id),
            })
        );
        tenant.delete().await;
    }

    #[tokio::test]
    async fn reports_that_cannot_be_prepared_are_rolled_back_alone() {
        let tenant = Tenant::new().await;
        let stored = tenant.report(Some(PREVIOUS)).await;
        let missing = Report {
            id: Uuid::new_v4().to_string(),
            tenant_id: tenant.id.clone(),
            ..daily_at_eight(PREVIOUS)
        };
        let unscheduled = Report {
            cron_config: None,
            ..stored.clone()
        };
        let dispatch = FakeDispatch::default();
        let scheduling = PreparingScheduling {
            dispatch: &dispatch,
        };
        let mut client = tenant.pool.get().await.expect("a database connection");
        let transaction = client.transaction().await.expect("a transaction");

        let failed = schedule_due_reports(
            transaction,
            &[&missing, &unscheduled, &stored],
            &scheduling,
            &dispatch,
        )
        .await
        .expect("the tick completes");

        assert_eq!(failed, 1);
        assert_eq!(
            dispatch.steps(),
            [
                format!("create {}", stored.id),
                "send 1".to_string(),
                format!("finish {}", stored.id),
            ]
        );
        let time = tenant.last_document_time(&stored).await;
        assert!(time.is_some_and(|time| time.as_str() > PREVIOUS));
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_run_claimed_by_another_tick_is_not_sent_again() {
        let tenant = Tenant::new().await;
        let report = tenant.report(Some(PREVIOUS)).await;
        // Another tick read the same time and recorded its run first.
        tenant
            .set_cron_config(
                &report,
                json!({"last_document_produced": "2026-01-02T08:00:00.000000"}),
            )
            .await;
        let dispatch = FakeDispatch::default();
        let scheduling = PreparingScheduling {
            dispatch: &dispatch,
        };
        let mut client = tenant.pool.get().await.expect("a database connection");
        let transaction = client.transaction().await.expect("a transaction");

        let failed = schedule_due_reports(transaction, &[&report], &scheduling, &dispatch)
            .await
            .expect("the tick completes");

        assert_eq!(failed, 0);
        assert!(dispatch.steps().is_empty());
        assert_eq!(
            tenant.last_document_time(&report).await.as_deref(),
            Some("2026-01-02T08:00:00.000000")
        );
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_tick_that_does_not_commit_sends_nothing() {
        let tenant = Tenant::new().await;
        let report = tenant.report(Some(PREVIOUS)).await;
        let dispatch = FakeDispatch::default();
        let scheduling = PreparingScheduling {
            dispatch: &dispatch,
        };
        let mut client = tenant.pool.get().await.expect("a database connection");
        let transaction = client.transaction().await.expect("a transaction");
        // A deferred constraint that the commit finds broken.
        transaction
            .batch_execute(
                "CREATE TEMPORARY TABLE commit_fails (
                     n INT UNIQUE DEFERRABLE INITIALLY DEFERRED
                 ) ON COMMIT DROP;
                 INSERT INTO commit_fails VALUES (1), (1);",
            )
            .await
            .expect("a commit that fails");

        let error = schedule_due_reports(transaction, &[&report], &scheduling, &dispatch)
            .await
            .expect_err("the commit fails");

        assert!(format!("{error:?}").contains("Error committing hasura transaction"));
        assert_eq!(
            dispatch.steps(),
            [
                format!("create {}", report.id),
                format!("fail execution {}", report.id),
            ]
        );
        assert_eq!(
            tenant.last_document_time(&report).await.as_deref(),
            Some(PREVIOUS)
        );
        assert_eq!(tenant.pending_dispatch(&report).await, Value::Null);
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_run_recorded_since_is_not_put_back() {
        let tenant = Tenant::new().await;
        let report = tenant
            .report_with(json!({
                "last_document_produced": "2999-02-02T08:00:00.000000",
                "pending_dispatch": {
                    "previous": "2999-02-01T08:00:00.000000",
                    "recorded": "2999-02-02T08:00:00.000000",
                },
            }))
            .await;
        let mut client = tenant.pool.get().await.expect("a database connection");
        let run = PreparedRun {
            tenant_id: tenant.id.clone(),
            report_id: report.id.clone(),
            recorded: "2999-01-02T08:00:00.000000".to_string(),
        };

        put_back_run(&mut client, &run)
            .await
            .expect("the restore runs");

        assert_eq!(
            tenant.last_document_time(&report).await.as_deref(),
            Some("2999-02-02T08:00:00.000000")
        );
        assert!(tenant.pending_dispatch(&report).await.is_object());
        tenant.delete().await;
    }

    #[tokio::test]
    async fn a_later_tick_undoes_the_runs_left_unsent() {
        let tenant = Tenant::new().await;
        let unsent_execution = tenant
            .task_execution(TasksExecutionStatus::IN_PROGRESS)
            .await;
        let finished_execution = tenant.task_execution(TasksExecutionStatus::SUCCESS).await;
        let in_flight_execution = tenant
            .task_execution(TasksExecutionStatus::IN_PROGRESS)
            .await;
        let unsent = tenant
            .report_with(json!({
                "last_document_produced": "2026-01-02T08:00:00.000000",
                "pending_dispatch": {
                    "previous": PREVIOUS,
                    "recorded": "2026-01-02T08:00:00.000000",
                    "task_execution_id": unsent_execution,
                },
            }))
            .await;
        let first_run = tenant
            .report_with(json!({
                "last_document_produced": "2026-01-02T08:00:00.000000",
                "pending_dispatch": {
                    "previous": null,
                    "recorded": "2026-01-02T08:00:00.000000",
                    "task_execution_id": finished_execution,
                },
            }))
            .await;
        let edited = tenant
            .report_with(json!({
                "last_document_produced": "2026-01-03T08:00:00.000000",
                "pending_dispatch": {
                    "previous": PREVIOUS,
                    "recorded": "2026-01-02T08:00:00.000000",
                },
            }))
            .await;
        let in_flight = tenant
            .report_with(json!({
                "last_document_produced": "2999-01-01T08:00:00.000000",
                "pending_dispatch": {
                    "previous": PREVIOUS,
                    "recorded": "2999-01-01T08:00:00.000000",
                    "task_execution_id": in_flight_execution,
                },
            }))
            .await;
        let mut client = tenant.pool.get().await.expect("a database connection");
        let mut transaction = client.transaction().await.expect("a transaction");

        restore_unsent_runs(&mut transaction)
            .await
            .expect("the unsent runs are undone");
        transaction.commit().await.expect("a commit");

        assert_eq!(
            tenant.last_document_time(&unsent).await.as_deref(),
            Some(PREVIOUS)
        );
        assert_eq!(tenant.last_document_time(&first_run).await, None);
        assert_eq!(
            tenant.last_document_time(&edited).await.as_deref(),
            Some("2026-01-03T08:00:00.000000")
        );
        for report in [&unsent, &first_run, &edited] {
            assert_eq!(tenant.pending_dispatch(report).await, Value::Null);
        }
        assert_eq!(
            tenant.last_document_time(&in_flight).await.as_deref(),
            Some("2999-01-01T08:00:00.000000")
        );
        assert!(tenant.pending_dispatch(&in_flight).await.is_object());
        assert_eq!(
            tenant.task_execution_state(&unsent_execution).await,
            (
                TasksExecutionStatus::FAILED.to_string(),
                vec![
                    "Error: The scheduler stopped before sending the scheduled report task; \
                     the report is due again"
                        .to_string()
                ]
            )
        );
        assert_eq!(
            tenant.task_execution_state(&finished_execution).await,
            (TasksExecutionStatus::SUCCESS.to_string(), vec![])
        );
        assert_eq!(
            tenant.task_execution_state(&in_flight_execution).await,
            (TasksExecutionStatus::IN_PROGRESS.to_string(), vec![])
        );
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
