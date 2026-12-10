// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashMap;
use std::iter::Map;
use std::str::FromStr;

use crate::services::audit;
use crate::services::authorization::authorize;
use crate::services::dependencies::HarvestServices;
use crate::services::signing_gate::{caller, waiting, Guarded};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use crate::types::optional::OptionalId;
use anyhow::Result;
use deadpool_postgres::Client as DbClient;
use reqwest::StatusCode;
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::services::jwt;
use sequent_core::services::keycloak::{
    get_event_realm, get_tenant_realm, GroupInfo, KeycloakAdminClient,
};
use sequent_core::types::keycloak::User;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::instrument;
use windmill::services::application::{
    confirm_application, get_group_names,
    reject_accepted_application_email_in_use, reject_application,
    verify_application, ApplicationAnnotations, ApplicationVerificationResult,
    EmailInUseRejection,
};
use windmill::services::database::{get_hasura_pool, get_keycloak_pool};
use windmill::services::signing::actions::voter::{
    cancel_for_rejection, cancel_waiting_decisions, gate_voter_approval,
    gate_voter_decision, VoterDecision,
};
use windmill::services::signing::guard::SigningRequestSummary;
use windmill::services::users::check_is_user_verified;
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;
use windmill::tasks::send_template::send_template;
use windmill::tasks::signing_log_outbox::kick_signing_log_outbox;
use windmill::types::application::{
    ApplicationStatus, ApplicationType, ApplicationsError,
};

#[derive(Deserialize, Debug)]
pub struct ApplicationVerifyBody {
    applicant_id: String,
    applicant_data: HashMap<String, String>,
    tenant_id: String,
    election_event_id: String,
    area_id: Option<String>,
    labels: Option<Value>,
    annotations: ApplicationAnnotations,
}

#[instrument(skip(claims))]
#[post("/verify-application", format = "json", data = "<body>")]
pub async fn verify_user_application(
    claims: jwt::JwtClaims,
    body: Json<ApplicationVerifyBody>,
) -> Result<Json<ApplicationVerificationResult>, JsonError> {
    let input: ApplicationVerifyBody = body.into_inner();

    info!("Verifiying application");

    let required_perm: Permissions = Permissions::SERVICE_ACCOUNT;

    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )
    .map_err(|e| {
        ErrorResponse::new(
            Status::Unauthorized,
            &format!("{:?}", e),
            ErrorCode::Unauthorized,
        )
    })?;

    let mut hasura_db_client: DbClient =
        get_hasura_pool().await.get().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{:?}", e),
                ErrorCode::InternalServerError,
            )
        })?;

    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{:?}", e),
                ErrorCode::GetTransactionFailed,
            )
        })?;
    // The service account verifies on the applicant's behalf: the entries of
    // the rows it writes name it as the actor.
    audit::act_for(&hasura_transaction, &claims)
        .await
        .map_err(audit::json_error)?;

    let mut keycloak_db_client: DbClient =
        get_keycloak_pool().await.get().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{:?}", e),
                ErrorCode::GetTransactionFailed,
            )
        })?;
    let keycloak_transaction =
        keycloak_db_client.transaction().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{:?}", e),
                ErrorCode::GetTransactionFailed,
            )
        })?;

    let result = verify_application(
        &hasura_transaction,
        &keycloak_transaction,
        &input.applicant_id,
        &input.applicant_data,
        &input.tenant_id,
        &input.election_event_id,
        &input.labels,
        &input.annotations,
    )
    .await
    .map_err(|e| {
        ErrorResponse::new(
            Status::InternalServerError,
            &format!("{:?}", e),
            ErrorCode::InternalServerError,
        )
    })?;

    let _commit = hasura_transaction.commit().await.map_err(|e| {
        ErrorResponse::new(
            Status::InternalServerError,
            &format!("commit failed: {e:?}"),
            ErrorCode::InternalServerError,
        )
    })?;
    kick_audit_log_outbox();

    Ok(Json(result))
}

/// No `Debug`: it carries the live enrollment session, which is never logged.
#[derive(Deserialize)]
pub struct EmailInUseRejectionBody {
    tenant_id: String,
    election_event_id: String,
    application_id: String,
    /// The Keycloak enrollment session that sent the application.
    session_id: String,
    /// The voter the application matched, that Keycloak was about to update.
    user_id: String,
}

#[derive(Serialize, Debug)]
pub struct EmailInUseRejectionOutput {
    application_status: ApplicationStatus,
}

/// Keycloak rejects an enrollment windmill accepted when, about to update the
/// matched voter, it finds the applicant's email already taken: the
/// application must not stay accepted. Only the tenant's service account can
/// ask, for an application of the enrollment session and matched voter it
/// names; the checks that decide it are all made again here. Asking again
/// once rejected succeeds without changing anything, so a lost answer can be
/// retried.
#[instrument(skip_all)]
#[post("/reject-application-email-in-use", format = "json", data = "<body>")]
pub async fn reject_application_email_in_use(
    claims: jwt::JwtClaims,
    body: Json<EmailInUseRejectionBody>,
) -> Result<Json<EmailInUseRejectionOutput>, JsonError> {
    let input = body.into_inner();
    info!(
        "Rejecting application {} as email in use",
        input.application_id
    );

    // The tenant's own service account only: no super admin tenant.
    authorize(
        &claims,
        false,
        Some(input.tenant_id.clone()),
        vec![Permissions::SERVICE_ACCOUNT],
    )
    .map_err(|e| {
        ErrorResponse::new(
            Status::Unauthorized,
            &format!("{:?}", e),
            ErrorCode::Unauthorized,
        )
    })?;

    let mut hasura_db_client: DbClient =
        get_hasura_pool().await.get().await.map_err(|e| {
            internal(format!("Error obtaining hasura pool: {e:?}"))
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{:?}", e),
                ErrorCode::GetTransactionFailed,
            )
        })?;
    audit::act_for(&hasura_transaction, &claims)
        .await
        .map_err(audit::json_error)?;

    let mut keycloak_db_client: DbClient =
        get_keycloak_pool().await.get().await.map_err(|e| {
            internal(format!("Error obtaining keycloak pool: {e:?}"))
        })?;
    let keycloak_transaction =
        keycloak_db_client.transaction().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{:?}", e),
                ErrorCode::GetTransactionFailed,
            )
        })?;

    let rejection = reject_accepted_application_email_in_use(
        &hasura_transaction,
        &keycloak_transaction,
        &input.tenant_id,
        &input.election_event_id,
        &input.application_id,
        &input.session_id,
        &input.user_id,
    )
    .await
    .map_err(|e| internal(format!("Error rejecting application: {e:?}")))?;

    match rejection {
        EmailInUseRejection::Refused(refusal) => {
            return Err(ErrorResponse::new(
                Status::Conflict,
                &refusal.to_string(),
                ErrorCode::ApplicationNotRejectable,
            ));
        }
        EmailInUseRejection::AlreadyRejected => {}
        EmailInUseRejection::Rejected(_) => {
            hasura_transaction
                .commit()
                .await
                .map_err(|e| internal(format!("commit failed: {e:?}")))?;
            kick_audit_log_outbox();
        }
    }

    Ok(Json(EmailInUseRejectionOutput {
        application_status: ApplicationStatus::REJECTED,
    }))
}

#[derive(Deserialize, Debug)]
pub struct ApplicationChangeStatusBody {
    tenant_id: String,
    election_event_id: String,
    area_id: Option<String>,
    id: String,
    user_id: String,
    rejection_reason: Option<String>, // Optional for rejection
    rejection_message: Option<String>, // Optional for rejection
}

#[derive(Serialize, Debug)]
pub struct ApplicationChangeStatusOutput {
    message: Option<String>,
    error: Option<String>,
    /// While approving the voter waits for signatures.
    #[serde(skip_serializing_if = "Option::is_none")]
    signing_request: Option<SigningRequestSummary>,
}

fn internal(message: String) -> JsonError {
    JsonError::from(ErrorResponse::new(
        Status::InternalServerError,
        &message,
        ErrorCode::InternalServerError,
    ))
}

/// Commits a decision that waits for signatures and answers its request.
async fn answer_waiting(
    hasura_transaction: deadpool_postgres::Transaction<'_>,
    signing_request: SigningRequestSummary,
) -> Result<Json<ApplicationChangeStatusOutput>, JsonError> {
    hasura_transaction
        .commit()
        .await
        .map_err(|e| internal(format!("Commit failed: {e:?}")))?;
    kick_signing_log_outbox();
    kick_audit_log_outbox();
    Ok(Json(ApplicationChangeStatusOutput {
        message: None,
        error: None,
        signing_request: Some(signing_request),
    }))
}

async fn group_names_of(
    tenant_id: &str,
    user_id: &str,
) -> Result<Vec<String>, JsonError> {
    get_group_names(&get_tenant_realm(tenant_id), user_id)
        .await
        .map_err(|e| internal(format!("Error getting group names: {:#?}", e)))
}

#[instrument(skip(claims, services))]
#[post("/change-application-status", format = "json", data = "<body>")]
pub async fn change_application_status(
    claims: jwt::JwtClaims,
    body: Json<ApplicationChangeStatusBody>,
    services: &State<HarvestServices>,
) -> Result<Json<ApplicationChangeStatusOutput>, Guarded<JsonError>> {
    let input = body.into_inner();

    info!("Changing application status: {input:?}");

    let required_perm: Permissions = Permissions::APPLICATION_WRITE;
    authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![required_perm],
    )
    .map_err(|e| {
        ErrorResponse::new(
            Status::Unauthorized,
            &format!("{:?}", e),
            ErrorCode::Unauthorized,
        )
    })?;

    let mut hasura_db_client: DbClient =
        services.databases.hasura().await.get().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("Error obtaining hasura pool: {:?}", e),
                ErrorCode::InternalServerError,
            )
        })?;

    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("Error obtaining transaction: {:?}", e),
                ErrorCode::GetTransactionFailed,
            )
        })?;
    audit::act_for(&hasura_transaction, &claims)
        .await
        .map_err(audit::json_error)?;

    let user_id = &claims.hasura_claims.user_id;
    let admin_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    let mut keycloak_db_client: DbClient = services
        .databases
        .keycloak()
        .await
        .get()
        .await
        .map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{:?}", e),
                ErrorCode::GetTransactionFailed,
            )
        })?;
    let keycloak_transaction =
        keycloak_db_client.transaction().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{:?}", e),
                ErrorCode::GetTransactionFailed,
            )
        })?;

    // Determine the action: Confirm or Reject
    if input.rejection_reason.is_some() {
        // Rejecting by hand is the same protected action as approving: it
        // may need the same signatures first (sequentech/meta#15551).
        let decision = VoterDecision::Reject {
            reason: input.rejection_reason.clone(),
            message: input.rejection_message.clone(),
        };
        let outcome = gate_voter_decision(
            &hasura_transaction,
            &keycloak_transaction,
            &caller(&claims),
            &input.tenant_id,
            &input.election_event_id,
            &input.id,
            &input.user_id,
            &decision,
        )
        .await?;
        if let Some(signing_request) = waiting(outcome) {
            return answer_waiting(hasura_transaction, signing_request)
                .await
                .map_err(Into::into);
        }
        // Rejected without signatures: no waiting decision may run later.
        cancel_for_rejection(
            &hasura_transaction,
            &caller(&claims),
            &input.tenant_id,
            &input.election_event_id,
            &input.id,
        )
        .await?;
        let group_names = group_names_of(&input.tenant_id, user_id).await?;
        // Rejection logic
        reject_application(
            &hasura_transaction,
            &input.id,
            &input.tenant_id,
            &input.election_event_id,
            &input.user_id,
            &claims.hasura_claims.user_id,
            input.rejection_reason,
            input.rejection_message,
            &admin_name,
            &group_names,
        )
        .await
        .map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("Error rejecting application: {:?}", e),
                ErrorCode::InternalServerError,
            )
        })?;
    } else {
        let realm = get_event_realm(&input.tenant_id, &input.election_event_id);

        let is_user_verified = check_is_user_verified(
            &keycloak_transaction,
            &realm,
            &input.user_id,
        )
        .await
        .map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("Error in check_is_user_verified: {:?}", e),
                ErrorCode::InternalServerError,
            )
        })?;

        if is_user_verified {
            return Ok(Json(ApplicationChangeStatusOutput {
                message: None,
                error: Some(ApplicationsError::APPROVED_VOTER.to_string()),
                signing_request: None,
            }));
        }

        // Approving a voter manually may need signatures first.
        let outcome = gate_voter_approval(
            &hasura_transaction,
            &keycloak_transaction,
            &caller(&claims),
            &input.tenant_id,
            &input.election_event_id,
            &input.id,
            &input.user_id,
        )
        .await?;
        if let Some(signing_request) = waiting(outcome) {
            return answer_waiting(hasura_transaction, signing_request)
                .await
                .map_err(Into::into);
        }
        // Approved without signatures: a waiting rejection never runs.
        cancel_waiting_decisions(
            &hasura_transaction,
            &caller(&claims),
            &input.tenant_id,
            &input.election_event_id,
            &input.id,
            "The application was approved.",
        )
        .await?;

        let group_names = group_names_of(&input.tenant_id, user_id).await?;
        //Confirmation logic
        confirm_application(
            &hasura_transaction,
            &input.id,
            &input.tenant_id,
            &input.election_event_id,
            &input.user_id,
            &claims.hasura_claims.user_id,
            &admin_name,
            &group_names,
        )
        .await
        .map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("Error confirming application: {:?}", e),
                ErrorCode::InternalServerError,
            )
        })?;
    };

    hasura_transaction.commit().await.map_err(|e| {
        ErrorResponse::new(
            Status::InternalServerError,
            &format!("Commit failed: {e:?}"),
            ErrorCode::InternalServerError,
        )
    })?;
    kick_audit_log_outbox();

    Ok(Json(ApplicationChangeStatusOutput {
        message: Some("Success".to_string()),
        error: None,
        signing_request: None,
    }))
}
