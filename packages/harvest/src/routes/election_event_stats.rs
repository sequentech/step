// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{authorize, cast_vote_read_elections};
use crate::services::dependencies::HarvestServices;
use crate::types::resources::{Aggregate, DataList, TotalAggregate};
use anyhow::Result;
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use windmill::services::cast_votes::{
    get_count_distinct_voters_by_channel, get_count_votes_per_day,
    get_top_count_votes_by_ip, CastVoteCountByIp, CastVotesPerDay,
    ListCastVotesByIpFilter, VotersByChannel, VotesTimeResolution,
};
use windmill::services::election_event_statistics::{
    get_count_areas, get_count_elections,
};
use windmill::services::signing::SigningCaller;
use windmill::services::users::count_keycloak_enabled_users;

#[derive(Serialize, Deserialize, Debug)]
pub struct ElectionEventStatsInput {
    election_event_id: String,
    start_date: String,
    end_date: String,
    user_timezone: String,
    #[serde(default)]
    time_resolution: VotesTimeResolution,
    bucket_count: Option<i32>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ElectionEventStatsOutput {
    total_eligible_voters: i64,
    total_distinct_voters: i64,
    voters_by_channel: Vec<VotersByChannel>,
    total_areas: i64,
    total_elections: i64,
    votes_per_day: Vec<CastVotesPerDay>,
}

#[instrument(skip(claims, services))]
#[post("/election-event/stats", format = "json", data = "<body>")]
pub async fn get_election_event_stats(
    body: Json<ElectionEventStatsInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<ElectionEventStatsOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::ADMIN_DASHBOARD_VIEW],
    )?;
    refuse_post_limited(&SigningCaller::from_claims(&claims))?;
    let input = body.into_inner();
    let tenant_id: String = claims.hasura_claims.tenant_id.clone();

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error loading hasura db client: {err}"),
            )
        })?;
    let hasura_transaction =
        hasura_db_client.transaction().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error creating a transaction: {err}"),
            )
        })?;
    let mut keycloak_db_client: DbClient = services
        .databases
        .keycloak()
        .await
        .get()
        .await
        .map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error loading keycloak db client: {err}"),
            )
        })?;
    let keycloak_transaction =
        keycloak_db_client.transaction().await.map_err(|err| {
            (
                Status::InternalServerError,
                format!("Error creating a transaction: {err}"),
            )
        })?;

    let elections = cast_vote_read_elections(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
        None,
    )
    .await?;

    let voters_by_channel = get_count_distinct_voters_by_channel(
        &hasura_transaction,
        tenant_id.as_str(),
        input.election_event_id.as_str(),
        elections.as_deref(),
    )
    .await
    .map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error retrieving voters_by_channel: {err}"),
        )
    })?;
    let total_distinct_voters: i64 =
        voters_by_channel.iter().map(|item| item.count).sum();

    let total_elections: i64 = get_count_elections(
        &hasura_transaction,
        &tenant_id.as_str(),
        &input.election_event_id.as_str(),
    )
    .await
    .map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error retrieving total_elections: {err}"),
        )
    })?;

    let total_areas: i64 = get_count_areas(
        &hasura_transaction,
        &tenant_id.as_str(),
        &input.election_event_id.as_str(),
    )
    .await
    .map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error retrieving total_areas: {err}"),
        )
    })?;

    let votes_per_day: Vec<CastVotesPerDay> = get_count_votes_per_day(
        &hasura_transaction,
        &tenant_id.as_str(),
        &input.election_event_id.as_str(),
        &input.start_date.as_str(),
        &input.end_date.as_str(),
        elections.as_deref(),
        &input.user_timezone.as_str(),
        input.time_resolution,
        input.bucket_count,
    )
    .await
    .map_err(|err| {
        (
            Status::InternalServerError,
            format!("Error retrieving votes_per_day: {err}"),
        )
    })?;

    let realm_name =
        get_event_realm(tenant_id.as_str(), input.election_event_id.as_str());

    let total_eligible_voters: i64 =
        count_keycloak_enabled_users(&keycloak_transaction, &realm_name)
            .await
            .map_err(|e| (Status::InternalServerError, format!("{:?}", e)))?;

    Ok(Json(ElectionEventStatsOutput {
        total_distinct_voters,
        voters_by_channel,
        total_areas,
        total_eligible_voters: total_eligible_voters.into(),
        total_elections: total_elections.into(),
        votes_per_day,
    }))
}

#[derive(Deserialize, Debug)]
pub struct GetTopCastVotesByIp {
    election_event_id: String,
    limit: Option<i32>,
    offset: Option<i32>,
    ip: Option<String>,
    country: Option<String>,
    election_id: Option<String>,
}

/// Historical ballot IP attribution is no longer exposed. Private network reads
/// use the explicitly authorized and audited forensic actions.
#[post("/election-event/top-votes-by-ip", format = "json", data = "<body>")]
pub async fn get_election_event_top_votes_by_ip(
    claims: JwtClaims,
    body: Json<GetTopCastVotesByIp>,
    _services: &State<HarvestServices>,
) -> Result<Json<DataList<CastVoteCountByIp>>, (Status, String)> {
    let _ = body;
    authorize(
        &claims,
        false,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::FORENSIC_READ],
    )?;
    Err((
        Status::Gone,
        "Use the audited forensic network actions".into(),
    ))
}

/// The event-level dashboard is not for Post-limited users (inspectors with
/// permission labels): its election, area and enabled-voter counts are
/// event-wide. They use the election-level dashboard of their own Post,
/// whose `/election/stats` is scoped by labels.
fn refuse_post_limited(caller: &SigningCaller) -> Result<(), (Status, String)> {
    if caller.limited_to_posts() {
        return Err((
            Status::Forbidden,
            "A Post-limited user sees the dashboard per election only"
                .to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod post_limited_tests {
    use super::*;
    use serde_json::json;

    fn caller(labels: &[&str]) -> SigningCaller {
        let mut caller = SigningCaller::from_claims(
            &serde_json::from_value(json!({
                "exp": 1, "iat": 0, "jti": "test", "iss": "test",
                "sub": "inspector", "typ": "Bearer", "azp": "admin-portal",
                "acr": "1", "allowed-origins": [], "scope": "openid",
                "email_verified": false,
                "https://hasura.io/jwt/claims": {
                    "x-hasura-default-role": "admin-user",
                    "x-hasura-tenant-id": "tenant",
                    "x-hasura-user-id": "inspector",
                    "x-hasura-allowed-roles": ["admin-user"]
                }
            }))
            .unwrap(),
        );
        caller.labels = labels.iter().map(|label| label.to_string()).collect();
        caller
    }

    #[test]
    fn post_limited_callers_cannot_read_the_event_dashboard() {
        let refused = refuse_post_limited(&caller(&["post-a"])).unwrap_err();
        assert_eq!(refused.0, Status::Forbidden);
        assert!(refuse_post_limited(&caller(&[])).is_ok());
    }
}

#[cfg(test)]
#[path = "../../tests/support/election_event_stats_routes.rs"]
mod route_tests;
