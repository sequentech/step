// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use std::str::FromStr;

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local, Utc};
use deadpool_postgres::Transaction;
use sequent_core::serialization::deserialize_with_path::{self, deserialize_value};
use sequent_core::services::date::ISO8601;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::extra::TasksExecutionStatus;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use strum_macros::{Display, EnumString};
use tokio_postgres::row::Row;
use tracing::{info, instrument};
use uuid::Uuid;

use crate::postgres::skip_unparseable_rows;
use crate::services::reports::template_renderer::EReportEncryption;

// Report, ReportCronConfig and ReportType now live in
// sequent_core::election_config, so that the tools which write an import bundle
// describe reports exactly as the importer reads them. Re-exported here because
// windmill refers to them by this path in a dozen places.
//
// The database mapping stays below: it needs tokio_postgres, which cannot be in
// a module that compiles to WASM.
pub use sequent_core::election_config::{Report, ReportCronConfig, ReportFormat, ReportType};

pub struct ReportWrapper(pub Report);

impl TryFrom<Row> for ReportWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        let cron_config_js: Option<Value> = item
            .try_get("cron_config")
            .map_err(|err| anyhow!("Error deserializing cron_config: {err}"))?;
        info!("cron_config wrapper: {:?}", cron_config_js);
        let cron_config: Option<ReportCronConfig> = cron_config_js
            .map(|val| deserialize_with_path::deserialize_value(val).unwrap_or_default());
        info!("cron_config wrapper: {:?}", cron_config);
        let encryption_policy: String = item
            .try_get("encryption_policy")
            .context("Error deserializing encryption_policy")?;
        Ok(ReportWrapper(Report {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_id: item
                .try_get::<_, Option<Uuid>>("election_id")?
                .map(|val| val.to_string()),
            report_type: item
                .try_get("report_type")
                .context("Error deserializing report_type")?,
            template_alias: item
                .try_get("template_alias")
                .context("Error deserializing template_alias")?,
            cron_config: cron_config,
            created_at: item
                .try_get("created_at")
                .map_err(|err| anyhow!("Error deserializing created_at: {err}"))?,
            encryption_policy: EReportEncryption::from_str(&encryption_policy).map_err(|err| {
                anyhow!("error deserializing encryption_policy: {err:?} {encryption_policy:?}")
            })?,
            permission_label: item
                .try_get::<_, Option<Vec<String>>>("permission_label")
                .context("Error deserializing permission_label")?,
            copies: item
                .try_get::<_, Option<i32>>("copies")?
                .map(u32::try_from)
                .transpose()
                .map_err(|err| anyhow!("error deserializing copies: {err}"))?,
            output_formats: item
                .try_get::<_, Option<Vec<String>>>("output_formats")?
                .map(|formats| {
                    formats
                        .iter()
                        .map(|format| ReportFormat::from_str(format))
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()
                .map_err(|err| anyhow!("error deserializing output_formats: {err}"))?,
        }))
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_all_active_reports(hasura_transaction: &Transaction<'_>) -> Result<Vec<Report>> {
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM
                "sequent_backend".report
            WHERE
                cron_config @> '{"is_active": true}'::jsonb
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[])
        .await
        .map_err(|err| anyhow!("Error running get_all_active_reports query: {err}"))?;

    let reports = skip_unparseable_rows(rows.into_iter().map(|row| {
        let id = row
            .try_get::<_, Uuid>("id")
            .map(|id| id.to_string())
            .unwrap_or_default();
        let cron_config = row
            .try_get::<_, Option<Value>>("cron_config")
            .map_err(|err| anyhow!("Error deserializing cron_config: {err}"))
            .and_then(parse_cron_config_strictly);
        cron_config
            .and_then(|cron_config| {
                ReportWrapper::try_from(row).map(|res| Report {
                    cron_config,
                    ..res.0
                })
            })
            .with_context(|| format!("Skipping report id={id}"))
    }));
    Ok(reports)
}

/// Reads a report's cron_config, failing on a value that is not a valid
/// ReportCronConfig. ReportWrapper turns such a value into the default config,
/// so that a bad schedule does not stop the report itself from being read;
/// get_all_active_reports reads it with this instead, so that the row is
/// logged and skipped.
fn parse_cron_config_strictly(cron_config: Option<Value>) -> Result<Option<ReportCronConfig>> {
    cron_config
        .map(deserialize_value::<ReportCronConfig>)
        .transpose()
        .map_err(|err| anyhow!("Error deserializing cron_config: {err}"))
}

#[instrument(skip(hasura_transaction), err)]
pub async fn update_report_last_document_time(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
) -> Result<()> {
    let tenant_uuid: Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: Uuid = parse_uuid_v4(id).with_context(|| "Error parsing id as UUID")?;

    let statement = hasura_transaction
        .prepare(
            r#"
            UPDATE
                "sequent_backend".report
            SET 
                cron_config = jsonb_set(
                    COALESCE(cron_config, '{}'::jsonb),
                    '{last_document_produced}',
                    to_jsonb(
                        to_char(NOW() at time zone 'utc', 'YYYY-MM-DD"T"HH24:MI:SS.US')
                    ),
                    true
                )
            WHERE
                tenant_id = $1
                AND id = $2
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    let affected_rows = hasura_transaction
        .execute(&statement, &[&tenant_uuid, &id_uuid])
        .await
        .map_err(|err| anyhow!("Error updating report: {err}"))?;

    if affected_rows == 0 {
        return Err(anyhow!("No report found with the given tenant_id and id"));
    }

    Ok(())
}

/// The `cron_config` of a report whose pending dispatch is undone: its last
/// document time goes back to the one the dispatch replaced (none, if it
/// replaced none), and the marker is removed.
const UNDO_PENDING_DISPATCH: &str = r#"
    CASE
        WHEN jsonb_typeof(cron_config->'pending_dispatch'->'previous') = 'string'
        THEN jsonb_set(
            cron_config - 'pending_dispatch',
            '{last_document_produced}',
            cron_config->'pending_dispatch'->'previous',
            true
        )
        ELSE cron_config - 'pending_dispatch' - 'last_document_produced'
    END
"#;

/// Claims a report's run for a tick that read `read` as its last document
/// time: sets that time to the transaction's time, in UTC, and stores a
/// `pending_dispatch` marker with the time it replaced, until the run's task
/// is sent. Returns the time recorded, or None when the stored time is no
/// longer `read` (another tick claimed the run) or the report is gone.
#[instrument(skip(hasura_transaction), err)]
pub async fn claim_report_run(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
    read: Option<&str>,
) -> Result<Option<String>> {
    let tenant_uuid: Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: Uuid = parse_uuid_v4(id).with_context(|| "Error parsing id as UUID")?;

    let row = hasura_transaction
        .query_opt(
            r#"
            WITH run AS (
                SELECT to_char(NOW() at time zone 'utc', 'YYYY-MM-DD"T"HH24:MI:SS.US') AS recorded
            )
            UPDATE
                "sequent_backend".report
            SET
                cron_config = jsonb_set(
                    jsonb_set(
                        COALESCE(cron_config, '{}'::jsonb),
                        '{last_document_produced}',
                        to_jsonb(run.recorded),
                        true
                    ),
                    '{pending_dispatch}',
                    jsonb_build_object(
                        'previous', cron_config->'last_document_produced',
                        'recorded', run.recorded
                    ),
                    true
                )
            FROM run
            WHERE
                tenant_id = $1
                AND id = $2
                AND (cron_config->>'last_document_produced') IS NOT DISTINCT FROM $3::text
            RETURNING
                run.recorded
            "#,
            &[&tenant_uuid, &id_uuid, &read],
        )
        .await
        .map_err(|err| anyhow!("Error claiming the report's run: {err}"))?;

    row.map(|row| row.try_get(0))
        .transpose()
        .map_err(|err| anyhow!("Error reading the recorded last document time: {err}"))
}

/// Stores in the marker of the run recorded as `recorded` the id of its task
/// execution, so that a tick undoing the run can also fail the execution.
#[instrument(skip(hasura_transaction), err)]
pub async fn record_report_run_execution(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
    recorded: &str,
    task_execution_id: &str,
) -> Result<()> {
    let tenant_uuid: Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: Uuid = parse_uuid_v4(id).with_context(|| "Error parsing id as UUID")?;

    let affected_rows = hasura_transaction
        .execute(
            r#"
            UPDATE
                "sequent_backend".report
            SET
                cron_config = jsonb_set(
                    cron_config,
                    '{pending_dispatch,task_execution_id}',
                    to_jsonb($4::text),
                    true
                )
            WHERE
                tenant_id = $1
                AND id = $2
                AND jsonb_typeof(cron_config) = 'object'
                AND jsonb_typeof(cron_config->'pending_dispatch') = 'object'
                AND cron_config->'pending_dispatch'->>'recorded' = $3
            "#,
            &[&tenant_uuid, &id_uuid, &recorded, &task_execution_id],
        )
        .await
        .map_err(|err| anyhow!("Error recording the run's task execution: {err}"))?;

    if affected_rows != 1 {
        return Err(anyhow!(
            "Expected the run's marker on one report, found it on {affected_rows}"
        ));
    }
    Ok(())
}

/// Removes the `pending_dispatch` marker of the run recorded as `recorded`,
/// once its task is sent. Returns whether the marker was removed.
#[instrument(skip(hasura_transaction), err)]
pub async fn finish_report_run(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
    recorded: &str,
) -> Result<bool> {
    let tenant_uuid: Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: Uuid = parse_uuid_v4(id).with_context(|| "Error parsing id as UUID")?;

    let affected_rows = hasura_transaction
        .execute(
            r#"
            UPDATE
                "sequent_backend".report
            SET
                cron_config = cron_config - 'pending_dispatch'
            WHERE
                tenant_id = $1
                AND id = $2
                AND jsonb_typeof(cron_config) = 'object'
                AND cron_config->'pending_dispatch'->>'recorded' = $3
            "#,
            &[&tenant_uuid, &id_uuid, &recorded],
        )
        .await
        .map_err(|err| anyhow!("Error finishing the report's run: {err}"))?;

    Ok(affected_rows > 0)
}

/// Undoes the run recorded as `recorded` when its task was not sent: puts back
/// the last document time it replaced and removes its marker. A run recorded
/// since is kept. Returns whether the run was undone.
#[instrument(skip(hasura_transaction), err)]
pub async fn restore_report_run(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
    recorded: &str,
) -> Result<bool> {
    let tenant_uuid: Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: Uuid = parse_uuid_v4(id).with_context(|| "Error parsing id as UUID")?;

    let affected_rows = hasura_transaction
        .execute(
            &format!(
                r#"
                UPDATE
                    "sequent_backend".report
                SET
                    cron_config = {UNDO_PENDING_DISPATCH}
                WHERE
                    tenant_id = $1
                    AND id = $2
                    AND jsonb_typeof(cron_config) = 'object'
                    AND jsonb_typeof(cron_config->'pending_dispatch') = 'object'
                    AND cron_config->'pending_dispatch'->>'recorded' = $3
                    AND cron_config->>'last_document_produced' = $3
                "#
            ),
            &[&tenant_uuid, &id_uuid, &recorded],
        )
        .await
        .map_err(|err| anyhow!("Error restoring the report's run: {err}"))?;

    Ok(affected_rows > 0)
}

/// Undoes the runs whose tasks a tick recorded but never sent: those whose
/// `pending_dispatch` marker is older than `stale_after_seconds`, because the
/// tick that wrote it crashed, was cancelled, or could not restore it. Their
/// reports are due again. A marker whose run was replaced since (the schedule
/// was edited) is only removed. The task execution a marker names is marked
/// failed if it is still in progress. Returns the ids of the reports changed.
#[instrument(skip(hasura_transaction), err)]
pub async fn restore_unsent_report_runs(
    hasura_transaction: &Transaction<'_>,
    stale_after_seconds: i64,
) -> Result<Vec<String>> {
    let log = json!([{
        "created_date": ISO8601::to_string(&ISO8601::now()),
        "log_text": "Error: The scheduler stopped before sending the scheduled report task; the report is due again",
    }]);
    let rows = hasura_transaction
        .query(
            &format!(
                r#"
                WITH stale AS (
                    SELECT
                        id,
                        tenant_id,
                        cron_config->'pending_dispatch'->>'task_execution_id' AS task_execution_id
                    FROM
                        "sequent_backend".report
                    WHERE
                        jsonb_typeof(cron_config) = 'object'
                        AND jsonb_typeof(cron_config->'pending_dispatch') = 'object'
                        AND COALESCE(cron_config->'pending_dispatch'->>'recorded', '') < to_char(
                            (NOW() at time zone 'utc') - make_interval(secs => $1::bigint),
                            'YYYY-MM-DD"T"HH24:MI:SS.US'
                        )
                    FOR UPDATE
                ),
                failed AS (
                    UPDATE
                        "sequent_backend".tasks_execution AS execution
                    SET
                        execution_status = $3,
                        end_at = NOW(),
                        logs = (
                            CASE
                                WHEN jsonb_typeof(execution.logs::jsonb) = 'array'
                                THEN execution.logs::jsonb
                                ELSE '[]'::jsonb
                            END || $2::jsonb
                        )::json
                    FROM
                        stale
                    WHERE
                        execution.id::text = stale.task_execution_id
                        AND execution.tenant_id = stale.tenant_id
                        AND execution.execution_status = $4
                    RETURNING
                        execution.id
                )
                UPDATE
                    "sequent_backend".report AS report
                SET
                    cron_config = CASE
                        WHEN cron_config->>'last_document_produced'
                            IS DISTINCT FROM cron_config->'pending_dispatch'->>'recorded'
                        THEN cron_config - 'pending_dispatch'
                        ELSE {UNDO_PENDING_DISPATCH}
                    END
                FROM
                    stale
                WHERE
                    report.id = stale.id
                    AND report.tenant_id = stale.tenant_id
                RETURNING
                    report.id::text
                "#
            ),
            &[
                &stale_after_seconds,
                &log,
                &TasksExecutionStatus::FAILED.to_string(),
                &TasksExecutionStatus::IN_PROGRESS.to_string(),
            ],
        )
        .await
        .map_err(|err| anyhow!("Error restoring unsent report runs: {err}"))?;

    rows.iter()
        .map(|row| row.try_get(0))
        .collect::<std::result::Result<Vec<String>, _>>()
        .map_err(|err| anyhow!("Error reading a restored report id: {err}"))
}

/// Turns off the schedule of a report, keeping the rest of its cron
/// configuration so it can be enabled again. The schedule is only turned off
/// while it is still active and still runs as `executer_username`, so a stale
/// check never overrides a schedule that was saved again in the meantime.
/// Returns whether the schedule was turned off.
#[instrument(skip(hasura_transaction), err)]
pub async fn deactivate_report_schedule(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
    executer_username: &str,
) -> Result<bool> {
    let tenant_uuid: Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: Uuid = parse_uuid_v4(id).with_context(|| "Error parsing id as UUID")?;

    let statement = hasura_transaction
        .prepare(
            r#"
            UPDATE
                "sequent_backend".report
            SET
                cron_config = jsonb_set(cron_config, '{is_active}', 'false'::jsonb)
            WHERE
                tenant_id = $1
                AND id = $2
                AND cron_config->>'executer_username' = $3
                AND cron_config->>'is_active' = 'true'
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    let affected_rows = hasura_transaction
        .execute(&statement, &[&tenant_uuid, &id_uuid, &executer_username])
        .await
        .map_err(|err| anyhow!("Error deactivating report schedule: {err}"))?;

    Ok(affected_rows > 0)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_report_by_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    id: &str,
) -> Result<Option<Report>> {
    let tenant_uuid: Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let id_uuid: Uuid = parse_uuid_v4(id).with_context(|| "Error parsing id as UUID")?;

    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM
                "sequent_backend".report
            WHERE
                tenant_id = $1
                AND id = $2
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&tenant_uuid, &id_uuid])
        .await
        .map_err(|err| anyhow!("Error running find_by_id query: {err}"))?;

    let reports = rows
        .into_iter()
        .map(|row| -> Result<Report> {
            row.try_into().map(|res: ReportWrapper| -> Report { res.0 })
        })
        .collect::<Result<Vec<Report>>>()
        .map_err(|err| anyhow!("Error converting rows into Report: {err:?}"))?;

    Ok(reports.get(0).cloned())
}

/// Returns ONLY THE FIRST the template_alias which matches these arguments,
/// If there are multiple matches, the rest are ignored.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_template_alias_for_report(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    report_type: &ReportType,
    election_id: Option<&str>,
) -> Result<Option<String>> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;
    let election_uuid = if let Some(election_id) = election_id {
        Some(parse_uuid_v4(election_id).with_context(|| "Error parsing election_id as UUID")?)
    } else {
        None
    };

    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT template_alias
            FROM "sequent_backend".report
            WHERE tenant_id = $1
              AND election_event_id = $2
              AND report_type = $3
              AND election_id IS NOT DISTINCT FROM $4::uuid
            LIMIT 1
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    let rows = hasura_transaction
        .query(
            &statement,
            &[
                &tenant_uuid,
                &election_event_uuid,
                &report_type.to_string(),
                &election_uuid,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error executing query: {err}"))?;

    // If found report is found, return the associated template_alias
    if let Some(row) = rows.get(0) {
        let template_alias: Option<String> = row.get("template_alias");
        return Ok(template_alias);
    }

    // Not found. If election_id was not set we finish
    if election_id.is_none() {
        return Ok(None);
    }

    // Election Id was set, but maybe we find the report if we don't set it,
    // at the election event level as a fallback
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                template_alias
            FROM
                "sequent_backend".report
            WHERE
                tenant_id = $1
                AND election_event_id = $2
                AND report_type = $3
                AND election_id IS NULL
            LIMIT 1
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    let rows = hasura_transaction
        .query(
            &statement,
            &[&tenant_uuid, &election_event_uuid, &report_type.to_string()],
        )
        .await
        .map_err(|err| anyhow!("Error executing query: {err}"))?;

    // If found, return
    if let Some(row) = rows.get(0) {
        let template_alias: Option<String> = row.get("template_alias");
        return Ok(template_alias);
    } else {
        return Ok(None);
    }
}

#[instrument(skip(hasura_transaction), err)]
async fn get_reports_by_condition(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    condition_value: &str,
    condition_column: &str,
) -> Result<Vec<Report>> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let condition_uuid = parse_uuid_v4(condition_value)
        .with_context(|| format!("Error parsing {condition_column} as UUID"))?;

    let statement = hasura_transaction
        .prepare(&format!(
            r#"
                SELECT
                    *
                FROM
                    "sequent_backend".report
                WHERE
                    tenant_id = $1
                    AND {condition_column} = $2
                "#
        ))
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&tenant_uuid, &condition_uuid])
        .await
        .map_err(|err| anyhow!("Error running get_reports_by_condition query: {err}"))?;

    let reports = rows
        .into_iter()
        .map(|row| -> Result<Report> {
            row.try_into().map(|res: ReportWrapper| -> Report { res.0 })
        })
        .collect::<Result<Vec<Report>>>()
        .with_context(|| "Error converting rows into Report")?;

    Ok(reports)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_reports_by_election_event_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<Report>> {
    get_reports_by_condition(
        hasura_transaction,
        tenant_id,
        election_event_id,
        "election_event_id",
    )
    .await
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_reports_by_election_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_id: &str,
) -> Result<Vec<Report>> {
    get_reports_by_condition(hasura_transaction, tenant_id, election_id, "election_id").await
}

#[instrument(skip(hasura_transaction), err)]
pub async fn insert_reports(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    reports: &[Report],
) -> Result<()> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;

    let statement = hasura_transaction
        .prepare(
            r#"
            INSERT INTO "sequent_backend".report (
                id, election_event_id, tenant_id, election_id, report_type, template_alias, cron_config, created_at, encryption_policy, permission_label, copies, output_formats
            ) VALUES (
                $1,
                $2,
                $3,
                $4,
                $5,
                $6,
                $7,
                $8,
                $9,
                $10,
                $11,
                $12
            )
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    for report in reports {
        let copies = report
            .copies
            .map(i32::try_from)
            .transpose()
            .map_err(|err| anyhow!("Too many copies for report {}: {err}", report.id))?;
        let output_formats = report
            .output_formats
            .as_ref()
            .map(|formats| formats.iter().map(ToString::to_string).collect::<Vec<_>>());
        hasura_transaction
            .execute(
                &statement,
                &[
                    &parse_uuid_v4(&report.id)?,
                    &election_event_uuid,
                    &tenant_uuid,
                    &report
                        .election_id
                        .as_ref()
                        .map(|id| parse_uuid_v4(id))
                        .transpose()?,
                    &report.report_type,
                    &report.template_alias,
                    &serde_json::to_value(&report.cron_config)
                        .map_err(|err| anyhow!("Error parsing cron config to value: {err}, cron_config={cron_config:?}", cron_config=report.cron_config))?,
                    &report.created_at,
                    &report.encryption_policy.to_string(),
                    &report.permission_label,
                    &copies,
                    &output_formats,
                ],
            )
            .await
            .map_err(|err| anyhow!("Error inserting report: {err}"))?;
    }

    Ok(())
}

/// How many copies the event prints of the `report_type` reports a tally
/// draws for all its elections at once: the event's own setting, else the
/// most any of its elections asks for. `None` when no report sets copies.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_report_copies(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    report_type: &ReportType,
) -> Result<Option<u32>> {
    let tenant_uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;
    let row = hasura_transaction
        .query_opt(
            r#"
            SELECT copies
            FROM "sequent_backend".report
            WHERE tenant_id = $1
              AND election_event_id = $2
              AND report_type = $3
              AND copies IS NOT NULL
            ORDER BY (election_id IS NULL) DESC, copies DESC
            LIMIT 1
            "#,
            &[&tenant_uuid, &election_event_uuid, &report_type.to_string()],
        )
        .await
        .map_err(|err| anyhow!("Error reading the report's copies: {err}"))?;
    row.map(|row| u32::try_from(row.get::<_, i32>("copies")))
        .transpose()
        .map_err(|err| anyhow!("Error reading the report's copies: {err}"))
}

#[instrument(skip_all, err)]
pub async fn get_report_by_type(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    report_type: &str,
    election_id: &Option<String>,
) -> Result<Option<Report>> {
    let tenant_uuid: Uuid =
        parse_uuid_v4(tenant_id).with_context(|| "Error parsing tenant_id as UUID")?;
    let election_event_uuid = parse_uuid_v4(election_event_id)
        .with_context(|| "Error parsing election_event_id as UUID")?;
    let election_uuid = election_id.as_ref().and_then(|id| parse_uuid_v4(&id).ok());

    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM
                "sequent_backend".report
            WHERE
                tenant_id = $1
                AND election_event_id = $2
                AND report_type = $3
              AND ($4::uuid IS NULL OR election_id = $4::uuid)
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing query: {err}"))?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &tenant_uuid,
                &election_event_uuid,
                &report_type,
                &election_uuid,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error running find_by_id query: {err}"))?;

    let reports = rows
        .into_iter()
        .map(|row| -> Result<Report> {
            row.try_into().map(|res: ReportWrapper| -> Report { res.0 })
        })
        .collect::<Result<Vec<Report>>>()
        .map_err(|err| anyhow!("Error converting rows into Report: {err:?}"))?;

    Ok(reports.get(0).cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_cron_config_strictly_reads_a_valid_config() {
        let cron_config = json!({
            "is_active": true,
            "cron_expression": "0 * * * *",
            "email_recipients": ["admin@example.com"]
        });
        assert_eq!(
            parse_cron_config_strictly(Some(cron_config)).unwrap(),
            Some(ReportCronConfig {
                is_active: true,
                cron_expression: "0 * * * *".to_string(),
                email_recipients: vec!["admin@example.com".to_string()],
                ..Default::default()
            })
        );
    }

    #[test]
    fn parse_cron_config_strictly_fails_on_a_malformed_config() {
        let cron_config = json!({ "is_active": true, "cron_expression": 42 });
        let err = parse_cron_config_strictly(Some(cron_config)).unwrap_err();
        let err = err.to_string();
        assert!(err.starts_with("Error deserializing cron_config"), "{err}");
        assert!(err.contains("cron_expression"), "{err}");
    }

    #[test]
    fn parse_cron_config_strictly_without_a_config() {
        assert_eq!(parse_cron_config_strictly(None).unwrap(), None);
    }
}
