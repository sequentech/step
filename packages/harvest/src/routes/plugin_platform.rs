// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Authenticated tenant plugin gateway. Input never selects the tenant or actor.
use crate::ports::identity::IdentityAdmin;
use crate::services::audit;
use crate::services::dependencies::HarvestServices;
use rocket::{
    fairing::AdHoc, http::Status, response::status::Custom, serde::json::Json,
    State,
};
use sequent_core::services::{jwt::JwtClaims, keycloak::get_tenant_realm};
use sequent_core::types::keycloak::Permission;
use sequent_core::types::permissions::Permissions;
use sequent_plugin_api::PluginError;
use sequent_plugin_host::{
    postgres::{PluginState, Registry, RoleProvisioner},
    Identity, TENANT_WRITE,
};
use sequent_plugin_projects::application::operations::{
    IMPORT_SCHEDULE, PREVIEW_SCHEDULE_IMPORT,
};
use sequent_plugin_projects::application::MANIFEST as PROJECTS;
use sequent_plugin_projects::Projects;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;
use windmill::services::import::configuration_package_projects::{
    classify_plan, Availability,
};
use windmill::services::import::configuration_package_schedule::{
    applied_package_schedule, package_schedule, plan_input, PackagePlan,
    PackageScheduleError, ScheduleMember,
};
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;

/// Bounds a remote Keycloak failure while the lifecycle row lock is held.
const PROVISIONING_TIMEOUT: Duration = Duration::from_secs(30);
const ADMIN_GROUP: &str = "admin";
const PLUGIN_ROLE_DESCRIPTION: &str = "Bundled plugin permission";

/// Every plugin compiled into this release. Remote code is never registered.
pub fn registry() -> Result<Registry, PluginError> {
    Registry::new(vec![Box::new(Projects)])
}

/// Refuses to launch when a bundled plugin is incompatible with the host.
pub fn registry_fairing() -> AdHoc {
    AdHoc::try_on_ignite("Bundled plugins", |rocket| async {
        match registry() {
            Ok(registry) => Ok(rocket.manage(registry)),
            Err(error) => {
                tracing::error!("Cannot register bundled plugins: {error}");
                Err(rocket)
            }
        }
    })
}

type ApiError = Custom<Json<Value>>;

fn api_error(error: PluginError) -> ApiError {
    let (status, code) = match &error {
        PluginError::Forbidden => (Status::Forbidden, "plugin-forbidden"),
        PluginError::Disabled => (Status::Forbidden, "plugin-disabled"),
        PluginError::Incompatible => (Status::Conflict, "plugin-incompatible"),
        PluginError::NotFound => (Status::NotFound, "plugin-not-found"),
        PluginError::Conflict(_) => (Status::Conflict, "plugin-conflict"),
        PluginError::StateConflict => {
            (Status::Conflict, "plugin-state-conflict")
        }
        PluginError::InvalidInput(_) => {
            (Status::BadRequest, "plugin-invalid-input")
        }
        PluginError::Storage(detail) => {
            tracing::error!("Plugin gateway failed: {detail}");
            (Status::InternalServerError, "plugin-unavailable")
        }
    };
    let current = match &error {
        PluginError::Conflict(record) => Some(record.as_ref()),
        _ => None,
    };
    Custom(
        status,
        Json(json!({
            "message": error.to_string(),
            "extensions": {"code": code, "current": current},
        })),
    )
}

fn unavailable(error: impl ToString) -> ApiError {
    api_error(PluginError::Storage(error.to_string()))
}

/// The plugin host identity of a tenant administrator's own token: its
/// tenant, subject and roles, as verified; nothing is added to them.
pub(crate) fn identity(claims: &JwtClaims) -> Result<Identity, ApiError> {
    let forbidden = || api_error(PluginError::Forbidden);
    let tenant_id = Uuid::parse_str(&claims.hasura_claims.tenant_id)
        .map_err(|_| forbidden())?;
    let tenant_realm =
        format!("/realms/{}", get_tenant_realm(&tenant_id.to_string()));
    // A signed event-realm token is not an administrative tenant session, even
    // if an event realm happens to define a similarly named role.
    if claims.hasura_claims.election_event_id.is_some()
        || !claims.iss.ends_with(&tenant_realm)
        || claims.sub != claims.hasura_claims.user_id
    {
        return Err(forbidden());
    }
    let identity = Identity {
        tenant_id,
        user_id: claims.sub.clone(),
        username: claims
            .preferred_username
            .clone()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| claims.sub.clone()),
        roles: claims.hasura_claims.allowed_roles.clone(),
    };
    identity
        .require(&Permissions::ADMIN_USER.to_string())
        .map_err(api_error)?;
    Ok(identity)
}

struct KeycloakRoles<'a>(&'a dyn IdentityAdmin);

#[rocket::async_trait]
impl RoleProvisioner for KeycloakRoles<'_> {
    async fn ensure_admin_roles(
        &self,
        tenant: Uuid,
        permissions: &[&str],
    ) -> Result<(), PluginError> {
        let storage =
            |error: anyhow::Error| PluginError::Storage(error.to_string());
        let realm = get_tenant_realm(&tenant.to_string());
        for permission in permissions {
            let (matches, _) = self
                .0
                .client()
                .await
                .map_err(storage)?
                .list_permissions(
                    &realm,
                    Some((*permission).into()),
                    None,
                    None,
                )
                .await
                .map_err(storage)?;
            if !matches
                .iter()
                .any(|role| role.name.as_deref() == Some(permission))
            {
                self.0
                    .client()
                    .await
                    .map_err(storage)?
                    .create_permission(
                        &realm,
                        &Permission {
                            id: None,
                            attributes: None,
                            container_id: None,
                            description: Some(PLUGIN_ROLE_DESCRIPTION.into()),
                            name: Some((*permission).into()),
                        },
                    )
                    .await
                    .map_err(storage)?;
            }
        }
        let (groups, _) = self
            .0
            .client()
            .await
            .map_err(storage)?
            .list_roles(&realm, Some(ADMIN_GROUP.into()), None, None)
            .await
            .map_err(storage)?;
        let admin_id = groups
            .iter()
            .find(|group| group.name.as_deref() == Some(ADMIN_GROUP))
            .and_then(|group| group.id.as_deref())
            .ok_or_else(|| {
                PluginError::Storage(
                    "The tenant's admin group is missing".into(),
                )
            })?;
        // Adds role mappings; the group's other permissions are unchanged.
        self.0
            .client()
            .await
            .map_err(storage)?
            .set_role_permissions(
                &realm,
                admin_id,
                &permissions.iter().map(|name| (*name).to_owned()).collect(),
            )
            .await
            .map_err(storage)
    }
}

#[derive(Serialize)]
pub struct Output {
    data: Value,
}

#[get("/plugins")]
pub async fn tenant_plugins(
    claims: JwtClaims,
    registry: &State<Registry>,
    services: &State<HarvestServices>,
) -> Result<Json<Output>, ApiError> {
    let identity = identity(&claims)?;
    let mut client = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(unavailable)?;
    let tx = client.transaction().await.map_err(unavailable)?;
    let plugins = registry.list(&tx, &identity).await.map_err(api_error)?;
    Ok(Json(Output {
        data: json!({ "plugins": plugins }),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetState {
    plugin_id: String,
    state: PluginState,
    expected_version: i32,
}

#[post("/plugins/state", format = "json", data = "<input>")]
pub async fn set_tenant_plugin_state(
    claims: JwtClaims,
    input: Json<SetState>,
    registry: &State<Registry>,
    services: &State<HarvestServices>,
) -> Result<Json<Output>, ApiError> {
    let identity = identity(&claims)?;
    identity.require(TENANT_WRITE).map_err(api_error)?;
    let mut client = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(unavailable)?;
    let tx = client.transaction().await.map_err(unavailable)?;
    audit::act_for(&tx, &claims)
        .await
        .map_err(|(_, message)| unavailable(message))?;
    // Partial role provisioning is safe to retry; the enabled state is only
    // committed after every role and group mapping exists.
    tokio::time::timeout(
        PROVISIONING_TIMEOUT,
        registry.set_state(
            &tx,
            &identity,
            &input.plugin_id,
            input.state,
            input.expected_version,
            &KeycloakRoles(services.identity.as_ref()),
        ),
    )
    .await
    .map_err(unavailable)?
    .map_err(api_error)?;
    let plugins = registry.list(&tx, &identity).await.map_err(api_error)?;
    tx.commit().await.map_err(unavailable)?;
    kick_audit_log_outbox();
    Ok(Json(Output {
        data: json!({ "plugins": plugins }),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Execute {
    plugin_id: String,
    operation: String,
    data: Value,
}

#[post("/plugins/execute", format = "json", data = "<input>")]
pub async fn execute_plugin_operation(
    claims: JwtClaims,
    input: Json<Execute>,
    registry: &State<Registry>,
    services: &State<HarvestServices>,
) -> Result<Json<Output>, ApiError> {
    let identity = identity(&claims)?;
    let request = input.into_inner();
    registry
        .authorize(&identity, &request.plugin_id, &request.operation)
        .map_err(api_error)?;
    let mut client = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(unavailable)?;
    let tx = client.transaction().await.map_err(unavailable)?;
    audit::act_for(&tx, &claims)
        .await
        .map_err(|(_, message)| unavailable(message))?;
    // Dropping the transaction on any error rolls back every write.
    let data = registry
        .execute(
            &tx,
            &identity,
            &request.plugin_id,
            &request.operation,
            request.data,
        )
        .await
        .map_err(api_error)?;
    tx.commit().await.map_err(unavailable)?;
    kick_audit_log_outbox();
    Ok(Json(Output { data }))
}

/// A schedule import names an uploaded configuration package and nothing it
/// contains: the schedule, revision and digest are read from the package's
/// verified bytes, never from the request.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct PackageScheduleImport {
    /// The tenant's uploaded configuration package (a signed ZIP).
    #[serde(default)]
    document_id: Option<String>,
    /// Or a successful package application of the tenant in Settings (its
    /// task id): the server takes the document and the package digest from
    /// that receipt, never from the request.
    #[serde(default)]
    applied_task_id: Option<String>,
    /// The name of a new project; a reimport keeps the project's own name.
    name: String,
    /// The timezone of a new project, where the schedule names several.
    #[serde(default)]
    timezone: Option<String>,
}

/// Where a plan's package comes from: exactly one of an upload or a receipt.
#[derive(Debug, PartialEq, Eq)]
enum PackageSource<'a> {
    Upload(&'a str),
    Applied(&'a str),
}

impl PackageScheduleImport {
    fn source(&self) -> Result<PackageSource<'_>, PluginError> {
        match (&self.document_id, &self.applied_task_id) {
            (Some(document), None) => Ok(PackageSource::Upload(document)),
            (None, Some(task)) => Ok(PackageSource::Applied(task)),
            _ => Err(PluginError::InvalidInput(
                "Name either an uploaded package or an applied one".into(),
            )),
        }
    }
}

/// The host-only operation's input. A package carrying workbook tasks uses
/// the same source instructions as Settings: an empty schedule does not
/// revoke earlier schedule rows. Keep explicit empty-schedule clearing for
/// older schedule-only packages imported through this standalone dialog.
fn package_schedule_input(
    plan: PackagePlan,
    request: &PackageScheduleImport,
) -> Result<Value, PluginError> {
    if plan.tasks.is_some() {
        return match classify_plan(
            Ok(plan),
            &request.name,
            request.timezone.as_deref(),
        ) {
            Availability::Ready(input) => Ok(input),
            Availability::Absent(message) | Availability::Invalid(message) => {
                Err(PluginError::InvalidInput(message))
            }
        };
    }
    let with_schedule = match &plan.schedule {
        ScheduleMember::Carried(_) => true,
        ScheduleMember::Absent(message) => {
            return Err(PluginError::InvalidInput(message.clone()))
        }
        ScheduleMember::NoEvent => {
            return Err(PluginError::InvalidInput(
                "The package carries no election event, so it has no schedule to plan".into(),
            ))
        }
    };
    Ok(plan_input(
        &plan,
        with_schedule,
        &request.name,
        request.timezone.as_deref(),
    ))
}

fn package_error(error: PackageScheduleError) -> ApiError {
    match error {
        // The standalone dialog needs a schedule: a package without one is
        // refused there, as before.
        PackageScheduleError::Refused(message)
        | PackageScheduleError::Absent(message) => {
            api_error(PluginError::InvalidInput(message))
        }
        PackageScheduleError::Unavailable(error) => {
            unavailable(format!("{error:#}"))
        }
    }
}

/// Verifies the package and runs `operation` with what it carries, in one
/// transaction. A preview is rolled back; an import commits.
async fn package_schedule_operation(
    claims: JwtClaims,
    request: PackageScheduleImport,
    registry: &Registry,
    services: &HarvestServices,
    operation: &str,
) -> Result<Json<Output>, ApiError> {
    let identity = identity(&claims)?;
    registry
        .authorize_host(&identity, PROJECTS.id, operation)
        .map_err(api_error)?;
    let mut client = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .map_err(unavailable)?;
    let tx = client.transaction().await.map_err(unavailable)?;
    audit::act_for(&tx, &claims)
        .await
        .map_err(|(_, message)| unavailable(message))?;
    let tenant_id = identity.tenant_id.to_string();
    let plan = match request.source().map_err(api_error)? {
        PackageSource::Upload(document) => {
            package_schedule(&tx, &tenant_id, document).await
        }
        PackageSource::Applied(task) => {
            applied_package_schedule(&tx, &tenant_id, task).await
        }
    }
    .map_err(package_error)?;
    let input = package_schedule_input(plan, &request).map_err(api_error)?;
    let data = registry
        .execute_host(&tx, &identity, PROJECTS.id, operation, input)
        .await
        .map_err(api_error)?;
    if operation == IMPORT_SCHEDULE {
        tx.commit().await.map_err(unavailable)?;
        kick_audit_log_outbox();
    }
    // Dropping a preview's transaction rolls it back and releases the import
    // lock taken to verify the package.
    Ok(Json(Output { data }))
}

/// What importing the package's schedule into its project would change.
#[post(
    "/plugins/projects/schedule-import/preview",
    format = "json",
    data = "<input>"
)]
pub async fn preview_project_schedule_import(
    claims: JwtClaims,
    input: Json<PackageScheduleImport>,
    registry: &State<Registry>,
    services: &State<HarvestServices>,
) -> Result<Json<Output>, ApiError> {
    package_schedule_operation(
        claims,
        input.into_inner(),
        registry,
        services,
        PREVIEW_SCHEDULE_IMPORT,
    )
    .await
}

/// Imports the package's schedule into its project, or updates it.
#[post("/plugins/projects/schedule-import", format = "json", data = "<input>")]
pub async fn import_project_schedule(
    claims: JwtClaims,
    input: Json<PackageScheduleImport>,
    registry: &State<Registry>,
    services: &State<HarvestServices>,
) -> Result<Json<Output>, ApiError> {
    package_schedule_operation(
        claims,
        input.into_inner(),
        registry,
        services,
        IMPORT_SCHEDULE,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::authorization::test_claims::admin_claims;
    use chrono::Utc;
    use sequent_plugin_api::Record;
    use windmill::services::import::configuration_package_schedule::{
        PackageSchedule, PackageTask,
    };

    const TENANT: &str = "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61";

    fn tenant_admin(roles: &[&str]) -> JwtClaims {
        let mut claims = admin_claims(TENANT, roles);
        claims.iss = format!("https://login.example/realms/tenant-{TENANT}");
        claims.sub = claims.hasura_claims.user_id.clone();
        claims
    }

    #[test]
    fn scope_comes_only_from_a_tenant_admin_token() {
        let mut claims = tenant_admin(&["admin-user", "projects-read"]);
        assert_eq!(identity(&claims).unwrap().tenant_id.to_string(), TENANT);

        claims.iss.push_str("-event-other");
        assert!(identity(&claims).is_err());

        let mut claims = tenant_admin(&["admin-user"]);
        claims.sub = "different-user".into();
        assert!(identity(&claims).is_err());

        let mut claims = tenant_admin(&["admin-user"]);
        claims.hasura_claims.election_event_id =
            Some(Uuid::new_v4().to_string());
        assert!(identity(&claims).is_err());

        let mut claims = tenant_admin(&["admin-user"]);
        claims.hasura_claims.tenant_id = "not-a-uuid".into();
        assert!(identity(&claims).is_err());
    }

    #[test]
    fn tokens_without_the_admin_role_are_refused() {
        let error = identity(&tenant_admin(&["projects-read"])).unwrap_err();
        assert_eq!(error.0, Status::Forbidden);
        assert_eq!(error.1 .0["extensions"]["code"], "plugin-forbidden");
    }

    #[test]
    fn requests_cannot_choose_a_tenant_or_unknown_fields() {
        assert!(serde_json::from_value::<Execute>(json!({
            "plugin_id": "projects", "operation": "list-projects",
            "data": {}, "tenant_id": TENANT,
        }))
        .is_err());
        assert!(serde_json::from_value::<SetState>(json!({
            "plugin_id": "projects", "state": "enabled",
            "expected_version": 0, "tenant_id": TENANT,
        }))
        .is_err());
        assert!(serde_json::from_value::<SetState>(json!({
            "plugin_id": "projects", "state": "on", "expected_version": 0,
        }))
        .is_err());
    }

    #[test]
    fn a_schedule_import_names_a_package_and_nothing_it_contains() {
        let request = json!({"document_id": "d", "name": "Plan"});
        assert!(
            serde_json::from_value::<PackageScheduleImport>(request).is_ok()
        );
        for field in [
            "source",
            "schedule",
            "elections",
            "revision",
            "sha256",
            "tenant_id",
        ] {
            let mut forged = json!({"document_id": "d", "name": "Plan"});
            forged[field] = json!("forged");
            assert!(
                serde_json::from_value::<PackageScheduleImport>(forged)
                    .is_err(),
                "{field}"
            );
        }
    }

    #[test]
    fn a_schedule_import_names_an_upload_or_a_receipt_never_both() {
        let read = |value: serde_json::Value| -> PackageScheduleImport {
            serde_json::from_value(value).unwrap()
        };
        let upload = read(json!({"document_id": "d", "name": "Plan"}));
        assert_eq!(upload.source().unwrap(), PackageSource::Upload("d"));
        let applied = read(json!({"applied_task_id": "t", "name": "P"}));
        assert_eq!(applied.source().unwrap(), PackageSource::Applied("t"));
        // Hasura sends absent optional arguments as null.
        let nulls = read(json!({
            "document_id": null, "applied_task_id": "t", "name": "Plan",
        }));
        assert_eq!(nulls.source().unwrap(), PackageSource::Applied("t"));
        for ambiguous in [
            json!({"name": "Plan"}),
            json!({
                "document_id": "d", "applied_task_id": "t", "name": "Plan",
            }),
        ] {
            assert!(read(ambiguous).source().is_err());
        }
    }

    #[test]
    fn the_plan_is_bound_to_the_verified_package() {
        let request: PackageScheduleImport = serde_json::from_value(json!({
            "document_id": "d", "name": "Plan", "timezone": "Asia/Manila",
        }))
        .unwrap();
        let plan = verified_plan(None);
        assert_eq!(
            package_schedule_input(plan, &request).unwrap(),
            json!({
                "source": {"key": "CFG-PH-2028", "revision": 7, "sha256": "b".repeat(64)},
                "name": "Plan",
                "timezone": "Asia/Manila",
                "schedule": "id,event_processor,cron_config,event_payload\n",
                "elections": {"e1": "Madrid"},
            })
        );
    }

    fn verified_plan(tasks: Option<Vec<PackageTask>>) -> PackagePlan {
        PackagePlan {
            external_id: "CFG-PH-2028".into(),
            revision: 7,
            manifest_sha256: "b".repeat(64),
            schedule: ScheduleMember::Carried(PackageSchedule {
                external_id: "CFG-PH-2028".into(),
                revision: 7,
                manifest_sha256: "b".repeat(64),
                schedule: "id,event_processor,cron_config,event_payload\n"
                    .into(),
                elections: [("e1".to_string(), "Madrid".to_string())].into(),
                primary_timezone: None,
            }),
            primary_timezone: None,
            tasks,
        }
    }

    #[test]
    fn the_verified_task_list_is_forwarded_and_never_requested() {
        let request: PackageScheduleImport =
            serde_json::from_value(json!({"document_id": "d", "name": "P"}))
                .unwrap();
        let kickoff = PackageTask {
            id: "kickoff".into(),
            kind: "milestone".into(),
            title: "Kick-off".into(),
            start: "2028-03-01T09:00:00+08:00".into(),
            end: None,
        };
        // A header-only schedule and workbook rows must not clear earlier schedule rows.
        let input = package_schedule_input(
            verified_plan(Some(vec![kickoff.clone()])),
            &request,
        )
        .unwrap();
        assert_eq!(input["tasks"][0]["id"], "kickoff");
        assert!(input.get("schedule").is_none());
        let Availability::Ready(settings) = classify_plan(
            Ok(verified_plan(Some(vec![kickoff.clone()]))),
            "P",
            None,
        ) else {
            panic!("Settings must accept these signed workbook rows")
        };
        assert_eq!(
            input, settings,
            "Stand-alone and Settings agree before either commits"
        );
        // Explicitly empty is forwarded as empty, never dropped.
        let input =
            package_schedule_input(verified_plan(Some(vec![])), &request)
                .unwrap();
        assert_eq!(input["tasks"], json!([]));
        assert!(input.get("schedule").is_none());
        // An older package without a schedule member plans its task list
        // only, and is refused as before when it has none.
        let mut extras = verified_plan(Some(vec![kickoff]));
        extras.schedule = ScheduleMember::Absent("no scheduled-events".into());
        let input = package_schedule_input(extras.clone(), &request).unwrap();
        assert!(input.get("schedule").is_none());
        assert_eq!(input["tasks"].as_array().unwrap().len(), 1);
        extras.tasks = None;
        assert!(package_schedule_input(extras, &request).is_err());
        // A request can never carry a task list of its own.
        let forged = json!({"document_id": "d", "name": "P", "tasks": []});
        assert!(
            serde_json::from_value::<PackageScheduleImport>(forged).is_err()
        );
    }

    #[test]
    fn only_the_verified_package_route_reaches_schedule_imports() {
        let registry = registry().unwrap();
        let claims = tenant_admin(&["admin-user", "projects-manage"]);
        let manager = identity(&claims).unwrap();
        for operation in [PREVIEW_SCHEDULE_IMPORT, IMPORT_SCHEDULE] {
            assert!(matches!(
                registry.authorize(&manager, PROJECTS.id, operation),
                Err(PluginError::NotFound)
            ));
            assert!(registry
                .authorize_host(&manager, PROJECTS.id, operation)
                .is_ok());
        }
        let writer =
            identity(&tenant_admin(&["admin-user", "projects-write"])).unwrap();
        assert!(matches!(
            registry.authorize_host(&writer, PROJECTS.id, IMPORT_SCHEDULE),
            Err(PluginError::Forbidden)
        ));
    }

    #[test]
    fn package_refusals_are_shown_and_storage_failures_are_not() {
        let refused = package_error(PackageScheduleError::Refused(
            "A plan's schedule must come from a signed configuration package"
                .into(),
        ));
        assert_eq!(refused.0, Status::BadRequest);
        assert_eq!(refused.1 .0["extensions"]["code"], "plugin-invalid-input");
        assert!(refused.1 .0["message"]
            .as_str()
            .unwrap()
            .contains("signed configuration package"));
        let failed = package_error(PackageScheduleError::Unavailable(
            anyhow::anyhow!("s3 bucket secret-name"),
        ));
        assert_eq!(failed.0, Status::InternalServerError);
        assert!(!failed.1 .0.to_string().contains("secret-name"));
    }

    #[test]
    fn errors_have_stable_codes_without_database_details() {
        let error =
            api_error(PluginError::Storage("private database detail".into()));
        assert_eq!(error.0, Status::InternalServerError);
        assert_eq!(error.1 .0["extensions"]["code"], "plugin-unavailable");
        assert!(!error.1 .0.to_string().contains("private database detail"));

        for (error, status, code) in [
            (PluginError::Disabled, Status::Forbidden, "plugin-disabled"),
            (
                PluginError::Incompatible,
                Status::Conflict,
                "plugin-incompatible",
            ),
            (PluginError::NotFound, Status::NotFound, "plugin-not-found"),
            (
                PluginError::StateConflict,
                Status::Conflict,
                "plugin-state-conflict",
            ),
            (
                PluginError::InvalidInput("Title is required".into()),
                Status::BadRequest,
                "plugin-invalid-input",
            ),
        ] {
            let response = api_error(error);
            assert_eq!(response.0, status);
            assert_eq!(response.1 .0["extensions"]["code"], code);
        }
    }

    #[test]
    fn conflicts_return_the_current_record_for_an_explicit_reload() {
        let current = Record {
            id: Uuid::new_v4(),
            kind: "task".into(),
            parent_id: None,
            data: json!({"title": "Their version"}),
            version: 2,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            updated_by: "planner-b".into(),
            updated_by_name: "planner.b".into(),
        };
        let response = api_error(PluginError::Conflict(Box::new(current)));
        assert_eq!(response.0, Status::Conflict);
        let extensions = &response.1 .0["extensions"];
        assert_eq!(extensions["code"], "plugin-conflict");
        assert_eq!(extensions["current"]["version"], 2);
        assert_eq!(extensions["current"]["data"]["title"], "Their version");
    }

    #[test]
    fn the_bundled_registry_is_compatible() {
        assert!(registry().is_ok());
    }
}

#[cfg(test)]
#[path = "../../tests/support/plugin_platform_routes.rs"]
mod route_tests;
