// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::audit;
use crate::services::authorization::{
    authorize, authorize_election_permission_labels,
};
use crate::services::dependencies::HarvestServices;
use crate::services::signing_gate::{caller, waiting, Guarded};
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use anyhow::{Context, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use electoral_log::messages::newtypes::BallotPublicationStage;
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::types::hasura::core::{BallotPublication, TasksExecution};
use sequent_core::types::permissions::Permissions;
use sequent_core::{
    ballot::{ElectionEventPresentation, LockedDown},
    services::jwt::{has_gold_permission, JwtClaims},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::instrument;
use windmill::{
    postgres::{
        ballot_publication::get_ballot_publication_by_id,
        election_event::get_election_event_by_id,
    },
    services::ballot_styles::ballot_publication::{
        get_ballot_publication_diff, link_publication_to_task,
        prepare_ballot_publication, publication_skipped_elections,
        update_publish_ballot, BallotPublicationValidationError,
        PublicationDiff,
    },
    services::ballot_styles::design_check::{
        review_publication_designs, DesignReview,
    },
    services::election_event_status::SkippedElection,
    services::signing::actions::configuration::{
        cancel_for_new_publication, cancel_unpublishable_requests,
        gate_publication,
    },
    services::signing::actions::design::{
        design_publish, gate_design_publication,
    },
    services::signing::actions::EffectRefused,
    services::signing::guard::SigningRequestSummary,
    tasks::audit_log_outbox::kick_audit_log_outbox,
    tasks::signing_log_outbox::kick_signing_log_outbox,
    tasks::update_election_event_ballot_styles::update_election_event_ballot_styles,
    types::tasks::ETasksExecution,
};

fn ballot_publication_error(
    is_validation_error: bool,
    failure_message: &str,
    response_message: &str,
) -> JsonError {
    if is_validation_error {
        ErrorResponse::new(
            Status::BadRequest,
            failure_message,
            ErrorCode::BallotPublicationValidation,
        )
    } else {
        ErrorResponse::new(
            Status::InternalServerError,
            response_message,
            ErrorCode::InternalServerError,
        )
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GenerateBallotPublicationInput {
    election_event_id: String,
    election_id: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GenerateBallotPublicationOutput {
    ballot_publication_id: String,
    task_execution: TasksExecution,
    /// The elections an event-level publication leaves out, with the reason.
    skipped_elections: Vec<SkippedElection>,
}

#[instrument(skip(claims, services))]
#[post("/generate-ballot-publication", format = "json", data = "<body>")]
pub async fn generate_ballot_publication(
    body: Json<GenerateBallotPublicationInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<GenerateBallotPublicationOutput>, JsonError> {
    generate_ballot_publication_response(body, claims, services)
        .await
        .map_err(|(status, message)| {
            let code = if status == Status::Forbidden
                || status == Status::Unauthorized
            {
                ErrorCode::Unauthorized
            } else {
                tracing::error!("Ballot publication request failed: {message}");
                return ErrorResponse::new(
                    status,
                    "Could not generate the ballot publication.",
                    ErrorCode::InternalServerError,
                );
            };
            ErrorResponse::new(status, &message, code)
        })
}

async fn generate_ballot_publication_response(
    body: Json<GenerateBallotPublicationInput>,
    claims: JwtClaims,
    services: &HarvestServices,
) -> Result<Json<GenerateBallotPublicationOutput>, (Status, String)> {
    if !has_gold_permission(&claims) {
        return Err((Status::Forbidden, "Insufficient privileges".into()));
    }

    let input = body.into_inner();
    authorize_publication_write(&claims, input.election_id.is_some())?;
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let user_id = claims.hasura_claims.user_id.clone();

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
    audit::act_for(&hasura_transaction, &claims).await?;

    authorize_election_permission_labels(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        input.election_id.as_ref().map(std::slice::from_ref),
    )
    .await?;

    let election_event = get_election_event_by_id(
        &hasura_transaction,
        &tenant_id,
        &input.election_event_id,
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    if let Some(election_event_presentation) = election_event.presentation {
        info!(
            "election_event_presentation {:?}",
            election_event_presentation
        );
        let maybe_err = deserialize_value::<ElectionEventPresentation>(
            election_event_presentation.clone(),
        );
        info!("presentation err {:?}", maybe_err);

        if deserialize_value::<ElectionEventPresentation>(
            election_event_presentation,
        )
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?
        .locked_down
            == Some(LockedDown::LOCKED_DOWN)
        {
            return Err((
                Status::Forbidden,
                format!("Election event is locked down"),
            ));
        }
    }

    let executer_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());

    // A new publication replaces the one waiting for signatures to publish.
    cancel_for_new_publication(
        &hasura_transaction,
        &caller(&claims),
        &tenant_id,
        &input.election_event_id,
        input.election_id.as_deref(),
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;

    let broker = services.tasks.connect().await.map_err(|error| {
        (
            Status::InternalServerError,
            format!("The task queues are not available: {error:#}"),
        )
    })?;
    let ballot_publication = prepare_ballot_publication(
        &hasura_transaction,
        tenant_id.clone(),
        input.election_event_id.clone(),
        input.election_id.clone(),
        user_id.clone(),
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
    let skipped_elections = publication_skipped_elections(&ballot_publication)
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    let task_execution = services
        .ledger
        .post(
            &tenant_id,
            Some(&input.election_event_id),
            ETasksExecution::GENERATE_BALLOT_PUBLICATION,
            &executer_name,
        )
        .await
        .context("Failed to insert task execution record")
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
    if let Err(error) = link_publication_to_task(
        &hasura_transaction,
        &ballot_publication,
        &task_execution,
    )
    .await
    {
        let message = format!(
            "Failed to link the ballot publication to its task: {error:#}"
        );
        services
            .ledger
            .update_fail(&task_execution, &message)
            .await
            .ok();
        return Err((Status::InternalServerError, message));
    }
    let task = match broker
        .send_task(update_election_event_ballot_styles::new(
            tenant_id.clone(),
            input.election_event_id.clone(),
            ballot_publication.id.clone(),
            task_execution.clone(),
        ))
        .await
    {
        Ok(task) => task,
        Err(err) => {
            let message =
                format!("Failed to enqueue ballot style generation: {err}");
            services
                .ledger
                .update_fail(&task_execution, &message)
                .await
                .ok();
            return Err((Status::InternalServerError, message));
        }
    };
    info!(
        "Sent CREATE_ELECTION_EVENT_BALLOT_STYLES task {}",
        task.task_id
    );

    let _commit = hasura_transaction.commit().await.map_err(|err| {
        (Status::InternalServerError, format!("Commit failed: {err}"))
    })?;
    kick_signing_log_outbox();
    kick_audit_log_outbox();

    Ok(Json(GenerateBallotPublicationOutput {
        ballot_publication_id: ballot_publication.id,
        task_execution,
        skipped_elections,
    }))
}

/// The elections whose permission labels a caller needs for `publication`:
/// its own election's, or every election of the event for an event-level
/// publication, which retires the event's other publications when published,
/// also those of the elections it leaves out.
fn publication_label_scope(
    publication: &BallotPublication,
) -> Option<&[String]> {
    publication
        .election_id
        .is_some()
        .then(|| publication.election_ids.as_deref())
        .flatten()
}

async fn authorize_publication_permission_labels(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> Result<(), (Status, String)> {
    let publication = get_ballot_publication_by_id(
        hasura_transaction,
        &claims.hasura_claims.tenant_id,
        election_event_id,
        ballot_publication_id,
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;
    match publication {
        Some(publication) => {
            authorize_election_permission_labels(
                hasura_transaction,
                claims,
                election_event_id,
                publication_label_scope(&publication),
            )
            .await
        }
        None => Ok(()),
    }
}

/// Writing a publication: `publish-write` covers every publication,
/// `publish-election-write` only one election's own (`single_election`).
fn authorize_publication_write(
    claims: &JwtClaims,
    single_election: bool,
) -> Result<(), (Status, String)> {
    let tenant_id = Some(claims.hasura_claims.tenant_id.clone());
    let everything = authorize(
        claims,
        true,
        tenant_id.clone(),
        vec![Permissions::PUBLISH_WRITE],
    );
    if everything.is_err() && single_election {
        authorize(
            claims,
            true,
            tenant_id,
            vec![Permissions::PUBLISH_ELECTION_WRITE],
        )
    } else {
        everything
    }
}

/// Publishing an existing publication: the caller's election permission
/// labels must cover it, and without `publish-write` it must be one
/// election's own, not the whole election event's.
async fn authorize_publication_target(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> Result<(), (Status, String)> {
    let publication = get_ballot_publication_by_id(
        hasura_transaction,
        &claims.hasura_claims.tenant_id,
        election_event_id,
        ballot_publication_id,
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;
    let Some(publication) = publication else {
        return Ok(());
    };
    authorize_publication_write(claims, publication.election_id.is_some())
        .map_err(|_| {
            (
                Status::Forbidden,
                "Publishing the whole election event needs publish-write."
                    .to_string(),
            )
        })?;
    authorize_election_permission_labels(
        hasura_transaction,
        claims,
        election_event_id,
        publication_label_scope(&publication),
    )
    .await
}

#[derive(Serialize, Deserialize, Debug)]
pub struct PublishBallotInput {
    election_event_id: String,
    ballot_publication_id: String,
}

#[derive(Serialize, Debug)]
pub struct PublishBallotOutput {
    ballot_publication_id: String,
    /// While publishing waits for signatures (approving a configuration
    /// version).
    #[serde(skip_serializing_if = "Option::is_none")]
    signing_request: Option<SigningRequestSummary>,
}

async fn record_publish_failure(
    services: &HarvestServices,
    task: &TasksExecution,
    publication_id: &str,
    message: &str,
) -> Result<()> {
    let status_result = services.ledger.update_fail(task, message).await;
    if let Err(error) = services
        .electoral_log
        .ballot_publication_failure(
            task,
            publication_id,
            BallotPublicationStage::Publish,
            message,
        )
        .await
    {
        tracing::error!(task_id = %task.id, "Could not record publication failure in the electoral log: {error:?}");
    }
    status_result
}

#[instrument(skip(claims, services))]
#[post("/publish-ballot", format = "json", data = "<body>")]
pub async fn publish_ballot(
    body: Json<PublishBallotInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<PublishBallotOutput>, Guarded<JsonError>> {
    // Whether the publication is one election's is checked once it is read.
    authorize_publication_write(&claims, true).map_err(
        |(status, message)| {
            let code = if status == Status::Unauthorized
                || status == Status::Forbidden
            {
                ErrorCode::Unauthorized
            } else {
                ErrorCode::UnknownError
            };
            ErrorResponse::new(status, &message, code)
        },
    )?;
    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let user_id = claims.hasura_claims.user_id.clone();
    let username = claims
        .preferred_username
        .clone()
        .unwrap_or_else(|| "-".to_string());
    let executer_name = claims.name.clone().unwrap_or_else(|| user_id.clone());

    let mut hasura_db_client: DbClient =
        services.databases.hasura().await.get().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{e:?}"),
                ErrorCode::InternalServerError,
            )
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{e:?}"),
                ErrorCode::InternalServerError,
            )
        })?;
    audit::act_for(&hasura_transaction, &claims)
        .await
        .map_err(audit::json_error)?;
    authorize_publication_target(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        &input.ballot_publication_id,
    )
    .await
    .map_err(|(status, message)| {
        let code = if status == Status::Forbidden {
            ErrorCode::Unauthorized
        } else {
            ErrorCode::InternalServerError
        };
        ErrorResponse::new(status, &message, code)
    })?;
    // Publishing a configuration version may need signatures first.
    let outcome = gate_publication(
        &hasura_transaction,
        &caller(&claims),
        &tenant_id,
        &input.election_event_id,
        &input.ballot_publication_id,
    )
    .await?;
    if let Some(signing_request) = waiting(outcome) {
        hasura_transaction.commit().await.map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("Commit failed: {e:?}"),
                ErrorCode::InternalServerError,
            )
        })?;
        kick_signing_log_outbox();
        kick_audit_log_outbox();
        return Ok(Json(PublishBallotOutput {
            ballot_publication_id: input.ballot_publication_id,
            signing_request: Some(signing_request),
        }));
    }

    let task_execution = services
        .ledger
        .post(
            &tenant_id,
            Some(&input.election_event_id),
            ETasksExecution::PUBLISH_BALLOT,
            &executer_name,
        )
        .await
        .map_err(|e| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!("{e:?}"),
                ErrorCode::InternalServerError,
            )
        })?;

    // Publishing can change what scheduled openings and closings will do.
    let publisher = windmill::services::signing::log::Actor {
        user_id: user_id.clone(),
        username: username.clone(),
    };
    let recompute_tenant_id = tenant_id.clone();
    // The recompute's log steps take the event's signing lock, which comes
    // before the publication's lock.
    let signing_lock = match (
        uuid::Uuid::parse_str(&tenant_id),
        uuid::Uuid::parse_str(&input.election_event_id),
    ) {
        (Ok(tenant), Ok(event)) => {
            windmill::postgres::signing::lock_signing_event(
                &hasura_transaction,
                tenant,
                event,
            )
            .await
        }
        _ => Ok(()),
    };
    let publish_result = match signing_lock {
        Err(error) => Err(error),
        Ok(()) => match update_publish_ballot(
            &hasura_transaction,
            user_id,
            username,
            tenant_id,
            input.election_event_id.clone(),
            input.ballot_publication_id.clone(),
            // No approval: the current values.
            &windmill::services::scheduled_outcome::PublicationLifecycle::Current,
        )
        .await
        {
            Ok(()) => match cancel_unpublishable_requests(
                &hasura_transaction,
                &recompute_tenant_id,
                &input.election_event_id,
                &publisher,
            )
            .await
            {
                Ok(_) => {
                    windmill::services::scheduled_outcome::recompute_predictions(
                        &hasura_transaction,
                        &recompute_tenant_id,
                        &input.election_event_id,
                        &publisher,
                    )
                    .await
                }
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        },
    };

    if let Err(error) = publish_result {
        let is_validation_error = error
            .downcast_ref::<BallotPublicationValidationError>()
            .is_some();
        let failure_message = error.to_string();
        let response_message = format!(
            "Publish task {} failed: {failure_message}",
            task_execution.id
        );

        if let Err(rollback_error) = hasura_transaction.rollback().await {
            let message =
                format!("{failure_message}\nRollback failed: {rollback_error}");
            record_publish_failure(
                services,
                &task_execution,
                &input.ballot_publication_id,
                &message,
            )
            .await
            .ok();
            return Err(ErrorResponse::new(
                Status::InternalServerError,
                &response_message,
                ErrorCode::InternalServerError,
            )
            .into());
        }

        record_publish_failure(
            services,
            &task_execution,
            &input.ballot_publication_id,
            &failure_message,
        )
        .await
        .map_err(|task_error| {
            ErrorResponse::new(
                Status::InternalServerError,
                &format!(
                    "{response_message}. The task failure could not be recorded: {task_error}"
                ),
                ErrorCode::InternalServerError,
            )
        })?;
        return Err(ballot_publication_error(
            is_validation_error,
            &failure_message,
            &response_message,
        )
        .into());
    }

    if let Err(commit_error) = hasura_transaction.commit().await {
        let failure_message = format!("Commit failed: {commit_error}");
        record_publish_failure(
            services,
            &task_execution,
            &input.ballot_publication_id,
            &failure_message,
        )
        .await
        .ok();
        return Err(ErrorResponse::new(
            Status::InternalServerError,
            &failure_message,
            ErrorCode::InternalServerError,
        )
        .into());
    }
    kick_audit_log_outbox();

    if let Err(task_error) =
        services.ledger.update_complete(&task_execution, None).await
    {
        let failure_message = format!(
            "Ballot was published, but task {} could not be marked complete: {task_error}",
            task_execution.id
        );
        record_publish_failure(
            services,
            &task_execution,
            &input.ballot_publication_id,
            &failure_message,
        )
        .await
        .ok();
        return Err(ErrorResponse::new(
            Status::InternalServerError,
            &failure_message,
            ErrorCode::InternalServerError,
        )
        .into());
    }

    Ok(Json(PublishBallotOutput {
        ballot_publication_id: input.ballot_publication_id.clone(),
        signing_request: None,
    }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct GetBallotPublicationChangesInput {
    election_event_id: String,
    ballot_publication_id: String,
    limit: Option<usize>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BallotPublicationStyles {
    ballot_publication_id: String,
    ballot_styles: Value,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct GetBallotPublicationChangesOutput {
    current: BallotPublicationStyles,
    previous: Option<BallotPublicationStyles>,
}

#[instrument(skip(claims, services))]
#[post("/get-ballot-publication-changes", format = "json", data = "<body>")]
pub async fn get_ballot_publication_changes(
    body: Json<GetBallotPublicationChangesInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<PublicationDiff>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::PUBLISH_READ],
    )?;
    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();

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

    authorize_publication_permission_labels(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        &input.ballot_publication_id,
    )
    .await?;

    let diff = get_ballot_publication_diff(
        &hasura_transaction,
        tenant_id.clone(),
        input.election_event_id.clone(),
        input.ballot_publication_id.clone(),
        input.limit,
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    Ok(Json(diff))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct DesignPublishBallotInput {
    election_event_id: String,
    ballot_publication_id: String,
}

#[derive(Serialize, Debug)]
pub struct DesignPublishBallotOutput {
    ballot_publication_id: String,
    /// Recorded now; `false` while it waits for signatures.
    design_published: bool,
    /// Never: a design publication is not for voting.
    for_voting: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    signing_request: Option<SigningRequestSummary>,
}

/// Design Publish's answer when the database or an unexpected error stops
/// it: logged here, never sent to the caller.
fn design_publish_failed(error: impl std::fmt::Debug) -> JsonError {
    tracing::error!("Design Publish could not be completed: {error:?}");
    ErrorResponse::new(
        Status::InternalServerError,
        "Design Publish could not be completed.",
        ErrorCode::InternalServerError,
    )
}

/// Design Publish: records a generated publication as the event's signed
/// design before the keys ceremony, **not for voting**.
///
/// The same authorization as Publish (its write permission and Post), and
/// the same signers and rule, but its own protected action over its own
/// subject: its signatures never authorize a Publish. It sets only the
/// design_published_* columns. It never publishes, never sets published_at,
/// emits no ElectionPublished and starts no lifecycle or enrollment sync, so
/// a later Publish with verified keys stays possible.
#[instrument(skip(claims, services))]
#[post("/design-publish-ballot", format = "json", data = "<body>")]
pub async fn design_publish_ballot(
    body: Json<DesignPublishBallotInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<DesignPublishBallotOutput>, Guarded<JsonError>> {
    let json_error = |status: Status, message: &str, code: ErrorCode| {
        ErrorResponse::new(status, message, code)
    };
    authorize_publication_write(&claims, true).map_err(
        |(status, message)| {
            json_error(status, &message, ErrorCode::Unauthorized)
        },
    )?;
    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let user_id = claims.hasura_claims.user_id.clone();

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(design_publish_failed)?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .map_err(design_publish_failed)?;
    audit::act_for(&hasura_transaction, &claims)
        .await
        .map_err(audit::json_error)?;
    authorize_publication_target(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        &input.ballot_publication_id,
    )
    .await
    .map_err(|(status, message)| {
        let code = if status == Status::Forbidden {
            ErrorCode::Unauthorized
        } else {
            ErrorCode::InternalServerError
        };
        json_error(status, &message, code)
    })?;
    let outcome = gate_design_publication(
        &hasura_transaction,
        &caller(&claims),
        &tenant_id,
        &input.election_event_id,
        &input.ballot_publication_id,
    )
    .await?;
    if let Some(signing_request) = waiting(outcome) {
        hasura_transaction
            .commit()
            .await
            .map_err(design_publish_failed)?;
        kick_signing_log_outbox();
        kick_audit_log_outbox();
        return Ok(Json(DesignPublishBallotOutput {
            ballot_publication_id: input.ballot_publication_id,
            design_published: false,
            for_voting: false,
            signing_request: Some(signing_request),
        }));
    }

    // Publish's rule needs no signatures: recorded now, by the caller.
    let (Ok(tenant), Ok(event)) = (
        uuid::Uuid::parse_str(&tenant_id),
        uuid::Uuid::parse_str(&input.election_event_id),
    ) else {
        return Err(json_error(
            Status::BadRequest,
            "The tenant and event must be UUIDs.",
            ErrorCode::BallotPublicationValidation,
        )
        .into());
    };
    design_publish(
        &hasura_transaction,
        tenant,
        event,
        &input.ballot_publication_id,
        None,
        &user_id,
        None,
    )
    .await
    .map_err(|error| match error.downcast_ref::<EffectRefused>() {
        Some(refused) => json_error(
            Status::BadRequest,
            &refused.message,
            ErrorCode::BallotPublicationValidation,
        ),
        None => design_publish_failed(error),
    })?;
    hasura_transaction
        .commit()
        .await
        .map_err(design_publish_failed)?;
    kick_audit_log_outbox();
    Ok(Json(DesignPublishBallotOutput {
        ballot_publication_id: input.ballot_publication_id,
        design_published: true,
        for_voting: false,
        signing_request: None,
    }))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct CheckBallotPublicationDesignInput {
    election_event_id: String,
    ballot_publication_id: String,
}

/// Review of a generated publication against the event's signed
/// configuration, before keys or before publishing: whether its ballots are
/// the approved designs, and whether it has official election keys yet.
///
/// Read only, with the read permission and Post scope of the changes view.
/// It publishes nothing, changes no published flag, emits nothing and starts
/// no lifecycle or enrollment sync: the transaction is rolled back. A draft
/// stays undeliverable to voters until the normal Publish, which still
/// requires verified keys.
#[instrument(skip(claims, services))]
#[post("/check-ballot-publication-design", format = "json", data = "<body>")]
pub async fn check_ballot_publication_design(
    body: Json<CheckBallotPublicationDesignInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<DesignReview>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::PUBLISH_READ],
    )?;
    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();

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

    authorize_publication_permission_labels(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        &input.ballot_publication_id,
    )
    .await?;

    let review = review_publication_designs(
        &hasura_transaction,
        &tenant_id,
        &input.election_event_id,
        &input.ballot_publication_id,
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;
    hasura_transaction
        .rollback()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    Ok(Json(review))
}

#[cfg(test)]
#[path = "../../tests/support/ballot_publication_errors.rs"]
mod ballot_publication_errors;

#[cfg(test)]
#[path = "../../tests/support/ballot_publication_routes.rs"]
mod route_tests;

#[cfg(test)]
mod publication_write_tests {
    use super::*;

    fn admin(roles: &[&str]) -> JwtClaims {
        serde_json::from_value(serde_json::json!({
            "exp": 1, "iat": 0, "jti": "test", "iss": "test",
            "sub": "admin", "typ": "Bearer", "azp": "admin-portal",
            "acr": "1", "allowed-origins": [], "scope": "openid",
            "email_verified": false,
            "https://hasura.io/jwt/claims": {
                "x-hasura-default-role": "admin-user",
                "x-hasura-tenant-id": "tenant",
                "x-hasura-user-id": "admin",
                "x-hasura-allowed-roles": roles
            }
        }))
        .unwrap()
    }

    #[test]
    fn publish_write_covers_every_publication() {
        let claims = admin(&["admin-user", "publish-write"]);
        assert!(authorize_publication_write(&claims, false).is_ok());
        assert!(authorize_publication_write(&claims, true).is_ok());
    }

    #[test]
    fn publish_election_write_covers_one_election_only() {
        let claims = admin(&["admin-user", "publish-election-write"]);
        assert!(authorize_publication_write(&claims, true).is_ok());
        assert_eq!(
            authorize_publication_write(&claims, false).unwrap_err().0,
            Status::Unauthorized
        );
    }

    fn publication(
        election_id: Option<&str>,
        election_ids: &[&str],
    ) -> BallotPublication {
        serde_json::from_value(serde_json::json!({
            "id": "publication", "tenant_id": "tenant",
            "election_event_id": "event", "labels": null,
            "annotations": null, "created_at": null, "deleted_at": null,
            "created_by_user_id": null, "is_generated": true,
            "election_ids": election_ids, "published_at": null,
            "election_id": election_id
        }))
        .unwrap()
    }

    #[test]
    fn an_event_publication_needs_every_elections_labels() {
        // It may leave out elections whose keys aren't ready, but
        // publishing it retires their publications too.
        assert_eq!(publication_label_scope(&publication(None, &["a"])), None);
        assert_eq!(publication_label_scope(&publication(None, &[])), None);
        assert_eq!(
            publication_label_scope(&publication(Some("b"), &["b"])),
            Some(&["b".to_string()][..])
        );
    }

    #[test]
    fn neither_permission_writes_nothing() {
        let claims = admin(&["admin-user", "publish-read"]);
        assert!(authorize_publication_write(&claims, true).is_err());
        assert!(authorize_publication_write(&claims, false).is_err());
    }
}
