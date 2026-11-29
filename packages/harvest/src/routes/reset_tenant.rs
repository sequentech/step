// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings → Configuration package → Reset: returns the admin's own tenant
//! to what it was before its first configuration package, so the package
//! and its roster can be imported again. See `windmill::services::tenant_reset`.

use super::architect_signer_roster::is_tenant_portal_token;
use crate::services::audit;
use crate::services::authorization::authorize;
use crate::services::tenant_activity::{TenantAction, TenantActivityRecorder};
use chrono::{DateTime, Local};
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::date::ISO8601;
use sequent_core::services::jwt::{has_gold_permission_at, JwtClaims};
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::instrument;
use uuid::Uuid;
use windmill::services::celery_app::get_celery_app;
use windmill::services::database::get_hasura_pool;
use windmill::services::tasks_execution::{post, update_fail};
use windmill::services::tenant_reset::{
    self, Preview, Refusal, ResetOptions, ERASE_BALLOTS_PHRASE,
};
use windmill::tasks::reset_tenant::reset_tenant_t;
use windmill::types::tasks::ETasksExecution;

#[derive(Deserialize, Debug)]
pub struct TenantResetPreviewInput {
    tenant_id: String,
}

#[derive(Serialize, Debug)]
pub struct TenantResetPreviewOutput {
    #[serde(flatten)]
    preview: Preview,
    /// What the admin types to confirm.
    slug: String,
}

#[derive(Deserialize, Debug)]
pub struct ResetTenantInput {
    tenant_id: String,
    /// The tenant's slug, typed by the admin.
    confirmation: String,
    /// `ERASE_BALLOTS_PHRASE`, typed by the admin, to erase cast or sealed
    /// ballots where the deployment allows it.
    #[serde(default)]
    erase_ballots_confirmation: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct ResetTenantOutput {
    task_execution: TasksExecution,
}

type RouteError = (Status, String);

fn internal(error: impl std::fmt::Display) -> RouteError {
    (Status::InternalServerError, error.to_string())
}

/// A reset needs a Gold sign-in made in this tenant's Admin Portal less
/// than a minute ago (`has_gold_permission`), as publishing does.
/// - The portal check refuses the Gold that `api-key-client` tokens get by
///   default from a client secret and a password, so no script can reset a
///   tenant without an interactive step-up.
/// - The sign-in time must be in the token: without it
///   `has_gold_permission` measures from the token's issue time, which a
///   refreshed token always has fresh.
fn is_fresh_gold_portal_sign_in(
    claims: &JwtClaims,
    tenant_id: &str,
    now: DateTime<Local>,
) -> bool {
    claims.auth_time.is_some()
        && is_tenant_portal_token(claims, tenant_id)
        && has_gold_permission_at(claims, now)
}

/// The admin resets their own tenant only.
fn own_tenant(
    claims: &JwtClaims,
    tenant_id: &str,
) -> Result<String, RouteError> {
    authorize(
        claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TENANT_RESET],
    )?;
    let target = Uuid::parse_str(tenant_id)
        .map_err(|_| (Status::BadRequest, "Invalid tenant ID".to_string()))?;
    let caller =
        Uuid::parse_str(&claims.hasura_claims.tenant_id).map_err(|_| {
            (Status::Unauthorized, "Invalid tenant identity".to_string())
        })?;
    if target != caller {
        return Err((
            Status::Forbidden,
            "A tenant can only be reset by its own admins".to_string(),
        ));
    }
    Ok(target.to_string())
}

/// The tenant's slug, what the admin types to confirm.
async fn tenant_slug(tenant_id: &str) -> Result<String, RouteError> {
    let client = get_hasura_pool().await.get().await.map_err(internal)?;
    let tenant = Uuid::parse_str(tenant_id).map_err(internal)?;
    let row = client
        .query_one(
            "SELECT slug FROM sequent_backend.tenant WHERE id = $1",
            &[&tenant],
        )
        .await
        .map_err(internal)?;
    Ok(row.get(0))
}

/// Refusals that stop a reset the admin confirmed: a ballot refusal does
/// not when the deployment allows erasing them and the admin typed the
/// phrase.
pub fn blocking_refusals(
    refusals: &[Refusal],
    erase_ballots: bool,
) -> Vec<Refusal> {
    refusals
        .iter()
        .filter(|refusal| {
            !matches!(
                refusal,
                Refusal::Ballots {
                    overridable: true,
                    ..
                } if erase_ballots
            )
        })
        .cloned()
        .collect()
}

#[instrument(skip(claims))]
#[post("/tenant-reset-preview", format = "json", data = "<body>")]
pub async fn tenant_reset_preview(
    body: Json<TenantResetPreviewInput>,
    claims: JwtClaims,
) -> Result<Json<TenantResetPreviewOutput>, RouteError> {
    let tenant_id = own_tenant(&claims, &body.tenant_id)?;
    let slug = tenant_slug(&tenant_id).await?;
    let preview = tenant_reset::preview(&tenant_id).await.map_err(internal)?;
    Ok(Json(TenantResetPreviewOutput { preview, slug }))
}

#[instrument(skip(claims, activity))]
#[post("/reset-tenant", format = "json", data = "<body>")]
pub async fn reset_tenant_f(
    body: Json<ResetTenantInput>,
    claims: JwtClaims,
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<ResetTenantOutput>, RouteError> {
    let input = body.into_inner();
    activity.record(
        &claims,
        TenantAction::ResetTenant,
        json!({"tenant_id": input.tenant_id}),
    );
    let tenant_id = own_tenant(&claims, &input.tenant_id)?;
    if !is_fresh_gold_portal_sign_in(&claims, &tenant_id, ISO8601::now()) {
        return Err((
            Status::Forbidden,
            "Verify with Gold in the Admin Portal before resetting the tenant"
                .to_string(),
        ));
    }
    let slug = tenant_slug(&tenant_id).await?;
    if input.confirmation.trim() != slug {
        return Err((
            Status::BadRequest,
            "Type the tenant's identifier to confirm".to_string(),
        ));
    }
    let erase_ballots = input
        .erase_ballots_confirmation
        .as_deref()
        .is_some_and(|phrase| phrase.trim() == ERASE_BALLOTS_PHRASE);
    // Its refusals include the super-admin tenant's while other tenants
    // exist, which the claim checks again.
    let preview = tenant_reset::preview(&tenant_id).await.map_err(internal)?;
    let blocking = blocking_refusals(&preview.refusals, erase_ballots);
    if !blocking.is_empty() {
        return Err((
            Status::Conflict,
            serde_json::to_string(&blocking).map_err(internal)?,
        ));
    }

    let executor_name = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());
    let task_execution = post(
        &tenant_id,
        None,
        ETasksExecution::RESET_TENANT,
        &executor_name,
    )
    .await
    .map_err(|error| {
        internal(format!("Failed to insert task execution record: {error:?}"))
    })?;

    let sent = get_celery_app()
        .await
        .send_task(reset_tenant_t::new(
            tenant_id.clone(),
            claims.hasura_claims.user_id.clone(),
            ResetOptions { erase_ballots },
            task_execution.clone(),
            Some(audit::actor(&claims)),
        ))
        .await;
    if let Err(error) = sent {
        let message = format!("Error sending the Reset Tenant task: {error}");
        let _ = update_fail(&task_execution, &message).await;
        return Err(internal(message));
    }
    Ok(Json(ResetTenantOutput { task_execution }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_phrase_lifts_only_an_overridable_ballot_refusal() {
        let overridable = Refusal::Ballots {
            cast: 1,
            sealed: 0,
            overridable: true,
        };
        let fixed = Refusal::Ballots {
            cast: 1,
            sealed: 0,
            overridable: false,
        };
        assert!(blocking_refusals(&[overridable.clone()], true).is_empty());
        assert_eq!(
            blocking_refusals(&[overridable.clone()], false),
            [overridable]
        );
        assert_eq!(blocking_refusals(&[fixed.clone()], true), [fixed]);
        assert_eq!(
            blocking_refusals(&[Refusal::Disabled], true),
            [Refusal::Disabled]
        );
    }

    use crate::services::authorization::test_claims::{
        admin_claims, CALLER_TENANT_ID, OTHER_TENANT_ID,
    };

    fn reset_admin(tenant_id: &str) -> JwtClaims {
        admin_claims(tenant_id, &[&Permissions::TENANT_RESET.to_string()])
    }

    #[test]
    fn an_admin_resets_only_their_own_tenant() {
        let claims = reset_admin(CALLER_TENANT_ID);
        assert_eq!(
            own_tenant(&claims, CALLER_TENANT_ID).unwrap(),
            CALLER_TENANT_ID
        );
        assert_eq!(
            own_tenant(&claims, OTHER_TENANT_ID).unwrap_err().0,
            Status::Forbidden
        );
        assert_eq!(
            own_tenant(&claims, "not-a-tenant").unwrap_err().0,
            Status::BadRequest
        );
        let without_role = admin_claims(CALLER_TENANT_ID, &[]);
        assert!(own_tenant(&without_role, CALLER_TENANT_ID).is_err());
    }

    #[test]
    fn internal_errors_keep_their_message() {
        assert_eq!(
            internal("boom"),
            (Status::InternalServerError, "boom".to_string())
        );
    }

    const SIGNED_IN_AT: i64 = 1_800_000_000;

    fn at(seconds: i64) -> DateTime<Local> {
        DateTime::<chrono::Utc>::from_timestamp(seconds, 0)
            .unwrap()
            .with_timezone(&Local)
    }

    /// A Gold sign-in in the caller tenant's Admin Portal at `SIGNED_IN_AT`.
    fn gold_portal_admin() -> JwtClaims {
        let mut claims = reset_admin(CALLER_TENANT_ID);
        claims.acr = "gold".to_string();
        claims.auth_time = Some(SIGNED_IN_AT);
        claims.iat = SIGNED_IN_AT;
        claims.iss =
            format!("https://keycloak.test/realms/tenant-{CALLER_TENANT_ID}");
        claims
    }

    fn passes(claims: &JwtClaims, seconds_after_sign_in: i64) -> bool {
        is_fresh_gold_portal_sign_in(
            claims,
            CALLER_TENANT_ID,
            at(SIGNED_IN_AT + seconds_after_sign_in),
        )
    }

    #[test]
    fn a_fresh_gold_sign_in_in_the_admin_portal_resets() {
        let claims = gold_portal_admin();
        assert!(passes(&claims, 0));
        assert!(passes(&claims, 59));
        let mut mfa = gold_portal_admin();
        mfa.acr = "gold-mfa".to_string();
        assert!(passes(&mfa, 30));
    }

    #[test]
    fn a_gold_sign_in_older_than_a_minute_does_not_reset() {
        assert!(!passes(&gold_portal_admin(), 60));
        assert!(!passes(&gold_portal_admin(), 301));
    }

    #[test]
    fn a_silver_sign_in_does_not_reset_however_recent() {
        let mut claims = gold_portal_admin();
        claims.acr = "silver".to_string();
        assert!(!passes(&claims, 0));
        claims.acr = "1".to_string();
        assert!(!passes(&claims, 0));
    }

    #[test]
    fn gold_from_another_client_does_not_reset() {
        // api-key-client tokens are Gold by default, from a secret and a password.
        let mut claims = gold_portal_admin();
        claims.azp = "api-key-client".to_string();
        assert!(!passes(&claims, 0));
        claims.azp = "cli-account-admin".to_string();
        assert!(!passes(&claims, 0));
    }

    #[test]
    fn gold_from_another_realm_does_not_reset() {
        let mut claims = gold_portal_admin();
        claims.iss =
            format!("https://keycloak.test/realms/tenant-{OTHER_TENANT_ID}");
        assert!(!passes(&claims, 0));
        claims.iss = format!(
            "https://keycloak.test/realms/tenant-{CALLER_TENANT_ID}-event-{OTHER_TENANT_ID}"
        );
        assert!(!passes(&claims, 0));
    }

    #[test]
    fn a_token_without_its_sign_in_time_does_not_reset() {
        // Without auth_time, has_gold_permission would measure from iat,
        // which a refreshed token always has fresh.
        let mut claims = gold_portal_admin();
        claims.auth_time = None;
        assert!(!passes(&claims, 0));
    }
}
