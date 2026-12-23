// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{
    authorize, authorize_election_permission_labels,
    authorize_event_election_permission_labels,
};
use anyhow::Result;
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use tracing::instrument;
use uuid::Uuid;
use windmill::services::audit_log::AuditActor;
use windmill::services::audit_log_export::{
    AuditExportFormat, AuditExportRequest, AuditExportScope,
};
use windmill::services::celery_app::get_celery_app;
use windmill::services::database::get_hasura_pool;
use windmill::services::reports::activity_log::{
    ActivityLogExportOptions, LogAccountKind, ReportFormat,
};
use windmill::services::tasks_execution::*;
use windmill::tasks::export_audit_logs::export_audit_logs;
use windmill::types::tasks::ETasksExecution;

#[derive(Serialize, Deserialize, Debug)]
pub struct ExportElectionEventInput {
    election_event_id: String,
    format: String,
    /// The first minute to export (RFC 3339 instant), inclusive.
    #[serde(default)]
    created_from: Option<String>,
    /// The last minute to export (RFC 3339 instant), inclusive.
    #[serde(default)]
    created_to: Option<String>,
    /// The IANA zone the times are shown in; the log zone when absent.
    #[serde(default)]
    time_zone: Option<String>,
    /// `ALL` (also when absent), `ELECTION`, `AREA` or `ACCOUNT`.
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    election_id: Option<String>,
    #[serde(default)]
    area_id: Option<String>,
    #[serde(default)]
    username: Option<String>,
    /// Filters of the whole-log CSV or PDF (the activity logs report): the
    /// countries, the kind of account (`SBEI`, `OFOV` or `VOTER`) and the
    /// tally authorization view. With them, `election_id` keeps one Post.
    #[serde(default)]
    area_ids: Option<Vec<String>>,
    #[serde(default)]
    account_kind: Option<String>,
    #[serde(default)]
    tally_authorization: Option<bool>,
}

/// The format of the exports that carry each entry's signatures.
const SQL_FORMAT: &str = "SQL";

impl ExportElectionEventInput {
    /// The activity logs report's options: the range, the zone and, for
    /// the whole log, its filters.
    pub fn activity_options(
        &self,
    ) -> Result<ActivityLogExportOptions, (Status, String)> {
        let account_kind = self
            .account_kind
            .as_deref()
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .map(|kind| {
                LogAccountKind::from_str(kind).map_err(|_| {
                    (
                        Status::BadRequest,
                        format!("Unknown account kind {kind:?}"),
                    )
                })
            })
            .transpose()?;
        Ok(ActivityLogExportOptions {
            created_from: self.created_from.clone(),
            created_to: self.created_to.clone(),
            time_zone: self.time_zone.clone(),
            election_id: self.election_id.clone(),
            area_ids: self.area_ids.clone().unwrap_or_default(),
            account_kind,
            tally_authorization: self.tally_authorization.unwrap_or(false),
        })
    }

    /// Whether the request filters the whole log beyond its range.
    fn has_activity_filters(&self) -> bool {
        self.area_ids
            .as_ref()
            .is_some_and(|areas| !areas.is_empty())
            || self
                .account_kind
                .as_deref()
                .is_some_and(|kind| !kind.trim().is_empty())
            || self.tally_authorization == Some(true)
    }

    /// The scoped or SQL export the request asks for, which the audit export
    /// writes; `None` for the whole log as CSV or PDF, which the activity
    /// logs report writes.
    pub fn audit_export(
        &self,
        claims: &jwt::JwtClaims,
    ) -> Result<Option<AuditExportRequest>, (Status, String)> {
        let bad_request = |error: String| (Status::BadRequest, error);
        let scope = match self
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
        {
            Some(scope) => AuditExportScope::from_str(scope)
                .map_err(|_| bad_request(format!("Unknown scope {scope:?}")))?,
            None => AuditExportScope::All,
        };
        let sql = self.format.eq_ignore_ascii_case(SQL_FORMAT);
        if scope == AuditExportScope::All && !sql {
            return Ok(None);
        }
        if self.has_activity_filters() {
            return Err(bad_request(
                "Countries, account kinds and the tally authorization view \
                 filter the whole log as CSV or PDF"
                    .to_string(),
            ));
        }
        let request = AuditExportRequest {
            tenant_id: claims.hasura_claims.tenant_id.clone(),
            election_event_id: Some(self.election_event_id.clone()),
            format: AuditExportFormat::from_str(&self.format.to_uppercase())
                .map_err(|_| {
                    bad_request(format!("Unknown format {:?}", self.format))
                })?,
            scope,
            username: self.username.clone(),
            election_id: self.election_id.clone(),
            area_id: self.area_id.clone(),
            created_from: self.created_from.clone(),
            created_to: self.created_to.clone(),
            time_zone: self.time_zone.clone(),
            requested_by: AuditActor {
                user_id: Some(claims.hasura_claims.user_id.clone()),
                username: claims.preferred_username.clone(),
                role: None,
            },
        };
        request
            .validate()
            .map_err(|error| bad_request(format!("{error:#}")))?;
        Ok(Some(request))
    }
}

/// The elections an export's permission labels are checked against: the
/// chosen election of an ELECTION-scoped export, or `None` (every election
/// of the event) for the whole log, an area or an account, whose entries may
/// be of any election.
fn label_scope(request: Option<&AuditExportRequest>) -> Option<Vec<String>> {
    request
        .filter(|request| request.scope == AuditExportScope::Election)
        .and_then(|request| request.election_id.as_deref())
        .map(|election_id| vec![election_id.trim().to_string()])
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ExportElectionEventOutput {
    document_id: String,
    task_execution: TasksExecution,
}

/// Queues a scoped or SQL export of the event's log behind a task row.
async fn queue_audit_export(
    claims: &jwt::JwtClaims,
    request: AuditExportRequest,
) -> Result<ExportElectionEventOutput, (Status, String)> {
    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());
    let task_execution = post(
        &request.tenant_id,
        request.election_event_id.as_deref(),
        ETasksExecution::EXPORT_ACTIVITY_LOGS_REPORT,
        &executer_name,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to insert task execution record: {error:?}"),
        )
    })?;
    let document_id = Uuid::new_v4().to_string();
    get_celery_app()
        .await
        .send_task(export_audit_logs::new(
            request,
            document_id.clone(),
            task_execution.clone(),
        ))
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error sending the logs export task: {error:?}"),
            )
        })?;
    Ok(ExportElectionEventOutput {
        document_id,
        task_execution,
    })
}

#[instrument(skip(claims))]
#[post("/export-election-event-logs", format = "json", data = "<input>")]
pub async fn export_election_event_logs_route(
    claims: jwt::JwtClaims,
    input: Json<ExportElectionEventInput>,
) -> Result<Json<ExportElectionEventOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::LOGS_EXPORT],
    )?;

    let body = input.into_inner();
    let audit_request = body.audit_export(&claims)?;
    {
        let mut hasura_db_client: DbClient = get_hasura_pool()
            .await
            .get()
            .await
            .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;
        let hasura_transaction = hasura_db_client
            .transaction()
            .await
            .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;
        match label_scope(audit_request.as_ref()) {
            Some(election_ids) => {
                authorize_event_election_permission_labels(
                    &hasura_transaction,
                    &claims,
                    &body.election_event_id,
                    &election_ids,
                )
                .await?
            }
            None => {
                authorize_election_permission_labels(
                    &hasura_transaction,
                    &claims,
                    &body.election_event_id,
                    None,
                )
                .await?
            }
        }
    }

    if let Some(request) = audit_request {
        return queue_audit_export(&claims, request).await.map(Json);
    }

    info!("Format: {}", &body.format);
    let report_fmt = ReportFormat::from_str(&body.format).map_err(|error| {
        (
            Status::InternalServerError,
            format!("Error sending export_election_event task: {error:?}"),
        )
    })?;
    info!("{:?}", report_fmt);
    let options = body.activity_options()?;
    // Refuse a bad range or zone now rather than in the task.
    options
        .range()
        .and_then(|_| options.zone())
        .map_err(|error| (Status::BadRequest, format!("{error:?}")))?;
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let election_event_id = body.election_event_id.clone();

    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    // Insert the task execution record
    let task_execution = post(
        &tenant_id,
        Some(&election_event_id),
        ETasksExecution::EXPORT_ACTIVITY_LOGS_REPORT,
        &executer_name,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to insert task execution record: {error:?}"),
        )
    })?;

    let document_id = Uuid::new_v4().to_string();
    let celery_app = get_celery_app().await;

    celery_app
        .send_task(
            windmill::tasks::activity_logs_report::generate_activity_logs_report::new(
                tenant_id,
                election_event_id,
                document_id.clone(),
                report_fmt,
                None,
                task_execution.clone(),
                Some(options),
                Some(AuditActor {
                    user_id: Some(claims.hasura_claims.user_id.clone()),
                    username: claims.preferred_username.clone(),
                    role: None,
                }),
            ),
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!(
                    "Error sending export_election_event_logs task: {error:?}"
                ),
            )
        })?;

    info!("Sent EXPORT_ELECTION_EVENT_LOGS task {task_execution:?}");
    let output = ExportElectionEventOutput {
        document_id,
        task_execution: task_execution.clone(),
    };

    Ok(Json(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: &str = "5b0b0f4e-1c2d-4e3f-8a9b-0c1d2e3f4a5b";
    const TENANT: &str = "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61";
    const ELECTION: &str = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d";

    fn input(
        scope: Option<&str>,
        election_id: Option<&str>,
    ) -> ExportElectionEventInput {
        ExportElectionEventInput {
            election_event_id: EVENT.to_string(),
            format: "CSV".to_string(),
            created_from: None,
            created_to: None,
            time_zone: None,
            scope: scope.map(str::to_string),
            election_id: election_id.map(str::to_string),
            area_id: None,
            username: None,
            area_ids: None,
            account_kind: None,
            tally_authorization: None,
        }
    }

    /// meta#15660: the whole log's filters reach the activity logs report,
    /// and a scoped or SQL export refuses them.
    #[test]
    fn whole_log_filters_reach_the_report_and_scoped_exports_refuse_them() {
        let mut request = input(None, Some(ELECTION));
        request.area_ids = Some(vec!["ph-tokyo".to_string()]);
        request.account_kind = Some("sbei".to_string());
        request.tally_authorization = Some(true);
        assert!(request.audit_export(&claims()).unwrap().is_none());
        let options = request.activity_options().unwrap();
        assert_eq!(options.election_id.as_deref(), Some(ELECTION));
        assert_eq!(options.area_ids, ["ph-tokyo"]);
        assert_eq!(options.account_kind, Some(LogAccountKind::SBEI));
        assert!(options.tally_authorization);
        request.account_kind = Some("nobody".to_string());
        assert!(request.activity_options().is_err());
        request.account_kind = None;
        request.format = "SQL".to_string();
        assert_eq!(
            request.audit_export(&claims()).unwrap_err().0,
            Status::BadRequest
        );
    }

    fn claims() -> jwt::JwtClaims {
        crate::test_claims::Claims::new(TENANT, "admin")
            .permission_labels(&["north"])
            .build()
    }

    /// meta#15614: an ELECTION-scoped export is checked against the chosen
    /// election only, not the whole event.
    #[test]
    fn an_election_scoped_export_checks_only_its_election() {
        let request = input(Some("ELECTION"), Some(&format!(" {ELECTION} ")))
            .audit_export(&claims())
            .unwrap();
        assert_eq!(
            label_scope(request.as_ref()),
            Some(vec![ELECTION.to_string()])
        );
    }

    #[test]
    fn other_scopes_check_every_election_of_the_event() {
        for (scope, format) in
            [(None, "CSV"), (Some("ALL"), "PDF"), (Some("ALL"), "SQL")]
        {
            let mut body = input(scope, Some(ELECTION));
            body.format = format.to_string();
            let request = body.audit_export(&claims()).unwrap();
            assert_eq!(label_scope(request.as_ref()), None, "{scope:?}");
        }
        let mut area = input(Some("AREA"), Some(ELECTION));
        area.area_id = Some(ELECTION.to_string());
        let request = area.audit_export(&claims()).unwrap();
        assert_eq!(label_scope(request.as_ref()), None);
    }
}
