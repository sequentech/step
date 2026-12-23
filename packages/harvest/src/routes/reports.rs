// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::routes::signing::{signing_failure, SigningReply};
use crate::services::audit;
use crate::services::authorization::{
    authorize, authorize_document_elections,
    authorize_election_permission_labels,
};
use crate::services::dependencies::HarvestServices;
use crate::services::signing_gate::{caller, waiting, Guarded};
use crate::services::signing_http::SigningError as SigningFailure;
use anyhow::{anyhow, Result};
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::{
    services::jwt::{self, JwtClaims},
    types::{
        hasura::core::TasksExecution, permissions::Permissions,
        secret::SecretString,
    },
};
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use windmill::services::audit_log::{self, AdminAction, AuditObject};
use windmill::services::electoral_log::{
    ElectoralLogAdminContext, VoterSecretAttributeAction,
    VoterSecretAttributeAudit,
};
use windmill::services::signing::actions::reports::{
    held_report_requests, reads_report_requests, HeldReportRequest,
};
use windmill::services::signing::guard::SigningRequestSummary;
use windmill::services::signing::{SigningCaller, SigningError};
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;

use strum_macros::{Display, EnumString};
use tracing::instrument;
use uuid::Uuid;
use windmill::postgres::reports::Report;
use windmill::postgres::reports::{get_report_by_type, ReportType};
use windmill::{
    postgres::{
        document::get_document,
        reports::get_report_by_id,
        tally_provenance::{
            bound_tally, get_document_tally_bindings, TallyBindingError,
            LEGACY_TALLY_POLICY,
        },
        tally_session::get_tally_session_by_id_if_exist,
    },
    services::reports::template_renderer::{
        EReportEncryption, GenerateReportMode,
    },
    tasks::generate_template::EGenerateTemplate,
    types::tasks::ETasksExecution,
};

#[derive(Serialize, Deserialize, Debug)]
pub struct RenderDocumentPdfInput {
    pub document_id: String,
    pub election_event_id: Option<String>,
    pub tally_session_id: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RenderDocumentPdfResponse {
    pub document_id: String,
    pub task_execution: TasksExecution,
}

#[instrument(skip(claims, services))]
#[post("/render-document-pdf", format = "json", data = "<body>")]
pub async fn render_document_pdf(
    claims: JwtClaims,
    body: Json<RenderDocumentPdfInput>,
    services: &State<HarvestServices>,
) -> Result<Json<RenderDocumentPdfResponse>, (Status, String)> {
    let input = body.into_inner();
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::REPORT_READ],
    )?;

    let mut hasura_db_client: DbClient =
        services.databases.hasura().await.get().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error obtaining keycloak transaction: {e:?}"),
            )
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error obtaining hasura transaction: {e:?}"),
            )
        })?;

    let election_event_id = input.election_event_id.clone();
    let document_id = input.document_id.clone();

    let Some(found_document) = get_document(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        election_event_id.clone(),
        &document_id,
    )
    .await
    .map_err(|e| {
        (
            Status::InternalServerError,
            format!("Error fetching document: {e:?}"),
        )
    })?
    else {
        return Err((
            Status::NotFound,
            format!("Document not found: {}", document_id),
        ));
    };
    // A Post's report is rendered only within the caller's Posts, as it is
    // downloaded.
    authorize_document_elections(&hasura_transaction, &claims, &found_document)
        .await?;
    // The PDF is queued for, and stored in, the document's own event (from
    // its row, never from the request), so it keeps the document's Posts.
    let event_id = found_document.election_event_id.clone();

    if let Some(media_type) = found_document.media_type {
        if "text/html".to_string() != media_type {
            return Err((
                Status::InternalServerError,
                format!("Invalid document type: {}", media_type),
            ));
        }
    } else {
        return Err((
            Status::InternalServerError,
            format!("Document {}: missing media type", document_id),
        ));
    };

    // A tally session gives the render its PDF options only when the tally
    // worker recorded it for the one results event that lists the document:
    // the results events are read by tenant and document id, in every event,
    // and must be of the document row's event. A document that two results
    // events list, or that is listed outside its event, is refused (403, as
    // the access check refuses such a document); another session is refused
    // (400). Both before a task row is written. No tally session or
    // execution row is read (admin-user may edit them); a legacy document
    // follows LEGACY_TALLY_POLICY, which only changes the PDF options: it is
    // rendered with the default options and the session is not sent.
    let listed = get_document_tally_bindings(
        &hasura_transaction,
        &claims.hasura_claims.tenant_id,
        &found_document.id,
    )
    .await
    .map_err(|e| {
        (
            Status::InternalServerError,
            format!("Error reading the tally sessions: {e:?}"),
        )
    })?;
    let tally_session_id = bound_tally(
        input.tally_session_id.as_deref(),
        event_id.as_deref(),
        &listed,
        LEGACY_TALLY_POLICY,
    )
    .map_err(|error| {
        let status = match &error {
            TallyBindingError::InvalidId
            | TallyBindingError::NotTheDocuments(_) => Status::BadRequest,
            TallyBindingError::NotTheDocumentsEvent
            | TallyBindingError::ManyResultsEvents => Status::Forbidden,
        };
        (status, error.to_string())
    })?
    .map(|tally| tally.tally_session_id);

    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    let executer_username = claims
        .preferred_username
        .clone()
        .unwrap_or_else(|| executer_name.clone());

    let output_document_id: String = Uuid::new_v4().to_string();

    let celery_app = services.tasks.connect().await.map_err(|error| {
        (
            Status::InternalServerError,
            format!("The task queues are not available: {error:#}"),
        )
    })?;

    // Insert the task execution record
    let task_execution = services
        .ledger
        .post(
            &claims.hasura_claims.tenant_id,
            event_id.as_deref(),
            ETasksExecution::RENDER_DOCUMENT_PDF,
            &executer_name,
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Failed to insert task execution record: {error:?}"),
            )
        })?;

    let _task = celery_app
        .send_task(
            windmill::tasks::render_document_pdf::render_document_pdf::new(
                claims.hasura_claims.tenant_id.clone(),
                document_id.clone(),
                event_id.clone(),
                task_execution.clone(),
                Some(executer_username),
                output_document_id.clone(),
                tally_session_id,
            ),
        )
        .await
        .map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error publishing task render_document_pdf {e:?}"),
            )
        })?;

    Ok(Json(RenderDocumentPdfResponse {
        document_id: output_document_id,
        task_execution: task_execution.clone(),
    }))
}

////////////

#[derive(Serialize, Deserialize, Debug)]
pub struct GenerateTemplateResponse {
    pub document_id: String,
    /// Absent while a protected VVPAT waits for its signatures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_execution: Option<TasksExecution>,
    /// The request VVPAT waits for (meta#15669); the slips are generated
    /// when its last signature arrives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing_request: Option<SigningRequestSummary>,
}

#[instrument(skip(claims, services))]
#[post("/generate-template", format = "json", data = "<body>")]
pub async fn generate_template(
    claims: JwtClaims,
    body: Json<EGenerateTemplate>,
    services: &State<HarvestServices>,
) -> Result<Json<GenerateTemplateResponse>, Guarded<(Status, String)>> {
    let input = body.into_inner();
    info!("Generating report: {input:?}");
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::REPORT_READ],
    )?;

    let mut hasura_db_client: DbClient =
        services.databases.hasura().await.get().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error obtaining keycloak transaction: {e:?}"),
            )
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error obtaining hasura transaction: {e:?}"),
            )
        })?;

    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    let executer_username = claims
        .preferred_username
        .clone()
        .unwrap_or_else(|| executer_name.clone());

    let document_id: String = Uuid::new_v4().to_string();
    let celery_app = services.tasks.connect().await.map_err(|error| {
        (
            Status::InternalServerError,
            format!("The task queues are not available: {error:#}"),
        )
    })?;
    // VVPAT is the second type of ballot images (sequentech/meta#15669),
    // and a protected action: it may wait for the inspectors' signatures.
    let election_event_id = input.election_event_id().to_string();
    let outcome = windmill::services::signing::actions::vvpat::start(
        &hasura_transaction,
        &caller(&claims),
        &claims.hasura_claims.tenant_id,
        &input,
    )
    .await?;
    if let Some(summary) = waiting(outcome) {
        hasura_transaction.commit().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error committing the signing request: {e:?}"),
            )
        })?;
        return Ok(Json(GenerateTemplateResponse {
            document_id,
            task_execution: None,
            signing_request: Some(summary),
        }));
    }

    // Insert the task execution record
    let task_execution = services
        .ledger
        .post(
            &claims.hasura_claims.tenant_id,
            Some(&election_event_id),
            ETasksExecution::GENERATE_REPORT,
            &executer_name,
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Failed to insert task execution record: {error:?}"),
            )
        })?;

    let _task = celery_app
        .send_task(windmill::tasks::generate_template::generate_template::new(
            claims.hasura_claims.tenant_id.clone(),
            document_id.clone(),
            input,
            Some(task_execution.clone()),
            Some(executer_username),
        ))
        .await
        .map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error generating template: {e:?}"),
            )
        })?;

    Ok(Json(GenerateTemplateResponse {
        document_id: document_id,
        task_execution: Some(task_execution.clone()),
        signing_request: None,
    }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GenerateReportBody {
    pub report_id: String,
    pub tenant_id: String,
    pub report_mode: GenerateReportMode,
    pub election_event_id: Option<String>,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct GenerateReportResponse {
    pub document_id: String,
    pub encryption_policy: EReportEncryption,
    pub task_execution: TasksExecution,
}

#[instrument(skip(claims, services))]
#[post("/generate-report", format = "json", data = "<body>")]
pub async fn generate_report(
    claims: JwtClaims,
    body: Json<GenerateReportBody>,
    services: &State<HarvestServices>,
) -> Result<Json<GenerateReportResponse>, (Status, String)> {
    let input = body.into_inner();
    info!("Generating report: {input:?}");
    // The report is read in the tenant the request names, so that is the
    // tenant authorized; generating needs the mode's own permission, as the
    // Reports tab asks for it.
    let mode_permission = match input.report_mode {
        GenerateReportMode::REAL => Permissions::REPORT_GENERATE,
        GenerateReportMode::PREVIEW => Permissions::REPORT_PREVIEW,
    };
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![Permissions::REPORT_READ, mode_permission],
    )?;

    let mut hasura_db_client: DbClient =
        services.databases.hasura().await.get().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error obtaining keycloak transaction: {e:?}"),
            )
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error obtaining hasura transaction: {e:?}"),
            )
        })?;

    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    let executer_username = claims
        .preferred_username
        .clone()
        .unwrap_or_else(|| executer_name.clone());

    let document_id: String = Uuid::new_v4().to_string();
    let celery_app = services.tasks.connect().await.map_err(|error| {
        (
            Status::InternalServerError,
            format!("The task queues are not available: {error:#}"),
        )
    })?;
    let report = get_report_by_id(
        &hasura_transaction,
        &input.tenant_id,
        &input.report_id,
    )
    .await
    .map_err(|e| {
        (
            Status::InternalServerError,
            format!("Error getting report by id: {e:?}"),
        )
    })?
    .ok_or_else(|| (Status::NotFound, "Report not found".to_string()))?;
    // The task row is written under the event the request names.
    if input
        .election_event_id
        .as_ref()
        .is_some_and(|event| *event != report.election_event_id)
    {
        return Err((
            Status::BadRequest,
            "The report belongs to another election event".to_string(),
        ));
    }
    // Permission labels belong to the caller's own tenant: the elections are
    // looked up there. A super-admin acting on another tenant (the only
    // caller whose tenant can differ, see `authorize`) is therefore not
    // label-restricted, as on the other super-admin routes.
    authorize_election_permission_labels(
        &hasura_transaction,
        &claims,
        &report.election_event_id,
        report.election_id.as_ref().map(std::slice::from_ref),
    )
    .await?;
    let report_type =
        ReportType::from_str(&report.report_type).map_err(|error| {
            (Status::BadRequest, format!("Invalid report type: {error}"))
        })?;
    // The list of voters who voted names them: whoever generates it must
    // be allowed to read voters. Its preview draws sample voters.
    if report_type == ReportType::OV_WHO_VOTED
        && input.report_mode == GenerateReportMode::REAL
    {
        authorize(
            &claims,
            true,
            Some(report.tenant_id.clone()),
            vec![Permissions::VOTER_READ],
        )?;
    }
    if input.report_mode == GenerateReportMode::REAL {
        if let Some(refusal) = signed_generation_refusal(
            &hasura_transaction,
            &report,
            &report_type,
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error reading the report's signing rule: {error:?}"),
            )
        })? {
            return Err(refusal);
        }
    }
    let declared_secret_names =
        windmill::services::reports::template_renderer::get_declared_report_secret_attribute_names(
            &hasura_transaction,
            &report.tenant_id,
            &report.election_event_id,
            &report_type,
            report.election_id.as_deref(),
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error reading report template: {error:#}"),
            )
        })?;
    let may_read_secret_attributes = !declared_secret_names.is_empty();
    if may_read_secret_attributes {
        authorize(
            &claims,
            true,
            Some(report.tenant_id.clone()),
            vec![Permissions::VOTER_SECRET_ATTRIBUTE_READ],
        )?;
        let attribute_names: Vec<String> =
            declared_secret_names.iter().cloned().collect();
        services
            .electoral_log
            .voter_secret_attributes(
            &report.tenant_id,
            &report.election_event_id,
            &ElectoralLogAdminContext::from_claims(&claims),
            VoterSecretAttributeAction::Report,
            VoterSecretAttributeAudit {
                voter_id: None,
                voter_username: None,
                attribute_names: &attribute_names,
                document_id: None,
            },
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Failed to record the secret-attribute electoral-log entry: {error:#}"),
            )
        })?;
    }

    // Insert the task execution record
    let task_execution = services
        .ledger
        .post(
            &input.tenant_id,
            input.election_event_id.as_deref(),
            ETasksExecution::GENERATE_REPORT,
            &executer_name,
        )
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Failed to insert task execution record: {error:?}"),
            )
        })?;

    let _task = celery_app
        .send_task(windmill::tasks::generate_report::generate_report::new(
            report.clone(),
            document_id.clone(),
            input.report_mode.clone(),
            false,
            Some(task_execution.clone()),
            Some(executer_username),
            None,
            may_read_secret_attributes,
            Some(SigningCaller::from_claims(&claims)),
        ))
        .await
        .map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error generating report: {e:?}"),
            )
        })?;

    // A report is an export of the event's data: who asked for it is
    // logged once the task that makes it is queued (SW-F-0364).
    let change = audit::change(
        &claims,
        audit::target(
            &report.tenant_id,
            Some(report.election_event_id.as_str()),
        )?,
        AuditObject::new(
            "report",
            &report.id,
            Some(report.report_type.as_str()),
        ),
        AdminAction::Export,
    )
    .with_description(format!(
        "Requested the {} report ({:?})",
        report.report_type, input.report_mode
    ));
    audit::record(services, &change).await?;

    Ok(Json(GenerateReportResponse {
        document_id: document_id,
        encryption_policy: report.encryption_policy,
        task_execution: task_execution.clone(),
    }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct EncryptReportBody {
    election_event_id: String,
    report_id: Option<String>,
    password: SecretString,
}
#[derive(Serialize, Deserialize, Debug)]
pub struct ExportTemplateOutput {
    document_id: String,
    error_msg: Option<String>,
}

#[instrument(skip(claims, input, services))]
#[post("/encrypt-report", format = "json", data = "<input>")]
pub async fn encrypt_report_route(
    claims: jwt::JwtClaims,
    input: Json<EncryptReportBody>,
    services: &State<HarvestServices>,
) -> Result<Json<ExportTemplateOutput>, (Status, String)> {
    let body = input.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();

    authorize(
        &claims,
        true,
        Some(tenant_id.clone()),
        vec![Permissions::REPORT_WRITE],
    )?;

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    services
        .vault
        .check_report_password(
            &hasura_transaction,
            tenant_id,
            body.election_event_id.clone(),
            body.report_id.clone(),
            body.password.expose_secret().to_string(),
        )
        .await
        .map_err(|err| (Status::InternalServerError, err.to_string()))?;

    // The password is a secret: the entry says that it was set, and for
    // which report, never the password.
    let object = match body.report_id.as_deref() {
        Some(report_id) => AuditObject::new("report", report_id, None),
        None => audit::election_event(&body.election_event_id),
    };
    let change = audit::change(
        &claims,
        audit::target(
            &claims.hasura_claims.tenant_id,
            Some(body.election_event_id.as_str()),
        )?,
        object,
        AdminAction::Update,
    )
    .with_changes(vec![audit::secret_change("encryption_password")])
    .with_description(match body.report_id.as_deref() {
        Some(report_id) => {
            format!("Set the encryption password of report {report_id}")
        }
        None => {
            "Set the encryption password of the event's reports".to_string()
        }
    });
    audit_log::stage(&hasura_transaction, &change)
        .await
        .map_err(audit::queue_error)?;

    let document_id = Uuid::new_v4().to_string();

    let output = ExportTemplateOutput {
        document_id,
        error_msg: None,
    };

    hasura_transaction
        .commit()
        .await
        .map_err(|err| (Status::InternalServerError, err.to_string()))?;
    kick_audit_log_outbox();

    Ok(Json(output))
}

/// A server error saying what failed, then why.
fn server_error<E: std::fmt::Debug>(
    what: &'static str,
) -> impl FnOnce(E) -> (Status, String) {
    move |error| (Status::InternalServerError, format!("{what}: {error:?}"))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GenerateTransmissionReportBody {
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: Option<String>,
    pub tally_session_id: Option<String>,
}

/// The Transmission Report of an election (a Post) after its tally: one
/// page per area with its counts, the transmission status of each of its
/// destinations and its SBEI members. It uses the election's saved report,
/// when there is one, for its template.
#[instrument(skip(claims, services))]
#[post("/generate-transmission-report", format = "json", data = "<body>")]
pub async fn generate_transmission_report(
    claims: JwtClaims,
    body: Json<GenerateTransmissionReportBody>,
    services: &State<HarvestServices>,
) -> Result<Json<GenerateReportResponse>, (Status, String)> {
    let input = body.into_inner();
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![Permissions::TRANSMISSION_REPORT_GENERATE],
    )?;
    let election_id = input.election_id.clone().ok_or_else(|| {
        (
            Status::BadRequest,
            "The transmission report is generated for one election".to_string(),
        )
    })?;
    let tally_session_id = input.tally_session_id.clone().ok_or_else(|| {
        (
            Status::BadRequest,
            "Tally session id is required to generate transmission report"
                .to_string(),
        )
    })?;
    Uuid::parse_str(&election_id)
        .map_err(|_| (Status::BadRequest, "Invalid election id".to_string()))?;
    Uuid::parse_str(&tally_session_id).map_err(|_| {
        (Status::BadRequest, "Invalid tally session id".to_string())
    })?;

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(server_error("Error obtaining hasura client"))?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .map_err(server_error("Error obtaining hasura transaction"))?;
    authorize_election_permission_labels(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        Some(std::slice::from_ref(&election_id)),
    )
    .await?;
    let tally_session = get_tally_session_by_id_if_exist(
        &hasura_transaction,
        &input.tenant_id,
        &input.election_event_id,
        &tally_session_id,
    )
    .await
    .map_err(server_error("Error reading the tally session"))?
    .ok_or_else(|| {
        (
            Status::NotFound,
            format!("Tally session {tally_session_id} not found"),
        )
    })?;
    if !tally_session
        .election_ids
        .as_ref()
        .is_some_and(|ids| ids.contains(&election_id))
    {
        return Err((
            Status::BadRequest,
            format!(
                "Tally session {tally_session_id} does not count election {election_id}"
            ),
        ));
    }

    let report = get_report_by_type(
        &hasura_transaction,
        &input.tenant_id,
        &input.election_event_id,
        &ReportType::TRANSMISSION_REPORT.to_string(),
        &input.election_id,
    )
    .await
    .map_err(server_error("Error getting report by type"))?
    .unwrap_or_else(|| Report {
        id: Uuid::new_v4().to_string(),
        election_event_id: input.election_event_id.clone(),
        tenant_id: input.tenant_id.clone(),
        election_id: input.election_id.clone(),
        report_type: ReportType::TRANSMISSION_REPORT.to_string(),
        template_alias: None,
        encryption_policy: EReportEncryption::Unencrypted,
        cron_config: None,
        created_at: chrono::Utc::now(),
        permission_label: None,
        copies: None,
        output_formats: None,
    });

    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());
    let executer_username = claims
        .preferred_username
        .clone()
        .unwrap_or_else(|| executer_name.clone());
    let celery_app = services.tasks.connect().await.map_err(|error| {
        (
            Status::InternalServerError,
            format!("The task queues are not available: {error:#}"),
        )
    })?;
    let task_execution = services
        .ledger
        .post(
            &input.tenant_id,
            Some(input.election_event_id.as_str()),
            ETasksExecution::GENERATE_TRANSMISSION_REPORT,
            &executer_name,
        )
        .await
        .map_err(server_error("Failed to insert task execution record"))?;

    let document_id: String = Uuid::new_v4().to_string();
    celery_app
        .send_task(windmill::tasks::generate_report::generate_report::new(
            report.clone(),
            document_id.clone(),
            GenerateReportMode::REAL,
            false,
            Some(task_execution.clone()),
            Some(executer_username),
            Some(tally_session_id),
            false,
            Some(SigningCaller::from_claims(&claims)),
        ))
        .await
        .map_err(|e| {
            (
                Status::InternalServerError,
                format!("Error generating report: {e:?}"),
            )
        })?;

    let change = audit::change(
        &claims,
        audit::target(
            &input.tenant_id,
            Some(input.election_event_id.as_str()),
        )?,
        AuditObject::new(
            "report",
            &report.id,
            Some(report.report_type.as_str()),
        ),
        AdminAction::Export,
    )
    .with_description(format!(
        "Requested the {} report of election {election_id}",
        report.report_type
    ));
    audit::record(services, &change).await?;

    Ok(Json(GenerateReportResponse {
        document_id,
        encryption_policy: report.encryption_policy,
        task_execution,
    }))
}

#[cfg(test)]
#[path = "../../tests/support/report_routes.rs"]
mod route_tests;

/// Why a real report can't be generated here while its action needs
/// signatures: the election returns and the initialization report are
/// produced and signed by the tally, and a held report is a Post's.
async fn signed_generation_refusal(
    hasura_transaction: &deadpool_postgres::Transaction<'_>,
    report: &windmill::postgres::reports::Report,
    report_type: &ReportType,
) -> anyhow::Result<Option<(Status, String)>> {
    use windmill::services::signing::guard::effective_rule;
    use windmill::services::signing::pdf::{
        report_signing_action, tally_signing_action,
    };
    let required = |action| async move {
        let tenant_id = Uuid::parse_str(&report.tenant_id)?;
        let election_event_id = Uuid::parse_str(&report.election_event_id)?;
        anyhow::Ok(
            effective_rule(
                hasura_transaction,
                tenant_id,
                election_event_id,
                action,
            )
            .await?
            .is_required(),
        )
    };
    if let Some(action) = tally_signing_action(report_type) {
        if required(action).await? {
            return Ok(Some((
                Status::Conflict,
                "This report needs signatures: the tally produces it for each Post, to be signed there."
                    .into(),
            )));
        }
    }
    if let Some(action) = report_signing_action(report_type) {
        if report.election_id.is_none() && required(action).await? {
            return Ok(Some((
                Status::BadRequest,
                "This report needs signatures: generate it for a Post.".into(),
            )));
        }
    }
    Ok(None)
}

#[derive(Debug, Deserialize)]
pub struct HeldReportRequestsInput {
    election_event_id: String,
}

#[derive(Debug, Serialize)]
pub struct HeldReportRequestsOutput {
    requests: Vec<HeldReportRequest>,
}

/// Safe request links for Reports and Tally, and the tally of a released
/// report. The tenant, action permissions and Post labels are enforced by
/// the same authenticated caller as the request panel.
#[instrument(skip(claims, services, body))]
#[post("/signing-reports/requests", format = "json", data = "<body>")]
pub async fn signing_held_report_requests(
    claims: JwtClaims,
    services: &State<HarvestServices>,
    body: Json<HeldReportRequestsInput>,
) -> SigningReply<HeldReportRequestsOutput> {
    crate::services::signing_http::authorize_403(
        &claims,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![],
    )?;
    let caller = SigningCaller::from_claims(&claims);
    if !reads_report_requests(&caller) {
        return Err(signing_failure(SigningError::Forbidden(
            "Reading it needs a report or signing request permission.".into(),
        )));
    }
    let tenant_id =
        Uuid::parse_str(&claims.hasura_claims.tenant_id).map_err(|_| {
            SigningFailure::new(
                Status::Unauthorized,
                crate::services::signing_http::SigningErrorCode::Unauthorized,
                "The token's tenant is not a UUID.",
            )
        })?;
    let election_event_id =
        Uuid::parse_str(&body.election_event_id).map_err(|_| {
            SigningFailure::invalid("election_event_id is not a UUID")
        })?;
    let mut client = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(SigningFailure::internal)?;
    let transaction = client
        .transaction()
        .await
        .map_err(SigningFailure::internal)?;
    let requests = held_report_requests(
        &transaction,
        &caller,
        tenant_id,
        election_event_id,
    )
    .await
    .map_err(signing_failure)?;
    Ok(Json(HeldReportRequestsOutput { requests }))
}
