// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{
    authorize, authorize_sealed_trustee_runner,
};
use crate::services::dependencies::HarvestServices;
use deadpool_postgres::Client as DbClient;
use protocol_board::{TrusteeBoardsResponse, TrusteeReport};
use rocket::serde::json::Json;
use rocket::{http::Status, State};
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::permissions::Permissions;
use serde::Serialize;
use tracing::instrument;
use windmill::services::trustee_boards;

#[derive(Serialize)]
pub struct TrusteeReportOutput {
    accepted: bool,
}

/// The boards the calling trustee has work on, with their kind and parent.
#[instrument(skip(claims, services))]
#[get("/trustee/boards")]
pub async fn list_trustee_boards(
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<TrusteeBoardsResponse>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TRUSTEE_CEREMONY],
    )?;
    let tenant_id = claims.hasura_claims.tenant_id.clone();

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;

    authorize_sealed_trustee_runner(&hasura_transaction, &claims).await?;
    let boards = trustee_boards::list_boards(
        &hasura_transaction,
        &tenant_id,
        claims.trustee.as_deref(),
    )
    .await
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;

    Ok(Json(boards))
}

/// The calling trustee's report about one of its boards.
#[instrument(skip(claims, services))]
#[post("/trustee/boards/report", format = "json", data = "<body>")]
pub async fn report_trustee_board(
    body: Json<TrusteeReport>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<TrusteeReportOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TRUSTEE_CEREMONY],
    )?;
    let tenant_id = claims.hasura_claims.tenant_id.clone();

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;

    authorize_sealed_trustee_runner(&hasura_transaction, &claims).await?;
    trustee_boards::report(
        hasura_transaction,
        &tenant_id,
        claims.trustee.as_deref(),
        body.into_inner(),
    )
    .await
    .map(|_| Json(TrusteeReportOutput { accepted: true }))
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))
}
