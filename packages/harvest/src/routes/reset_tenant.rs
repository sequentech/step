// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Settings → Configuration package → Reset: returns the admin's own tenant
//! to what it was before its first configuration package, so the package
//! and its roster can be imported again. See `windmill::services::tenant_reset`.

use crate::services::audit;
use crate::services::authorization::authorize;
use crate::services::tenant_activity::{TenantAction, TenantActivityRecorder};
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;
use tracing::instrument;
use uuid::Uuid;
use windmill::services::celery_app::get_celery_app;
use windmill::services::database::get_hasura_pool;
use windmill::services::tasks_execution::{post, update_fail};
use windmill::services::tenant_reset::{
    self, Preview, Refusal, ResetOptions, TenantToDelete, ERASE_BALLOTS_PHRASE,
};
use windmill::tasks::reset_tenant::reset_tenant_t;
use windmill::types::tasks::ETasksExecution;

/// How recent the admin's sign-in must be to reset.
const FRESH_AUTH_SECONDS: i64 = 300;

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
    /// The admin must sign in again before resetting.
    fresh_login_required: bool,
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
    /// The slugs of the other tenants the super-admin tenant's reset
    /// deletes, each typed by the admin.
    #[serde(default)]
    delete_tenants_confirmation: Option<Vec<String>>,
    /// The IDs of the tenants the dialog showed: a tenant deleted and
    /// created again under the same slug meanwhile is not the one reviewed.
    #[serde(default)]
    delete_tenant_ids: Option<Vec<String>>,
}

#[derive(Serialize, Debug)]
pub struct ResetTenantOutput {
    task_execution: TasksExecution,
}

type RouteError = (Status, String);

fn internal(error: impl std::fmt::Display) -> RouteError {
    (Status::InternalServerError, error.to_string())
}

fn is_fresh_login(claims: &JwtClaims, now: i64) -> bool {
    signed_in_recently(claims.auth_time, now)
}

fn signed_in_recently(auth_time: Option<i64>, now: i64) -> bool {
    auth_time
        .and_then(|authenticated| now.checked_sub(authenticated))
        .is_some_and(|age| (0..=FRESH_AUTH_SECONDS).contains(&age))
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

/// Whether the admin may delete tenants (`TENANT_DELETE` on their own
/// tenant), which the administration tenant's reset does: the reset
/// permission alone doesn't give it.
fn may_delete_tenants(claims: &JwtClaims) -> bool {
    authorize(
        claims,
        true,
        Some(claims.hasura_claims.tenant_id.clone()),
        vec![Permissions::TENANT_DELETE],
    )
    .is_ok()
}

/// What an admin without `TENANT_DELETE` sees of a reset that deletes other
/// tenants: a refusal, and nothing of those tenants, their refusals
/// (which name them) included.
fn without_tenant_deletion(mut preview: Preview) -> Preview {
    if !preview.tenants_to_delete.is_empty() {
        preview.tenants_to_delete.clear();
        preview
            .refusals
            .retain(|refusal| !matches!(refusal, Refusal::OtherTenant { .. }));
        preview.refusals.push(Refusal::MissingPermission {
            permission: Permissions::TENANT_DELETE.to_string(),
        });
    }
    preview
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

/// Refusals that stop a reset the admin confirmed: a ballot refusal, of the
/// tenant or of a tenant its reset deletes, does not when the deployment
/// allows erasing them and the admin typed the phrase.
pub fn blocking_refusals(
    refusals: &[Refusal],
    erase_ballots: bool,
) -> Vec<Refusal> {
    fn lifted(refusal: &Refusal, erase_ballots: bool) -> bool {
        match refusal {
            Refusal::Ballots {
                overridable: true, ..
            } => erase_ballots,
            Refusal::OtherTenant { refusal, .. } => {
                lifted(refusal, erase_ballots)
            }
            _ => false,
        }
    }
    refusals
        .iter()
        .filter(|refusal| !lifted(refusal, erase_ballots))
        .cloned()
        .collect()
}

/// The IDs of the tenants the reset deletes, once the admin typed the slug of
/// each and no other, and the dialog showed exactly these tenants.
pub fn confirmed_tenants_to_delete(
    tenants: &[TenantToDelete],
    typed: &[String],
    shown: &[String],
) -> Option<BTreeSet<String>> {
    let typed: BTreeSet<&str> = typed.iter().map(|slug| slug.trim()).collect();
    let expected: BTreeSet<&str> =
        tenants.iter().map(|tenant| tenant.slug.as_str()).collect();
    let ids: BTreeSet<Uuid> = tenants
        .iter()
        .filter_map(|tenant| Uuid::parse_str(&tenant.id).ok())
        .collect();
    let shown: Option<BTreeSet<Uuid>> =
        shown.iter().map(|id| Uuid::parse_str(id).ok()).collect();
    (typed == expected
        && ids.len() == tenants.len()
        && shown.is_some_and(|shown| shown == ids))
    .then(|| tenants.iter().map(|tenant| tenant.id.clone()).collect())
}

#[instrument(skip(claims))]
#[post("/tenant-reset-preview", format = "json", data = "<body>")]
pub async fn tenant_reset_preview(
    body: Json<TenantResetPreviewInput>,
    claims: JwtClaims,
) -> Result<Json<TenantResetPreviewOutput>, RouteError> {
    let tenant_id = own_tenant(&claims, &body.tenant_id)?;
    let slug = tenant_slug(&tenant_id).await?;
    let mut preview =
        tenant_reset::preview(&tenant_id).await.map_err(internal)?;
    if !may_delete_tenants(&claims) {
        preview = without_tenant_deletion(preview);
    }
    Ok(Json(TenantResetPreviewOutput {
        preview,
        slug,
        fresh_login_required: !is_fresh_login(
            &claims,
            chrono::Utc::now().timestamp(),
        ),
    }))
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
    if !is_fresh_login(&claims, chrono::Utc::now().timestamp()) {
        return Err((
            Status::Forbidden,
            "Sign in again before resetting the tenant".to_string(),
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
    if !preview.tenants_to_delete.is_empty() && !may_delete_tenants(&claims) {
        return Err((
            Status::Forbidden,
            "Deleting the other tenants needs the tenant deletion permission"
                .to_string(),
        ));
    }
    let blocking = blocking_refusals(&preview.refusals, erase_ballots);
    if !blocking.is_empty() {
        return Err((
            Status::Conflict,
            serde_json::to_string(&blocking).map_err(internal)?,
        ));
    }
    let Some(delete_tenants) = confirmed_tenants_to_delete(
        &preview.tenants_to_delete,
        input
            .delete_tenants_confirmation
            .as_deref()
            .unwrap_or_default(),
        input.delete_tenant_ids.as_deref().unwrap_or_default(),
    ) else {
        return Err((
            Status::BadRequest,
            "The tenants the reset deletes changed, or not every one was \
             typed: open the reset again"
                .to_string(),
        ));
    };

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
            ResetOptions {
                erase_ballots,
                delete_tenants,
            },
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

    fn to_delete(id: &str, slug: &str) -> TenantToDelete {
        TenantToDelete {
            id: id.into(),
            slug: slug.into(),
            election_events: vec![],
            rows: 0,
            cast_ballots: 0,
            sealed_ballots: 0,
        }
    }

    #[test]
    fn deleting_other_tenants_takes_the_tenant_deletion_permission() {
        let reset_only = reset_admin(CALLER_TENANT_ID);
        assert!(!may_delete_tenants(&reset_only));
        let both = admin_claims(
            CALLER_TENANT_ID,
            &[
                &Permissions::TENANT_RESET.to_string(),
                &Permissions::TENANT_DELETE.to_string(),
            ],
        );
        assert!(may_delete_tenants(&both));
    }

    #[test]
    fn without_the_permission_the_preview_hides_the_tenants_and_refuses() {
        let preview = Preview {
            enabled: true,
            has_baseline: true,
            baseline_captured_at: None,
            resetting: false,
            election_events: vec![],
            rows: Default::default(),
            cast_ballots: 0,
            sealed_ballots: 0,
            refusals: vec![
                Refusal::OtherTenant {
                    tenant_id: "a".into(),
                    slug: "alpha".into(),
                    refusal: Box::new(Refusal::TaskRunning {
                        task_id: "t".into(),
                        name: "export".into(),
                    }),
                },
                Refusal::NothingToReset,
            ],
            erase_ballots_phrase: ERASE_BALLOTS_PHRASE,
            tenants_to_delete: vec![to_delete("a", "alpha")],
        };
        let hidden = without_tenant_deletion(preview.clone());
        assert!(hidden.tenants_to_delete.is_empty());
        assert_eq!(
            hidden.refusals,
            [
                Refusal::NothingToReset,
                Refusal::MissingPermission {
                    permission: "tenant-delete".into()
                }
            ]
        );
        // Nothing to delete: nothing to refuse.
        let alone = Preview {
            tenants_to_delete: vec![],
            ..preview
        };
        assert_eq!(without_tenant_deletion(alone.clone()), alone);
    }

    #[test]
    fn the_tenants_a_reset_deletes_are_each_typed_and_were_shown() {
        const A: &str = "11111111-1111-4111-8111-111111111111";
        const B: &str = "22222222-2222-4222-8222-222222222222";
        let tenants = [to_delete(A, "alpha"), to_delete(B, "beta")];
        let strings = |values: &[&str]| -> Vec<String> {
            values.iter().map(|s| s.to_string()).collect()
        };
        let shown = strings(&[B, &A.to_uppercase()]);
        assert_eq!(
            confirmed_tenants_to_delete(
                &tenants,
                &strings(&["beta", " alpha "]),
                &shown
            ),
            Some([A.to_string(), B.to_string()].into())
        );
        for wrong in [
            strings(&["alpha"]),
            strings(&[]),
            strings(&["alpha", "beta", "gamma"]),
            strings(&["alpha", "Beta"]),
        ] {
            assert_eq!(
                confirmed_tenants_to_delete(&tenants, &wrong, &shown),
                None,
                "{wrong:?}"
            );
        }
        // A tenant deleted and created again under its slug: not the one shown.
        let recreated = [
            to_delete(A, "alpha"),
            to_delete("33333333-3333-4333-8333-333333333333", "beta"),
        ];
        assert_eq!(
            confirmed_tenants_to_delete(
                &recreated,
                &strings(&["alpha", "beta"]),
                &shown
            ),
            None
        );
        // No IDs sent (an older client): no deletion.
        assert_eq!(
            confirmed_tenants_to_delete(
                &tenants,
                &strings(&["alpha", "beta"]),
                &[]
            ),
            None
        );
        // No other tenant: nothing to type or show, nothing deleted.
        assert_eq!(
            confirmed_tenants_to_delete(&[], &[], &[]),
            Some(BTreeSet::new())
        );
        assert_eq!(
            confirmed_tenants_to_delete(&[], &strings(&["alpha"]), &[]),
            None
        );
    }

    #[test]
    fn the_typed_phrase_also_lifts_ballot_refusals_of_tenants_to_delete() {
        let other = |overridable| Refusal::OtherTenant {
            tenant_id: "t".into(),
            slug: "alpha".into(),
            refusal: Box::new(Refusal::Ballots {
                cast: 1,
                sealed: 0,
                overridable,
            }),
        };
        assert!(blocking_refusals(&[other(true)], true).is_empty());
        assert_eq!(blocking_refusals(&[other(true)], false), [other(true)]);
        assert_eq!(blocking_refusals(&[other(false)], true), [other(false)]);
        let provisioned = Refusal::OtherTenant {
            tenant_id: "t".into(),
            slug: "alpha".into(),
            refusal: Box::new(Refusal::OperatorProvisioned { tables: vec![] }),
        };
        assert_eq!(
            blocking_refusals(&[provisioned.clone()], true),
            [provisioned]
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
    fn the_claims_sign_in_time_decides_a_fresh_login() {
        let mut claims = reset_admin(CALLER_TENANT_ID);
        assert!(!is_fresh_login(&claims, 1_000));
        claims.auth_time = Some(1_000);
        assert!(is_fresh_login(&claims, 1_000));
        assert_eq!(
            internal("boom"),
            (Status::InternalServerError, "boom".to_string())
        );
    }

    #[test]
    fn a_reset_needs_a_recent_sign_in() {
        assert!(signed_in_recently(Some(1_000), 1_000 + FRESH_AUTH_SECONDS));
        assert!(!signed_in_recently(Some(1_000), 1_001 + FRESH_AUTH_SECONDS));
        assert!(!signed_in_recently(Some(1_000), 999));
        assert!(!signed_in_recently(None, 1_000));
    }
}
