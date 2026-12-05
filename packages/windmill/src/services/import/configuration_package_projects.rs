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
//!
//! A package may also carry a workbook task list (`projects_tasks.json`),
//! read only from its verified members. Absent, the tasks earlier packages
//! planned from one are kept; present, they follow it (an empty list
//! removes them, and only them, from an existing project with Projects on).
//! Schedule tasks and people's own tasks are never affected by the list,
//! and nothing here touches the election's executable scheduled events.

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
    plan_from_verified, plan_input, PackagePlan, PackageSchedule, PackageScheduleError,
    ScheduleMember,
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
    /// The tenant's Projects lifecycle row version when previewed (0 when
    /// the tenant never had one). With `plugin_enabled` it is what an Apply
    /// is bound to: a later explicit enable or disable stops the Apply.
    #[serde(default)]
    pub plugin_version: i32,
    /// The project already plans exactly this package: an application
    /// writes nothing, so planners' edits stay as they are, and the plugin
    /// is left in whatever state the tenant chose for it.
    pub identical: bool,
    /// Where `timezone` came from, so a surprising zone can be traced.
    /// Absent in records written before it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone_source: Option<TimezoneSource>,
}

/// Where a Projects import's project timezone comes from. Never the
/// browser's zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimezoneSource {
    /// The project exists: it keeps its established zone.
    ExistingProject,
    /// Every signed scheduled event names this one zone.
    Schedule,
    /// The operator chose it explicitly in the Preview.
    Operator,
    /// The signed election event's primary timezone.
    SignedEventPrimary,
    /// A Settings application of a signed package that carries no timezone
    /// at all (no scheduled event names one and the event names no primary):
    /// the platform's default, [`SETTINGS_DEFAULT_TIMEZONE`].
    SettingsDefault,
}

/// A new project's zone when a signed package applied in Settings carries
/// no timezone information at all.
pub const SETTINGS_DEFAULT_TIMEZONE: &str = "Asia/Manila";

/// How a new project's zone is decided when the signed data names none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimezonePolicy {
    /// The manual (Harvest) schedule import: the operator's explicit choice,
    /// else the signed event's primary zone, else the plugin asks for one.
    OperatorDecides,
    /// A signed package applied in Settings: a valid signed zone binds (an
    /// operator's different choice is refused, never preferred); invalid or
    /// conflicting signed zones are never replaced by a default; with no
    /// signed zone information at all, [`SETTINGS_DEFAULT_TIMEZONE`].
    SettingsSignedPackage,
}

/// Records where a previewed project's zone came from: `source` (from
/// [`classify_plan_with`]) for a new project, its own for an existing one.
pub fn with_timezone_source(status: ProjectsStatus, source: TimezoneSource) -> ProjectsStatus {
    let traced = |mut preview: ProjectsPreview| {
        preview.timezone_source = Some(if preview.project_exists {
            TimezoneSource::ExistingProject
        } else {
            source
        });
        preview
    };
    match status {
        ProjectsStatus::Previewed { preview } => ProjectsStatus::Previewed {
            preview: traced(preview),
        },
        ProjectsStatus::Unchanged { preview } => ProjectsStatus::Unchanged {
            preview: traced(preview),
        },
        other => other,
    }
}

/// A plain reason when an import's zone is not a known IANA zone (the plugin
/// only says to choose one), naming the zone so the signed data can be fixed.
pub fn unknown_zone_problem(input: &Value) -> Option<String> {
    let zone = input.get("timezone").and_then(Value::as_str)?;
    crate::services::time_zones::parse_zone(zone).is_err().then(|| {
        format!(
            "The project timezone {zone} is not a known IANA timezone. Correct the signed election event's primary timezone, or choose one"
        )
    })
}

impl ProjectsPreview {
    /// Whether applying turns the plugin on.
    pub fn enables_plugin(&self) -> bool {
        !self.plugin_enabled && !self.identical
    }

    pub fn plugin(&self) -> PluginSnapshot {
        PluginSnapshot {
            enabled: self.plugin_enabled,
            version: self.plugin_version,
        }
    }
}

/// The tenant's Projects lifecycle as a confirmed Preview saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSnapshot {
    pub enabled: bool,
    pub version: i32,
}

/// What an opt-in Apply's confirmed Preview bound it to, read by the task
/// from that Preview's server-written record (never from the request).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmedProjects {
    /// The Preview found nothing to plan: the Apply writes nothing either.
    NoSchedule,
    /// The Preview planned an import with the plugin in this state.
    Planned(PluginSnapshot),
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
    /// Only in records written by earlier releases, which took a project
    /// found after a stopped write as that run's import. A stopped write is
    /// now settled as `Unchanged` (already present, writer not known): an
    /// in-flight marker is not proof of who committed it.
    #[serde(default)]
    pub reconciled: bool,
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
    /// Chosen, and the package has nothing to plan (no election event, or a
    /// schedule with no scheduled events, and no task list; or an empty task
    /// list with no earlier package tasks to remove). Nothing was turned on
    /// and no project was created or changed. Not an error.
    NoSchedule { reason: String },
    /// Chosen, and the package or its schedule cannot be planned (unsigned,
    /// malformed, a timezone to choose, missing rights). Before any section
    /// is applied this refuses the application.
    Blocked { errors: Vec<String> },
    /// Chosen, and the signed zones for a new project conflict (the
    /// scheduled events disagree and the event names no primary): the
    /// operator must choose one in the Preview (it is then bound to the
    /// Apply). A package naming no zone at all gets the Settings default
    /// instead. Refuses like `Blocked`.
    NeedsTimezone { errors: Vec<String> },
    /// Preview: what applying would do. Nothing was changed.
    Previewed { preview: ProjectsPreview },
    /// The tenant's project already plans exactly this package; nothing was
    /// written.
    Unchanged { preview: ProjectsPreview },
    /// This run's import committed. (An earlier run's import that committed
    /// without being recorded is found again as `Unchanged`: present, with
    /// its writer not attributed.)
    Applied { result: ProjectsApplied },
    /// The import failed and was rolled back: Projects is as it was.
    Failed { error: String },
    /// The step stopped on an internal error and what it did is not known.
    /// At `Write`, whether the import committed is not known (the next run
    /// settles it); at `Preview`, nothing was written by this run.
    Unknown {
        error: String,
        /// Absent in records written by earlier releases: the record's
        /// in-flight marker tells then (see [`ProjectsRecord::stop`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<ProjectsStep>,
    },
}

/// The Projects step a run stopped in with an unknown result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectsStep {
    /// The read-only preview (a Preview, or an Apply's preflight): nothing
    /// was written to Projects by this run.
    Preview,
    /// The write (an Apply's import, begun after its in-flight marker was
    /// saved): it may or may not have committed.
    Write,
}

/// Why a run's Projects step stopped it: a typed reason with fixed wording,
/// safe for the task's own log and error detail (never the recorded cause,
/// an internal error or package data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectsStop {
    /// The package or its schedule cannot be planned as it is.
    Blocked,
    /// A new project needs the operator's explicit timezone.
    NeedsTimezone,
    /// The import failed and was rolled back.
    Failed,
    /// Whether the import was saved is not known.
    NotConfirmed,
    /// The read-only preview stopped: this run wrote nothing to Projects.
    NotPreviewed,
}

impl ProjectsStop {
    /// A stable code for logs.
    pub fn code(self) -> &'static str {
        match self {
            ProjectsStop::Blocked => "blocked",
            ProjectsStop::NeedsTimezone => "needs-timezone",
            ProjectsStop::Failed => "failed",
            ProjectsStop::NotConfirmed => "not-confirmed",
            ProjectsStop::NotPreviewed => "not-previewed",
        }
    }

    /// What is known, in fixed words; the run's record has the details.
    pub fn detail(self) -> &'static str {
        match self {
            ProjectsStop::Blocked => STOP_BLOCKED,
            ProjectsStop::NeedsTimezone => STOP_NEEDS_TIMEZONE,
            ProjectsStop::Failed => STOP_FAILED,
            ProjectsStop::NotConfirmed => STOP_NOT_CONFIRMED,
            ProjectsStop::NotPreviewed => STOP_NOT_PREVIEWED,
        }
    }
}

const STOP_BLOCKED: &str =
    "Projects could not be planned from this package; see the run's Projects result";
const STOP_NEEDS_TIMEZONE: &str =
    "Projects needs a timezone chosen for the new project; preview again with one";
const STOP_FAILED: &str = "Projects import failed and was rolled back: Projects is as it was. Sections already applied stay applied";
const STOP_NOT_CONFIRMED: &str = "Projects import was not confirmed: whether it was saved is not known. Sections already applied stay applied";
const STOP_NOT_PREVIEWED: &str = "Projects could not be previewed: this run wrote nothing to Projects. Anything applied earlier stays as it was";

impl ProjectsStatus {
    /// The typed reason this status stops a run with, if it does. An
    /// unknown result without its recorded step is taken as a write (never
    /// claimed to have written nothing); [`ProjectsRecord::stop`] also reads
    /// the record's in-flight marker.
    pub fn stop(&self) -> Option<ProjectsStop> {
        match self {
            ProjectsStatus::Blocked { .. } => Some(ProjectsStop::Blocked),
            ProjectsStatus::NeedsTimezone { .. } => Some(ProjectsStop::NeedsTimezone),
            ProjectsStatus::Failed { .. } => Some(ProjectsStop::Failed),
            ProjectsStatus::Unknown {
                step: Some(ProjectsStep::Preview),
                ..
            } => Some(ProjectsStop::NotPreviewed),
            ProjectsStatus::Unknown { .. } => Some(ProjectsStop::NotConfirmed),
            _ => None,
        }
    }

    /// Settled for a run that chose to import: nothing remains to do.
    pub fn settled(&self) -> bool {
        matches!(
            self,
            ProjectsStatus::NoSchedule { .. }
                | ProjectsStatus::Unchanged { .. }
                | ProjectsStatus::Applied { .. }
        )
    }

    /// Refuses the application at Preview: the operator must act first.
    pub fn refuses(&self) -> bool {
        matches!(
            self,
            ProjectsStatus::Blocked { .. } | ProjectsStatus::NeedsTimezone { .. }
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
    /// Saved before a run's Projects write starts and cleared once its
    /// outcome is recorded: a run killed in between (before or after the
    /// Projects commit) leaves it set, so the next run settles it from the
    /// tenant's Projects instead of taking the receipt as finished or as
    /// never started.
    pub in_flight: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectsRecord {
    pub choice: ProjectsChoice,
    pub status: ProjectsStatus,
    #[serde(default)]
    pub history: ProjectsHistory,
    /// The operator's explicit timezone for a new project, as previewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// The authenticated operator (user id) the run imports as: an Apply is
    /// bound to a Preview by the same operator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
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
            timezone: None,
            operator: None,
        }
    }

    /// The request a run makes, recorded with it.
    pub fn requested(
        choice: ProjectsChoice,
        history: ProjectsHistory,
        request: &ProjectsRequest,
    ) -> Self {
        let mut record = ProjectsRecord::new(choice, history);
        if choice == ProjectsChoice::Import {
            record.timezone = request.timezone.clone();
            record.operator = request.operator.clone();
        }
        record
    }

    /// The typed reason this record's Projects step stops its run, if it
    /// does. An unknown result is "not confirmed" only when a write may have
    /// happened: its recorded step or, for a record from before the step was
    /// recorded, the in-flight marker (saved before any write begins and
    /// kept while its result is unknown). A preview that stopped with no
    /// write marker wrote nothing, whatever the run's mode.
    pub fn stop(&self) -> Option<ProjectsStop> {
        match &self.status {
            ProjectsStatus::Unknown { step: None, .. } if !self.history.in_flight => {
                Some(ProjectsStop::NotPreviewed)
            }
            status => status.stop(),
        }
    }

    /// Whether the Projects result is unknown after a write may have begun.
    pub fn write_unconfirmed(&self) -> bool {
        self.stop() == Some(ProjectsStop::NotConfirmed)
    }

    /// Whether this record's Projects write ran: committed, rolled back, or
    /// of unknown result after it began. A stopped preview is not a write.
    pub fn write_attempted(&self) -> bool {
        match self.status {
            ProjectsStatus::Applied { .. } | ProjectsStatus::Failed { .. } => true,
            _ => self.write_unconfirmed(),
        }
    }

    /// Whether a run that chose to import has nothing left to do for
    /// Projects. A run that did not choose it is never pending.
    pub fn pending(&self) -> bool {
        self.choice == ProjectsChoice::Import && !self.status.settled()
    }
}

/// What the operator asked of Projects with this run, as the server stamped
/// it: the timezone they chose in the Preview and who they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectsRequest {
    pub timezone: Option<String>,
    pub operator: Option<String>,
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
/// the verified package; the name of a new project from its configuration;
/// the timezone only from the operator's explicit Preview decision (never a
/// browser's), and only when the schedule does not name a single one.
pub fn import_input(schedule: &PackageSchedule, name: &str, timezone: Option<&str>) -> Value {
    json!({
        "source": {
            "key": schedule.external_id,
            "revision": schedule.revision,
            "sha256": schedule.manifest_sha256,
        },
        "name": name,
        "timezone": timezone,
        "schedule": schedule.schedule,
        "elections": schedule.elections,
    })
}

const NO_EVENT: &str = "The package carries no election event, so it has no schedule to plan";
const NOTHING_TO_CLEAR: &str = "The package's task list is empty and there are no earlier package tasks in Projects to remove; nothing is turned on and no project is created";

/// Classifies what a delivery offers Projects in a Settings application.
/// `carries_event` is whether the delivery has an applicable election event
/// (its schedule lives there); `timezone` is the operator's explicit choice,
/// if any. The workbook task list is read only from a verified package's
/// signed members.
pub fn availability(
    verified: Option<&VerifiedPackage>,
    carries_event: bool,
    timezone: Option<&str>,
) -> Availability {
    settings_availability(verified, carries_event, timezone).0
}

/// [`availability`] with where a new project's zone comes from. Preview and
/// Apply both call this with the same verified package and the same
/// recorded choice, so they plan the same input.
pub fn settings_availability(
    verified: Option<&VerifiedPackage>,
    carries_event: bool,
    timezone: Option<&str>,
) -> (Availability, TimezoneSource) {
    let Some(verified) = verified else {
        let availability = if carries_event {
            Availability::Invalid(
                "Projects are imported only from a signed configuration package, whose revision and digest the plan is bound to. Apply a signed package, or clear Import Projects".into(),
            )
        } else {
            Availability::Absent(NO_EVENT.into())
        };
        return (availability, TimezoneSource::Schedule);
    };
    classify_plan_with(
        plan_from_verified(verified, carries_event),
        &project_name(verified),
        timezone,
        TimezonePolicy::SettingsSignedPackage,
    )
}

/// Classifies a verified package's schedule alone (no task list), as read
/// from its event, as the manual import does.
pub fn classify(
    schedule: Result<PackageSchedule, PackageScheduleError>,
    name: &str,
    timezone: Option<&str>,
) -> Availability {
    classify_with(schedule, name, timezone, TimezonePolicy::OperatorDecides).0
}

/// [`classify`] under `policy`, with where a new project's zone comes from.
pub fn classify_with(
    schedule: Result<PackageSchedule, PackageScheduleError>,
    name: &str,
    timezone: Option<&str>,
    policy: TimezonePolicy,
) -> (Availability, TimezoneSource) {
    classify_plan_with(
        schedule.map(|schedule| PackagePlan {
            external_id: schedule.external_id.clone(),
            revision: schedule.revision,
            manifest_sha256: schedule.manifest_sha256.clone(),
            primary_timezone: schedule.primary_timezone.clone(),
            schedule: ScheduleMember::Carried(schedule),
            tasks: None,
        }),
        name,
        timezone,
        policy,
    )
}

/// Classifies a verified package's plan. The schedule keeps its own
/// semantics: a malformed one cannot be planned; one with no scheduled-events
/// member (an older signed package) or no scheduled event instructs nothing,
/// so an automatic import leaves the tasks earlier schedules planned as they
/// are (even for a newer signed revision that is empty). The standalone dialog
/// reconciles a newer empty schedule explicitly only for schedule-only packages.
///
/// The workbook task list is independent: absent, it instructs nothing; a
/// malformed one cannot be planned; present (even empty) it is forwarded,
/// so an extras-only package (a task list and no scheduled event) still
/// plans. Whether an empty list may write anything is decided against the
/// tenant's Projects in `preview_in`: it never turns Projects on or creates
/// a blank project.
///
/// This is the manual (Harvest) import's classification: a new project's
/// zone is never defaulted here (see [`TimezonePolicy::OperatorDecides`]).
pub fn classify_plan(
    plan: Result<PackagePlan, PackageScheduleError>,
    name: &str,
    timezone: Option<&str>,
) -> Availability {
    classify_plan_with(plan, name, timezone, TimezonePolicy::OperatorDecides).0
}

/// [`classify_plan`] under `policy`, with where a new project's zone comes
/// from (an existing project keeps its own whatever this says).
pub fn classify_plan_with(
    plan: Result<PackagePlan, PackageScheduleError>,
    name: &str,
    timezone: Option<&str>,
    policy: TimezonePolicy,
) -> (Availability, TimezoneSource) {
    let unplanned = |availability: Availability| (availability, TimezoneSource::Schedule);
    let predates = |message: &str| {
        format!(
            "{message}: this signed package predates schedules, so there is nothing to plan; no project is created and an existing plan is left as it is"
        )
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(PackageScheduleError::Absent(message)) => {
            return unplanned(Availability::Absent(predates(&message)))
        }
        Err(PackageScheduleError::Refused(message)) => {
            return unplanned(Availability::Invalid(message))
        }
        Err(PackageScheduleError::Unavailable(error)) => {
            return unplanned(Availability::Invalid(format!("{error:#}")))
        }
    };
    // The signed event's primary zone, whenever the event is carried (even
    // without a scheduled-events member).
    let primary = plan
        .primary_timezone
        .clone()
        .or_else(|| match &plan.schedule {
            ScheduleMember::Carried(schedule) => schedule.primary_timezone.clone(),
            _ => None,
        });
    // Whether the schedule instructs anything, the zone it names, how many
    // distinct zones its rows name, and why not if it instructs nothing.
    let (schedule_plans, named, zones_named, absence) = match &plan.schedule {
        ScheduleMember::NoEvent => (false, None, 0, NO_EVENT.to_owned()),
        ScheduleMember::Absent(message) => (false, None, 0, predates(message)),
        ScheduleMember::Carried(schedule) => {
            let elections: HashMap<String, String> = schedule
                .elections
                .iter()
                .map(|(id, name)| (id.clone(), name.clone()))
                .collect();
            match sequent_plugin_projects::schedule::map(&schedule.schedule, &elections) {
                Err(error) => return unplanned(Availability::Invalid(error.to_string())),
                Ok(mapping) => (
                    !(mapping.tasks.is_empty() && mapping.errors.is_empty()),
                    mapping.timezone,
                    mapping.zones_named,
                    "The package's schedule has no scheduled events to plan; no project is created and an existing plan is left as it is".to_owned(),
                ),
            }
        }
    };
    if !schedule_plans && plan.tasks.is_none() {
        return unplanned(Availability::Absent(absence));
    }
    // A verified schedule that names one zone decides it; an operator's
    // different choice would move its dates, so it is refused rather than
    // silently preferred or ignored. An existing project keeps its own zone
    // whatever is sent (the plugin ignores this then). Signed instants are
    // never reinterpreted: the zone only labels a new project.
    if let (Some(named), true) = (named.as_deref(), schedule_plans) {
        return match timezone {
            Some(chosen) if chosen != named => unplanned(Availability::Invalid(format!(
                "The signed schedule names the timezone {named}; clear the chosen timezone {chosen}"
            ))),
            _ => (
                Availability::Ready(plan_input(&plan, schedule_plans, name, None)),
                TimezoneSource::Schedule,
            ),
        };
    }
    let decided = match policy {
        TimezonePolicy::OperatorDecides => operator_decides(timezone, primary.as_deref()),
        TimezonePolicy::SettingsSignedPackage => {
            // Only scheduled rows that plan count: an empty schedule names
            // nothing for this import.
            let rows_name_zones = schedule_plans && zones_named > 0;
            signed_package_zone(timezone, primary.as_deref(), rows_name_zones)
        }
    };
    match decided {
        Ok((zone, source)) => (
            Availability::Ready(plan_input(&plan, schedule_plans, name, zone)),
            source,
        ),
        Err(problem) => unplanned(Availability::Invalid(problem)),
    }
}

/// The manual import: the operator's explicit choice, else the signed
/// event's primary zone; with neither nothing is guessed and the plugin
/// asks for one.
fn operator_decides<'a>(
    chosen: Option<&'a str>,
    primary: Option<&'a str>,
) -> Result<(Option<&'a str>, TimezoneSource), String> {
    Ok(match (chosen, primary) {
        (Some(chosen), _) => (Some(chosen), TimezoneSource::Operator),
        (None, Some(primary)) => (Some(primary), TimezoneSource::SignedEventPrimary),
        (None, None) => (None, TimezoneSource::Schedule),
    })
}

/// A Settings application of a signed package, where the schedule names no
/// single zone for this import:
/// - a valid signed primary zone binds; a different choice is refused;
/// - an invalid signed primary is never replaced by a default: only an
///   explicit choice corrects it, else the plugin refuses it by name;
/// - rows that name zones without agreeing are a conflict, not an absence:
///   the operator's explicit choice, else the plugin asks for one;
/// - with no signed zone at all, the explicit choice, else
///   [`SETTINGS_DEFAULT_TIMEZONE`].
fn signed_package_zone<'a>(
    chosen: Option<&'a str>,
    primary: Option<&'a str>,
    rows_name_zones: bool,
) -> Result<(Option<&'a str>, TimezoneSource), String> {
    let valid = |zone: &str| crate::services::time_zones::parse_zone(zone).is_ok();
    match (primary, chosen) {
        (Some(primary), Some(chosen)) if valid(primary) && chosen != primary => Err(format!(
            "The signed election event's primary timezone is {primary}; clear the chosen timezone {chosen}"
        )),
        (Some(primary), _) if valid(primary) => {
            Ok((Some(primary), TimezoneSource::SignedEventPrimary))
        }
        (_, Some(chosen)) => Ok((Some(chosen), TimezoneSource::Operator)),
        (Some(invalid), None) => Ok((Some(invalid), TimezoneSource::SignedEventPrimary)),
        (None, None) if rows_name_zones => Ok((None, TimezoneSource::Schedule)),
        (None, None) => Ok((
            Some(SETTINGS_DEFAULT_TIMEZONE),
            TimezoneSource::SettingsDefault,
        )),
    }
}

/// Whether an import only clears: no schedule instruction and an explicit
/// empty task list. Such an import may delete the package tasks an earlier
/// import created in an existing project with Projects on, and nothing else.
pub fn clears_only(input: &Value) -> bool {
    input.get("schedule").is_none()
        && input
            .get("tasks")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
}

/// The tenant's Projects lifecycle row as it is now, without a lock (a
/// Preview). A tenant that never had it is disabled at version 0.
pub async fn plugin_snapshot(tx: &Transaction<'_>, tenant: uuid::Uuid) -> Result<PluginSnapshot> {
    let row = tx
        .query_opt(
            "SELECT state, version FROM sequent_backend.plugin_tenant \
             WHERE tenant_id=$1 AND plugin_id=$2",
            &[&tenant, &PROJECTS.id],
        )
        .await?;
    Ok(snapshot_of(row))
}

/// Locks the tenant's Projects lifecycle for the rest of `tx` and returns it
/// as locked. `SELECT ... FOR UPDATE` alone locks nothing while the row does
/// not exist, so a tenant that never had it gets the same never-used row
/// (disabled, version 0) that the host's `set_state` and
/// `enable_for_host_operation` insert first: both then wait on this row (its
/// key) until `tx` ends, and an explicit enable or disable can never commit
/// between this check and the import. The inserted row reads exactly as an
/// absent one, and goes with `tx` unless the import commits.
pub async fn lock_plugin(tx: &Transaction<'_>, identity: &Identity) -> Result<PluginSnapshot> {
    tx.execute(
        "INSERT INTO sequent_backend.plugin_tenant \
         (tenant_id, plugin_id, data_version, updated_by) \
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        &[
            &identity.tenant_id,
            &PROJECTS.id,
            &PROJECTS.data_version,
            &identity.user_id,
        ],
    )
    .await?;
    let row = tx
        .query_opt(
            "SELECT state, version FROM sequent_backend.plugin_tenant \
             WHERE tenant_id=$1 AND plugin_id=$2 FOR UPDATE",
            &[&identity.tenant_id, &PROJECTS.id],
        )
        .await?;
    Ok(snapshot_of(row))
}

fn snapshot_of(row: Option<tokio_postgres::Row>) -> PluginSnapshot {
    match row {
        None => PluginSnapshot {
            enabled: false,
            version: 0,
        },
        Some(row) => PluginSnapshot {
            enabled: row.get::<_, String>(0) == "enabled",
            version: row.get(1),
        },
    }
}

/// Whether an Apply may go on with the plugin as it is now, given what its
/// confirmed Preview saw: any lifecycle change since (an explicit disable,
/// an enable, a reset) needs a new Preview, so a later explicit disable is
/// never overridden.
pub fn plugin_drift(confirmed: PluginSnapshot, now: PluginSnapshot) -> Option<String> {
    (confirmed != now).then(|| {
        "Projects was turned on or off for this tenant since your Preview. Preview the package again before applying".to_string()
    })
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

/// Why a new project's timezone must be chosen, whatever the cause (the
/// signed zones conflict, only some scheduled events name one, or none is
/// named): the same decision for the operator, never a claimed absence.
pub const NO_CONSISTENT_TIMEZONE: &str = "One consistent, valid timezone for the new project could not be determined from the signed schedule and the signed election event. Choose one and preview again";

/// The status of a plugin preview that cannot be imported as it is: a new
/// project without a settled zone needs the operator's explicit timezone
/// (nothing is guessed); anything else is blocked.
fn unplannable(
    project_exists: bool,
    timezone_settled: bool,
    problems: Vec<PluginRowError>,
    unknown_zone: Option<String>,
) -> ProjectsStatus {
    let needs_timezone = !project_exists && !timezone_settled;
    let errors = problems
        .into_iter()
        .map(|problem| {
            if problem.line > 0 {
                format!("line {}: {}", problem.line, problem.message)
            } else {
                problem.message
            }
        })
        .collect::<Vec<_>>();
    let mut errors = if errors.is_empty() {
        vec!["The schedule can't be imported into Projects".into()]
    } else {
        errors
    };
    // Only a new project takes the zone: name the one that was refused.
    if let (false, Some(problem)) = (project_exists, unknown_zone) {
        errors.insert(0, problem);
    }
    if needs_timezone {
        errors.push(NO_CONSISTENT_TIMEZONE.into());
        ProjectsStatus::NeedsTimezone { errors }
    } else {
        ProjectsStatus::Blocked { errors }
    }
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
    let clear_only = clears_only(&input);
    let unknown_zone = unknown_zone_problem(&input);
    // Read before this transaction (rolled back for a Preview) turns it on.
    let snapshot = plugin_snapshot(tx, identity.tenant_id).await?;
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
    // An explicit empty task list with no schedule instruction is a newer
    // signed instruction to remove the package tasks an earlier import
    // created, and nothing more: it never turns Projects on, never creates a
    // blank project, and with nothing to remove it writes nothing.
    if clear_only && !identical {
        let removes = preview
            .counts
            .get("delete")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if !preview.project_exists || !snapshot.enabled || removes == 0 {
            return Ok((
                ProjectsStatus::NoSchedule {
                    reason: NOTHING_TO_CLEAR.into(),
                },
                enabled_now,
            ));
        }
    }
    if !preview.valid && !identical {
        let status = unplannable(
            preview.project_exists,
            preview.timezone.is_some(),
            preview.errors,
            unknown_zone,
        );
        return Ok((status, enabled_now));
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
                plugin_version: snapshot.version,
                identical,
                timezone_source: None,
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
    confirmed: &ConfirmedProjects,
) -> Result<ProjectsStatus> {
    // Lock the lifecycle row or its absence before checking the confirmed plan.
    let now = lock_plugin(tx, identity).await?;
    let seen = match confirmed {
        ConfirmedProjects::Planned(seen) => *seen,
        // Preview found nothing to clear: keep this a zero-write operation.
        ConfirmedProjects::NoSchedule if clears_only(&input) => {
            return Ok(ProjectsStatus::NoSchedule {
                reason: NOTHING_TO_CLEAR.into(),
            });
        }
        // The Preview said there was nothing to plan; the package has a plan
        // now only if something changed since, so preview again.
        ConfirmedProjects::NoSchedule => return Ok(blocked(
            "Your Preview found no schedule to import. Preview the package again before applying",
        )),
    };
    let (status, enabled_now) = preview_in(tx, registry, identity, input.clone()).await?;
    let preview = match status {
        ProjectsStatus::Previewed { preview } => preview,
        other => return Ok(other),
    };
    // Exactly this package is planned already: nothing is written and the
    // caller rolls back, so the plugin stays in whatever state the tenant
    // chose (a run stopped after its own commit finds its import here, with
    // the plugin state that commit left).
    if preview.identical {
        return Ok(ProjectsStatus::Unchanged { preview });
    }
    // Anything else writes: only under the exact lifecycle the Preview saw,
    // so a later explicit disable (or enable) is never overridden.
    if let Some(drift) = plugin_drift(seen, now) {
        return Ok(blocked(drift));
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
            reconciled: false,
        },
    })
}

#[cfg(test)]
#[path = "configuration_package_projects_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/support/configuration_package_projects_tasks_tests.rs"]
mod tasks_tests;
