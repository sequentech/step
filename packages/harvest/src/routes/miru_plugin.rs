// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::authorization::{
    authorize, authorize_election_permission_labels,
};
use crate::services::dependencies::HarvestServices;
use crate::services::signing_gate::Guarded;
use crate::services::signing_http::{
    SigningError as SigningFailure, SigningErrorCode,
};
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::services::jwt;
use sequent_core::types::hasura::core::{
    Area, Election, ElectionEvent, TallySession, TasksExecution,
};
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::{info, instrument};
use uuid::Uuid;
use windmill::postgres::area::get_areas_by_election_id;
use windmill::postgres::election::get_election_by_id;
use windmill::postgres::election_event::get_election_event_by_id;
use windmill::postgres::tally_session::get_tally_session_by_id_if_exist;
use windmill::services::consolidation::download_log::{
    record_transmission_download as windmill_record_download, DownloadRefusal,
    Downloader, RecordedDownload, TransmissionDownload,
};
use windmill::services::consolidation::send_transmission_package_service::SendRefusal;
use windmill::services::signing::actions::transmission::TransmissionRefusal;
use windmill::services::signing::operational_policy::require_legacy_signing;
use windmill::services::signing::SigningCaller;
use windmill::services::tasks_execution::*;
use windmill::tasks::miru_plugin_tasks::upload_signature_task;
use windmill::types::tasks::ETasksExecution;
use windmill::{
    services::{
        celery_app::get_celery_app,
        consolidation::send_transmission_package_service::signed_transmission_refusal,
        consolidation::transmission_readiness::{
            live_record_problems, readiness_error,
        },
        consolidation::upload_signature_service::upload_transmission_package_signature_service,
    },
    tasks::miru_plugin_tasks::{
        create_transmission_package_task, send_transmission_package_task,
    },
};

#[derive(Serialize, Deserialize, Debug)]
pub struct CreateTransmissionPackageInput {
    election_event_id: String,
    election_id: String,
    area_id: String,
    tally_session_id: String,
    force: bool,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct CreateTransmissionPackageOutput {
    task_execution: Option<TasksExecution>,
    error_msg: Option<String>,
}

/// The one refusal for a package outside the caller's exact scope: another
/// Post's (or another event's) election, area or tally session is neither
/// confirmed nor described.
const PACKAGE_REFUSED: &str =
    "You can't create a transmission package for this Post and tally.";

fn package_refused() -> (Status, String) {
    (Status::Forbidden, PACKAGE_REFUSED.to_string())
}

/// Whether the tally session counted the election and, when it lists its
/// areas, the area.
fn tally_covers(
    tally: &TallySession,
    election_id: &str,
    area_id: &str,
) -> bool {
    let has = |ids: &Option<Vec<String>>, id: &str| match ids {
        Some(ids) => ids.iter().any(|x| x == id),
        None => false,
    };
    has(&tally.election_ids, election_id)
        && (tally.area_ids.is_none() || has(&tally.area_ids, area_id))
}

/// The exact scope of a package, before anything is recorded or read: the
/// election, the area and the tally session belong to the event, the area
/// to the election, the tally session counted both, and the caller's Post
/// labels allow the election. Any mismatch is the same refusal.
async fn authorize_package_scope(
    claims: &jwt::JwtClaims,
    services: &HarvestServices,
    body: &CreateTransmissionPackageInput,
) -> Result<(ElectionEvent, Election, Area), (Status, String)> {
    let scope_error = || {
        (
            Status::InternalServerError,
            "The package's scope could not be checked".to_string(),
        )
    };
    let tenant_id = &claims.hasura_claims.tenant_id;
    let event_id = &body.election_event_id;
    let mut client = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|_| scope_error())?;
    let tx = client.transaction().await.map_err(|_| scope_error())?;
    let election =
        get_election_by_id(&tx, tenant_id, event_id, &body.election_id)
            .await
            .map_err(|_| scope_error())?
            .ok_or_else(package_refused)?;
    let areas =
        get_areas_by_election_id(&tx, tenant_id, event_id, &body.election_id)
            .await
            .map_err(|_| scope_error())?;
    let area_id = body.area_id.as_str();
    let area = areas
        .into_iter()
        .find(|area| area.id == area_id)
        .ok_or_else(package_refused)?;
    let tally = get_tally_session_by_id_if_exist(
        &tx,
        tenant_id,
        event_id,
        &body.tally_session_id,
    )
    .await
    .map_err(|_| scope_error())?
    .ok_or_else(package_refused)?;
    if !tally_covers(&tally, &body.election_id, &body.area_id) {
        return Err(package_refused());
    }
    let post = [body.election_id.clone()];
    authorize_election_permission_labels(&tx, claims, event_id, Some(&post))
        .await
        .map_err(|(status, _)| match status {
            status if status == Status::Forbidden => package_refused(),
            _ => scope_error(),
        })?;
    let event = get_election_event_by_id(&tx, tenant_id, event_id)
        .await
        .map_err(|_| scope_error())?;
    Ok((event, election, area))
}

#[instrument(skip(claims, services))]
#[post("/miru/create-transmission-package", format = "json", data = "<input>")]
pub async fn create_transmission_package(
    claims: jwt::JwtClaims,
    input: Json<CreateTransmissionPackageInput>,
    services: &State<HarvestServices>,
) -> Result<Json<CreateTransmissionPackageOutput>, (Status, String)> {
    let body = input.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let election_event_id = body.election_event_id.clone();
    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    // The permission, then the exact Post scope, before the task is
    // recorded or the tally archive is read: a refused caller learns
    // nothing of another Post's records or of why its package fails.
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::MIRU_CREATE],
    )?;
    let (event, election, area) =
        authorize_package_scope(&claims, services, &body).await?;
    // The live records' MIRU fields, for the caller the Post's scope
    // allows: every problem now, before a task that would fail on them.
    // The contests and candidates of the completed tally are checked by
    // the task.
    let problems = live_record_problems(&event, &election, &area);
    if let Some(message) = readiness_error(&problems) {
        return Ok(Json(CreateTransmissionPackageOutput {
            task_execution: None,
            error_msg: Some(message),
        }));
    }

    // Insert the task execution record
    let task_execution = post(
        &tenant_id,
        Some(&election_event_id),
        ETasksExecution::CREATE_TRANSMISSION_PACKAGE,
        &executer_name,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to insert task execution record: {error:?}"),
        )
    })?;

    let celery_app = get_celery_app().await;
    let celery_task = match celery_app
        .send_task(create_transmission_package_task::new(
            tenant_id,
            body.election_id.clone(),
            body.area_id.clone(),
            body.tally_session_id.clone(),
            body.force,
            task_execution.clone(),
            Some(SigningCaller::from_claims(&claims)),
        ))
        .await
    {
        Ok(celery_task) => celery_task,
        Err(err) => {
            return Ok(Json(CreateTransmissionPackageOutput {
                    error_msg: Some(format!(
                        "Error sending create_transmission_package_task task: ${err}"
                    )),
                    task_execution: Some(task_execution.clone()),
                }));
        }
    };

    info!(
        "Sent create_transmission_package_task task {}",
        task_execution.id
    );

    let output = CreateTransmissionPackageOutput {
        error_msg: None,
        task_execution: Some(task_execution.clone()),
    };

    Ok(Json(output))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SendTransmissionPackageInput {
    election_id: String,
    area_id: String,
    tally_session_id: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SendTransmissionPackageOutput {}

#[instrument(skip(claims))]
#[post("/miru/send-transmission-package", format = "json", data = "<input>")]
pub async fn send_transmission_package(
    claims: jwt::JwtClaims,
    input: Json<SendTransmissionPackageInput>,
) -> Result<Json<SendTransmissionPackageOutput>, Guarded<(Status, String)>> {
    let body = input.into_inner();
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::MIRU_SEND],
    )?;
    // A package that needs signatures is sent once its signing request ran;
    // the person sending sees why not.
    if let Some(refusal) = signed_transmission_refusal(
        &claims.hasura_claims.tenant_id,
        &body.election_id,
        &body.area_id,
        &body.tally_session_id,
    )
    .await
    .map_err(SigningFailure::internal)?
    {
        return Err(send_refusal(&refusal).into());
    }
    let celery_app = get_celery_app().await;
    let task = celery_app
        .send_task(send_transmission_package_task::new(
            claims.hasura_claims.tenant_id.clone(),
            body.election_id.clone(),
            body.area_id.clone(),
            body.tally_session_id.clone(),
        ))
        .await
        .map_err(|error| {
            (
                Status::InternalServerError,
                format!("Error sending send_transmission_package_task task: {error:?}"),
            )
        })?;
    info!("Sent send_transmission_package_task task {}", task.task_id);

    Ok(Json(SendTransmissionPackageOutput {}))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct UploadSignatureInput {
    election_id: String,
    area_id: String,
    tally_session_id: String,
    document_id: String,
    password: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct UploadSignatureOutput {}

#[instrument(skip(claims, input, services))]
#[post("/miru/upload-signature", format = "json", data = "<input>")]
pub async fn upload_signature(
    claims: jwt::JwtClaims,
    input: Json<UploadSignatureInput>,
    services: &State<HarvestServices>,
) -> Result<Json<UploadSignatureOutput>, Guarded<(Status, String)>> {
    let body = input.into_inner();
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::MIRU_SIGN],
    )?;

    {
        let tenant = Uuid::parse_str(&claims.hasura_claims.tenant_id)
            .map_err(|_| SigningFailure::forbidden("Invalid tenant."))?;
        let mut client = services
            .databases
            .hasura()
            .await
            .get()
            .await
            .map_err(SigningFailure::internal)?;
        let policy_tx = client
            .transaction()
            .await
            .map_err(SigningFailure::internal)?;
        require_legacy_signing(&policy_tx, tenant)
            .await
            .map_err(|error| SigningFailure::forbidden(error.to_string()))?;
    }

    let Some(username) = claims.preferred_username.clone() else {
        return Err((
            Status::InternalServerError,
            "missing username in claims".to_string(),
        )
            .into());
    };

    upload_signature_task(
        claims.hasura_claims.tenant_id.clone(),
        body.election_id.clone(),
        body.area_id.clone(),
        body.tally_session_id.clone(),
        username,
        body.document_id.clone(),
        body.password.clone(),
    )
    .await
    .map_err(|err| -> Guarded<(Status, String)> {
        // A package signed through its signing request takes no upload.
        match err.downcast_ref::<TransmissionRefusal>() {
            Some(refusal) => transmission_failure(refusal).into(),
            None => (
                Status::InternalServerError,
                format!("Error creating signature {}", err),
            )
                .into(),
        }
    })?;

    Ok(Json(UploadSignatureOutput {}))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RecordTransmissionDownloadInput {
    election_event_id: String,
    election_id: String,
    area_id: String,
    tally_session_id: String,
    document_id: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RecordTransmissionDownloadOutput {
    pub(crate) file_name: String,
    pub(crate) sha256: String,
}

/// Records a download of a transmission package's file before the browser
/// fetches it: the package's log line and the election event log's entry.
#[instrument(skip(claims))]
#[post("/miru/record-download", format = "json", data = "<input>")]
pub async fn record_transmission_download(
    claims: jwt::JwtClaims,
    input: Json<RecordTransmissionDownloadInput>,
) -> Result<Json<RecordTransmissionDownloadOutput>, (Status, String)> {
    let body = input.into_inner();
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::MIRU_DOWNLOAD],
    )?;
    let user_id = claims.hasura_claims.user_id.clone();
    let downloader = Downloader {
        name: claims
            .name
            .clone()
            .or_else(|| claims.preferred_username.clone())
            .unwrap_or_else(|| user_id.clone()),
        username: claims.preferred_username.clone(),
        user_id,
    };
    let download = TransmissionDownload {
        tenant_id: claims.hasura_claims.tenant_id.clone(),
        election_event_id: body.election_event_id,
        election_id: body.election_id,
        area_id: body.area_id,
        tally_session_id: body.tally_session_id,
        document_id: body.document_id,
    };
    recorded_download_reply(
        windmill_record_download(&download, &downloader).await,
    )
}

/// The route's answer to a download's record: the file's name and SHA-256,
/// 404 when it is not a file of the package, 500 when it can't be recorded.
pub(crate) fn recorded_download_reply(
    recorded: anyhow::Result<
        std::result::Result<RecordedDownload, DownloadRefusal>,
    >,
) -> Result<Json<RecordTransmissionDownloadOutput>, (Status, String)> {
    match recorded {
        Ok(Ok(recorded)) => Ok(Json(RecordTransmissionDownloadOutput {
            file_name: recorded.file_name,
            sha256: recorded.sha256,
        })),
        Ok(Err(refusal)) => Err((Status::NotFound, refusal.to_string())),
        Err(error) => Err((
            Status::InternalServerError,
            format!("Error recording the download: {error:?}"),
        )),
    }
}

/// A transmission refusal in the signing contract's error shape.
pub(crate) fn transmission_failure(
    refusal: &TransmissionRefusal,
) -> SigningFailure {
    match refusal {
        TransmissionRefusal::NotSigned { status, .. } => {
            let failure = SigningFailure::new(
                Status::Conflict,
                SigningErrorCode::SigningRequired,
                refusal.to_string(),
            );
            match status {
                Some(status) => failure.with("status", status.to_string()),
                None => failure,
            }
        }
        TransmissionRefusal::NotTheSignedPackage { .. } => {
            SigningFailure::conflict(refusal.to_string())
        }
        TransmissionRefusal::SignaturesShort(_) => SigningFailure::new(
            Status::Conflict,
            SigningErrorCode::SignaturesShort,
            refusal.to_string(),
        ),
        TransmissionRefusal::SignedByRequest => SigningFailure::new(
            Status::Conflict,
            SigningErrorCode::SigningRequired,
            refusal.to_string(),
        ),
    }
}

/// Why a send is not queued, in the signing contract's error shape.
pub(crate) fn send_refusal(refusal: &SendRefusal) -> SigningFailure {
    match refusal {
        SendRefusal::NoTallySession => {
            SigningFailure::not_found("There is no such tally session.")
        }
        SendRefusal::ManualReceiptOnly => SigningFailure::conflict(
            "Every destination of this package receives it by hand: download it and hand it over.",
        ),
        SendRefusal::Refused(refusal) => transmission_failure(refusal),
    }
}

#[cfg(test)]
mod package_scope_tests {
    use super::*;
    use serde_json::json;

    fn tally(
        elections: Option<&[&str]>,
        areas: Option<&[&str]>,
    ) -> TallySession {
        serde_json::from_value(json!({
            "id": "tally", "tenant_id": "t", "election_event_id": "e",
            "is_execution_completed": true, "keys_ceremony_id": "k",
            "threshold": 2,
            "election_ids": elections, "area_ids": areas,
        }))
        .unwrap()
    }

    #[test]
    fn a_package_needs_a_tally_that_counted_its_election_and_area() {
        let counted = tally(Some(&["post-a"]), Some(&["area-a"]));
        assert!(tally_covers(&counted, "post-a", "area-a"));
        // Another Post, another area, or a tally that names no election.
        assert!(!tally_covers(&counted, "post-b", "area-a"));
        assert!(!tally_covers(&counted, "post-a", "area-b"));
        assert!(!tally_covers(&tally(None, None), "post-a", "area-a"));
        // A tally that doesn't list its areas counted all of them.
        let unlisted = tally(Some(&["post-a"]), None);
        assert!(tally_covers(&unlisted, "post-a", "x"));
    }

    #[test]
    fn a_refusal_says_nothing_about_the_records() {
        let (status, message) = package_refused();
        assert_eq!(status, Status::Forbidden);
        assert_eq!(message, PACKAGE_REFUSED);
        assert!(!message.contains("annotation"));
    }
}
