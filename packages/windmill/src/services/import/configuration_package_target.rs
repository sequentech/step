// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The platform side of applying a delivery: reads the target's state for the
//! previews and runs the existing importers for the submissions, each with
//! its own task row, so every section is recorded the way its standalone
//! import is.

use super::configuration_package::PackageMember;
use super::configuration_package_apply::{
    PackageTarget, SectionPreview, SectionSubmission, TaskState,
};
use super::configuration_package_messaging::{explain, preview_note, PackageMessaging};
use super::configuration_package_sections::{
    absent_admin_rows, admin_changes, admin_column_problems, admin_detail_problems,
    admin_permission_label_updates, admin_profile_updates, admin_trustee_authority, event_changes,
    merged_tenant, preview_admin_permission_labels, preview_admin_profile, profile_write_stamped,
    read_admin_rows, read_group_roles, role_changes, roles_to_create, tenant_configuration_changes,
    tenant_settings_changes, trustee_changes, ExistingAdmin, GroupRoles,
};
use super::configuration_package_sections::{
    admission_problem, carries_messaging, census_usernames, event_document, messaging_problem,
    paired_event_changes, test_twin_label_problems, trustee_reference_problems, EventState,
    PairedEvent,
};
use crate::postgres::election_event::get_election_event_by_id_if_exist;
use crate::postgres::keycloak_realm::{realm_usernames, user_groups};
use crate::postgres::tasks_execution::get_task_by_id;
use crate::postgres::tenant::get_tenant_by_id;
use crate::postgres::tenant::{lock_tenant, update_tenant_configuration};
use crate::postgres::trustee::{get_all_trustees, insert_trustee};
use crate::services::audit_log::{self, AdminAction, AuditActor, AuditOrigin};
use crate::services::database::get_hasura_pool;
use crate::services::database::get_keycloak_pool;
use crate::services::documents::upload_and_return_document;
use crate::services::import::import_election_event::get_election_event_schema;
use crate::services::keycloak::map_realm_data;
use crate::services::task_audit;
use crate::services::tasks_execution::{post, update_complete, update_fail};
use crate::tasks::import_election_event::ImportElectionEventBody;
use crate::tasks::import_tenant_config::ImportOptions;
use crate::tasks::import_users::ImportUsersBody;
use crate::tasks::migrate_realm_permissions::MIGRATED_PERMISSIONS;
use crate::types::tasks::ETasksExecution;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use deadpool_postgres::Client as DbClient;
use keycloak::types::RoleRepresentation;
use sequent_core::election_config::archive::Artifact;
use sequent_core::election_config::design::DesignDigestAlgorithm;
use sequent_core::election_config::manifest::read_zip;
use sequent_core::election_config::package_contract::Section;
use sequent_core::election_config::tenant_package::secret_field_paths;
use sequent_core::election_config::tenant_package::TenantConfiguration;
use sequent_core::election_config::tenant_package::TrusteePublic;
use sequent_core::services::keycloak::{
    get_event_realm, get_tenant_realm, partial_import_realm_roles, IfResourceExists,
    KeycloakAdminClient,
};
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::hasura::extra::TasksExecutionStatus;
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

/// Who is applying and with what rights: set by the server from the
/// requesting administrator's token, never from the package.
#[derive(Clone)]
pub struct ApplyContext {
    pub tenant_id: String,
    pub executed_by: String,
    pub audit_actor: Option<AuditActor>,
    /// The event import's body without a document: importer, privileges,
    /// messaging permission, secret-attribute rights.
    pub event_import: ImportElectionEventBody,
    pub package_sha256: String,
    /// The whole signed package when the delivery was signed: the event
    /// importer admits it itself, so the tenant's signing policy applies to
    /// the event exactly as it does to a standalone import.
    pub signed_package: Option<Vec<u8>>,
    /// Original private intake row; the accepted byte snapshot is passed
    /// in-process rather than restaged in ordinary document storage.
    pub protected_document_id: Option<String>,
    pub managed_roster_binding: Option<crate::services::managed_webauthn_roster::Binding>,
    pub managed_preview_operator_binding: Option<String>,
    /// Groups the package's roles section defines, so administrators may name
    /// them before that section has run.
    pub package_groups: BTreeSet<String>,
    /// Trustees the package registers, so the event's key ceremony may name
    /// them before that section has run.
    pub package_trustees: BTreeSet<String>,
    /// The verified package when the delivery was signed. Its freshness
    /// against the tenant's imports is checked in every section's preview,
    /// so it is checked again right before each section is applied.
    pub demo_login: Option<
        std::sync::Arc<super::configuration_package_demo_credentials::VerifiedDemoLoginAdmission>,
    >,
    pub verified:
        Option<std::sync::Arc<sequent_core::election_config::package_verify::VerifiedPackage>>,
    /// In-process only and constructed from the verified signed account member.
    pub package_messaging: Option<std::sync::Arc<PackageMessaging>>,
    /// Whether the operator chose to import the schedule into Projects.
    pub projects: super::configuration_package_projects::ProjectsChoice,
    /// Who imports Projects, stamped by Harvest from the verified token when
    /// it holds the rights to; `None` otherwise.
    pub projects_operator: Option<super::configuration_package_projects::ProjectsOperator>,
    /// The operator's explicit timezone for a new project, from the request
    /// Harvest validated; bound to the Apply through its confirmed Preview.
    pub projects_timezone: Option<String>,
    /// What the confirmed Preview of an opt-in Apply saw, read by the task
    /// from that Preview's record. `None` for a Preview, and for an Apply
    /// without one (which then imports nothing).
    pub projects_confirmed: Option<super::configuration_package_projects::ConfirmedProjects>,
    /// The sections the operator chose to import, from the request; `None`
    /// imports every section the package carries.
    pub selection: Option<super::configuration_package_selection::Selection>,
}

/// The event's id on this tenant: derived from the tenant and the package, so
/// applying the same package again targets the same event instead of
/// importing a second one.
pub fn derived_event_id(tenant_id: &str, package_sha256: &str) -> String {
    let digest = Sha256::digest(
        format!("sequent.package-application/1\n{tenant_id}\n{package_sha256}").as_bytes(),
    );
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

/// A companion event's id on this tenant: derived like the official event's,
/// and apart from it by the companion's role.
pub fn derived_companion_event_id(
    tenant_id: &str,
    package_sha256: &str,
    role: sequent_core::election_config::companion::CompanionRole,
) -> String {
    derived_event_id(tenant_id, &format!("{package_sha256}\n{}", role.as_str()))
}

/// One event the event section imports: its id, how its package is admitted
/// and recorded, and the external id it is stored under when that is not
/// the one its document carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventMember {
    pub event_id: String,
    pub member: PackageMember,
    pub external_id: Option<String>,
}

/// The events a delivery's event section imports, official first: the
/// configuration's own event and each companion its signed content
/// declares, or the one event of a package that declares none.
pub fn event_members(
    tenant_id: &str,
    package_sha256: &str,
    verified: Option<&sequent_core::election_config::package_verify::VerifiedPackage>,
) -> Vec<EventMember> {
    let official = derived_event_id(tenant_id, package_sha256);
    let companions = verified
        .map(|package| package.manifest.content.companion_events.as_slice())
        .unwrap_or_default();
    if companions.is_empty() {
        return vec![EventMember {
            event_id: official,
            member: PackageMember::Standalone,
            external_id: None,
        }];
    }
    let mut members = vec![EventMember {
        event_id: official,
        member: PackageMember::Official,
        external_id: verified.map(|package| package.manifest.configuration.external_id.clone()),
    }];
    members.extend(companions.iter().map(|companion| EventMember {
        event_id: derived_companion_event_id(tenant_id, package_sha256, companion.role),
        member: PackageMember::Companion(companion.role),
        external_id: Some(companion.external_id.clone()),
    }));
    members
}

impl EventMember {
    fn role(&self) -> &'static str {
        match self.member {
            PackageMember::Companion(role) => role.as_str(),
            PackageMember::Standalone | PackageMember::Official => "official",
        }
    }
}

pub struct PlatformTarget {
    pub context: ApplyContext,
    /// Set when THIS invocation's election-event submission succeeded (its
    /// import ran and its task row is SUCCESS), or when the task, under the
    /// application claim and import lock, proved that this package's events
    /// were committed by this same unfinished application (its own record
    /// names the event submission, no finished receipt exists, and every
    /// chain ends exactly at this package's derived events: see
    /// `apply_configuration_package::committed_by_unfinished_application`).
    /// A format-2 package that is already imported is admitted again only so
    /// that application's sections converge by re-preview; never because a
    /// finished receipt or the deterministic event id alone matches, and the
    /// event itself is never submitted again (its preview has converged).
    pub event_imported_by_this_run: std::sync::atomic::AtomicBool,
}

fn one<'a>(files: &'a [Artifact], what: &str) -> Result<&'a Artifact> {
    match files {
        [file] => Ok(file),
        _ => Err(anyhow!(
            "the package carries {} {what} files; exactly one is applied",
            files.len()
        )),
    }
}

impl PlatformTarget {
    /// Existing-user profile updates require the enqueue-time stamp
    /// AND the unchanged initiating user's currently effective roles in this realm.
    async fn require_live_admin_profile_write(&self) -> Result<()> {
        const DENIED: &str =
            "administrator profile changes require a currently authorized tenant user editor";
        if self.context.verified.is_none()
            || !profile_write_stamped(&self.context.event_import.privileges)
        {
            return Err(anyhow!("{DENIED}"));
        }
        self.require_live_permissions(&[Permissions::USER_WRITE, Permissions::ROLE_WRITE], DENIED)
            .await
    }

    async fn require_portable_messaging(&self) -> Result<&PackageMessaging> {
        self.require_portable_messaging_permissions().await?;
        self.context
            .package_messaging
            .as_deref()
            .context("missing verified portable messaging accounts")
    }

    pub(crate) async fn require_portable_messaging_permissions(&self) -> Result<()> {
        const DENIED: &str =
            "portable messaging requires a currently authorized tenant messaging administrator";
        if self.context.verified.is_none()
            || self.context.event_import.messaging_config_permission
                != crate::services::messaging::config::MessagingConfigPermission::PERMITTED
        {
            return Err(anyhow!("{DENIED}"));
        }
        self.require_live_permissions(
            &[
                Permissions::MESSAGING_ACCOUNT_READ,
                Permissions::MESSAGING_ACCOUNT_WRITE,
                Permissions::MESSAGING_CONFIG_WRITE,
            ],
            DENIED,
        )
        .await
    }

    async fn require_live_permissions(
        &self,
        required: &[Permissions],
        denial: &'static str,
    ) -> Result<()> {
        let deny = || anyhow!("{denial}");
        let actor = self
            .context
            .audit_actor
            .as_ref()
            .and_then(|a| a.user_id.as_deref())
            .ok_or_else(deny)?;
        let actor = uuid::Uuid::parse_str(actor)
            .map_err(|_| deny())?
            .to_string();
        let realm = get_tenant_realm(&self.context.tenant_id);
        let kc = KeycloakAdminClient::new().await.map_err(|_| deny())?;
        let user = kc
            .client
            .realm_users_with_user_id_get(&realm, &actor, None)
            .await
            .map_err(|_| deny())?;
        if user.enabled != Some(true)
            || user.id.as_deref() != Some(actor.as_str())
            || user.service_account_client_id.is_some()
        {
            return Err(deny());
        }
        let roles = kc
            .client
            .realm_users_with_user_id_role_mappings_realm_composite_get(&realm, &actor, Some(true))
            .await
            .map_err(|_| deny())?;
        let roles: BTreeSet<_> = roles.into_iter().filter_map(|role| role.name).collect();
        if !required
            .iter()
            .all(|permission| roles.contains(&permission.to_string()))
        {
            return Err(deny());
        }
        Ok(())
    }

    async fn realm(&self) -> Result<keycloak::types::RealmRepresentation> {
        let client = KeycloakAdminClient::new().await?;
        let pub_client = KeycloakAdminClient::pub_new().await?;
        client
            .get_realm(&pub_client, &get_tenant_realm(&self.context.tenant_id))
            .await
            .map_err(|e| anyhow!("Error reading the tenant realm: {e:?}"))
    }

    async fn group_roles(
        &self,
        realm: &keycloak::types::RealmRepresentation,
        wanted: &BTreeSet<String>,
    ) -> Result<(BTreeMap<String, BTreeSet<String>>, BTreeSet<String>)> {
        let client = KeycloakAdminClient::new().await?;
        let pub_client = KeycloakAdminClient::pub_new().await?;
        let (_, groups, roles) = map_realm_data(realm);
        let mut current = BTreeMap::new();
        for group in groups {
            let (Some(name), Some(id)) = (group.name.clone(), group.id.clone()) else {
                continue;
            };
            // Only the groups the package lists are compared or changed.
            if !wanted.contains(&name) {
                current.insert(name, BTreeSet::new());
                continue;
            }
            let assigned = client
                .get_group_assigned_roles(&self.context.tenant_id, &id, &pub_client)
                .await
                .map_err(|e| anyhow!("Error reading roles of group {name}: {e}"))?;
            current.insert(name, assigned.into_iter().filter_map(|r| r.name).collect());
        }
        let realm_roles = roles.into_iter().filter_map(|r| r.name).collect();
        Ok((current, realm_roles))
    }

    /// Why a signed package may not be applied now: a revision not newer
    /// than the tenant's last import, or this same package imported into an
    /// event other than the one this application imports (then the event
    /// section would be refused after the tenant sections had changed).
    async fn admission_blocker(&self) -> Result<Option<String>> {
        use crate::services::browser_package_policy::{
            admit_with_policy, admitted_as_before, freshness, recheck, BrowserPolicy, Recheck,
        };
        use sequent_core::election_config::package_verify::{Admission, Freshness};
        use sequent_core::election_config::webauthn_package::is_browser_verified;
        let admitted = self.context.verified.as_deref();
        let mut db: DbClient = get_hasura_pool().await.get().await?;
        let transaction = db.transaction().await?;
        let policy = BrowserPolicy::load_with_db(&transaction, &self.context.tenant_id).await;
        if policy.managed_binding() != self.context.managed_roster_binding.as_ref() {
            return Ok(Some(
                "The receiver roster changed after this application started".into(),
            ));
        }
        let recheck = recheck(&policy, admitted);
        if let Recheck::Block(reason) = recheck {
            return Ok(Some(reason));
        }
        let Some(verified) = admitted else {
            return Ok(None);
        };
        if recheck == Recheck::Readmit {
            let bytes = self
                .context
                .signed_package
                .as_deref()
                .ok_or_else(|| anyhow!("verified package bytes are missing"))?;
            let setting =
                super::configuration_package::tenant_setting(&transaction, &self.context.tenant_id)
                    .await?;
            let lists = crate::postgres::configuration_packages::revocation_lists(
                &transaction,
                &self.context.tenant_id,
            )
            .await?;
            match admit_with_policy(
                bytes,
                setting.as_ref(),
                &self.context.tenant_id,
                lists,
                chrono::Utc::now(),
                &policy,
            ) {
                Ok(Admission::Verified(again)) if admitted_as_before(verified, &again) => {}
                Ok(_) => {
                    return Ok(Some(
                        "the package no longer has the same verified admission".into(),
                    ))
                }
                Err(report) => {
                    return Err(anyhow::Error::new(
                        sequent_core::election_config::Rejected::new(
                            "configuration package",
                            report,
                        ),
                    ))
                }
            }
        }
        let imported_by_this_run = self
            .event_imported_by_this_run
            .load(std::sync::atomic::Ordering::SeqCst);
        // Every event the package creates keeps its own revision chain, and
        // each is admitted on it exactly as a single event is.
        for member in event_members(
            &self.context.tenant_id,
            &self.context.package_sha256,
            Some(verified),
        ) {
            let chain_key = match member.member.chain_key(&verified.manifest) {
                Ok(chain_key) => chain_key,
                Err(problem) => return Ok(Some(format!("{}: {}", problem.path, problem.message))),
            };
            let last = crate::postgres::configuration_packages::last_import_with_event(
                &transaction,
                &self.context.tenant_id,
                &chain_key,
            )
            .await?;
            let event_id = member.event_id;
            let blocker = if is_browser_verified(verified) {
                match freshness(verified, last.as_ref().map(|(last, _)| last)) {
                    Ok(Freshness::New) => None,
                    Ok(Freshness::AlreadyImported)
                        if imported_by_this_run
                            && last
                                .as_ref()
                                .is_some_and(|(_, imported)| imported == &event_id) =>
                    {
                        None
                    }
                    Ok(Freshness::AlreadyImported) => Some(
                        "this security-key package is already imported; it may not be replayed"
                            .into(),
                    ),
                    Err(problem) => Some(format!("{}: {}", problem.path, problem.message)),
                }
            } else {
                admission_problem(
                    last.as_ref().map(|(last, imported_into)| {
                        (freshness(verified, Some(last)), imported_into.as_str())
                    }),
                    &event_id,
                    verified.manifest.format,
                    verified.manifest.configuration.revision,
                    imported_by_this_run,
                )
            };
            if blocker.is_some() {
                return Ok(blocker);
            }
        }
        Ok(None)
    }

    /// The events this package creates and the configuration it is a
    /// revision of: neither shares the package's templates with another
    /// event.
    fn own_events_and_configuration(&self) -> (Vec<String>, Option<String>) {
        let verified = self.context.verified.as_deref();
        let events = event_members(
            &self.context.tenant_id,
            &self.context.package_sha256,
            verified,
        )
        .into_iter()
        .map(|member| member.event_id)
        .collect();
        let configuration =
            verified.map(|package| package.manifest.configuration.external_id.clone());
        (events, configuration)
    }

    async fn tenant(&self) -> Result<sequent_core::types::hasura::core::Tenant> {
        let mut db: DbClient = get_hasura_pool().await.get().await?;
        let transaction = db.transaction().await?;
        get_tenant_by_id(&transaction, &self.context.tenant_id).await
    }

    fn tenant_configuration(&self, files: &[Artifact]) -> Result<TenantConfiguration> {
        serde_json::from_slice(&one(files, "tenant configuration")?.bytes)
            .context("the tenant configuration is not the package's tenant record")
    }

    /// Each existing administrator account's groups, from the Keycloak
    /// database the user import writes to.
    async fn existing_usernames(
        &self,
        usernames: &[String],
    ) -> Result<BTreeMap<String, BTreeSet<String>>> {
        let mut db: DbClient = get_keycloak_pool().await.get().await?;
        let transaction = db.transaction().await?;
        user_groups(
            &transaction,
            &get_tenant_realm(&self.context.tenant_id),
            usernames,
        )
        .await
    }

    /// Read only public roster fields; never inspect credential storage.
    async fn existing_admin_details(
        &self,
        usernames: &[String],
    ) -> Result<BTreeMap<String, ExistingAdmin>> {
        let mut db: DbClient = get_keycloak_pool().await.get().await?;
        let transaction = db.transaction().await?;
        let lowered: Vec<String> = usernames.iter().map(|u| u.to_lowercase()).collect();
        let names = vec![
            "permission_labels",
            "trustee",
            "title",
            "sequent.read-only.mobile-number",
        ];
        let rows = transaction.query(
            "SELECT u.username, u.email, u.first_name, u.last_name, u.enabled, u.email_verified,
                    (u.service_account_client_link IS NOT NULL) AS service_account,
                    a.name AS attribute_name, a.value AS attribute_value
             FROM user_entity u JOIN realm r ON r.id = u.realm_id
             LEFT JOIN user_attribute a ON a.user_id = u.id AND a.name = ANY($3)
             WHERE r.name = $1 AND u.username = ANY($2)",
            &[&get_tenant_realm(&self.context.tenant_id), &lowered, &names],
        ).await.context("Error reading existing administrator public fields")?;
        let mut result: BTreeMap<String, ExistingAdmin> = BTreeMap::new();
        for row in rows {
            let entry = result
                .entry(row.get::<_, String>("username").to_lowercase())
                .or_default();
            entry.service_account = row.get("service_account");
            for field in ["email", "first_name", "last_name"] {
                if let Some(mut value) = row.get::<_, Option<String>>(field) {
                    if field == "email" {
                        value = value.to_lowercase();
                    }
                    if !value.is_empty() {
                        entry.fields.entry(field.into()).or_default().insert(value);
                    }
                }
            }
            for field in ["enabled", "email_verified"] {
                let value: bool = row.get(field);
                entry
                    .fields
                    .entry(field.into())
                    .or_default()
                    .insert(value.to_string());
            }
            if let (Some(name), Some(value)) = (
                row.get::<_, Option<String>>("attribute_name"),
                row.get::<_, Option<String>>("attribute_value"),
            ) {
                if !value.is_empty() {
                    entry.fields.entry(name).or_default().insert(value);
                }
            }
        }
        Ok(result)
    }

    fn event_document(&self, files: &[Artifact]) -> Result<Vec<u8>> {
        Ok(match &self.context.signed_package {
            Some(package) => package.clone(),
            None => one(files, "election event")?.bytes.clone(),
        })
    }

    /// Upload one file as a document for its import.
    async fn stage(&self, name: &str, media_type: &str, bytes: &[u8]) -> Result<String> {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(bytes)?;
        file.flush()?;
        let path = file
            .path()
            .to_str()
            .ok_or_else(|| anyhow!("temporary path is not UTF-8"))?
            .to_string();
        let mut db: DbClient = get_hasura_pool().await.get().await?;
        let transaction = db.transaction().await?;
        let document = upload_and_return_document(
            &transaction,
            &path,
            bytes.len() as u64,
            media_type,
            &self.context.tenant_id,
            None,
            name,
            None,
            false,
        )
        .await?;
        transaction.commit().await?;
        Ok(document.id)
    }

    async fn task(&self, task_id: Option<&str>) -> Result<TasksExecution> {
        let id = task_id.ok_or_else(|| anyhow!("the section was not begun"))?;
        get_task_by_id(id).await
    }

    /// A section's import counts as submitted only when its task row says it
    /// succeeded; anything else is the task's own failure message.
    async fn terminal(
        &self,
        task: &TasksExecution,
        ran: crate::types::error::Result<()>,
    ) -> Result<SectionSubmission> {
        let row = get_task_by_id(&task.id).await?;
        let status = row.execution_status.clone();
        match ran {
            Ok(()) if status == TasksExecutionStatus::SUCCESS.to_string() => {
                Ok(SectionSubmission {
                    task_id: Some(task.id.clone()),
                    detail: json!({"status": status}),
                })
            }
            Ok(()) => Err(anyhow!("task {} ended as {status}", task.id)),
            Err(error) => Err(anyhow!("task {} failed: {error:?}", task.id)),
        }
    }

    fn zip_one(name: &str, bytes: &[u8]) -> Result<Vec<u8>> {
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        out.start_file(name, zip::write::SimpleFileOptions::default())?;
        out.write_all(bytes)?;
        Ok(out.finish()?.into_inner())
    }

    async fn import_tenant_config(
        &self,
        file: &Artifact,
        options: ImportOptions,
        task_id: Option<&str>,
    ) -> Result<SectionSubmission> {
        let zipped = Self::zip_one(&file.name, &file.bytes)?;
        let document_id = self
            .stage(
                "configuration-package-tenant.zip",
                "application/zip",
                &zipped,
            )
            .await?;
        let task = self.task(task_id).await?;
        let ran = crate::tasks::import_tenant_config::execute(
            options,
            self.context.tenant_id.clone(),
            document_id,
            None,
            task.clone(),
            self.context.audit_actor.clone(),
        )
        .await;
        self.terminal(&task, ran).await
    }
}

impl PlatformTarget {
    /// Creates in the tenant realm the roles the package grants that the
    /// realm lacks but this release knows ([`roles_to_create`]), the way the
    /// release's permission migration does: a roles-only partial import that
    /// skips any role the realm already has, so existing roles, groups and
    /// users stay as they are. The roles created are audited. Grants follow
    /// in the ordinary roles import.
    async fn create_catalog_roles(&self, wanted: &[GroupRoles]) -> Result<()> {
        let realm = self.realm().await?;
        let (_, _, roles) = map_realm_data(&realm);
        let present: BTreeSet<String> = roles.into_iter().filter_map(|r| r.name).collect();
        let missing = roles_to_create(wanted, &present);
        if missing.is_empty() {
            return Ok(());
        }
        let representations: Vec<RoleRepresentation> = missing
            .iter()
            .map(|name| RoleRepresentation {
                name: Some(name.clone()),
                description: MIGRATED_PERMISSIONS
                    .iter()
                    .find(|(permission, _)| permission.to_string() == *name)
                    .map(|(_, label)| label.to_string()),
                composite: Some(false),
                client_role: Some(false),
                ..Default::default()
            })
            .collect();
        let pub_client = KeycloakAdminClient::pub_new().await?;
        let realm_name = get_tenant_realm(&self.context.tenant_id);
        let summary = partial_import_realm_roles(
            &pub_client,
            &realm_name,
            &representations,
            IfResourceExists::Skip,
        )
        .await
        .context("creating the realm roles the package grants")?;
        tracing::info!(
            realm = realm_name,
            roles = ?missing,
            added = summary.added,
            skipped = summary.skipped,
            "Configuration package created missing realm roles"
        );
        let audit = task_audit::tenant_config(
            self.context.audit_actor.clone(),
            &self.context.tenant_id,
            AdminAction::Create,
            json!({"section": "roles", "createdRoles": missing}),
        )?;
        let mut db: DbClient = get_hasura_pool().await.get().await?;
        let tx = db.transaction().await?;
        audit_log::stage(&tx, &audit).await?;
        tx.commit().await?;
        crate::tasks::audit_log_outbox::kick_audit_log_outbox();
        Ok(())
    }

    async fn preview_section(
        &self,
        section: Section,
        files: &[Artifact],
    ) -> Result<SectionPreview> {
        match section {
            Section::TenantConfiguration => {
                let wanted = self.tenant_configuration(files)?;
                let mut preview = tenant_configuration_changes(&self.tenant().await?, &wanted);
                let raw: Value =
                    serde_json::from_slice(&one(files, "tenant configuration")?.bytes)?;
                for path in secret_field_paths(&raw, "tenant configuration") {
                    preview.blockers.push(format!(
                        "{path}: credentials never travel in a package; set them on the installed system"
                    ));
                }
                Ok(preview)
            }
            Section::TenantSettings => {
                let wanted: Value = serde_json::from_slice(&one(files, "tenant settings")?.bytes)
                    .context("tenant settings are not JSON")?;
                let realm = self.realm().await?;
                let localization = realm
                    .localization_texts
                    .as_ref()
                    .map(serde_json::to_value)
                    .transpose()?;
                Ok(tenant_settings_changes(
                    realm.display_name.as_deref(),
                    localization.as_ref(),
                    &wanted,
                ))
            }
            Section::RolePermissions => {
                let wanted = read_group_roles(&one(files, "roles")?.bytes)?;
                let names = wanted.iter().map(|r| r.group.clone()).collect();
                let realm = self.realm().await?;
                let (current, realm_roles) = self.group_roles(&realm, &names).await?;
                let listed: BTreeMap<String, BTreeSet<String>> = current
                    .into_iter()
                    .filter(|(name, _)| names.contains(name))
                    .collect();
                Ok(role_changes(&wanted, &listed, &realm_roles))
            }
            Section::AdminAccounts => {
                let rows = read_admin_rows(&one(files, "administrators")?.bytes)?;
                let usernames: Vec<String> = rows.iter().map(|r| r.username.clone()).collect();
                let existing = self.existing_usernames(&usernames).await?;
                let realm = self.realm().await?;
                let (_, groups, _) = map_realm_data(&realm);
                let mut known: BTreeSet<String> =
                    groups.into_iter().filter_map(|g| g.name).collect();
                known.extend(self.context.package_groups.iter().cloned());
                let mut preview = admin_changes(&rows, &existing, &known);
                let current = self.existing_admin_details(&usernames).await?;
                preview_admin_permission_labels(&mut preview, &rows, &current);
                let verified = self.context.verified.is_some();
                let profile_updates = admin_profile_updates(&rows, &current, verified);
                if !profile_updates.is_empty() {
                    match self.require_live_admin_profile_write().await {
                        Ok(()) => preview_admin_profile(&mut preview, &profile_updates),
                        Err(_) => preview.blockers.push("administrator profile changes require a currently authorized tenant user editor".to_owned()),
                    }
                }
                let mut db: DbClient = get_hasura_pool().await.get().await?;
                let transaction = db.transaction().await?;
                // Live registered trustees are the authority; the package's
                // own names count only when its Trustees section is imported.
                let trustees = admin_trustee_authority(
                    get_all_trustees(&transaction, &self.context.tenant_id)
                        .await?
                        .into_iter()
                        .map(|t| t.name),
                    &self.context.package_trustees,
                    self.context
                        .selection
                        .as_ref()
                        .is_none_or(|selection| selection.includes(Section::Trustees)),
                );
                preview.blockers.extend(admin_detail_problems(
                    &rows,
                    &current,
                    &trustees,
                    &self.context.event_import.privileges,
                    verified,
                ));
                preview
                    .blockers
                    .extend(admin_column_problems(&one(files, "administrators")?.bytes)?);
                if let Some(demo) = &self.context.demo_login {
                    demo.verify_roster(&rows)?;
                    match demo.authorized_new_usernames(
                        &existing, || self.require_live_admin_profile_write(),
                    ).await {
                        Ok(new) => {
                            if let Some(changes) = preview.changes.as_array_mut() {
                                changes.extend(new.into_iter().map(|username|
                                    json!({"username":username,"action":"seed-new-demo-login"})));
                            }
                        }
                        Err(_) => preview.blockers.push(
                            "new workbook logins require a currently authorized tenant user and role editor".into()
                        ),
                    }
                }
                Ok(preview)
            }
            Section::MessageTemplates => {
                use super::configuration_package_templates as templates;
                let wanted = match sequent_core::election_config::package_templates::read(
                    &one(files, "message templates")?.bytes,
                ) {
                    Ok(wanted) => wanted,
                    Err(problem) => {
                        return Ok(SectionPreview {
                            needs_apply: false,
                            changes: json!([]),
                            blockers: vec![problem],
                        })
                    }
                };
                let tenant = uuid::Uuid::parse_str(&self.context.tenant_id)?;
                let mut db: DbClient = get_hasura_pool().await.get().await?;
                let transaction = db.transaction().await?;
                let stored = templates::stored(&transaction, &tenant, &wanted).await?;
                let (own_events, own_configuration) = self.own_events_and_configuration();
                let shared = templates::shared(
                    &transaction,
                    &tenant,
                    &wanted,
                    &own_events,
                    own_configuration.as_deref(),
                )
                .await?;
                Ok(templates::preview(&wanted, &stored, &shared))
            }
            Section::Trustees => {
                let wanted: Vec<TrusteePublic> =
                    serde_json::from_slice(&one(files, "trustees")?.bytes)
                        .context("trustees are not the public trustee list")?;
                let mut db: DbClient = get_hasura_pool().await.get().await?;
                let transaction = db.transaction().await?;
                let existing = get_all_trustees(&transaction, &self.context.tenant_id).await?;
                Ok(trustee_changes(&wanted, &existing))
            }
            Section::MessagingAccounts => {
                let result = async {
                    let plan = self.require_portable_messaging().await?;
                    let mut db: DbClient = get_hasura_pool().await.get().await?;
                    let tx = db.transaction().await?;
                    plan.preview_registry(&tx).await
                }
                .await;
                Ok(result.unwrap_or_else(|error| SectionPreview {
                    needs_apply: false,
                    changes: json!([]),
                    blockers: vec![portable_blocker(&error)],
                }))
            }
            Section::ElectionEvent => {
                let event_zip = &one(files, "election event")?.bytes;
                let event_id =
                    derived_event_id(&self.context.tenant_id, &self.context.package_sha256);
                let mut problems = Vec::new();
                // Said in the preview, never a blocker: a different major
                // version imports with a warning (meta#14760).
                let mut warnings: Vec<String> = Vec::new();
                let mut pending_messaging = vec![];
                let mut db: DbClient = get_hasura_pool().await.get().await?;
                let transaction = db.transaction().await?;
                // The importer's own validation of the event, before anything
                // is applied rather than when the import runs last.
                let document = String::from_utf8(event_document(event_zip)?)
                    .context("the event document is not UTF-8")?;
                // The Post options' areas and the TEST elections' labels.
                let package_checks = super::configuration_package_checks::event_package_checks(
                    event_zip,
                    self.context
                        .verified
                        .as_ref()
                        .map(|verified| verified.manifest.content.companion_events.as_slice()),
                )?;
                problems.extend(package_checks.blockers);
                warnings.extend(package_checks.warnings);
                match get_election_event_schema(
                    &document,
                    Some(event_id.clone()),
                    self.context.tenant_id.clone(),
                )
                .await
                {
                    Ok((schema, replacement_map, read_warnings)) => {
                        warnings.extend(read_warnings.iter().map(ToString::to_string));
                        // The importer skips a messaging configuration its caller
                        // may not write and still reports the event imported.
                        problems.extend(messaging_problem(
                            carries_messaging(
                                schema.messaging_config.as_ref(),
                                schema.keycloak_event_realm.as_ref(),
                                &schema
                                    .elections
                                    .iter()
                                    .map(|election| election.id.clone())
                                    .collect::<Vec<_>>(),
                            ),
                            &self.context.event_import.messaging_config_permission,
                        ));
                        let is_v2 = self.context.verified.as_ref().is_some_and(|package| {
                            package.manifest.content.ballot_design_digest_algorithm
                                == DesignDigestAlgorithm::V2
                        });
                        if is_v2 && problems.is_empty() {
                            let election_ids: Vec<String> =
                                schema.elections.iter().map(|e| e.id.clone()).collect();
                            if let Some(portable) = self.context.package_messaging.as_deref() {
                                match schema.messaging_config.as_ref() {
                                    None => problems.push("The signed event has no messaging references for its declared accounts.".into()),
                                    Some(config) => {
                                        match portable.preview_event(&transaction, config, &replacement_map, &election_ids).await {
                                            Ok(preview) if !preview.pending.is_empty() => {
                                                warnings.push(preview_note(&preview.pending));
                                                pending_messaging = preview.pending;
                                            }
                                            Ok(_) => {}
                                            Err(error) => problems.push(portable_blocker(&error)),
                                        }
                                    }
                                }
                            } else if let Some(config) = schema.messaging_config.as_ref() {
                                use crate::services::messaging::config::preview_import_event_messaging_config;
                                let tenant = uuid::Uuid::parse_str(&self.context.tenant_id)?;
                                match preview_import_event_messaging_config(
                                    &transaction, &tenant, &election_ids, config, &replacement_map,
                                    self.context.event_import.messaging_config_permission,
                                ).await {
                                    Ok(errors) => problems.extend(errors.iter().map(explain)),
                                    Err(_) => problems.push("The signed event messaging configuration cannot be validated in this tenant.".into()),
                                }
                            }
                        }
                        let referenced: Vec<String> = schema
                            .keys_ceremonies
                            .iter()
                            .flatten()
                            .flat_map(|ceremony| ceremony.trustee_ids.iter().cloned())
                            .collect();
                        let registered: Vec<String> =
                            get_all_trustees(&transaction, &self.context.tenant_id)
                                .await?
                                .into_iter()
                                .filter_map(|t| t.name)
                                .collect();
                        problems.extend(trustee_reference_problems(
                            &referenced,
                            &registered,
                            &self.context.package_trustees,
                        ));
                        // A TEST election's label is its Post's: checked by
                        // `event_package_checks` above (meta#15602).
                        problems.extend(test_twin_label_problems(&schema.elections));
                    }
                    Err(error) => problems.push(format!("the event would be refused: {error:#}")),
                }
                let census = match census_usernames(event_zip)? {
                    Ok(census) => census,
                    Err(problem) => {
                        problems.push(problem);
                        BTreeSet::new()
                    }
                };
                let members = event_members(
                    &self.context.tenant_id,
                    &self.context.package_sha256,
                    self.context.verified.as_deref(),
                );
                let mut keycloak: DbClient = get_keycloak_pool().await.get().await?;
                let keycloak = keycloak.transaction().await?;
                let mut states = Vec::with_capacity(members.len());
                for member in &members {
                    let exists = get_election_event_by_id_if_exist(
                        &transaction,
                        &self.context.tenant_id,
                        &member.event_id,
                    )
                    .await?
                    .is_some();
                    let voters = realm_usernames(
                        &keycloak,
                        &get_event_realm(&self.context.tenant_id, &member.event_id),
                    )
                    .await?;
                    states.push(match (exists, voters) {
                        (true, voters) => EventState::Present {
                            voters: voters.unwrap_or_default(),
                        },
                        (false, Some(_)) => EventState::RealmOnly,
                        (false, None) => EventState::Absent,
                    });
                }
                let mut preview = match (members.as_slice(), states.as_slice()) {
                    ([single], [state]) => {
                        event_changes(&single.event_id, state, &census, problems)
                    }
                    _ => {
                        let tenant = uuid::Uuid::parse_str(&self.context.tenant_id)?;
                        for member in &members {
                            let (PackageMember::Companion(_), Some(external_id)) =
                                (member.member, member.external_id.as_ref())
                            else {
                                continue;
                            };
                            // The companion is found by this id, so no other
                            // event may already carry it.
                            let taken = transaction
                                .query(
                                    "SELECT id::text FROM sequent_backend.election_event
                                     WHERE tenant_id = $1 AND external_id = $2 AND id::text <> $3",
                                    &[&tenant, external_id, &member.event_id],
                                )
                                .await?;
                            for row in taken {
                                let other: String = row.get(0);
                                problems.push(format!(
                                    "event {other} already has the external id '{external_id}' \
                                     that this package's {} event is created with; rename or \
                                     remove it before applying",
                                    member.role()
                                ));
                            }
                        }
                        // Each event is previewed with its own roster: the ERT
                        // event with its signed census, kept apart from the
                        // official one, never with the official census.
                        let declared = self.context.verified.as_deref().and_then(|verified| {
                            super::configuration_package::declared_ert_census(&verified.manifest)
                                .map(str::to_string)
                        });
                        if let Some(declared) = &declared {
                            problems.extend(
                                super::configuration_package_sections::ert_roster_problems(
                                    event_zip, declared,
                                )?,
                            );
                        }
                        let mut paired: Vec<PairedEvent> = Vec::with_capacity(members.len());
                        for (member, state) in members.iter().zip(states) {
                            let census = match member.member {
                                PackageMember::Companion(
                                    sequent_core::election_config::companion::CompanionRole::Rehearsal,
                                ) => Some(
                                    match super::configuration_package_sections::member_census_usernames(
                                        event_zip,
                                        member.member,
                                        declared.as_deref(),
                                    )? {
                                        Ok(census) => census,
                                        Err(problem) => {
                                            problems.push(format!("the ERT census: {problem}"));
                                            BTreeSet::new()
                                        }
                                    },
                                ),
                                _ => None,
                            };
                            paired.push(PairedEvent {
                                event_id: member.event_id.clone(),
                                external_id: member.external_id.clone().unwrap_or_default(),
                                role: member.role(),
                                state,
                                census,
                            });
                        }
                        paired_event_changes(&paired, &census, problems)
                    }
                };
                if let Some(change) = preview.changes.get_mut(0) {
                    if !warnings.is_empty() {
                        change["warnings"] = json!(warnings);
                    }
                    if !pending_messaging.is_empty() {
                        change["pendingMessaging"] = json!(pending_messaging);
                    }
                }
                Ok(preview)
            }
        }
    }
}

const PROJECTS_RIGHTS: &str = "Importing Projects needs a current Admin Portal administrator with tenant-write and projects-manage on this tenant. Ask for them, or clear Import Projects";
/// A Projects write that failed inside its own transaction, which was rolled
/// back: Projects is as it was. The cause is logged, not recorded.
const PROJECTS_FAILED: &str = "The Projects import failed on an internal error and was rolled back: Projects is as it was. Sections already applied stay applied. Preview and apply the same package again with Import Projects to retry only Projects";
/// The Projects commit returned an error, which is not classified: it may or
/// may not have landed, so the record states only that uncertainty.
pub(crate) const PROJECTS_COMMIT_UNKNOWN: &str = "Saving the Projects import did not confirm; whether it was saved is not known. Sections already applied stay applied. Preview and apply the same package again with Import Projects: it finds out and imports only what is missing";

/// The head of one revision chain an applied package's events were recorded
/// on: the event this application derives for the chain, and the newest
/// import recorded under its chain key (with the event it went into).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainHead {
    pub expected_event_id: String,
    pub head: Option<(
        sequent_core::election_config::package_verify::LastImport,
        String,
    )>,
}

/// Why the configuration a Projects import would plan, or an application's
/// recovery would adopt, is no longer exactly the one this run verified and
/// applied, as read under the tenant's import lock. `None` when it still is.
///
/// Every chain counts, official and companion alike (`chains`, one per
/// verified `event_members` entry): each must end at exactly the verified
/// revision and manifest digest, recorded into the event this application
/// derives for it. A newer companion-only import leaves the official chain
/// as it was, so checking the official head alone would miss it.
/// `events_found` is how many of those events still exist for the tenant.
pub fn projects_source_drift(
    verified_manifest_sha256: &str,
    verified_revision: u64,
    readmitted_manifest_sha256: Option<&str>,
    chains: &[ChainHead],
    events_found: usize,
) -> Option<String> {
    const STALE: &str = "The tenant's configuration changed since this package was applied (a newer import, a changed signing trust or a removed election event). Projects were not imported; apply the current package instead";
    if readmitted_manifest_sha256 != Some(verified_manifest_sha256)
        || chains.is_empty()
        || events_found != chains.len()
    {
        return Some(STALE.into());
    }
    let exact = chains.iter().all(|chain| {
        chain.head.as_ref().is_some_and(|(head, event)| {
            head.revision == verified_revision
                && head
                    .manifest_sha256
                    .eq_ignore_ascii_case(verified_manifest_sha256)
                && *event == chain.expected_event_id
        })
    });
    (!exact).then(|| STALE.into())
}

/// Reads, in `tx` (which must hold the tenant's import lock), the head of
/// every chain the verified package's events were recorded on, and locks the
/// tenant-owned events themselves against deletion until `tx` ends. Returns
/// the chains and how many of their events exist, or the problem that keeps
/// a chain key from being derived from the verified manifest.
pub async fn locked_event_chains(
    tx: &deadpool_postgres::Transaction<'_>,
    tenant_id: &str,
    package_sha256: &str,
    verified: &sequent_core::election_config::package_verify::VerifiedPackage,
) -> Result<std::result::Result<(Vec<ChainHead>, usize), String>> {
    let members = event_members(tenant_id, package_sha256, Some(verified));
    let mut chains = Vec::with_capacity(members.len());
    for member in &members {
        let chain_key = match member.member.chain_key(&verified.manifest) {
            Ok(chain_key) => chain_key,
            Err(problem) => return Ok(Err(format!("{}: {}", problem.path, problem.message))),
        };
        let head = crate::postgres::configuration_packages::last_import_with_event(
            tx, tenant_id, &chain_key,
        )
        .await?;
        chains.push(ChainHead {
            expected_event_id: member.event_id.clone(),
            head,
        });
    }
    let ids = members
        .iter()
        .map(|member| uuid::Uuid::parse_str(&member.event_id))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let found = tx
        .query(
            "SELECT id FROM sequent_backend.election_event \
             WHERE tenant_id = $1 AND id = ANY($2) FOR KEY SHARE",
            &[&uuid::Uuid::parse_str(tenant_id)?, &ids],
        )
        .await?
        .len();
    Ok(Ok((chains, found)))
}

/// Whether, read under the import lock in `tx`, every chain of the verified
/// package still ends exactly at it with this application's derived events,
/// all of which exist (and are locked until `tx` ends). The package was
/// admitted again by the caller under the same lock.
pub async fn event_chains_problem(
    tx: &deadpool_postgres::Transaction<'_>,
    tenant_id: &str,
    package_sha256: &str,
    verified: &sequent_core::election_config::package_verify::VerifiedPackage,
) -> Result<Option<String>> {
    Ok(
        match locked_event_chains(tx, tenant_id, package_sha256, verified).await? {
            Err(problem) => Some(problem),
            Ok((chains, found)) => projects_source_drift(
                &verified.manifest_sha256,
                verified.manifest.configuration.revision,
                Some(verified.manifest_sha256.as_str()),
                &chains,
                found,
            ),
        },
    )
}

impl PlatformTarget {
    /// Rechecks, inside the Projects transaction and under the tenant's
    /// import lock that transaction holds, that the authenticated package
    /// bytes still verify under the tenant's current signing trust as the
    /// same manifest, that it is still the newest import on every chain it
    /// was recorded on (the configuration's own and each companion's, with
    /// exactly the revision, digest and event this application derives for
    /// it), and that every official and companion event it applied still
    /// exists for this tenant (locked against deletion until the import
    /// commits). A configuration history row alone is not proof the election
    /// exists.
    async fn projects_source_problem(
        &self,
        tx: &deadpool_postgres::Transaction<'_>,
    ) -> Result<Option<String>> {
        use sequent_core::election_config::package_verify::Admission;
        let context = &self.context;
        let (Some(bytes), Some(verified)) = (
            context.signed_package.as_deref(),
            context.verified.as_deref(),
        ) else {
            return Ok(Some(
                "Projects are imported only from a signed configuration package".into(),
            ));
        };
        let digest = format!("{:x}", Sha256::digest(bytes));
        let policy = crate::services::browser_package_policy::BrowserPolicy::load_with_db(
            tx,
            &context.tenant_id,
        )
        .await;
        let setting = super::configuration_package::tenant_setting(tx, &context.tenant_id).await?;
        let lists =
            crate::postgres::configuration_packages::revocation_lists(tx, &context.tenant_id)
                .await?;
        let readmitted = match crate::services::browser_package_policy::admit_with_policy(
            bytes,
            setting.as_ref(),
            &context.tenant_id,
            lists,
            chrono::Utc::now(),
            &policy,
        ) {
            Ok(Admission::Verified(current)) if digest == context.package_sha256 => {
                Some(current.manifest_sha256.clone())
            }
            _ => None,
        };
        let (chains, found) =
            match locked_event_chains(tx, &context.tenant_id, &context.package_sha256, verified)
                .await?
            {
                Ok(read) => read,
                Err(problem) => return Ok(Some(problem)),
            };
        Ok(projects_source_drift(
            &verified.manifest_sha256,
            verified.manifest.configuration.revision,
            readmitted.as_deref(),
            &chains,
            found,
        ))
    }

    /// Previews (`apply` false) or applies the Projects import of the
    /// verified package for the application's own tenant. A preview's
    /// transaction is always rolled back; an application's commits only a
    /// whole successful import, so the plugin's state and records change
    /// together or not at all.
    async fn projects_step(
        &self,
        carries_event: bool,
        apply: bool,
    ) -> Result<super::configuration_package_projects::ProjectsStatus> {
        use super::configuration_package_projects::{
            apply_in, preview_in, registry, settings_availability, with_timezone_source,
            Availability, ProjectsChoice, ProjectsStatus, ProjectsStep,
        };
        let context = &self.context;
        if context.projects != ProjectsChoice::Import {
            return Ok(ProjectsStatus::NotSelected);
        }
        // Preview and Apply resolve the same input (and the same zone) from
        // the same verified package and the same recorded choice.
        let (availability, timezone_source) = settings_availability(
            context.verified.as_deref(),
            carries_event,
            context.projects_timezone.as_deref(),
        );
        let input = match availability {
            Availability::Absent(reason) => return Ok(ProjectsStatus::NoSchedule { reason }),
            Availability::Invalid(reason) => {
                return Ok(ProjectsStatus::Blocked {
                    errors: vec![reason],
                })
            }
            Availability::Ready(input) => input,
        };
        // Never fabricated: without the operator Harvest stamped from a token
        // that holds the rights, there is no one to import as.
        let Some(operator) = context.projects_operator.as_ref() else {
            return Ok(ProjectsStatus::Blocked {
                errors: vec![
                    "Importing Projects needs tenant-write and projects-manage on this tenant. Ask for them, or clear Import Projects".into(),
                ],
            });
        };
        let identity = operator.identity(&context.tenant_id)?;
        // The stamped token roles are not enough on their own: the same
        // operator (the audited actor) must still hold the rights now, in
        // the tenant realm, as an enabled interactive user. Nothing is
        // granted; the package's own role changes never count, since they
        // are not the operator's until Keycloak says so.
        if !context
            .audit_actor
            .as_ref()
            .and_then(|actor| actor.user_id.as_deref())
            .is_some_and(|actor| actor == operator.user_id)
        {
            return Ok(ProjectsStatus::Blocked {
                errors: vec![PROJECTS_RIGHTS.into()],
            });
        }
        if self
            .require_live_permissions(
                &[
                    Permissions::ADMIN_USER,
                    Permissions::TENANT_WRITE,
                    Permissions::PROJECTS_MANAGE,
                ],
                PROJECTS_RIGHTS,
            )
            .await
            .is_err()
        {
            return Ok(ProjectsStatus::Blocked {
                errors: vec![PROJECTS_RIGHTS.into()],
            });
        }
        let registry = registry()?;
        let mut db: DbClient = get_hasura_pool().await.get().await?;
        let transaction = db.transaction().await?;
        if let Some(actor) = &context.audit_actor {
            audit_log::act_for_tenant(
                &transaction,
                actor,
                AuditOrigin::Windmill,
                &context.tenant_id,
            )
            .await?;
        }
        if !apply {
            let (status, _) = preview_in(&transaction, &registry, &identity, input.clone()).await?;
            transaction.rollback().await?;
            return Ok(with_timezone_source(status, timezone_source));
        }
        // Every opt-in Apply is bound to its operator's confirmed Preview.
        let Some(confirmed) = context.projects_confirmed.as_ref() else {
            transaction.rollback().await?;
            return Ok(ProjectsStatus::Blocked {
                errors: vec![
                    "Importing Projects needs your confirmed Preview of this package with Import Projects. Preview it again".into(),
                ],
            });
        };
        // The tenant's import lock, taken once by this transaction only (the
        // run holds no other connection's lock now), so no newer signed
        // import can commit between this check and the Projects write.
        crate::postgres::configuration_packages::lock_imports(&transaction, &context.tenant_id)
            .await?;
        if let Some(problem) = self.projects_source_problem(&transaction).await? {
            transaction.rollback().await?;
            return Ok(ProjectsStatus::Blocked {
                errors: vec![problem],
            });
        }
        // The tenant's Projects lifecycle, locked (even if it has no row yet)
        // so no explicit enable or disable commits before this import does.
        // `apply_in` compares it with what the confirmed Preview saw.
        if let Err(error) =
            super::configuration_package_projects::lock_plugin(&transaction, &identity).await
        {
            transaction.rollback().await.ok();
            return Err(error);
        }
        // Every blocking lock is held: the operator's rights are read again
        // now, immediately before the write, so rights withdrawn while this
        // run waited for the locks are not used.
        if self
            .require_live_permissions(
                &[
                    Permissions::ADMIN_USER,
                    Permissions::TENANT_WRITE,
                    Permissions::PROJECTS_MANAGE,
                ],
                PROJECTS_RIGHTS,
            )
            .await
            .is_err()
        {
            transaction.rollback().await?;
            return Ok(ProjectsStatus::Blocked {
                errors: vec![PROJECTS_RIGHTS.into()],
            });
        }
        let status =
            match apply_in(&transaction, &registry, &identity, input.clone(), confirmed).await {
                Ok(status) => with_timezone_source(status, timezone_source),
                Err(error) => {
                    // Nothing committed: the transaction is rolled back. The
                    // cause may name internals: logged, never recorded.
                    transaction.rollback().await.ok();
                    tracing::error!("Projects import failed: {error:#}");
                    return Ok(ProjectsStatus::Failed {
                        error: PROJECTS_FAILED.into(),
                    });
                }
            };
        if !matches!(status, ProjectsStatus::Applied { .. }) {
            transaction.rollback().await?;
            return Ok(status);
        }
        match transaction.commit().await {
            Ok(()) => {
                crate::tasks::audit_log_outbox::kick_audit_log_outbox();
                Ok(status)
            }
            // The commit returned an error: it may or may not have landed. The
            // next run's preview finds out (the same package is `identical`).
            Err(error) => {
                tracing::error!("committing the Projects import: {error}");
                Ok(ProjectsStatus::Unknown {
                    error: PROJECTS_COMMIT_UNKNOWN.into(),
                    step: Some(ProjectsStep::Write),
                })
            }
        }
    }
}

#[async_trait]
impl PackageTarget for PlatformTarget {
    fn managed_roster_binding(&self) -> Option<&crate::services::managed_webauthn_roster::Binding> {
        self.context.managed_roster_binding.as_ref()
    }

    fn managed_preview_operator_binding(&self) -> Option<&str> {
        self.context.managed_preview_operator_binding.as_deref()
    }

    fn messaging_plan_sha256(&self) -> Option<String> {
        self.context
            .package_messaging
            .as_deref()
            .and_then(PackageMessaging::fingerprint)
    }

    async fn hold_imports(&self) -> Result<Box<dyn std::any::Any + Send>> {
        let held = crate::postgres::configuration_packages::hold_imports(
            get_hasura_pool().await.as_ref(),
            &self.context.tenant_id,
        )
        .await?;
        Ok(Box::new(held))
    }

    async fn preview(&self, section: Section, files: &[Artifact]) -> Result<SectionPreview> {
        let mut preview = self.preview_section(section, files).await?;
        if let Some(blocker) = self.admission_blocker().await? {
            preview.blockers.insert(0, blocker);
        }
        Ok(preview)
    }

    async fn begin(&self, section: Section) -> Result<Option<String>> {
        let task_type = match section {
            Section::TenantConfiguration | Section::TenantSettings | Section::RolePermissions => {
                ETasksExecution::IMPORT_TENANT_CONFIG
            }
            Section::AdminAccounts => ETasksExecution::IMPORT_USERS,
            Section::ElectionEvent => ETasksExecution::IMPORT_ELECTION_EVENT,
            // One transaction in this process: nothing outlives the run.
            Section::Trustees | Section::MessageTemplates | Section::MessagingAccounts => {
                return Ok(None)
            }
        };
        let task = post(
            &self.context.tenant_id,
            None,
            task_type,
            &self.context.executed_by,
        )
        .await?;
        Ok(Some(task.id))
    }

    /// The caller holds the application's claim, and every import runs in the
    /// claiming run's own process, so a row still in progress belongs to a run
    /// that stopped: its import cannot continue. It is closed as interrupted.
    async fn submission_state(&self, task_id: &str) -> Result<TaskState> {
        let task = get_task_by_id(task_id).await?;
        if task.tenant_id != self.context.tenant_id {
            return Err(anyhow!("task {task_id} belongs to another tenant"));
        }
        Ok(
            if task.execution_status == TasksExecutionStatus::SUCCESS.to_string() {
                TaskState::Succeeded
            } else if task.execution_status == TasksExecutionStatus::FAILED.to_string() {
                TaskState::Failed
            } else {
                // Open, under the claim: its run stopped. The next preview
                // says whether its import landed, and settles the row.
                TaskState::Interrupted
            },
        )
    }

    async fn settle(&self, task_id: &str, succeeded: bool) -> Result<()> {
        let task = get_task_by_id(task_id).await?;
        let open = task.execution_status != TasksExecutionStatus::SUCCESS.to_string()
            && task.execution_status != TasksExecutionStatus::FAILED.to_string();
        if open {
            if succeeded {
                update_complete(&task, None).await?;
            } else {
                update_fail(&task, "the section did not converge").await?;
            }
        }
        Ok(())
    }

    fn projects_choice(&self) -> super::configuration_package_projects::ProjectsChoice {
        self.context.projects
    }

    fn projects_request(&self) -> super::configuration_package_projects::ProjectsRequest {
        super::configuration_package_projects::ProjectsRequest {
            timezone: self.context.projects_timezone.clone(),
            operator: self
                .context
                .projects_operator
                .as_ref()
                .map(|operator| operator.user_id.clone()),
        }
    }

    fn selection(&self) -> Option<&super::configuration_package_selection::Selection> {
        self.context.selection.as_ref()
    }

    async fn preview_projects(
        &self,
        carries_event: bool,
    ) -> Result<super::configuration_package_projects::ProjectsStatus> {
        self.projects_step(carries_event, false).await
    }

    async fn apply_projects(
        &self,
        carries_event: bool,
    ) -> Result<super::configuration_package_projects::ProjectsStatus> {
        self.projects_step(carries_event, true).await
    }

    async fn apply(
        &self,
        section: Section,
        files: &[Artifact],
        task_id: Option<&str>,
    ) -> Result<SectionSubmission> {
        match section {
            Section::TenantConfiguration => {
                let wanted = self.tenant_configuration(files)?;
                let task = self.task(task_id).await?;
                let mut db: DbClient = get_hasura_pool().await.get().await?;
                let transaction = db.transaction().await?;
                // Merged over the row as it is now, locked until committed, and
                // only the four fields written: keys the package does not name
                // (a legacy service-account key, the signing trust) stay.
                let current = lock_tenant(&transaction, &self.context.tenant_id).await?;
                let merged = merged_tenant(&current, &wanted);
                update_tenant_configuration(&transaction, &merged).await?;
                transaction.commit().await?;
                let changes = tenant_configuration_changes(&current, &wanted).changes;
                task_audit::record(task_audit::tenant_config(
                    self.context.audit_actor.clone(),
                    &self.context.tenant_id,
                    AdminAction::Import,
                    json!({"section": "tenant-configuration", "changes": changes}),
                )?)
                .await?;
                update_complete(&task, None).await?;
                Ok(SectionSubmission {
                    task_id: Some(task.id.clone()),
                    detail: json!({"changes": changes}),
                })
            }
            Section::TenantSettings => {
                self.import_tenant_config(
                    one(files, "tenant settings")?,
                    ImportOptions {
                        include_tenant: Some(false),
                        include_keycloak: Some(true),
                        include_roles: Some(false),
                    },
                    task_id,
                )
                .await
            }
            Section::RolePermissions => {
                let file = one(files, "roles")?;
                self.create_catalog_roles(&read_group_roles(&file.bytes)?)
                    .await?;
                self.import_tenant_config(
                    file,
                    ImportOptions {
                        include_tenant: Some(false),
                        include_keycloak: Some(false),
                        include_roles: Some(true),
                    },
                    task_id,
                )
                .await
            }
            Section::AdminAccounts => {
                // Recheck profiles, grants and trustee references immediately before
                // staging; only explicit profile and permission-label changes are mutable.
                let preview = self.preview_section(Section::AdminAccounts, files).await?;
                if !preview.blockers.is_empty() {
                    return Err(anyhow!(
                        "administrator roster changed or is blocked; preview again"
                    ));
                }
                let file = one(files, "administrators")?;
                let rows = read_admin_rows(&file.bytes)?;
                let usernames: Vec<String> = rows.iter().map(|r| r.username.clone()).collect();
                let existing = self.existing_usernames(&usernames).await?;
                let current = self.existing_admin_details(&usernames).await?;
                let profile_updates =
                    admin_profile_updates(&rows, &current, self.context.verified.is_some());
                let updates = admin_permission_label_updates(&rows, &current);
                if !profile_updates.is_empty() {
                    let realm = get_tenant_realm(&self.context.tenant_id);
                    let keycloak = KeycloakAdminClient::new().await?;
                    for (username, change) in &profile_updates {
                        self.require_live_admin_profile_write().await?;
                        let row = rows
                            .iter()
                            .find(|row| row.username.to_lowercase() == *username)
                            .ok_or_else(|| {
                                anyhow!("administrator profile update lacks a roster identity")
                            })?;
                        if !existing
                            .get(username)
                            .is_some_and(|groups| groups.contains(&row.group))
                        {
                            return Err(anyhow!("administrator group changed; preview again"));
                        }
                        let db: DbClient = get_keycloak_pool().await.get().await?;
                        let account = db.query_one(
                            "SELECT u.id FROM user_entity u JOIN realm r ON r.id=u.realm_id WHERE r.name=$1 AND u.username=$2 AND u.service_account_client_link IS NULL",
                            &[&realm, username],
                        ).await.context("Error resolving administrator for profile update")?;
                        let id: String = account.get("id");
                        drop(db);
                        let live = keycloak
                            .client
                            .realm_users_with_user_id_get(&realm, &id, None)
                            .await
                            .map_err(|_| {
                                anyhow!("Error reading current administrator for profile update")
                            })?;
                        if !live
                            .username
                            .as_deref()
                            .is_some_and(|value| value == username)
                        {
                            return Err(anyhow!("administrator identity changed; preview again"));
                        }
                        if live.service_account_client_id.is_some() {
                            return Err(anyhow!("administrator identity changed; preview again"));
                        }
                        // Keycloak preserves omitted fields. Never resubmit a stale full
                        // profile, group, attribute, required action, or credential.
                        let update = keycloak::types::UserRepresentation {
                            email: change.email.clone(),
                            email_verified: change.email_verified,
                            first_name: change.first_name.clone(),
                            last_name: change.last_name.clone(),
                            ..Default::default()
                        };
                        keycloak
                            .client
                            .realm_users_with_user_id_put(&realm, &id, update)
                            .await
                            .map_err(|_| {
                                anyhow!("Error updating administrator profile in Keycloak")
                            })?;
                        task_audit::record(task_audit::bulk(
                            self.context.audit_actor.clone(),
                            task_audit::target(&self.context.tenant_id, None)?,
                            "user",
                            AdminAction::Update,
                            "Reconciled administrator profile fields from verified configuration package",
                            json!({"username": username, "email_changed": change.email.is_some(),
                                   "email_verified": change.email_verified,
                                   "first_name_changed": change.first_name.is_some(),
                                   "last_name_changed": change.last_name.is_some()}),
                        ))
                        .await?;
                    }
                }
                if !updates.is_empty() {
                    use super::import_users::PermissionLabelPolicy;
                    if !matches!(
                        self.context.event_import.privileges.permission_labels,
                        PermissionLabelPolicy::Allowed
                    ) {
                        return Err(anyhow!(
                            "administrator label updates require permission-label-write"
                        ));
                    }
                    let realm = get_tenant_realm(&self.context.tenant_id);
                    for (username, labels) in &updates {
                        // Tenant-scoped identity lookup. Never resolve an account globally.
                        let db: DbClient = get_keycloak_pool().await.get().await?;
                        let row = db.query_one(
                            "SELECT u.id FROM user_entity u JOIN realm r ON r.id=u.realm_id WHERE r.name=$1 AND u.username=$2 AND u.service_account_client_link IS NULL",
                            &[&realm, username],
                        ).await.context("Error resolving administrator for label update")?;
                        let id: String = row.get("id");
                        drop(db);
                        // The existing helper reads the current representation and merges
                        // this one attribute, preserving credentials and all other fields.
                        KeycloakAdminClient::new()
                            .await?
                            .edit_user(
                                &realm,
                                &id,
                                None,
                                Some(std::collections::HashMap::from([(
                                    "permission_labels".to_string(),
                                    labels.iter().cloned().collect(),
                                )])),
                                None,
                                None,
                                None,
                                None,
                                None,
                                None,
                            )
                            .await
                            .context("Error updating administrator permission labels")?;
                        task_audit::record(task_audit::bulk(
                            self.context.audit_actor.clone(),
                            task_audit::target(&self.context.tenant_id, None)?,
                            "user",
                            AdminAction::Update,
                            "Reconciled administrator permission labels from configuration package",
                            json!({"username": username, "permission_labels": labels}),
                        ))
                        .await?;
                    }
                }
                let mut existing = existing;
                if let Some(demo) = &self.context.demo_login {
                    demo.authorized_new_usernames(
                        &existing, || self.require_live_admin_profile_write(),
                    ).await.context("new workbook logins require a currently authorized tenant user and role editor")?;
                    let realm = get_tenant_realm(&self.context.tenant_id);
                    for username in demo
                        .seed_new(
                            &self.context.tenant_id,
                            &realm,
                            &rows,
                            &existing,
                            self.context.audit_actor.as_ref(),
                        )
                        .await?
                    {
                        existing.insert(username, BTreeSet::new());
                    }
                }
                let absent = absent_admin_rows(&file.bytes, &existing)?;
                if read_admin_rows(&absent)?.is_empty() {
                    let task = self.task(task_id).await?;
                    update_complete(&task, None).await?;
                    return Ok(SectionSubmission {
                        task_id: Some(task.id),
                        detail: json!({"permission_label_updates": updates.len(), "email_updates": profile_updates.values().filter(|update| update.email.is_some() || update.email_verified.is_some()).count(),
                                       "name_updates": profile_updates.values().filter(|update| update.first_name.is_some() || update.last_name.is_some()).count()}),
                    });
                }
                let document_id = self.stage("admin_users.csv", "text/csv", &absent).await?;
                let task = self.task(task_id).await?;
                let ran = crate::tasks::import_users::execute(
                    ImportUsersBody {
                        tenant_id: self.context.tenant_id.clone(),
                        document_id,
                        election_event_id: None,
                        is_admin: true,
                        may_write_secret_attributes: false,
                        secret_write_initiator: None,
                        privileges: self.context.event_import.privileges,
                        sha256: None,
                        audit_actor: self.context.audit_actor.clone(),
                    },
                    task.clone(),
                )
                .await;
                self.terminal(&task, ran).await
            }
            Section::MessageTemplates => {
                let wanted = sequent_core::election_config::package_templates::read(
                    &one(files, "message templates")?.bytes,
                )
                .map_err(|problem| anyhow!("{problem}"))?;
                let tenant = uuid::Uuid::parse_str(&self.context.tenant_id)?;
                let mut db: DbClient = get_hasura_pool().await.get().await?;
                let tx = db.transaction().await?;
                let (own_events, own_configuration) = self.own_events_and_configuration();
                let changes = super::configuration_package_templates::apply(
                    &tx,
                    &tenant,
                    &wanted,
                    &own_events,
                    own_configuration.as_deref(),
                )
                .await?;
                let audit = task_audit::tenant_config(
                    self.context.audit_actor.clone(),
                    &self.context.tenant_id,
                    AdminAction::Import,
                    json!({"section": "message-templates", "changes": changes}),
                )?;
                crate::services::audit_log::stage(&tx, &audit).await?;
                // One transaction: every template or none.
                tx.commit().await?;
                crate::tasks::audit_log_outbox::kick_audit_log_outbox();
                Ok(SectionSubmission {
                    task_id: None,
                    detail: json!({ "changes": changes }),
                })
            }
            Section::Trustees => {
                let wanted: Vec<TrusteePublic> =
                    serde_json::from_slice(&one(files, "trustees")?.bytes)?;
                let mut db: DbClient = get_hasura_pool().await.get().await?;
                let transaction = db.transaction().await?;
                // Registrations of one tenant's trustees by name are serialized,
                // so two writers cannot both find a name absent and insert it.
                transaction
                    .query_one(
                        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                        &[&format!("trustee-registration:{}", self.context.tenant_id)],
                    )
                    .await?;
                let existing = get_all_trustees(&transaction, &self.context.tenant_id).await?;
                let mut names: BTreeSet<String> =
                    existing.into_iter().filter_map(|t| t.name).collect();
                let mut registered = Vec::new();
                for trustee in &wanted {
                    // Each name once, even if the file repeats it.
                    if !names.insert(trustee.name.clone()) {
                        continue;
                    }
                    let id = insert_trustee(
                        &transaction,
                        &self.context.tenant_id,
                        &trustee.name,
                        &trustee.signing_public_key,
                        &trustee.share_encryption_public_key,
                        None,
                    )
                    .await?;
                    registered.push(json!({"name": trustee.name, "id": id}));
                }
                // One transaction: either every absent trustee is registered
                // or none is.
                transaction.commit().await?;
                Ok(SectionSubmission {
                    task_id: None,
                    detail: json!({"registered": registered}),
                })
            }
            Section::MessagingAccounts => {
                let plan = self.require_portable_messaging().await?;
                let mut db: DbClient = get_hasura_pool().await.get().await?;
                let tx = db.transaction().await?;
                let actor = self.context.audit_actor.clone().unwrap_or_default();
                audit_log::act_for_tenant(
                    &tx,
                    &actor,
                    AuditOrigin::Windmill,
                    &self.context.tenant_id,
                )
                .await?;
                let (changes, installed) = plan
                    .install(&tx)
                    .await
                    .map_err(|error| anyhow!("{}", portable_blocker(&error)))?;
                let audit = task_audit::tenant_config(
                    self.context.audit_actor.clone(),
                    &self.context.tenant_id,
                    AdminAction::Import,
                    json!({
                        "section": "messaging-accounts", "changes": changes,
                        "recipientAccountIds": plan.audit_bindings()?,
                    }),
                )?;
                crate::services::audit_log::stage(&tx, &audit).await?;
                tx.commit().await?;
                plan.installed(installed);
                crate::tasks::audit_log_outbox::kick_audit_log_outbox();
                Ok(SectionSubmission {
                    task_id: None,
                    detail: json!({ "changes": changes }),
                })
            }
            Section::ElectionEvent => {
                if self.context.package_messaging.is_some() {
                    self.require_portable_messaging().await?;
                }
                // Apply, and every retry of it, refuses an ERT roster the
                // preview would refuse, before anything is staged.
                if let Some(declared) = self.context.verified.as_deref().and_then(|verified| {
                    super::configuration_package::declared_ert_census(&verified.manifest)
                        .map(str::to_string)
                }) {
                    let event_zip = &one(files, "election event")?.bytes;
                    let problems = super::configuration_package_sections::ert_roster_problems(
                        event_zip, &declared,
                    )?;
                    anyhow::ensure!(
                        problems.is_empty(),
                        "the ERT roster is refused, nothing was applied: {}",
                        problems.join("; ")
                    );
                }
                let (document_id, protected_snapshot) = match (
                    &self.context.protected_document_id,
                    &self.context.signed_package,
                ) {
                    (Some(id), Some(bytes)) => (
                        id.clone(),
                        Some(std::sync::Arc::<[u8]>::from(bytes.as_slice())),
                    ),
                    _ => {
                        let document = self.event_document(files)?;
                        let id = self
                            .stage(
                                "configuration-package-event.zip",
                                "application/zip",
                                &document,
                            )
                            .await?;
                        (id, None)
                    }
                };
                let task = self.task(task_id).await?;
                let members = event_members(
                    &self.context.tenant_id,
                    &self.context.package_sha256,
                    self.context.verified.as_deref(),
                );
                let event_id =
                    derived_event_id(&self.context.tenant_id, &self.context.package_sha256);
                // A realm that an earlier run left without its event is
                // recreated, never adopted (sequentech/meta#15549).
                let event_ids: Vec<String> = members
                    .iter()
                    .map(|member| member.event_id.clone())
                    .collect();
                let recreated = match super::event_realms::recreate_orphan_realms(
                    &self.context.tenant_id,
                    &event_ids,
                )
                .await
                {
                    Ok(recreated) => recreated,
                    Err(error) => {
                        let message = format!("{error:#}");
                        let _ = update_fail(&task, &message).await;
                        return Err(error);
                    }
                };
                let mut body = self.context.event_import.clone();
                body.tenant_id = self.context.tenant_id.clone();
                body.document_id = document_id;
                body.check_only = Some(false);
                body.password = None;
                body.sha256 = None;
                let ran = crate::tasks::import_election_event::execute_with_package_snapshot(
                    body,
                    members
                        .iter()
                        .map(|member| (member.event_id.clone(), member.member))
                        .collect(),
                    self.context.tenant_id.clone(),
                    task.clone(),
                    protected_snapshot,
                    self.context.package_messaging.clone(),
                )
                .await;
                let mut submission = self.terminal(&task, ran).await?;
                self.event_imported_by_this_run
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                submission.detail["electionEventId"] = json!(event_id);
                if !recreated.is_empty() {
                    submission.detail["recreatedRealms"] = json!(recreated);
                }
                let companions: Vec<Value> = members
                    .iter()
                    .filter(|member| matches!(member.member, PackageMember::Companion(_)))
                    .map(|member| {
                        json!({
                            "electionEventId": member.event_id,
                            "externalId": member.external_id,
                            "role": member.role(),
                        })
                    })
                    .collect();
                if !companions.is_empty() {
                    submission.detail["companionEvents"] = json!(companions);
                }
                Ok(submission)
            }
        }
    }
}

/// Only explicitly public validation errors are passed to the task UI.
fn portable_blocker(error: &anyhow::Error) -> String {
    let msg = error.to_string();
    if msg == super::configuration_package_messaging::STALE
        || msg == messaging::providers::FAKE_PROVIDER_NOT_CONFIGURED
        || msg == crate::postgres::messaging::ENDPOINT_CREDENTIALS_REASON
        || msg.starts_with("The signed event ")
        || msg.starts_with("portable messaging requires ")
        || msg.starts_with("The destination messaging ")
        || msg.starts_with("Unbound package messaging ")
        || msg.starts_with("portable messaging reference package:")
        || msg == "portable messaging accounts changed; preview the configuration package again"
        || msg == "portable messaging registry is busy; preview the configuration package again"
    {
        msg
    } else {
        "The portable messaging plan cannot be resolved or is no longer available in this tenant."
            .into()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn provider_switch_errors_are_visible_in_package_review() {
        for reason in [
            messaging::providers::FAKE_PROVIDER_NOT_CONFIGURED,
            crate::postgres::messaging::ENDPOINT_CREDENTIALS_REASON,
        ] {
            assert_eq!(portable_blocker(&anyhow!(reason)), reason);
        }
    }

    /// A legacy signed V1 package (`configuration-manifest/1`, no portable
    /// messaging member); reused by the apply task's recovery tests.
    pub(crate) fn verified(
        companions: serde_json::Value,
    ) -> sequent_core::election_config::package_verify::VerifiedPackage {
        use sequent_core::election_config::package_verify::{
            CertificateIdentity, VerificationScheme, VerifiedPackage,
        };
        VerifiedPackage {
            scheme: VerificationScheme::Certificate,
            manifest: serde_json::from_value(json!({
                "format": "sequent.configuration-manifest/1",
                "configuration": {"external_id": "ov-2028", "name": "Election", "revision": 3, "previous": null},
                "content_sha256": "cd".repeat(32),
                "content": {"files": [], "ballot_designs": [], "reports": [], "companion_events": companions},
                "approvals": [],
                "produced": {"at": "2026-10-17T00:00:00Z", "custodian": "Custodian", "key_label": "configuration", "producer": {}}
            }))
            .unwrap(),
            manifest_sha256: "ab".repeat(32),
            signer: CertificateIdentity {
                subject: "Signer".into(),
                issuer: "Issuer".into(),
                serial: "1".into(),
                fingerprint_sha256: "ef".repeat(32),
                spki_sha256: "12".repeat(32),
            },
            approvers: vec![],
            members: vec![],
            signer_id: None,
            approver_ids: vec![],
        }
    }

    #[test]
    fn a_package_without_companions_imports_its_one_event_as_before() {
        for package in [None, Some(verified(json!([])))] {
            assert_eq!(
                event_members("t1", "aaaa", package.as_ref()),
                vec![EventMember {
                    event_id: derived_event_id("t1", "aaaa"),
                    member: PackageMember::Standalone,
                    external_id: None,
                }]
            );
        }
    }

    #[test]
    fn a_paired_package_imports_the_official_event_and_its_final_test_apart() {
        use sequent_core::election_config::companion::CompanionRole;
        let package = verified(json!([{"role": "final-test", "external_id": "ov-2028-tfl"}]));
        let members = event_members("t1", "aaaa", Some(&package));
        assert_eq!(
            members,
            vec![
                EventMember {
                    event_id: derived_event_id("t1", "aaaa"),
                    member: PackageMember::Official,
                    external_id: Some("ov-2028".into()),
                },
                EventMember {
                    event_id: derived_companion_event_id("t1", "aaaa", CompanionRole::FinalTest),
                    member: PackageMember::Companion(CompanionRole::FinalTest),
                    external_id: Some("ov-2028-tfl".into()),
                },
            ]
        );
        assert_eq!(members[0].role(), "official");
        assert_eq!(members[1].role(), "final-test");
    }

    #[test]
    fn the_final_test_id_is_stable_distinct_from_the_official_and_a_valid_v4() {
        use sequent_core::election_config::companion::CompanionRole;
        let final_test = derived_companion_event_id("t1", "aaaa", CompanionRole::FinalTest);
        assert_eq!(
            final_test,
            derived_companion_event_id("t1", "aaaa", CompanionRole::FinalTest)
        );
        assert_ne!(final_test, derived_event_id("t1", "aaaa"));
        assert_ne!(
            final_test,
            derived_companion_event_id("t2", "aaaa", CompanionRole::FinalTest)
        );
        assert_ne!(
            final_test,
            derived_companion_event_id("t1", "bbbb", CompanionRole::FinalTest)
        );
        assert!(sequent_core::services::uuid_validation::parse_uuid_v4(&final_test).is_ok());
    }

    #[test]
    fn the_event_id_is_stable_per_tenant_and_package_and_a_valid_v4() {
        let a = derived_event_id("t1", "aaaa");
        assert_eq!(a, derived_event_id("t1", "aaaa"));
        assert_ne!(a, derived_event_id("t2", "aaaa"));
        assert_ne!(a, derived_event_id("t1", "bbbb"));
        assert!(sequent_core::services::uuid_validation::parse_uuid_v4(&a).is_ok());
    }
}
