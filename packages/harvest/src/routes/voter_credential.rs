// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::authorize_voter_election;
use crate::types::error_response::{ErrorCode, ErrorResponse, JsonError};
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::permissions::VoterPermissions;
use sequent_core::voter_credential::VoterCredential;
use serde::{Deserialize, Serialize};
use tracing::{error, instrument};
use uuid::Uuid;
use windmill::services::voter_credentials::{issue_for_voter, IssueError};

#[derive(Deserialize, Debug)]
pub struct IssueVoterCredentialInput {
    pub election_id: Uuid,
    /// The key the voter's browser keeps, in base64.
    pub voter_signing_pk: String,
}

#[derive(Serialize, Debug)]
pub struct IssueVoterCredentialOutput {
    pub voter_credential: VoterCredential,
}

/// A credential binding the key the signed-in voter's browser keeps to the
/// voter in the election event, in events whose voter signing policy is
/// `with-credential`. POST coming from the frontend->Hasura->Harvest->Here.
#[instrument(skip_all)]
#[post("/issue-voter-credential", format = "json", data = "<body>")]
pub async fn issue_voter_credential(
    body: Json<IssueVoterCredentialInput>,
    claims: JwtClaims,
) -> Result<Json<IssueVoterCredentialOutput>, JsonError> {
    let input = body.into_inner();
    let (area_id, voting_channel) = authorize_voter_election(
        &claims,
        vec![VoterPermissions::CAST_VOTE],
        &input.election_id.to_string(),
    )
    .map_err(|e| {
        ErrorResponse::new(
            Status::Unauthorized,
            &format!("{:?}", e),
            ErrorCode::Unauthorized,
        )
    })?;
    let voter_credential = issue_for_voter(
        &claims.hasura_claims.tenant_id,
        &claims.hasura_claims.user_id,
        &area_id,
        voting_channel,
        &input.voter_signing_pk,
    )
    .await
    .map_err(|error| match error {
        IssueError::Refused(reason) => ErrorResponse::new(
            Status::BadRequest,
            &reason,
            ErrorCode::CheckStatusFailed,
        ),
        IssueError::Failed(reason) => {
            error!("issue-voter-credential failed: {reason}");
            ErrorResponse::new(
                Status::InternalServerError,
                ErrorCode::InternalServerError.to_string().as_str(),
                ErrorCode::InternalServerError,
            )
        }
    })?;
    Ok(Json(IssueVoterCredentialOutput { voter_credential }))
}
