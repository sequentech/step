// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::routes::ballot_checks::{ensure_checks_open, voter_check_scope};
use anyhow::Result;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::services::uuid_validation::parse_uuid_v4_field;
use sequent_core::types::date_time::TimeZone;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::VoterPermissions;
use serde::{Deserialize, Serialize};
use tracing::{event, instrument, Level};
use uuid::Uuid;
use windmill::services::celery_app::try_get_celery_app;
use windmill::services::tasks_execution::post;
use windmill::types::tasks::ETasksExecution;

#[derive(Serialize, Deserialize, Debug)]
pub struct CreateBallotReceiptInput {
    pub ballot_id: String,
    pub ballot_tracker_url: String,
    pub election_event_id: String,
    pub election_id: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct CreateBallotReceiptOutput {
    pub id: String,
    pub ballot_id: String,
    pub status: String,
    pub task_execution: TasksExecution,
}

/// The voter's area and the requested ids in canonical (lower-case) form.
#[derive(Debug, PartialEq)]
struct ReceiptScope {
    area_id: String,
    election_event_id: String,
    election_id: String,
}

/// Returns 400 for malformed ids, then checks the voter's own election event
/// and the requested election.
fn authorize_receipt(
    claims: &JwtClaims,
    input: &CreateBallotReceiptInput,
) -> Result<ReceiptScope, (Status, String)> {
    let canonical = |value: &str, field: &str| {
        parse_uuid_v4_field(value, field)
            .map(|uuid| uuid.to_string())
            .map_err(|error| (Status::BadRequest, error.to_string()))
    };
    let election_event_id =
        canonical(&input.election_event_id, "election_event_id")?;
    let election_id = canonical(&input.election_id, "election_id")?;
    let area_id = voter_check_scope(claims, &election_event_id, &election_id)?;
    Ok(ReceiptScope {
        area_id,
        election_event_id,
        election_id,
    })
}

/// Queues a ballot receipt for an election of the voter's own election
/// event.
#[instrument(skip_all)]
#[post("/create-ballot-receipt", format = "json", data = "<body>")]
pub async fn create_ballot_receipt(
    body: Json<CreateBallotReceiptInput>,
    claims: JwtClaims,
) -> Result<Json<CreateBallotReceiptOutput>, (Status, String)> {
    let input = body.into_inner();
    let tenant_id = claims.hasura_claims.tenant_id.clone();
    let executer_name = String::new();

    let scope = authorize_receipt(&claims, &input)?;
    ensure_checks_open(&tenant_id, &scope.election_event_id).await?;

    // Resolve before enqueueing: a durable task must not pair a real voter
    // identifier with the ballot or its receipt document.
    let voter_id = {
        let mut client = windmill::services::database::get_hasura_pool()
            .await
            .get()
            .await
            .map_err(|_| {
                (
                    Status::InternalServerError,
                    "Receipt unavailable".to_string(),
                )
            })?;
        let tx = client.transaction().await.map_err(|_| {
            (
                Status::InternalServerError,
                "Receipt unavailable".to_string(),
            )
        })?;
        let event =
            windmill::postgres::election_event::get_election_event_by_id(
                &tx,
                &tenant_id,
                &scope.election_event_id,
            )
            .await
            .map_err(|_| {
                (
                    Status::InternalServerError,
                    "Receipt unavailable".to_string(),
                )
            })?;
        windmill::services::vote_privacy::ballot_identity(
            &event,
            &claims.hasura_claims.user_id,
        )
        .await
        .map_err(|_| (Status::Forbidden, "Receipt unavailable".to_string()))?
    };
    let document_id: String = Uuid::new_v4().to_string();
    let celery_app = try_get_celery_app().await.map_err(|error| {
        (
            Status::InternalServerError,
            format!("The task queues are not available: {error:#}"),
        )
    })?;

    windmill::services::electoral_log_board::get_event_store(
        &scope.election_event_id,
    )
    .await
    .map_err(|_| {
        (
            Status::InternalServerError,
            "Receipt unavailable".to_string(),
        )
    })?
    .register_receipt_document(
        &scope.election_event_id,
        &document_id,
        &voter_id,
    )
    .await
    .map_err(|_| {
        (
            Status::InternalServerError,
            "Receipt unavailable".to_string(),
        )
    })?;

    // Insert the task execution record
    let task_execution = post(
        &tenant_id,
        Some(&scope.election_event_id),
        ETasksExecution::CREATE_BALLOT_RECEIPT,
        &executer_name,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to insert task execution record: {error:?}"),
        )
    })?;

    let celery_task_result = celery_app
        .send_task(
            windmill::tasks::create_ballot_receipt::create_ballot_receipt::new(
                document_id.clone(),
                input.ballot_id.clone(),
                input.ballot_tracker_url,
                tenant_id.clone(),
                scope.election_event_id,
                scope.election_id,
                scope.area_id,
                voter_id,
                task_execution.clone(),
            ),
        )
        .await;

    let task = match celery_task_result {
        Ok(task) => task,
        Err(error) => {
            return Err((
                Status::InternalServerError,
                format!("Error sending create_ballot_receipt task: {error:?}"),
            ));
        }
    };

    let _ = task;

    Ok(Json(CreateBallotReceiptOutput {
        id: document_id,
        ballot_id: input.ballot_id,
        status: "pending".to_string(),
        task_execution: task_execution,
    }))
}

#[cfg(test)]
mod create_ballot_receipt_scope_tests {
    use super::*;
    use crate::test_claims::Claims;

    const EVENT: &str = "b7e2d915-3c4a-4e8f-9a61-5d0f2c8b7e43";
    const OTHER_EVENT: &str = "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61";
    const ELECTION: &str = "0d3f6e2a-8b1c-4f7e-9a5d-6c2b1e0f4a87";

    fn voter() -> JwtClaims {
        Claims::new("tenant", "voter")
            .azp("voting-portal")
            .area("area")
            .election_event(EVENT)
            .authorized_elections(&[ELECTION])
            .roles(["user"])
            .build()
    }

    fn request(
        election_event_id: &str,
        election_id: &str,
    ) -> CreateBallotReceiptInput {
        CreateBallotReceiptInput {
            ballot_id: "ballot".into(),
            ballot_tracker_url: "https://example.com/ballot".into(),
            election_event_id: election_event_id.into(),
            election_id: election_id.into(),
        }
    }

    /// Another election event is refused; the voter's own is accepted.
    #[test]
    fn receipt_requires_the_voters_own_election_event() {
        assert_eq!(
            authorize_receipt(&voter(), &request(OTHER_EVENT, ELECTION))
                .unwrap_err()
                .0,
            Status::Forbidden
        );
        assert_eq!(
            authorize_receipt(&voter(), &request(EVENT, ELECTION)).unwrap(),
            ReceiptScope {
                area_id: "area".into(),
                election_event_id: EVENT.into(),
                election_id: ELECTION.into(),
            }
        );
    }

    /// Ids are compared as UUIDs, so letter case does not matter, and the
    /// route continues with the canonical ids.
    #[test]
    fn receipt_ids_are_compared_as_uuids() {
        let scope = authorize_receipt(
            &voter(),
            &request(&EVENT.to_uppercase(), &ELECTION.to_uppercase()),
        )
        .unwrap();
        assert_eq!(scope.election_event_id, EVENT);
        assert_eq!(scope.election_id, ELECTION);
    }

    /// Malformed ids are a client error, not an authorization failure.
    #[test]
    fn malformed_receipt_ids_get_400() {
        for input in [request("event", ELECTION), request(EVENT, "election")] {
            assert_eq!(
                authorize_receipt(&voter(), &input).unwrap_err().0,
                Status::BadRequest
            );
        }
    }
}
