// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::routes::keys_ceremony::{
    custody_proof_failure, finish_custody_proof_step,
};
use crate::services::audit;
use crate::services::authorization::{
    authorize, authorize_election_permission_labels,
    authorize_tally_custody_permission_labels,
    authorize_tally_session_permission_labels,
};
use crate::services::dependencies::HarvestServices;
use crate::services::signing_gate::{caller, waiting, Guarded};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use anyhow::{anyhow, Result};
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::services::jwt::decode_permission_labels;
use sequent_core::types::ceremonies::TallyExecutionStatus;
use sequent_core::types::ceremonies::TallyResolution;
use sequent_core::types::ceremonies::TallyType;
use sequent_core::types::permissions::Permissions;
use sequent_core::{
    services::jwt::JwtClaims, types::hasura::core::TallySessionConfiguration,
};
use serde::{Deserialize, Serialize};
use tracing::{event, instrument, Level};
use uuid::Uuid;
use windmill::postgres::tally_session::get_tally_session_by_id;
use windmill::services::ceremonies::tally_ceremony::{self};
use windmill::services::ceremonies::tally_resolution::{
    self, ResolutionSubmission, ResolutionSubmissionNotPermitted,
};
use windmill::services::ceremonies::tally_validation::TallyValidationError;
use windmill::services::providers::transactions_provider::provide_hasura_transaction;
use windmill::services::signing::actions::initialize::gate_tally_creation;
use windmill::services::signing::custody_proofs::{
    take_custody_proof_step, CustodyProofInput, CustodyProofKind,
    TallyCustodyProof,
};
use windmill::services::signing::guard::SigningRequestSummary;
use windmill::services::signing::SigningCaller;
use windmill::tasks::execute_tally_session::execute_tally_session;
use windmill::tasks::signing_log_outbox::kick_signing_log_outbox;

fn tally_response_error((status, message): (Status, String)) -> JsonError {
    let code = if status == Status::BadRequest {
        ErrorCode::TallyValidation
    } else if status == Status::Unauthorized || status == Status::Forbidden {
        ErrorCode::Unauthorized
    } else {
        tracing::error!("Tally request failed: {message}");
        return ErrorResponse::new(
            status,
            "Could not complete the tally operation.",
            ErrorCode::InternalServerError,
        );
    };
    ErrorResponse::new(status, &message, code)
}

/// Kinds of tie-break submission the caller may make. Changing a decision on
/// a completed tally recounts it, so it also needs the recount permission.
fn permitted_resolution_submissions(
    claims: &JwtClaims,
) -> Vec<ResolutionSubmission> {
    let mut permitted = vec![ResolutionSubmission::ResumePausedTally];
    if authorize(
        claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TALLY_RECOUNT_EXECUTE],
    )
    .is_ok()
    {
        permitted.push(ResolutionSubmission::RecountCompletedTally);
    }
    permitted
}

fn tally_resolution_error(error: anyhow::Error) -> (Status, String) {
    if error
        .downcast_ref::<ResolutionSubmissionNotPermitted>()
        .is_some()
    {
        (Status::Unauthorized, error.to_string())
    } else {
        tally_service_error(error)
    }
}

fn tally_service_error(error: anyhow::Error) -> (Status, String) {
    if let Some(validation) = error.downcast_ref::<TallyValidationError>() {
        (Status::BadRequest, validation.to_string())
    } else {
        tracing::error!("Tally operation failed: {error:?}");
        (
            Status::InternalServerError,
            "Could not complete the tally operation.".into(),
        )
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct CreateTallyCeremonyInput {
    election_event_id: String,
    election_ids: Vec<String>,
    configuration: Option<TallySessionConfiguration>,
    tally_type: String,
    /// The countries an initialization report covers when a Post is
    /// initialized country by country; absent for the whole Posts.
    #[serde(default)]
    area_ids: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct CreateTallyCeremonyOutput {
    tally_session_id: String,
}

/// What `/create-tally-ceremony` answers: the new session, or the signing
/// request while initializing voting waits for signatures.
#[derive(Serialize, Debug)]
pub struct CreateTallyOutput {
    tally_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signing_request: Option<SigningRequestSummary>,
}

// The main function to start a key ceremony
#[instrument(skip(claims, services))]
#[post("/create-tally-ceremony", format = "json", data = "<body>")]
pub async fn create_tally_ceremony(
    body: Json<CreateTallyCeremonyInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<CreateTallyOutput>, Guarded<JsonError>> {
    create_tally_ceremony_response(body, claims, services)
        .await
        .map_err(|error| error.map_route(tally_response_error))
}

async fn create_tally_ceremony_response(
    body: Json<CreateTallyCeremonyInput>,
    claims: JwtClaims,
    services: &HarvestServices,
) -> Result<Json<CreateTallyOutput>, Guarded<(Status, String)>> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::ADMIN_CEREMONY],
    )?;
    let input = body.into_inner();
    let tenant_id: String = claims.hasura_claims.tenant_id.clone();
    let user_id = claims.clone().hasura_claims.user_id;
    let username = claims
        .clone()
        .preferred_username
        .unwrap_or(claims.name.clone().unwrap_or_else(|| user_id.clone()));
    let permission_labels = decode_permission_labels(&claims);

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error getting hasura db pool: {err}"),
            )
        })?;

    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error starting hasura transaction: {err}"),
            )
        })?;
    audit::act_for(&hasura_transaction, &claims).await?;

    // Initializing voting may need signatures first.
    let outcome = gate_tally_creation(
        &hasura_transaction,
        &caller(&claims),
        &tenant_id,
        &input.election_event_id,
        &input.election_ids,
        &input.tally_type,
        input.configuration.is_some(),
        input.area_ids.as_deref(),
    )
    .await?;
    if let Some(signing_request) = waiting(outcome) {
        hasura_transaction.commit().await.map_err(|err| {
            (Status::InternalServerError, format!("Commit failed: {err}"))
        })?;
        windmill::tasks::audit_log_outbox::kick_audit_log_outbox();
        kick_signing_log_outbox();
        return Ok(Json(CreateTallyOutput {
            tally_session_id: None,
            signing_request: Some(signing_request),
        }));
    }

    let tally_session_id = tally_ceremony::create_tally_ceremony(
        &hasura_transaction,
        tenant_id,
        &user_id,
        input.election_event_id.clone(),
        input.election_ids,
        input.configuration,
        input.tally_type.clone(),
        &permission_labels,
        username,
        input.area_ids,
    )
    .await
    .map_err(tally_service_error)?;

    let _commit = hasura_transaction.commit().await.map_err(|err| {
        (Status::InternalServerError, format!("Commit failed: {err}"))
    })?;
    windmill::tasks::audit_log_outbox::kick_audit_log_outbox();
    event!(
        Level::INFO,
        "Created Tally Ceremony, type={}, electionEventId={}, tallySessionId={}",
        input.tally_type,
        input.election_event_id,
        tally_session_id,
    );

    Ok(Json(CreateTallyOutput {
        tally_session_id: Some(tally_session_id),
        signing_request: None,
    }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct UpdateTallyCeremonyInput {
    election_event_id: String,
    tally_session_id: String,
    status: TallyExecutionStatus,
}

#[instrument(skip(claims, services))]
#[post("/update-tally-ceremony", format = "json", data = "<body>")]
pub async fn update_tally_ceremony(
    body: Json<UpdateTallyCeremonyInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<CreateTallyCeremonyOutput>, JsonError> {
    update_tally_ceremony_response(body, claims, services)
        .await
        .map_err(tally_response_error)
}

async fn update_tally_ceremony_response(
    body: Json<UpdateTallyCeremonyInput>,
    claims: JwtClaims,
    services: &HarvestServices,
) -> Result<Json<CreateTallyCeremonyOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::ADMIN_CEREMONY],
    )?;
    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();

    let user_id = claims.clone().hasura_claims.user_id;
    let username = claims
        .clone()
        .preferred_username
        .unwrap_or(claims.name.clone().unwrap_or_else(|| user_id.clone()));

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error getting hasura db pool: {err}"),
            )
        })?;

    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error starting hasura transaction: {err}"),
            )
        })?;
    audit::act_for(&hasura_transaction, &claims).await?;

    let tally_session = get_tally_session_by_id(
        &hasura_transaction,
        &tenant_id,
        &input.election_event_id,
        &input.tally_session_id,
    )
    .await
    .map_err(|_| {
        (
            Status::InternalServerError,
            format!(
                "Could not find tally session by id {}",
                input.election_event_id
            ),
        )
    })?;
    authorize_election_permission_labels(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        tally_session.election_ids.as_deref(),
    )
    .await?;
    tally_ceremony::update_tally_ceremony(
        &hasura_transaction,
        tenant_id,
        input.election_event_id.clone(),
        tally_session.clone(),
        input.status.clone(),
        user_id.clone(),
        username.clone(),
    )
    .await
    .map_err(tally_service_error)?;

    hasura_transaction.commit().await.map_err(|err| {
        (Status::InternalServerError, format!("Commit failed: {err}"))
    })?;
    windmill::tasks::audit_log_outbox::kick_audit_log_outbox();

    Ok(Json(CreateTallyCeremonyOutput {
        tally_session_id: input.tally_session_id.clone(),
    }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RecountTallySessionInput {
    election_event_id: String,
    tally_session_id: String,
}

#[instrument(skip(claims, services))]
#[post("/recount-tally-session", format = "json", data = "<body>")]
pub async fn recount_tally_session(
    body: Json<RecountTallySessionInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<CreateTallyCeremonyOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TALLY_RECOUNT_EXECUTE],
    )?;

    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error getting hasura db pool: {err}"),
            )
        })?;

    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error starting hasura transaction: {err}"),
            )
        })?;
    audit::act_for(&hasura_transaction, &claims).await?;

    let tally_session = get_tally_session_by_id(
        &hasura_transaction,
        &tenant_id,
        &input.election_event_id,
        &input.tally_session_id,
    )
    .await
    .map_err(|_| {
        (
            Status::NotFound,
            format!(
                "Could not find tally session by id {}",
                input.tally_session_id
            ),
        )
    })?;
    authorize_election_permission_labels(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        tally_session.election_ids.as_deref(),
    )
    .await?;

    if tally_session.execution_status.as_deref()
        != Some(TallyExecutionStatus::SUCCESS.to_string().as_str())
        || !tally_session.is_execution_completed
    {
        return Err((
            Status::BadRequest,
            "Only completed tally sessions can be recounted".to_string(),
        ));
    }

    let election_ids = tally_session.election_ids.clone().unwrap_or_default();
    let recount_started = tally_ceremony::begin_tally_session_recount(
        &hasura_transaction,
        &tenant_id,
        &input.election_event_id,
        &input.tally_session_id,
        &election_ids,
    )
    .await
    .map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error starting tally session recount: {err:?}"),
        )
    })?;
    if !recount_started {
        return Err((
            Status::Conflict,
            "Only a completed tally session with execution history can be recounted".to_string(),
        ));
    }

    hasura_transaction.commit().await.map_err(|err| {
        (Status::InternalServerError, format!("Commit failed: {err}"))
    })?;
    windmill::tasks::audit_log_outbox::kick_audit_log_outbox();

    let task = services
        .tasks
        .send_task(execute_tally_session::new(
            tenant_id.clone(),
            input.election_event_id.clone(),
            input.tally_session_id.clone(),
            tally_session.tally_type.clone(),
            tally_session.election_ids.clone(),
            true, // force_new_results_id: manual recount always produces a fresh results event
        ))
        .await;

    match task {
        Ok(_) => event!(
            Level::INFO,
            "Sent recount tally task for election_event_id={}, tally_session_id={}",
            input.election_event_id,
            input.tally_session_id,
        ),
        Err(err) => event!(
            Level::ERROR,
            "Recount request is durable but its immediate task nudge failed for \
             election_event_id={}, tally_session_id={}; process_board will retry: {err:?}",
            input.election_event_id,
            input.tally_session_id,
        ),
    }

    Ok(Json(CreateTallyCeremonyOutput {
        tally_session_id: input.tally_session_id,
    }))
}

////////////////////////////////////////////////////////////////////////////////
/// Endpoint: /authorize-tally-custody
////////////////////////////////////////////////////////////////////////////////

#[derive(Serialize, Deserialize)]
pub struct AuthorizeTallyCustodyInput {
    election_event_id: String,
    custody_proof_json: String,
    tally_session_id: String,
    /// The SHA-256 the browser computed of the custody proof.
    #[serde(default)]
    custody_proof_sha256: Option<String>,
    /// The trustee's completed signing request, when the step needs it.
    #[serde(default)]
    signing_request_id: Option<Uuid>,
}

#[derive(Serialize, Debug)]
pub struct AuthorizeTallyCustodyOutput {
    /// Whether the custody proof is the trustee's.
    is_valid: bool,
    /// The request the trustee signs before the custody proof is contributed.
    signing_request: Option<SigningRequestSummary>,
}

// The main function to restore the private key
#[instrument(skip(body, claims, services))]
#[post("/authorize-tally-custody", format = "json", data = "<body>")]
pub async fn authorize_tally_custody(
    body: Json<AuthorizeTallyCustodyInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<AuthorizeTallyCustodyOutput>, Guarded<(Status, String)>> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TRUSTEE_CEREMONY],
    )?;
    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error getting hasura db pool: {err}"),
            )
        })?;

    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error starting hasura transaction: {err}"),
            )
        })?;
    audit::act_for(&hasura_transaction, &claims).await?;

    authorize_tally_custody_permission_labels(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        &input.tally_session_id,
    )
    .await?;

    let outcome = take_custody_proof_step(
        &hasura_transaction,
        &SigningCaller::from_claims(&claims),
        &TallyCustodyProof {
            claims: &claims,
            tenant_id: &tenant_id,
            election_event_id: &input.election_event_id,
            tally_session_id: &input.tally_session_id,
        },
        &CustodyProofInput {
            tenant_id: &tenant_id,
            election_event_id: &input.election_event_id,
            kind: CustodyProofKind::Contribute,
            target_id: &input.tally_session_id,
            custody_proof: &input.custody_proof_json,
            custody_proof_sha256: input.custody_proof_sha256.as_deref(),
            signing_request_id: input.signing_request_id,
        },
    )
    .await
    .map_err(custody_proof_failure)?;
    let (is_valid, signing_request) =
        finish_custody_proof_step(hasura_transaction, outcome).await?;
    windmill::tasks::audit_log_outbox::kick_audit_log_outbox();

    event!(
        Level::INFO,
        "Restoring given private key, election_event_id={}, tally_session_id={}, is_valid={}, signing_request={:?}",
        input.election_event_id,
        input.tally_session_id,
        is_valid,
        signing_request.as_ref().map(|request| request.id),
    );

    Ok(Json(AuthorizeTallyCustodyOutput {
        is_valid,
        signing_request,
    }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SubmitTallyResolutionInput {
    election_event_id: String,
    tally_session_id: String,
    resolutions: Vec<TallyResolution>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct SubmitTallyResolutionOutput {
    success: bool,
    tally_session_id: String,
    resolved_count: usize,
}

/// Submit multiple tally resolutions for a paused tally (batch operation)
#[instrument(skip(claims, services))]
#[post("/submit-tally-resolution", format = "json", data = "<body>")]
pub async fn submit_tally_resolution(
    body: Json<SubmitTallyResolutionInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<SubmitTallyResolutionOutput>, JsonError> {
    submit_tally_resolution_response(body, claims, services)
        .await
        .map_err(tally_response_error)
}

async fn submit_tally_resolution_response(
    body: Json<SubmitTallyResolutionInput>,
    claims: JwtClaims,
    services: &HarvestServices,
) -> Result<Json<SubmitTallyResolutionOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TALLY_RESOLUTION_SUBMIT],
    )?;

    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let user_id = claims.hasura_claims.user_id.clone();

    if input.resolutions.is_empty() {
        return Err((
            Status::BadRequest,
            "At least one resolution required".to_string(),
        ));
    }

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error getting hasura db pool: {err}"),
            )
        })?;

    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error starting hasura transaction: {err}"),
            )
        })?;
    audit::act_for(&hasura_transaction, &claims).await?;

    authorize_tally_session_permission_labels(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        &input.tally_session_id,
    )
    .await?;

    let resolved_count = tally_resolution::submit_tally_resolution(
        &hasura_transaction,
        &tenant_id,
        &input.election_event_id,
        &input.tally_session_id,
        &input.resolutions,
        &user_id,
        claims.preferred_username.clone(),
        &permitted_resolution_submissions(&claims),
    )
    .await
    .map_err(tally_resolution_error)?;

    hasura_transaction.commit().await.map_err(|err| {
        (Status::InternalServerError, format!("Commit failed: {err}"))
    })?;
    windmill::tasks::audit_log_outbox::kick_audit_log_outbox();

    event!(
        Level::INFO,
        "Batch tally resolution submission completed for tally session {}, resolved {} contest(s)",
        input.tally_session_id,
        resolved_count
    );

    Ok(Json(SubmitTallyResolutionOutput {
        success: true,
        tally_session_id: input.tally_session_id,
        resolved_count,
    }))
}

#[cfg(test)]
mod tally_error_tests {
    use super::*;
    use rocket::http::ContentType;
    use rocket::local::asynchronous::Client;

    #[get("/tally-validation-error")]
    fn invalid_tally() -> JsonError {
        tally_response_error(tally_service_error(
            TallyValidationError::new(
                "Election selected: end its voting period before tallying.",
            )
            .into(),
        ))
    }

    #[get("/tally-resolution-error")]
    fn rejected_resolution() -> JsonError {
        tally_response_error(tally_resolution_error(
            TallyValidationError::new("Tally session is not awaiting input")
                .into(),
        ))
    }

    #[rocket::async_test]
    async fn resolution_response_has_the_json_contract_required_by_hasura() {
        let client = Client::tracked(
            rocket::build().mount("/", routes![rejected_resolution]),
        )
        .await
        .expect("a local client");
        let response = client.get("/tally-resolution-error").dispatch().await;
        assert_eq!(response.status(), Status::BadRequest);
        assert_eq!(response.content_type(), Some(ContentType::JSON));
        let body: serde_json::Value =
            response.into_json().await.expect("a JSON body");
        assert_eq!(body["message"], "Tally session is not awaiting input");
        assert_eq!(body["extensions"]["code"], "TallyValidation");
    }

    #[rocket::async_test]
    async fn validation_response_has_the_json_contract_required_by_hasura() {
        let client =
            Client::tracked(rocket::build().mount("/", routes![invalid_tally]))
                .await
                .unwrap();
        let response = client.get("/tally-validation-error").dispatch().await;
        assert_eq!(response.status(), Status::BadRequest);
        assert_eq!(response.content_type(), Some(ContentType::JSON));
        let body: serde_json::Value = response.into_json().await.unwrap();
        assert_eq!(
            body["message"],
            "Election selected: end its voting period before tallying."
        );
        assert_eq!(body["extensions"]["code"], "TallyValidation");
    }

    fn claims_with_roles(roles: &[Permissions]) -> JwtClaims {
        let roles: Vec<String> =
            roles.iter().map(|role| role.to_string()).collect();
        let roles: Vec<&str> = roles.iter().map(String::as_str).collect();
        crate::services::authorization::test_claims::admin_claims(
            "tenant", &roles,
        )
    }

    #[test]
    fn completed_tally_resolution_requires_recount_permission() {
        let submit_only =
            claims_with_roles(&[Permissions::TALLY_RESOLUTION_SUBMIT]);
        assert_eq!(
            permitted_resolution_submissions(&submit_only),
            vec![ResolutionSubmission::ResumePausedTally]
        );

        let submit_and_recount = claims_with_roles(&[
            Permissions::TALLY_RESOLUTION_SUBMIT,
            Permissions::TALLY_RECOUNT_EXECUTE,
        ]);
        assert_eq!(
            permitted_resolution_submissions(&submit_and_recount),
            vec![
                ResolutionSubmission::ResumePausedTally,
                ResolutionSubmission::RecountCompletedTally,
            ]
        );
    }

    #[test]
    fn resolution_submission_errors_map_to_client_statuses() {
        let not_permitted = tally_resolution_error(
            ResolutionSubmissionNotPermitted(
                ResolutionSubmission::RecountCompletedTally,
            )
            .into(),
        );
        assert_eq!(not_permitted.0, Status::Unauthorized);

        let invalid = tally_resolution_error(
            TallyValidationError::new("Tally session is not awaiting input")
                .into(),
        );
        assert_eq!(
            invalid,
            (
                Status::BadRequest,
                "Tally session is not awaiting input".to_string()
            )
        );

        let failed = tally_resolution_error(anyhow!("database unavailable"));
        assert_eq!(
            failed,
            (
                Status::InternalServerError,
                "Could not complete the tally operation.".to_string()
            )
        );
    }

    #[test]
    fn internal_errors_do_not_expose_service_diagnostics() {
        let response = tally_response_error((
            Status::InternalServerError,
            "private database details".into(),
        ));
        assert_eq!(response.0, Status::InternalServerError);
        assert_eq!(
            response.1.message,
            "Could not complete the tally operation."
        );
        assert_eq!(response.1.extensions.code, "InternalServerError");
    }
}

#[cfg(test)]
#[path = "../../tests/support/tally_service_errors.rs"]
mod tally_service_errors;

#[cfg(test)]
#[path = "../../tests/support/tally_ceremony_routes.rs"]
mod route_tests;
