// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::services::authorization::{
    authorize, cast_vote_read_elections, elections_outside_permission_labels,
    event_elections_permission_labels, PermissionLabels,
};
use crate::services::dependencies::HarvestServices;
use crate::types::resources::{Aggregate, DataList, TotalAggregate};
use anyhow::Result;
use deadpool_postgres::{Client as DbClient, Transaction};
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use windmill::postgres::election::ElectionPermissionLabel;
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
    let scope = event_dashboard_scope(
        &hasura_transaction,
        &claims,
        &input.election_event_id,
    )
    .await?;
    if scope != DashboardScope::Event {
        return Err((
            Status::Forbidden,
            "A Post-limited user sees the dashboard per election only"
                .to_string(),
        ));
    }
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

/// Which dashboards of an election event a caller reads.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DashboardScope {
    /// The event-level dashboard, and that of each election they reach.
    Event,
    /// Only the dashboard of each election they reach: the event-level one
    /// counts elections, areas and enabled voters event-wide.
    Election,
}

/// The dashboards a caller reads, given every election of the event as
/// stored (not as their permission labels filter it). A caller with labels
/// reads the event-level dashboard only when their labels reach every
/// election of the event; an inspector of some Posts reads those Posts'
/// election-level dashboards, whose `/election/stats` is scoped by labels.
/// A caller without labels reads it as before Post scoping.
fn dashboard_scope(
    claims: &JwtClaims,
    elections: &[ElectionPermissionLabel],
) -> DashboardScope {
    let unreached = elections_outside_permission_labels(
        &PermissionLabels::from_claims(claims),
        elections,
    );
    if SigningCaller::from_claims(claims).limited_to_posts()
        && !unreached.is_empty()
    {
        DashboardScope::Election
    } else {
        DashboardScope::Event
    }
}

/// [`dashboard_scope`] for the event, read from the database only for a
/// caller with labels.
async fn event_dashboard_scope(
    hasura_transaction: &Transaction<'_>,
    claims: &JwtClaims,
    election_event_id: &str,
) -> Result<DashboardScope, (Status, String)> {
    if !SigningCaller::from_claims(claims).limited_to_posts() {
        return Ok(DashboardScope::Event);
    }
    let elections = event_elections_permission_labels(
        hasura_transaction,
        &claims.hasura_claims.tenant_id,
        election_event_id,
        None,
    )
    .await?;
    Ok(dashboard_scope(claims, &elections))
}

#[derive(Deserialize, Debug)]
pub struct DashboardScopeInput {
    election_event_id: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct DashboardScopeOutput {
    scope: DashboardScope,
}

/// The dashboards of the event the caller reads, so the Admin Portal shows
/// the event's Dashboard tab exactly when `/election-event/stats` answers:
/// its own list of elections is already filtered by the caller's labels.
#[instrument(skip(claims, services))]
#[post("/election-event/dashboard-scope", format = "json", data = "<body>")]
pub async fn get_election_event_dashboard_scope(
    body: Json<DashboardScopeInput>,
    claims: JwtClaims,
    services: &State<HarvestServices>,
) -> Result<Json<DashboardScopeOutput>, (Status, String)> {
    authorize(
        &claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::ADMIN_DASHBOARD_VIEW],
    )?;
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
    let scope = event_dashboard_scope(
        &hasura_transaction,
        &claims,
        &body.election_event_id,
    )
    .await?;
    Ok(Json(DashboardScopeOutput { scope }))
}

#[cfg(test)]
mod post_limited_tests {
    use super::*;
    use crate::test_claims::Claims;

    const POSTS: [&str; 4] = ["BANGKOK", "HONGKONG", "CANBERRA", "MELBOURNE"];

    fn caller(labels: &[&str]) -> JwtClaims {
        let claims = Claims::new("tenant", "inspector");
        if labels.is_empty() {
            claims.build()
        } else {
            claims.permission_labels(labels).build()
        }
    }

    fn election(id: &str, label: Option<&str>) -> ElectionPermissionLabel {
        ElectionPermissionLabel {
            election_id: id.to_string(),
            permission_label: label.map(str::to_string),
        }
    }

    /// One election per Post, each with the Post's label.
    fn four_posts() -> Vec<ElectionPermissionLabel> {
        POSTS
            .iter()
            .map(|post| election(&post.to_lowercase(), Some(post)))
            .collect()
    }

    #[test]
    fn a_caller_with_every_posts_label_reads_the_event_dashboard() {
        assert_eq!(
            dashboard_scope(&caller(&POSTS), &four_posts()),
            DashboardScope::Event
        );
    }

    #[test]
    fn a_caller_missing_a_posts_label_reads_it_per_election_only() {
        for labels in [&POSTS[..1], &POSTS[..3], &["SYDNEY"][..]] {
            assert_eq!(
                dashboard_scope(&caller(labels), &four_posts()),
                DashboardScope::Election,
                "{labels:?}"
            );
        }
    }

    #[test]
    fn a_caller_without_labels_reads_the_event_dashboard_as_before() {
        assert_eq!(
            dashboard_scope(&caller(&[]), &four_posts()),
            DashboardScope::Event
        );
    }

    #[test]
    fn unlabelled_elections_are_reached_by_every_caller() {
        let mut elections = four_posts();
        elections.push(election("open", None));
        assert_eq!(
            dashboard_scope(&caller(&POSTS), &elections),
            DashboardScope::Event
        );
        assert_eq!(
            dashboard_scope(&caller(&POSTS[..1]), &[election("open", None)]),
            DashboardScope::Event
        );
    }
}

#[cfg(test)]
#[path = "../../tests/support/election_event_stats_routes.rs"]
mod route_tests;
