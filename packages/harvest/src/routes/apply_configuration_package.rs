// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Preview or apply a whole configuration delivery to the caller's tenant.
//! The task does the work; this checks the caller holds every section's
//! permission and stamps the rights the event import uses from their token.

use crate::routes::architect_signer_roster::is_tenant_portal_token;
use crate::routes::insert_election_event::stamp_initiators;
use crate::services::audit;
use crate::services::authorization::authorize;
use crate::services::tenant_activity::{TenantAction, TenantActivityRecorder};
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::election_config::package_contract::Requirements;
use sequent_core::services::{jwt::JwtClaims, uuid_validation::parse_uuid_v4};
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use tracing::instrument;
use windmill::services::celery_app::get_celery_app;
use windmill::services::import::configuration_package_apply::ApplyMode;
use windmill::services::import::configuration_package_projects::{
    ProjectsChoice, ProjectsOperator,
};
use windmill::services::import::configuration_package_selection::Selection;
use windmill::services::tasks_execution::{post, update_fail};
use windmill::tasks::apply_configuration_package::{
    self, ApplyConfigurationPackageBody,
};
use windmill::tasks::import_election_event::ImportElectionEventBody;
use windmill::types::tasks::ETasksExecution;

#[derive(Serialize, Deserialize, Debug)]
pub struct ApplyConfigurationPackageInput {
    tenant_id: String,
    document_id: String,
    mode: ApplyMode,
    /// The action declares it nullable: absent and null both mean none.
    #[serde(default)]
    requirements: Option<Requirements>,
    /// Exact successful preview for portal-managed package application.
    #[serde(default)]
    preview_task_id: Option<String>,
    #[serde(default)]
    keep_messaging_providers: Option<BTreeSet<String>>,
    /// Digest of the authenticated inner ZIP; also requests signed-only admission.
    #[serde(default)]
    encrypted_payload_sha256: Option<String>,
    /// Whether to import the package's schedule into Projects. Absent and
    /// null mean not chosen. Unrelated to `requirements`, which say what the
    /// package must carry.
    #[serde(default)]
    projects: Option<ProjectsChoice>,
    /// The operator's explicit timezone for a new project whose schedule
    /// names none or several. Shown in the Preview and bound to the Apply;
    /// never guessed from the browser.
    #[serde(default)]
    projects_timezone: Option<String>,
    /// The sections to import, plus "census" with "election-event". Absent
    /// and null import every section carried (older clients). Unknown or
    /// repeated names are refused. Unrelated to `requirements`. When given,
    /// an Apply must confirm this operator's Preview with the same list.
    #[serde(default)]
    import_sections: Option<Selection>,
}

/// An IANA zone name, as the operator chose it: bounded and plain. The
/// Projects plugin validates that the zone exists.
fn projects_timezone(
    choice: ProjectsChoice,
    timezone: Option<String>,
) -> Result<Option<String>, (Status, String)> {
    let Some(timezone) = timezone.map(|zone| zone.trim().to_owned()) else {
        return Ok(None);
    };
    if choice != ProjectsChoice::Import {
        return Err((
            Status::BadRequest,
            "A Projects timezone is chosen only with Import Projects".into(),
        ));
    }
    if timezone.is_empty()
        || timezone.len() > 64
        || !timezone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b))
    {
        return Err((Status::BadRequest, "Invalid Projects timezone".into()));
    }
    Ok(Some(timezone))
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ApplyConfigurationPackageOutput {
    task_execution: TasksExecution,
}

/// Every permission a package's sections need, for preview as for apply: a
/// preview reads the same tenant state an application changes.
pub const PACKAGE_PERMISSIONS: [Permissions; 6] = [
    Permissions::TENANT_WRITE,
    Permissions::USER_WRITE,
    Permissions::ROLE_WRITE,
    Permissions::TRUSTEE_CREATE,
    Permissions::TRUSTEE_WRITE,
    Permissions::ELECTION_EVENT_CREATE,
];

fn authorize_apply(
    claims: &JwtClaims,
    tenant_id: &str,
) -> Result<(), (Status, String)> {
    authorize(
        claims,
        true,
        Some(tenant_id.to_string()),
        PACKAGE_PERMISSIONS.to_vec(),
    )
}

/// The operator a chosen Projects import runs as: the verified tenant
/// administrator's own token (its tenant realm, subject and roles), which
/// must already hold tenant-write and projects-manage on the request's
/// tenant. Nothing is granted or provisioned for it; without the rights the
/// request is refused before a task exists.
fn projects_operator(
    claims: &JwtClaims,
    tenant_id: &str,
) -> Result<ProjectsOperator, (Status, String)> {
    let forbidden = || {
        (
            Status::Forbidden,
            "Importing Projects needs tenant-write and projects-manage on this tenant. Clear Import Projects, or ask for those permissions".to_string(),
        )
    };
    // An interactive Admin Portal session of the tenant's own realm, not a
    // service account, event-realm or other client's token with the role.
    if !is_tenant_portal_token(claims, tenant_id) {
        return Err(forbidden());
    }
    let identity = crate::routes::plugin_platform::identity(claims)
        .map_err(|_| forbidden())?;
    if parse_uuid_v4(tenant_id).ok() != Some(identity.tenant_id) {
        return Err(forbidden());
    }
    for permission in [Permissions::TENANT_WRITE, Permissions::PROJECTS_MANAGE]
    {
        identity
            .require(&permission.to_string())
            .map_err(|_| forbidden())?;
    }
    Ok(ProjectsOperator {
        tenant_id: identity.tenant_id.to_string(),
        user_id: identity.user_id,
        username: identity.username,
        roles: identity.roles,
    })
}

/// Bind the selected Preview to the verified actor without returning their
/// OIDC subject or creating a stable cross-task identifier in task records.
fn managed_preview_operator_binding(
    claims: &JwtClaims,
    tenant_id: &str,
    mode: ApplyMode,
    current_task: &str,
    confirmed_preview: Option<&str>,
) -> Option<String> {
    let tenant = parse_uuid_v4(tenant_id).ok()?;
    if tenant.to_string() != tenant_id
        || claims.hasura_claims.tenant_id != tenant_id
        || !is_tenant_portal_token(claims, tenant_id)
        || claims.sub.is_empty()
        || claims.sub.len() > 255
    {
        return None;
    }
    let preview_task = match mode {
        ApplyMode::Preview => current_task,
        // Without a confirmed preview this only authenticates the request for
        // a historical result. Windmill still requires the named Preview to submit.
        ApplyMode::Apply => confirmed_preview.unwrap_or(current_task),
    };
    let preview = parse_uuid_v4(preview_task).ok()?;
    if preview.to_string() != preview_task {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(b"sequent-package-preview-operator/1\0");
    hash.update(tenant.as_bytes());
    hash.update(preview.as_bytes());
    hash.update(claims.sub.as_bytes());
    Some(format!("{:x}", hash.finalize()))
}

#[instrument(skip(claims, activity))]
#[post("/apply-configuration-package", format = "json", data = "<input>")]
pub async fn apply_configuration_package_route(
    claims: JwtClaims,
    input: Json<ApplyConfigurationPackageInput>,
    activity: TenantActivityRecorder<'_>,
) -> Result<Json<ApplyConfigurationPackageOutput>, (Status, String)> {
    let input = input.into_inner();
    activity.record(
        &claims,
        TenantAction::ApplyConfigurationPackage,
        json!({
            "tenant_id": input.tenant_id,
            "document_id": input.document_id,
            "mode": input.mode,
        }),
    );
    authorize_apply(&claims, &input.tenant_id)?;
    if input
        .encrypted_payload_sha256
        .as_deref()
        .is_some_and(|sha| {
            sha.len() != 64 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err((
            Status::BadRequest,
            "Invalid encrypted package digest".into(),
        ));
    }
    let projects = input.projects.unwrap_or_default();
    // Checked for a preview as for an application: a preview reads the
    // tenant's Projects as the import would.
    let projects_operator = match projects {
        ProjectsChoice::Import => {
            Some(projects_operator(&claims, &input.tenant_id)?)
        }
        ProjectsChoice::Skip => None,
    };
    let projects_timezone =
        projects_timezone(projects, input.projects_timezone.clone())?;
    let mut event_import = ImportElectionEventBody {
        tenant_id: input.tenant_id.clone(),
        document_id: input.document_id.clone(),
        password: None,
        check_only: Some(false),
        sha256: None,
        may_write_secret_attributes: false,
        secret_write_initiator: None,
        importer: None,
        messaging_config_permission: Default::default(),
        privileges: Default::default(),
    };
    stamp_initiators(&mut event_import, &claims);
    let executed_by = claims
        .name
        .clone()
        .unwrap_or_else(|| claims.hasura_claims.user_id.clone());
    let task_execution = post(
        &input.tenant_id,
        None,
        ETasksExecution::APPLY_CONFIGURATION_PACKAGE,
        &executed_by,
    )
    .await
    .map_err(|error| {
        (
            Status::InternalServerError,
            format!("Failed to insert task execution record: {error:?}"),
        )
    })?;
    let operator_binding = managed_preview_operator_binding(
        &claims,
        &input.tenant_id,
        input.mode,
        &task_execution.id,
        input.preview_task_id.as_deref(),
    );
    let portable_messaging_authorized = authorize(
        &claims,
        true,
        Some(input.tenant_id.clone()),
        vec![
            Permissions::MESSAGING_ACCOUNT_READ,
            Permissions::MESSAGING_ACCOUNT_WRITE,
            Permissions::MESSAGING_CONFIG_WRITE,
        ],
    )
    .is_ok();
    let body = ApplyConfigurationPackageBody {
        tenant_id: input.tenant_id.clone(),
        document_id: input.document_id.clone(),
        mode: input.mode,
        requirements: input.requirements.unwrap_or_default(),
        preview_task_id: input.preview_task_id,
        keep_messaging_providers: input
            .keep_messaging_providers
            .unwrap_or_default(),
        encrypted_payload_sha256: input.encrypted_payload_sha256,
        managed_preview_operator_binding: operator_binding,
        portable_messaging_authorized,
        event_import,
        audit_actor: Some(audit::actor(&claims)),
        executed_by,
        projects,
        projects_operator,
        projects_timezone,
        selection: input.import_sections,
    };
    let sent = get_celery_app()
        .await
        .send_task(
            apply_configuration_package::apply_configuration_package::new(
                body,
                task_execution.clone(),
            ),
        )
        .await;
    if let Err(error) = sent {
        let message = format!(
            "Error sending apply_configuration_package task: {error:?}"
        );
        let _ = update_fail(&task_execution, &message).await;
        return Err((Status::InternalServerError, message));
    }
    Ok(Json(ApplyConfigurationPackageOutput { task_execution }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::authorization::test_claims::{
        admin_claims, CALLER_TENANT_ID, OTHER_TENANT_ID,
    };

    fn claims_holding(held: &[&Permissions]) -> JwtClaims {
        let roles: Vec<String> = held.iter().map(|p| p.to_string()).collect();
        let roles: Vec<&str> = roles.iter().map(String::as_str).collect();
        admin_claims(CALLER_TENANT_ID, &roles)
    }

    #[test]
    fn managed_operator_binding_uses_verified_subject_and_the_specific_preview()
    {
        let tenant = CALLER_TENANT_ID;
        let first = "550e8400-e29b-41d4-a716-446655440000";
        let second = "550e8400-e29b-41d4-a716-446655440001";
        let mut claims = admin_claims(tenant, &[]);
        claims.iss = format!("https://login.example/realms/tenant-{tenant}");
        claims.sub = "test-subject-1".into();
        let stamp = |claims: &JwtClaims, mode, current, preview| {
            managed_preview_operator_binding(
                claims, tenant, mode, current, preview,
            )
        };
        let preview = stamp(&claims, ApplyMode::Preview, first, None).unwrap();
        claims.preferred_username = Some("A different display name".into());
        assert_eq!(
            stamp(&claims, ApplyMode::Apply, second, Some(first)),
            Some(preview.clone())
        );
        assert_ne!(
            stamp(&claims, ApplyMode::Preview, second, None),
            Some(preview.clone())
        );
        claims.sub = "test-subject-2".into();
        assert_ne!(
            stamp(&claims, ApplyMode::Apply, second, Some(first)),
            Some(preview)
        );
        // An unconfirmed request can identify this operator for a historical receipt.
        // It has no preview_task_id and cannot pass a submitting Apply's confirmation.
        assert_eq!(
            stamp(&claims, ApplyMode::Apply, second, None),
            stamp(&claims, ApplyMode::Preview, second, None)
        );
        claims.iss = format!(
            "https://login.example/realms/tenant-{tenant}-event-sample"
        );
        assert!(stamp(&claims, ApplyMode::Preview, first, None).is_none());
        assert!(managed_preview_operator_binding(
            &claims,
            OTHER_TENANT_ID,
            ApplyMode::Preview,
            first,
            None
        )
        .is_none());
    }

    #[test]
    fn requirements_may_be_absent_or_null() {
        for body in [
            json!({"tenant_id": "t", "document_id": "d", "mode": "preview"}),
            json!({"tenant_id": "t", "document_id": "d", "mode": "preview", "requirements": null}),
        ] {
            let input: ApplyConfigurationPackageInput =
                serde_json::from_value(body).unwrap();
            assert_eq!(
                input.requirements.unwrap_or_default(),
                Requirements::default()
            );
        }
    }

    #[test]
    fn import_sections_are_optional_but_strict_when_given() {
        let parse = |value: Option<serde_json::Value>| {
            let mut body = json!({"tenant_id": "t", "document_id": "d", "mode": "preview"});
            if let Some(value) = value {
                body["import_sections"] = value;
            }
            serde_json::from_value::<ApplyConfigurationPackageInput>(body)
        };
        // Older clients: absent or null, everything carried is imported.
        assert!(parse(None).unwrap().import_sections.is_none());
        assert!(parse(Some(json!(null))).unwrap().import_sections.is_none());
        let selected =
            parse(Some(json!(["tenant-settings", "election-event", "census"])))
                .unwrap()
                .import_sections
                .unwrap();
        assert!(!selected.includes(
            sequent_core::election_config::package_contract::Section::Trustees
        ));
        for invalid in [
            json!(["trustee"]),
            json!(["projects"]),
            json!(["tenant-settings", "tenant-settings"]),
            json!(["election-event"]),
            json!("tenant-settings"),
            json!([null]),
        ] {
            assert!(parse(Some(invalid.clone())).is_err(), "{invalid}");
        }
    }

    fn portal_claims(roles: &[&str]) -> JwtClaims {
        let mut claims = admin_claims(CALLER_TENANT_ID, roles);
        claims.iss =
            format!("https://login.example/realms/tenant-{CALLER_TENANT_ID}");
        claims.sub = claims.hasura_claims.user_id.clone();
        claims
    }

    #[test]
    fn projects_are_imported_only_as_an_operator_who_already_holds_the_rights()
    {
        let operator = projects_operator(
            &portal_claims(&["admin-user", "tenant-write", "projects-manage"]),
            CALLER_TENANT_ID,
        )
        .unwrap();
        assert_eq!(operator.tenant_id, CALLER_TENANT_ID);
        // The token's roles, never more.
        assert_eq!(
            operator.roles,
            ["admin-user", "tenant-write", "projects-manage"]
        );
        for roles in [
            &["admin-user", "tenant-write"][..],
            &["admin-user", "projects-manage"],
            &["tenant-write", "projects-manage"],
        ] {
            let error =
                projects_operator(&portal_claims(roles), CALLER_TENANT_ID)
                    .unwrap_err();
            assert_eq!(error.0, Status::Forbidden, "{roles:?}");
        }
        // Another tenant, an event-realm token or a mismatched subject.
        let all = ["admin-user", "tenant-write", "projects-manage"];
        assert!(
            projects_operator(&portal_claims(&all), OTHER_TENANT_ID).is_err()
        );
        let mut event_token = portal_claims(&all);
        event_token.iss.push_str("-event-sample");
        assert!(projects_operator(&event_token, CALLER_TENANT_ID).is_err());
        let mut other_subject = portal_claims(&all);
        other_subject.sub = "someone-else".into();
        assert!(projects_operator(&other_subject, CALLER_TENANT_ID).is_err());
        // Holding the roles is not enough without an interactive Admin
        // Portal session: another client's or a non-bearer token is refused.
        let mut other_client = portal_claims(&all);
        other_client.azp = "service-client".into();
        assert!(projects_operator(&other_client, CALLER_TENANT_ID).is_err());
        let mut not_bearer = portal_claims(&all);
        not_bearer.typ = "ID".into();
        assert!(projects_operator(&not_bearer, CALLER_TENANT_ID).is_err());
    }

    #[test]
    fn a_projects_timezone_is_explicit_bounded_and_only_with_import() {
        assert_eq!(projects_timezone(ProjectsChoice::Import, None), Ok(None));
        assert_eq!(
            projects_timezone(
                ProjectsChoice::Import,
                Some(" Asia/Manila ".into())
            ),
            Ok(Some("Asia/Manila".into()))
        );
        for bad in ["", "Asia/Manila; DROP", &"A".repeat(65), "Europe/../x y"] {
            assert!(
                projects_timezone(ProjectsChoice::Import, Some(bad.into()))
                    .is_err(),
                "{bad}"
            );
        }
        assert!(projects_timezone(ProjectsChoice::Skip, Some("UTC".into()))
            .is_err());
    }

    #[test]
    fn a_projects_choice_may_be_absent_null_or_named_but_nothing_else() {
        for (value, expected) in [
            (None, ProjectsChoice::Skip),
            (Some(json!(null)), ProjectsChoice::Skip),
            (Some(json!("skip")), ProjectsChoice::Skip),
            (Some(json!("import")), ProjectsChoice::Import),
        ] {
            let mut body =
                json!({"tenant_id": "t", "document_id": "d", "mode": "apply"});
            if let Some(value) = value {
                body["projects"] = value;
            }
            let input: ApplyConfigurationPackageInput =
                serde_json::from_value(body).unwrap();
            assert_eq!(input.projects.unwrap_or_default(), expected);
        }
        assert!(serde_json::from_value::<ApplyConfigurationPackageInput>(
            json!({"tenant_id": "t", "document_id": "d", "mode": "apply", "projects": true})
        )
        .is_err());
    }

    #[test]
    fn applying_needs_every_sections_permission_on_the_callers_tenant() {
        let all: Vec<&Permissions> = PACKAGE_PERMISSIONS.iter().collect();
        let claims = claims_holding(&all);
        assert!(authorize_apply(&claims, CALLER_TENANT_ID).is_ok());
        assert_eq!(
            authorize_apply(&claims, OTHER_TENANT_ID).unwrap_err().0,
            Status::Unauthorized
        );
        // Control above; now drop one permission at a time.
        for missing in &PACKAGE_PERMISSIONS {
            let held: Vec<&Permissions> =
                all.iter().copied().filter(|p| *p != missing).collect();
            assert!(
                authorize_apply(&claims_holding(&held), CALLER_TENANT_ID)
                    .is_err(),
                "{missing:?} must be required"
            );
        }
    }
}
