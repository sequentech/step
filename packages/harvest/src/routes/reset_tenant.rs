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
use std::collections::BTreeSet;
use tracing::instrument;
use uuid::Uuid;
use windmill::services::celery_app::get_celery_app;
use windmill::services::tasks_execution::{post, update_fail};
use windmill::services::tenant_reset::{
    self, OtherTenant, Preview, Refusal, ResetOptions, CONFIRMATION_PHRASE,
    ERASE_BALLOTS_PHRASE,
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
    confirmation_phrase: &'static str,
}

#[derive(Deserialize, Debug)]
pub struct ResetTenantInput {
    tenant_id: String,
    /// `CONFIRMATION_PHRASE`, typed by the admin.
    confirmation: String,
    /// `ERASE_BALLOTS_PHRASE`, typed by the admin, to erase cast or sealed
    /// ballots where the deployment allows it.
    #[serde(default)]
    erase_ballots_confirmation: Option<String>,
    /// The slugs of the other tenants the admin chose to delete with the
    /// super-admin tenant's reset, each typed by the admin.
    #[serde(default)]
    delete_tenants_confirmation: Option<Vec<String>>,
    /// The IDs of the tenants the admin chose to delete: a tenant deleted
    /// and created again under the same slug meanwhile is not the one
    /// reviewed. None chosen keeps every other tenant.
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

/// A reset needs a Gold sign-in made in this tenant's Admin Portal less
/// than a minute ago (`has_gold_permission`), as publishing does.
/// - The portal check refuses the Gold that `api-key-client` tokens get by
///   default from a client secret and a password, so no script can reset a
///   tenant without an interactive step-up.
/// - The sign-in time must be in the token: without it
///   `has_gold_permission` measures from the token's issue time, which a
///   refreshed token always has fresh.
/// - A sign-in time ahead of this server's clock by more than
///   `MAX_AUTH_TIME_SKEW_SECONDS` is refused: it would stay fresh longer
///   than a minute.
fn is_fresh_gold_portal_sign_in(
    claims: &JwtClaims,
    tenant_id: &str,
    now: DateTime<Local>,
) -> bool {
    claims.auth_time.is_some_and(|auth_time| {
        auth_time <= now.timestamp() + MAX_AUTH_TIME_SKEW_SECONDS
    }) && is_tenant_portal_token(claims, tenant_id)
        && has_gold_permission_at(claims, now)
}

/// How far ahead of this server's clock a sign-in time may be, as for the
/// trustee keys' step-up.
const MAX_AUTH_TIME_SKEW_SECONDS: i64 = 30;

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
/// tenant), which the administration tenant's reset can also do: the reset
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

/// What an admin without `TENANT_DELETE` sees of the administration
/// tenant's reset: nothing of the other tenants, which it keeps.
fn without_other_tenants(mut preview: Preview) -> Preview {
    preview.other_tenants.clear();
    // Before any choice, an other tenant's refusal here is one whose rows an
    // unfinished reset already deleted (its ballots are still to erase):
    // its reason stays, its name doesn't.
    preview.refusals = std::mem::take(&mut preview.refusals)
        .into_iter()
        .map(|refusal| match refusal {
            Refusal::OtherTenant { refusal, .. } => *refusal,
            refusal => refusal,
        })
        .collect();
    preview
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

/// The IDs of the tenants the admin chose to delete, once each is one of
/// the `others` the reset may delete now and the admin typed the slug of each
/// and no other. Choosing none keeps every other tenant.
pub fn confirmed_tenants_to_delete(
    others: &[OtherTenant],
    typed: &[String],
    chosen: &[String],
) -> Option<BTreeSet<String>> {
    let chosen: BTreeSet<Uuid> = chosen
        .iter()
        .map(|id| Uuid::parse_str(id).ok())
        .collect::<Option<_>>()?;
    let tenants: Vec<&OtherTenant> = others
        .iter()
        .filter(|tenant| {
            Uuid::parse_str(&tenant.id).is_ok_and(|id| chosen.contains(&id))
        })
        .collect();
    let typed: BTreeSet<&str> = typed.iter().map(|slug| slug.trim()).collect();
    let expected: BTreeSet<&str> =
        tenants.iter().map(|tenant| tenant.slug.as_str()).collect();
    (tenants.len() == chosen.len() && typed == expected)
        .then(|| tenants.iter().map(|tenant| tenant.id.clone()).collect())
}

/// The refusals of a reset that deletes `chosen` of the other tenants: the
/// tenant's own, and those of each tenant chosen, which name it. Deleting a
/// tenant is something to reset.
pub fn refusals_with_chosen(
    preview: &Preview,
    chosen: &BTreeSet<String>,
) -> Vec<Refusal> {
    let mut refusals: Vec<Refusal> = preview
        .refusals
        .iter()
        .filter(|refusal| {
            chosen.is_empty() || **refusal != Refusal::NothingToReset
        })
        .cloned()
        .collect();
    for tenant in &preview.other_tenants {
        if chosen.contains(&tenant.id) {
            refusals.extend(tenant.refusals.iter().map(|refusal| {
                Refusal::OtherTenant {
                    tenant_id: tenant.id.clone(),
                    slug: tenant.slug.clone(),
                    refusal: Box::new(refusal.clone()),
                }
            }));
        }
    }
    refusals
}

#[instrument(skip(claims))]
#[post("/tenant-reset-preview", format = "json", data = "<body>")]
pub async fn tenant_reset_preview(
    body: Json<TenantResetPreviewInput>,
    claims: JwtClaims,
) -> Result<Json<TenantResetPreviewOutput>, RouteError> {
    let tenant_id = own_tenant(&claims, &body.tenant_id)?;
    let mut preview =
        tenant_reset::preview(&tenant_id, Some(&claims.hasura_claims.user_id))
            .await
            .map_err(internal)?;
    if !may_delete_tenants(&claims) {
        preview = without_other_tenants(preview);
    }
    Ok(Json(TenantResetPreviewOutput {
        preview,
        confirmation_phrase: CONFIRMATION_PHRASE,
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
    if !is_fresh_gold_portal_sign_in(&claims, &tenant_id, ISO8601::now()) {
        return Err((
            Status::Forbidden,
            "Verify with Gold in the Admin Portal before resetting the tenant"
                .to_string(),
        ));
    }
    if input.confirmation.trim() != CONFIRMATION_PHRASE {
        return Err((
            Status::BadRequest,
            format!("Type {CONFIRMATION_PHRASE} to confirm"),
        ));
    }
    let erase_ballots = input
        .erase_ballots_confirmation
        .as_deref()
        .is_some_and(|phrase| phrase.trim() == ERASE_BALLOTS_PHRASE);
    let chosen = input.delete_tenant_ids.as_deref().unwrap_or_default();
    if !chosen.is_empty() && !may_delete_tenants(&claims) {
        return Err((
            Status::Forbidden,
            "Deleting other tenants needs the tenant deletion permission"
                .to_string(),
        ));
    }
    // The claim checks them all again.
    let preview =
        tenant_reset::preview(&tenant_id, Some(&claims.hasura_claims.user_id))
            .await
            .map_err(internal)?;
    let Some(delete_tenants) = confirmed_tenants_to_delete(
        &preview.other_tenants,
        input
            .delete_tenants_confirmation
            .as_deref()
            .unwrap_or_default(),
        chosen,
    ) else {
        return Err((
            Status::BadRequest,
            "The tenants chosen for deletion changed, or not every one was \
             typed: open the reset again"
                .to_string(),
        ));
    };
    let blocking = blocking_refusals(
        &refusals_with_chosen(&preview, &delete_tenants),
        erase_ballots,
    );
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
    use windmill::services::tenant_reset::realm::CallerRefusal;

    #[test]
    fn typed_phrase_lifts_only_an_overridable_ballot_refusal() {
        let overridable = Refusal::Ballots {
            cast: 1,
            sealed: 0,
            overridable: true,
            elections: vec![],
        };
        let fixed = Refusal::Ballots {
            cast: 1,
            sealed: 0,
            overridable: false,
            elections: vec![],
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
        // Ballots that can't be counted aren't erased on the phrase: it
        // isn't known what it would erase.
        assert_eq!(
            blocking_refusals(&[Refusal::BallotsUnknown], true),
            [Refusal::BallotsUnknown]
        );
    }

    #[test]
    fn an_admin_who_would_lose_access_is_refused_before_any_task() {
        let caller = Refusal::CallerAccess {
            access: CallerRefusal::RolesLost {
                roles: vec!["sign-generate-vvpat".to_string()],
            },
        };
        assert_eq!(
            blocking_refusals(&[caller.clone()], true),
            [caller.clone()]
        );
        assert_eq!(blocking_refusals(&[caller.clone()], false), [caller]);
    }

    fn other(id: &str, slug: &str) -> OtherTenant {
        OtherTenant {
            id: id.into(),
            slug: slug.into(),
            election_events: vec![],
            rows: 0,
            cast_ballots: 0,
            sealed_ballots: 0,
            refusals: vec![],
        }
    }

    fn preview(refusals: Vec<Refusal>, others: Vec<OtherTenant>) -> Preview {
        Preview {
            enabled: true,
            has_baseline: true,
            baseline_captured_at: None,
            resetting: false,
            election_events: vec![],
            rows: Default::default(),
            cast_ballots: 0,
            sealed_ballots: 0,
            refusals,
            erase_ballots_phrase: ERASE_BALLOTS_PHRASE,
            other_tenants: others,
            leftovers: Default::default(),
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
    fn without_the_permission_the_preview_hides_the_other_tenants_only() {
        let mut busy = other("a", "alpha");
        busy.refusals = vec![Refusal::TaskRunning {
            task_id: "t".into(),
            name: "export".into(),
        }];
        let full = preview(vec![Refusal::NothingToReset], vec![busy]);
        let hidden = without_other_tenants(full.clone());
        assert!(hidden.other_tenants.is_empty());
        // The reset keeps them: nothing more is refused.
        assert_eq!(hidden.refusals, full.refusals);

        // A tenant an unfinished reset deleted the rows of still has
        // ballots to erase: the reason shows, not the tenant.
        let ballots = Refusal::Ballots {
            cast: 3,
            sealed: 0,
            overridable: true,
            elections: vec![],
        };
        let pending = preview(
            vec![Refusal::OtherTenant {
                tenant_id: "a".into(),
                slug: "alpha".into(),
                refusal: Box::new(ballots.clone()),
            }],
            vec![],
        );
        let hidden = without_other_tenants(pending.clone());
        assert_eq!(hidden.refusals, [ballots.clone()]);
        // Either way, the ballots stop the reset until the phrase is typed.
        assert_eq!(blocking_refusals(&hidden.refusals, false), [ballots]);
        assert!(blocking_refusals(&hidden.refusals, true).is_empty());
        assert_eq!(
            blocking_refusals(&pending.refusals, false),
            pending.refusals
        );
        assert!(blocking_refusals(&pending.refusals, true).is_empty());
    }

    #[test]
    fn only_the_tenants_chosen_are_deleted_each_typed() {
        const A: &str = "11111111-1111-4111-8111-111111111111";
        const B: &str = "22222222-2222-4222-8222-222222222222";
        let others = [other(A, "alpha"), other(B, "beta")];
        let strings = |values: &[&str]| -> Vec<String> {
            values.iter().map(|s| s.to_string()).collect()
        };
        // Both, in any order and case.
        assert_eq!(
            confirmed_tenants_to_delete(
                &others,
                &strings(&["beta", " alpha "]),
                &strings(&[B, &A.to_uppercase()])
            ),
            Some([A.to_string(), B.to_string()].into())
        );
        // One: the other is kept.
        assert_eq!(
            confirmed_tenants_to_delete(
                &others,
                &strings(&["beta"]),
                &strings(&[B])
            ),
            Some([B.to_string()].into())
        );
        // None: every other tenant is kept, with nothing to type.
        assert_eq!(
            confirmed_tenants_to_delete(&others, &[], &[]),
            Some(BTreeSet::new())
        );
        for (typed, chosen) in [
            // Not typed, typed for another, or a slug typed too many.
            (strings(&[]), strings(&[B])),
            (strings(&["alpha"]), strings(&[B])),
            (strings(&["alpha", "beta"]), strings(&[B])),
            (strings(&["Beta"]), strings(&[B])),
            // A slug typed with nothing chosen deletes nothing.
            (strings(&["alpha"]), strings(&[])),
            // Not one of the tenants the reset may delete, or not an ID.
            (
                strings(&["beta"]),
                strings(&["33333333-3333-4333-8333-333333333333"]),
            ),
            (strings(&["beta"]), strings(&["beta"])),
        ] {
            assert_eq!(
                confirmed_tenants_to_delete(&others, &typed, &chosen),
                None,
                "{typed:?} {chosen:?}"
            );
        }
        // A tenant deleted and created again under its slug: not the one
        // chosen.
        let recreated = [other("33333333-3333-4333-8333-333333333333", "beta")];
        assert_eq!(
            confirmed_tenants_to_delete(
                &recreated,
                &strings(&["beta"]),
                &strings(&[B])
            ),
            None
        );
    }

    #[test]
    fn only_the_refusals_of_tenants_chosen_stop_the_reset() {
        const A: &str = "11111111-1111-4111-8111-111111111111";
        const B: &str = "22222222-2222-4222-8222-222222222222";
        let running = Refusal::TaskRunning {
            task_id: "t".into(),
            name: "export".into(),
        };
        let mut busy = other(A, "alpha");
        busy.refusals = vec![running.clone()];
        let full = preview(
            vec![Refusal::NothingToReset],
            vec![busy, other(B, "beta")],
        );
        // Keeping them all: only the tenant's own refusals.
        assert_eq!(
            refusals_with_chosen(&full, &BTreeSet::new()),
            [Refusal::NothingToReset]
        );
        // Deleting one is something to reset, and its refusals count.
        assert_eq!(refusals_with_chosen(&full, &[B.to_string()].into()), []);
        assert_eq!(
            refusals_with_chosen(&full, &[A.to_string()].into()),
            [Refusal::OtherTenant {
                tenant_id: A.into(),
                slug: "alpha".into(),
                refusal: Box::new(running),
            }]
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
                elections: vec![],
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
    fn a_gold_sign_in_ahead_of_the_clock_resets_only_within_the_skew() {
        assert!(passes(&gold_portal_admin(), -MAX_AUTH_TIME_SKEW_SECONDS));
        assert!(!passes(
            &gold_portal_admin(),
            -MAX_AUTH_TIME_SKEW_SECONDS - 1
        ));
        assert!(!passes(&gold_portal_admin(), -3600));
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
