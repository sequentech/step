// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Importing a signed configuration package's schedule into Projects as part
//! of applying the package in Settings.
//!
//! This is not a package section: sections say what a delivery must carry
//! (and a present section is applied whether it was required or not), while
//! importing Projects is something the operator chooses. Unchosen, nothing
//! here runs and the record says so.
//!
//! Chosen, the schedule is read from the same verified package and the same
//! authenticated tenant the application runs for, never from the request.
//! Turning the plugin on and importing the plan happen in one transaction:
//! either both commit or neither does. The plugin is turned on only through
//! the host's import path, which requires the operator to already hold
//! `tenant-write` and `projects-manage` and provisions no role, so nobody
//! gains a permission by it. A package with no schedule to plan turns
//! nothing on and creates no project.

use anyhow::{anyhow, Result};
use sequent_core::election_config::package_verify::VerifiedPackage;
use sequent_plugin_api::PluginError;
use sequent_plugin_host::postgres::{Compatibility, PluginState, Registry};
use sequent_plugin_host::Identity;
use sequent_plugin_projects::application::operations::{IMPORT_SCHEDULE, PREVIEW_SCHEDULE_IMPORT};
use sequent_plugin_projects::application::MANIFEST as PROJECTS;
use sequent_plugin_projects::Projects;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use tokio_postgres::Transaction;

use super::configuration_package_schedule::{
    schedule_from_verified, PackageSchedule, PackageScheduleError,
};

/// The reason a package application records when it turns Projects on.
pub const ENABLE_REASON: &str = "configuration-package";
/// A project's name is at most this long (the plugin's own limit).
const MAX_PROJECT_NAME: usize = 200;

/// Whether the operator chose to import the package's schedule into
/// Projects. Absent means not chosen: older callers (the CLI, a resumed
/// request) never import Projects by accident.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectsChoice {
    #[default]
    Skip,
    Import,
}

/// The operator a Projects import runs as, stamped by Harvest from the
/// verified tenant token, never from the request body. Its roles are the
/// token's own; nothing is added to them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectsOperator {
    pub tenant_id: String,
    pub user_id: String,
    pub username: String,
    pub roles: Vec<String>,
}

impl ProjectsOperator {
    /// The host identity, bound to the application's own tenant.
    pub fn identity(&self, tenant_id: &str) -> Result<Identity> {
        let tenant = uuid::Uuid::parse_str(tenant_id)?;
        if uuid::Uuid::parse_str(&self.tenant_id)? != tenant || self.user_id.is_empty() {
            return Err(anyhow!(
                "the Projects operator was stamped for another tenant"
            ));
        }
        Ok(Identity {
            tenant_id: tenant,
            user_id: self.user_id.clone(),
            username: self.username.clone(),
            roles: self.roles.clone(),
        })
    }
}

/// What the package's schedule would do to the tenant's Projects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsPreview {
    pub project_id: String,
    pub project_exists: bool,
    pub name: String,
    #[serde(default)]
    pub timezone: Option<String>,
    /// The verified package the plan comes from: configuration key,
    /// revision and manifest digest.
    pub source: Value,
    #[serde(default)]
    pub previous_source: Option<Value>,
    /// Tasks created, updated, unchanged, deleted and kept (added by people).
    pub counts: Value,
    /// Whether Projects is on for the tenant now.
    pub plugin_enabled: bool,
    /// The project already plans exactly this package: an application
    /// writes nothing, so planners' edits stay as they are, and the plugin
    /// is left in whatever state the tenant chose for it.
    pub identical: bool,
}

impl ProjectsPreview {
    /// Whether applying turns the plugin on.
    pub fn enables_plugin(&self) -> bool {
        !self.plugin_enabled && !self.identical
    }
}

/// What applying did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsApplied {
    pub project_id: String,
    /// Whether this application turned Projects on.
    pub enabled_plugin: bool,
    pub source: Value,
    pub counts: Value,
}

/// Where the Projects import stands, as honestly as the run knows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "state")]
pub enum ProjectsStatus {
    /// The operator did not choose to import Projects; nothing was read or
    /// changed.
    NotSelected,
    /// Chosen, and not previewed yet (the run stopped before it got there).
    Pending,
    /// Chosen, and the package has no schedule to plan (no election event,
    /// or a schedule with no scheduled events). Nothing was turned on and no
    /// project was created or changed. Not an error.
    NoSchedule { reason: String },
    /// Chosen, and the package or its schedule cannot be planned (unsigned,
    /// malformed, a timezone to choose, missing rights). Before any section
    /// is applied this refuses the application.
    Blocked { errors: Vec<String> },
    /// Preview: what applying would do. Nothing was changed.
    Previewed { preview: ProjectsPreview },
    /// The tenant's project already plans exactly this package; nothing was
    /// written.
    Unchanged { preview: ProjectsPreview },
    /// This run's import committed. (An earlier run's import that committed
    /// without being recorded is found again as `Unchanged`.)
    Applied { result: ProjectsApplied },
    /// The import failed and was rolled back: Projects is as it was.
    Failed { error: String },
    /// Whether the import committed is not known; the next run settles it.
    Unknown { error: String },
}

impl ProjectsStatus {
    /// Settled for a run that chose to import: nothing remains to do.
    pub fn settled(&self) -> bool {
        matches!(
            self,
            ProjectsStatus::NoSchedule { .. }
                | ProjectsStatus::Unchanged { .. }
                | ProjectsStatus::Applied { .. }
        )
    }
}

/// What every run of the package did to Projects.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProjectsHistory {
    /// Whether a run's import committed.
    pub applied: bool,
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsRecord {
    pub choice: ProjectsChoice,
    pub status: ProjectsStatus,
    #[serde(default)]
    pub history: ProjectsHistory,
}

impl ProjectsRecord {
    pub fn new(choice: ProjectsChoice, history: ProjectsHistory) -> Self {
        ProjectsRecord {
            choice,
            status: match choice {
                ProjectsChoice::Skip => ProjectsStatus::NotSelected,
                ProjectsChoice::Import => ProjectsStatus::Pending,
            },
            history,
        }
    }

    /// Whether a run that chose to import has nothing left to do for
    /// Projects. A run that did not choose it is never pending.
    pub fn pending(&self) -> bool {
        self.choice == ProjectsChoice::Import && !self.status.settled()
    }
}

/// What the package holds for a plan.
#[derive(Debug, Clone, PartialEq)]
pub enum Availability {
    /// Optional absence: nothing to plan, which is not an error.
    Absent(String),
    /// The package cannot be planned as it is.
    Invalid(String),
    /// The host-only operation's input, built from the verified package.
    Ready(Value),
}

/// A project name from the signed configuration: its name, else its key.
pub fn project_name(verified: &VerifiedPackage) -> String {
    let configuration = &verified.manifest.configuration;
    let name = configuration.name.trim();
    let name = if name.is_empty() {
        configuration.external_id.trim()
    } else {
        name
    };
    name.chars()
        .take(MAX_PROJECT_NAME)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The schedule import's input: everything that binds the plan comes from
/// the verified package; the name of a new project from its configuration.
pub fn import_input(schedule: &PackageSchedule, name: &str) -> Value {
    json!({
        "source": {
            "key": schedule.external_id,
            "revision": schedule.revision,
            "sha256": schedule.manifest_sha256,
        },
        "name": name,
        "timezone": null,
        "schedule": schedule.schedule,
        "elections": schedule.elections,
    })
}

/// Classifies what a delivery offers Projects. `carries_event` is whether
/// the delivery has an applicable election event (its schedule lives there).
pub fn availability(verified: Option<&VerifiedPackage>, carries_event: bool) -> Availability {
    if !carries_event {
        return Availability::Absent(
            "The package carries no election event, so it has no schedule to plan".into(),
        );
    }
    let Some(verified) = verified else {
        return Availability::Invalid(
            "Projects are imported only from a signed configuration package, whose revision and digest the plan is bound to. Apply a signed package, or clear Import Projects".into(),
        );
    };
    classify(schedule_from_verified(verified), &project_name(verified))
}

/// Classifies a verified package's schedule, as read from its event: a
/// malformed one cannot be planned; one with no scheduled event has nothing
/// to plan.
pub fn classify(
    schedule: Result<PackageSchedule, PackageScheduleError>,
    name: &str,
) -> Availability {
    let schedule = match schedule {
        Ok(schedule) => schedule,
        Err(PackageScheduleError::Refused(message)) => return Availability::Invalid(message),
        Err(PackageScheduleError::Unavailable(error)) => {
            return Availability::Invalid(format!("{error:#}"))
        }
    };
    let elections: HashMap<String, String> = schedule
        .elections
        .iter()
        .map(|(id, name)| (id.clone(), name.clone()))
        .collect();
    match sequent_plugin_projects::schedule::map(&schedule.schedule, &elections) {
        Err(error) => Availability::Invalid(error.to_string()),
        Ok(mapping) if mapping.tasks.is_empty() && mapping.errors.is_empty() => {
            Availability::Absent(
                "The package's schedule has no scheduled events to plan; no project is created and an existing plan is left as it is".into(),
            )
        }
        Ok(_) => Availability::Ready(import_input(&schedule, name)),
    }
}

pub fn registry() -> Result<Registry> {
    Registry::new(vec![Box::new(Projects)]).map_err(|error| anyhow!("{error}"))
}

/// The plugin's preview, as much of it as the record keeps.
#[derive(Deserialize)]
struct PluginPreview {
    project_id: String,
    project_exists: bool,
    name: String,
    #[serde(default)]
    timezone: Option<String>,
    source: Value,
    #[serde(default)]
    previous_source: Option<Value>,
    valid: bool,
    #[serde(default)]
    errors: Vec<PluginRowError>,
    counts: Value,
}

#[derive(Deserialize)]
struct PluginRowError {
    line: u64,
    message: String,
}

fn blocked(message: impl Into<String>) -> ProjectsStatus {
    ProjectsStatus::Blocked {
        errors: vec![message.into()],
    }
}

/// A plugin refusal the operator can act on, or a storage failure.
fn refusal(error: PluginError) -> Result<ProjectsStatus> {
    match error {
        PluginError::Forbidden => Ok(blocked(
            "Importing Projects needs tenant-write and projects-manage on this tenant. Ask for them, or clear Import Projects",
        )),
        PluginError::Incompatible => Ok(blocked(
            "This tenant's Projects data needs a newer release of Projects",
        )),
        PluginError::InvalidInput(message) => Ok(blocked(message)),
        other => Err(anyhow!("Projects is unavailable: {other}")),
    }
}

/// Previews the import in `tx` as `identity` would run it: turns the plugin
/// on in `tx` if it is off (the caller rolls back a preview) and returns
/// what importing would do, with whether this call turned it on.
pub async fn preview_in(
    tx: &Transaction<'_>,
    registry: &Registry,
    identity: &Identity,
    input: Value,
) -> Result<(ProjectsStatus, bool)> {
    let (state, compatibility) = match registry.state(tx, identity, PROJECTS.id).await {
        Ok(found) => found,
        Err(error) => return refusal(error).map(|status| (status, false)),
    };
    if compatibility == Compatibility::Incompatible {
        return refusal(PluginError::Incompatible).map(|status| (status, false));
    }
    let enabled_now = match registry
        .enable_for_host_operation(tx, identity, PROJECTS.id, IMPORT_SCHEDULE, ENABLE_REASON)
        .await
    {
        Ok(changed) => changed,
        Err(error) => return refusal(error).map(|status| (status, false)),
    };
    let value = match registry
        .execute_host(tx, identity, PROJECTS.id, PREVIEW_SCHEDULE_IMPORT, input)
        .await
    {
        Ok(value) => value,
        Err(error) => return refusal(error).map(|status| (status, enabled_now)),
    };
    let preview: PluginPreview = serde_json::from_value(value)
        .map_err(|error| anyhow!("unexpected Projects preview: {error}"))?;
    // Exactly this package is planned already: nothing would be written
    // (even to an archived project), so nothing can be refused either.
    let identical =
        preview.project_exists && preview.previous_source.as_ref() == Some(&preview.source);
    if !preview.valid && !identical {
        let errors = preview
            .errors
            .into_iter()
            .map(|problem| {
                if problem.line > 0 {
                    format!("line {}: {}", problem.line, problem.message)
                } else {
                    problem.message
                }
            })
            .collect::<Vec<_>>();
        return Ok((
            ProjectsStatus::Blocked {
                errors: if errors.is_empty() {
                    vec!["The schedule can't be imported into Projects".into()]
                } else {
                    errors
                },
            },
            enabled_now,
        ));
    }
    Ok((
        ProjectsStatus::Previewed {
            preview: ProjectsPreview {
                project_id: preview.project_id,
                project_exists: preview.project_exists,
                name: preview.name,
                timezone: preview.timezone,
                source: preview.source,
                previous_source: preview.previous_source,
                counts: preview.counts,
                plugin_enabled: state == PluginState::Enabled,
                identical,
            },
        },
        enabled_now,
    ))
}

/// Applies the import in `tx`: re-previews it there (a preview response is
/// never the plan), and imports unless the project already plans exactly
/// this package. The caller commits only when the status is `Applied`, and
/// rolls back otherwise, so the plugin's state and records are unchanged by
/// anything but a whole successful import.
pub async fn apply_in(
    tx: &Transaction<'_>,
    registry: &Registry,
    identity: &Identity,
    input: Value,
) -> Result<ProjectsStatus> {
    let (status, enabled_now) = preview_in(tx, registry, identity, input.clone()).await?;
    let preview = match status {
        ProjectsStatus::Previewed { preview } => preview,
        other => return Ok(other),
    };
    if preview.identical {
        return Ok(ProjectsStatus::Unchanged { preview });
    }
    let imported = match registry
        .execute_host(tx, identity, PROJECTS.id, IMPORT_SCHEDULE, input)
        .await
    {
        Ok(imported) => imported,
        Err(PluginError::InvalidInput(message)) => return Ok(blocked(message)),
        Err(PluginError::Storage(detail)) => {
            tracing::error!("Projects import failed: {detail}");
            return Ok(ProjectsStatus::Failed {
                error: "Projects storage failed; nothing was imported".into(),
            });
        }
        Err(error) => {
            return Ok(ProjectsStatus::Failed {
                error: error.to_string(),
            })
        }
    };
    Ok(ProjectsStatus::Applied {
        result: ProjectsApplied {
            project_id: imported
                .pointer("/project/id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or(preview.project_id),
            enabled_plugin: enabled_now,
            source: imported
                .pointer("/import/source")
                .cloned()
                .unwrap_or(preview.source),
            counts: imported
                .pointer("/import/counts")
                .cloned()
                .unwrap_or(preview.counts),
        },
    })
}

#[cfg(test)]
#[path = "configuration_package_projects_tests.rs"]
mod tests;
