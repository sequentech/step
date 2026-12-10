// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::reports::{
    claim_report_run, finish_report_run, get_all_active_reports, record_report_run_execution,
    restore_report_run, restore_unsent_report_runs, Report,
};
use crate::services::celery_app::get_celery_app;
use crate::services::database::get_hasura_pool;
use crate::services::reports::template_renderer::GenerateReportMode;
use crate::services::tasks_execution;
use crate::tasks::generate_report::generate_report;
use crate::types::error::Result;
use crate::types::tasks::ETasksExecution;
use anyhow::{anyhow, Context};
use celery::{error::TaskError, task::Signature, Celery};
use chrono::{DateTime, Duration, Local, NaiveDateTime, Utc};
use croner::Cron;
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::types::hasura::core::TasksExecution;
use std::future::Future;
use tracing::{error, event, info, instrument, warn, Level};
use uuid::Uuid;

/// Parse the next scheduled time for the report using the cron expression.
/// Returns the next run time if it is due within the current time window.
#[instrument(skip_all)]
pub fn get_next_scheduled_time(report: &Report) -> Option<DateTime<Local>> {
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
    let next_run = match schedule.find_next_occurrence(&last_run, false) {
        Ok(next_run) => next_run,
        Err(err) => {
            error!("Error finding next occurence: {err:?}");
            return None;
        }
    };

    info!("Next run: {:?}", next_run);
    return Some(next_run.with_timezone(&Local));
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

/// Dispatches through the Celery broker and the Hasura database pool.
struct CeleryDispatch<'a> {
    celery_app: &'a Celery,
}

impl ReportDispatch for CeleryDispatch<'_> {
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
        self.celery_app
            .send_task(task)
            .await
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
        .map_err(|err| anyhow!("Error creating savepoint: {err:?}"))?;
    match restore_unsent_report_runs(&savepoint, UNSENT_RUN_AFTER_SECONDS).await {
        Ok(ids) => {
            if !ids.is_empty() {
                warn!("Undid the unsent runs of reports {ids:?}, which are due again");
            }
            savepoint
                .commit()
                .await
                .map_err(|err| anyhow!("Error releasing savepoint: {err:?}"))?;
        }
        Err(err) => {
            error!("Error undoing unsent report runs: {err:?}");
            savepoint
                .rollback()
                .await
                .map_err(|err| anyhow!("Error rolling back savepoint: {err:?}"))?;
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
/// so that the other due reports are still prepared. Returns how many failed.
async fn prepare_due_reports(
    hasura_transaction: &mut Transaction<'_>,
    due_reports: &[(&Report, DateTime<Utc>)],
    dispatch: &impl ReportDispatch,
    prepared: &mut Vec<PreparedReport>,
) -> Result<usize> {
    let mut failed = 0;
    for (report, datetime) in due_reports {
        let savepoint = hasura_transaction
            .transaction()
            .await
            .map_err(|err| anyhow!("Error creating savepoint: {err:?}"))?;
        match prepare_report(&savepoint, report, *datetime, dispatch).await {
            Ok(report) => {
                prepared.extend(report);
                savepoint
                    .commit()
                    .await
                    .map_err(|err| anyhow!("Error releasing savepoint: {err:?}"))?;
            }
            Err(err) => {
                failed += 1;
                error!("Error scheduling report id={id}: {err:?}", id = report.id);
                savepoint
                    .rollback()
                    .await
                    .map_err(|err| anyhow!("Error rolling back savepoint: {err:?}"))?;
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
async fn schedule_due_reports(
    mut hasura_transaction: Transaction<'_>,
    due_reports: &[(&Report, DateTime<Utc>)],
    dispatch: &impl ReportDispatch,
) -> Result<usize> {
    let mut prepared = Vec::new();
    let committed: Result<usize> = match prepare_due_reports(
        &mut hasura_transaction,
        due_reports,
        dispatch,
        &mut prepared,
    )
    .await
    {
        Ok(failed) => hasura_transaction
            .commit()
            .await
            .map(|()| failed)
            .map_err(|err| anyhow!("Error committing hasura transaction: {err:?}").into()),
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

/// The Celery task for scheduling reports based on cron configuration.
#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(time_limit = 10, max_retries = 0, expires = 30)]
pub async fn scheduled_reports(rate_seconds: u64) -> Result<()> {
    // Get the Celery app for scheduling tasks
    let celery_app = get_celery_app().await;

    // Get the current time
    let now = Local::now();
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

    // Keep the reports that need to run now based on their cron configuration
    let to_be_run_now = active_reports
        .iter()
        .filter_map(|report| {
            let next_run = get_next_scheduled_time(report)?;
            (next_run < nsecs_later).then(|| (report, next_run.with_timezone(&Utc)))
        })
        .collect::<Vec<_>>();
    info!(
        "Found {num} reports to be run now",
        num = to_be_run_now.len()
    );

    let dispatch = CeleryDispatch {
        celery_app: &celery_app,
    };
    schedule_due_reports(hasura_transaction, &to_be_run_now, &dispatch).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::postgres::reports::{ReportCronConfig, ReportType};
    use crate::services::reports::template_renderer::EReportEncryption;
    use chrono::Local;
    use deadpool_postgres::Pool;
    use sequent_core::types::hasura::extra::TasksExecutionStatus;
    use std::sync::Mutex;

    fn due_report() -> Report {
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
                last_document_produced: None,
                cron_expression: "0 8 * * *".to_string(),
                email_recipients: Vec::new(),
                executer_username: "admin".to_string(),
            }),
            created_at: Utc::now(),
            permission_label: None,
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

        send_prepared(prepared(&due_report()), &dispatch)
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

        let error = send_prepared(prepared(&due_report()), &dispatch)
            .await
            .expect_err("the task cannot be sent");

        assert!(format!("{error:?}").contains("Error sending generate_report task"));
        assert_eq!(
            dispatch.steps(),
            ["send 1", "fail execution report", "restore report"]
        );
    }

    /// Scheduling against the `sequent_backend.report` table of the PostgreSQL
    /// server that `HASURA_DB__*` names. Each test writes its reports under a
    /// tenant of its own and deletes them at the end.
    mod postgres_tests {
        use super::*;
        use crate::services::database::hasura_test_pool;
        use serde_json::{json, Value};

        const PREVIOUS: &str = "2026-01-01T08:00:00.000000";

        struct Tenant {
            pool: Pool,
            id: String,
        }

        impl Tenant {
            async fn new() -> Tenant {
                let pool = hasura_test_pool();
                let mut client = pool.get().await.expect("a database connection");
                let transaction = client.transaction().await.expect("a transaction");
                transaction
                    .batch_execute(
                        "SELECT pg_advisory_xact_lock(13928);
                         CREATE SCHEMA IF NOT EXISTS sequent_backend;
                         CREATE TABLE IF NOT EXISTS sequent_backend.report (
                             id UUID PRIMARY KEY,
                             election_event_id UUID NOT NULL,
                             tenant_id UUID NOT NULL,
                             election_id UUID,
                             report_type TEXT NOT NULL,
                             template_alias TEXT,
                             cron_config JSONB,
                             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                             encryption_policy TEXT NOT NULL,
                             permission_label TEXT[]
                         );
                         CREATE TABLE IF NOT EXISTS sequent_backend.tasks_execution (
                             id UUID PRIMARY KEY,
                             tenant_id UUID NOT NULL,
                             election_event_id UUID NOT NULL,
                             name TEXT NOT NULL,
                             type TEXT NOT NULL,
                             execution_status TEXT NOT NULL,
                             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                             start_at TIMESTAMPTZ NOT NULL DEFAULT now(),
                             end_at TIMESTAMPTZ,
                             annotations JSONB,
                             labels JSONB,
                             logs JSON,
                             executed_by_user TEXT NOT NULL
                         );",
                    )
                    .await
                    .expect("the report and task execution tables");
                transaction.commit().await.expect("a commit");
                Tenant {
                    pool,
                    id: Uuid::new_v4().to_string(),
                }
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
                let client = self.pool.get().await.expect("a database connection");
                client
                    .execute(
                        "INSERT INTO sequent_backend.report (id, election_event_id,
                             tenant_id, report_type, cron_config, encryption_policy)
                         VALUES ($1::text::uuid, gen_random_uuid(), $2::text::uuid,
                             'PARTICIPATION_REPORT', $3, 'unencrypted')",
                        &[&id, &self.id, &cron_config],
                    )
                    .await
                    .expect("a report");
                let mut client = self.pool.get().await.expect("a database connection");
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
                         VALUES ($1::text::uuid, $2::text::uuid, gen_random_uuid(),
                             'Generate Report', $3, $4, 'admin')",
                        &[
                            &id,
                            &self.id,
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
                         DELETE FROM sequent_backend.tasks_execution WHERE tenant_id = '{id}';",
                        id = self.id
                    ))
                    .await
                    .expect("the tenant's reports and task executions are deleted");
            }
        }

        fn due<'r>(reports: &[&'r Report]) -> Vec<(&'r Report, DateTime<Utc>)> {
            reports.iter().map(|report| (*report, Utc::now())).collect()
        }

        #[tokio::test]
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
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
            let mut client = tenant.pool.get().await.expect("a database connection");
            let transaction = client.transaction().await.expect("a transaction");

            let failed = schedule_due_reports(transaction, &due(&[&a, &b, &c]), &dispatch)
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
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
        async fn a_report_never_produced_that_is_not_sent_has_no_last_document_time() {
            let tenant = Tenant::new().await;
            let report = tenant.report(None).await;
            let dispatch = FakeDispatch {
                failing_sends: vec![1],
                pool: Some(tenant.pool.clone()),
                ..FakeDispatch::default()
            };
            let mut client = tenant.pool.get().await.expect("a database connection");
            let transaction = client.transaction().await.expect("a transaction");

            let failed = schedule_due_reports(transaction, &due(&[&report]), &dispatch)
                .await
                .expect("the tick completes");

            assert_eq!(failed, 1);
            assert_eq!(tenant.last_document_time(&report).await, None);
            assert_eq!(tenant.pending_dispatch(&report).await, Value::Null);
            tenant.delete().await;
        }

        #[tokio::test]
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
        async fn a_run_whose_task_is_never_sent_keeps_its_marker() {
            let tenant = Tenant::new().await;
            let report = tenant.report(Some(PREVIOUS)).await;
            let dispatch = FakeDispatch::default();
            let mut client = tenant.pool.get().await.expect("a database connection");
            let mut transaction = client.transaction().await.expect("a transaction");
            let mut prepared = Vec::new();

            // The tick commits, then is cancelled before it sends anything.
            prepare_due_reports(&mut transaction, &due(&[&report]), &dispatch, &mut prepared)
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
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
        async fn reports_that_cannot_be_prepared_are_rolled_back_alone() {
            let tenant = Tenant::new().await;
            let stored = tenant.report(Some(PREVIOUS)).await;
            let missing = Report {
                id: Uuid::new_v4().to_string(),
                tenant_id: tenant.id.clone(),
                ..due_report()
            };
            let unscheduled = Report {
                cron_config: None,
                ..stored.clone()
            };
            let dispatch = FakeDispatch::default();
            let mut client = tenant.pool.get().await.expect("a database connection");
            let transaction = client.transaction().await.expect("a transaction");

            let failed = schedule_due_reports(
                transaction,
                &due(&[&missing, &unscheduled, &stored]),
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
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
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
            let mut client = tenant.pool.get().await.expect("a database connection");
            let transaction = client.transaction().await.expect("a transaction");

            let failed = schedule_due_reports(transaction, &due(&[&report]), &dispatch)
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
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
        async fn a_tick_that_does_not_commit_sends_nothing() {
            let tenant = Tenant::new().await;
            let report = tenant.report(Some(PREVIOUS)).await;
            let dispatch = FakeDispatch::default();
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

            let error = schedule_due_reports(transaction, &due(&[&report]), &dispatch)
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
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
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
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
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
    }
}
