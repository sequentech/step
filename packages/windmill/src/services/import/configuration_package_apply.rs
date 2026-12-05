// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Applying a whole delivery: tenant settings, roles, administrators,
//! trustees and the election event, in that order.
//!
//! Every section is previewed against the target first, and only what the
//! preview says is missing is applied. After applying, the section is
//! previewed again and must have converged; that second preview, not the
//! absence of an error, is what records it as applied. Progress is saved
//! before and after each submission, so a run interrupted mid-section is
//! resumed by previewing again: a section whose effect already reached the
//! target is recorded as applied without being submitted twice, and one the
//! target cannot be asked about stops the run as unknown rather than being
//! retried blindly.
//!
//! The members each section reads, and which members nothing applies, come
//! from `sequent_core`'s shared [`package_contract`], the same table the
//! wizard's review shows.

use super::configuration_package_projects::{
    ProjectsChoice, ProjectsRecord, ProjectsRequest, ProjectsStatus,
};
pub use super::configuration_package_selection::Selection;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sequent_core::election_config::archive::{Artifact, ADMIN_PORTAL_MEMBER, IMPORTABLE_MEMBER};
use sequent_core::election_config::manifest::{file_entries, read_zip, FileEntry};
use sequent_core::election_config::package_contract::{
    coverage, nested_disposition, Coverage, Disposition, Requirements, Section, SectionState,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const APPLICATION_FORMAT: &str = "sequent.package-application/1";

/// Preview only, or preview and apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApplyMode {
    Preview,
    Apply,
}

/// What a delivery holds for each section, read once.
#[derive(Debug, Clone)]
pub struct PackagePlan {
    pub package_sha256: String,
    pub requirements: Requirements,
    pub coverage: Coverage,
    pub payloads: BTreeMap<Section, Vec<Artifact>>,
}

/// Read a delivery (the outer zip; a signed package's verified members are
/// passed the same way) into the files each section applies.
pub fn plan_package(bytes: &[u8], requirements: &Requirements) -> Result<PackagePlan> {
    let members = read_zip(bytes, "package").map_err(|p| anyhow!("{p}"))?;
    plan_members(&members, sha256_hex(bytes), requirements)
}

pub fn plan_members(
    members: &[Artifact],
    package_sha256: String,
    requirements: &Requirements,
) -> Result<PackagePlan> {
    let entries = file_entries(members).map_err(|p| anyhow!("{p}"))?;
    refuse_unproved_demo_credentials(&entries)?;
    let mut requirements = requirements.clone();
    requirements.sections.sort_unstable();
    requirements.sections.dedup();
    let coverage = coverage(&entries, &requirements);
    let mut payloads: BTreeMap<Section, Vec<Artifact>> = BTreeMap::new();
    let present = |section: Section| {
        matches!(
            coverage.sections.get(&section),
            Some(SectionState::Present { .. })
        )
    };
    for member in members {
        if member.name == IMPORTABLE_MEMBER && present(Section::ElectionEvent) {
            // The event importer takes its zip whole. A zip without its event
            // document is not an event and is never submitted.
            payloads
                .entry(Section::ElectionEvent)
                .or_default()
                .push(member.clone());
        } else if member.name == ADMIN_PORTAL_MEMBER {
            let inner = read_zip(&member.bytes, ADMIN_PORTAL_MEMBER).map_err(|p| anyhow!("{p}"))?;
            for file in inner {
                if let Disposition::Applied(section) =
                    nested_disposition(ADMIN_PORTAL_MEMBER, &file.name)
                {
                    payloads.entry(section).or_default().push(file);
                }
            }
        }
    }
    // Each section is applied from exactly one file; two is a package defect,
    // refused before anything is asked of the target.
    for (section, files) in &payloads {
        if files.len() != 1 {
            return Err(anyhow!(
                "the package carries {} files for the {section:?} section; exactly one is applied",
                files.len()
            ));
        }
    }
    Ok(PackagePlan {
        package_sha256,
        requirements,
        coverage,
        payloads,
    })
}

/// Keep only the sections the operator chose to import. The coverage still
/// says what the package carries (and what is missing), so a skipped section
/// is reported as skipped rather than absent; no file is rewritten, so the
/// signed bytes stay exactly what was verified. `None` (an older client)
/// imports everything the package carries.
pub fn select(mut plan: PackagePlan, selection: Option<&Selection>) -> PackagePlan {
    if let Some(selection) = selection {
        plan.payloads
            .retain(|section, _| selection.includes(*section));
    }
    plan
}

/// Whether the operator chose not to import a section the package carries.
fn intentionally_skipped(
    plan: &PackagePlan,
    selection: Option<&Selection>,
    section: Section,
) -> bool {
    selection.is_some_and(|selection| !selection.includes(section))
        && matches!(
            plan.coverage.sections.get(&section),
            Some(SectionState::Present { .. })
        )
}

// Skipping Trustees never imports, registers or replaces a trustee or its
// keys: the deselected member leaves the plan in `select`, before any name is
// derived from it. A selected administrator roster's trustee links are not
// refused here wholesale; the target checks each against the tenant's live
// registered trustees (`admin_trustee_authority`, `admin_detail_problems`),
// with the same scoped-permission and immutable-link checks as without a
// selection.

/// The verified receiver removes the one canonical verifier document before
/// planning. Elsewhere, do not silently ignore a verifier document or allow
/// its relocation into an ordinary nested settings/reports member.
fn refuse_unproved_demo_credentials(entries: &[FileEntry]) -> Result<()> {
    if entries.iter().any(|entry| {
        entry
            .path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("demo_login_verifiers.json"))
            || refuse_unproved_demo_credentials(&entry.members).is_err()
    }) {
        return Err(anyhow!(
            "demo login verifiers require a receiver-authorized signed configuration intake"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod demo_credential_intake_tests {
    use super::*;

    fn entry(path: &str, members: Vec<FileEntry>) -> FileEntry {
        FileEntry {
            path: path.to_owned(),
            size: 0,
            sha256: String::new(),
            members,
        }
    }

    #[test]
    fn generic_planner_refuses_even_a_root_member_with_a_plausible_digest() {
        let error = plan_members(
            &[Artifact {
                name: "demo_login_verifiers.json".into(),
                bytes: b"not-secret-test-only".to_vec(),
            }],
            "0".repeat(64),
            &Requirements::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("receiver-authorized signed"));
        assert!(!error.to_string().contains("not-secret-test-only"));
    }

    #[test]
    fn generic_planner_rejects_relocated_members_and_accepts_unrelated_files() {
        assert!(refuse_unproved_demo_credentials(&[entry("normal.json", vec![])]).is_ok());
        assert!(refuse_unproved_demo_credentials(&[entry(
            "settings.zip",
            vec![entry("extra/Demo_Login_Verifiers.json", vec![])],
        )])
        .is_err());
    }
}

/// Pre-portability receipts do not have a key for the new optional section.
pub(crate) fn same_coverage(previous: &Coverage, current: &Coverage) -> bool {
    fn normalize(coverage: &Coverage) -> Coverage {
        let mut normalized = coverage.clone();
        if normalized.sections.get(&Section::MessagingAccounts) == Some(&SectionState::NotIncluded)
        {
            normalized.sections.remove(&Section::MessagingAccounts);
        }
        normalized
    }
    normalize(previous) == normalize(current)
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// What the target says about one section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionPreview {
    /// Whether anything remains to be applied.
    pub needs_apply: bool,
    /// The planned changes, for the operator: created, updated, unchanged.
    pub changes: Value,
    /// Reasons the section cannot be applied as it stands (an unknown role,
    /// a trustee whose registered keys differ). Any blocker stops the run.
    pub blockers: Vec<String>,
}

/// The outcome of submitting one section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionSubmission {
    /// The task row that records the section's own import, when it has one.
    pub task_id: Option<String>,
    pub detail: Value,
}

/// What became of a submission an earlier run began, as its task row says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskState {
    /// Still running: it may yet change the target.
    Running,
    Succeeded,
    /// Ended without succeeding.
    Failed,
    /// Still open, but the run that held it stopped: it cannot continue.
    /// Whether its effect landed is for the next preview to say.
    Interrupted,
}

/// The platform side: previewing and applying each section through the
/// existing importers and with the requesting administrator's permissions.
#[async_trait]
pub trait PackageTarget: Send + Sync {
    fn managed_roster_binding(&self) -> Option<&crate::services::managed_webauthn_roster::Binding> {
        None
    }

    fn managed_preview_operator_binding(&self) -> Option<&str> {
        None
    }

    /// Receiver-derived digest of the exact account mapping and current registry state.
    fn messaging_plan_sha256(&self) -> Option<String> {
        None
    }

    async fn preview(&self, section: Section, files: &[Artifact]) -> Result<SectionPreview>;
    /// Record a submission before it starts (its task row), so an
    /// interruption leaves its identity behind. `None` for a section whose
    /// submission is one transaction with nothing to wait for.
    async fn begin(&self, section: Section) -> Result<Option<String>>;
    async fn apply(
        &self,
        section: Section,
        files: &[Artifact],
        task_id: Option<&str>,
    ) -> Result<SectionSubmission>;
    /// The state of a submission an earlier run began.
    async fn submission_state(&self, task_id: &str) -> Result<TaskState>;
    /// Hold back the tenant's standalone package imports until the returned
    /// value is dropped, so none commits between a section's re-preview (its
    /// freshness check) and its application.
    async fn hold_imports(&self) -> Result<Box<dyn std::any::Any + Send>> {
        Ok(Box::new(()))
    }
    /// Close a submission's task row once the section is decided, if its
    /// import left it open.
    async fn settle(&self, _task_id: &str, _succeeded: bool) -> Result<()> {
        Ok(())
    }
    /// Whether the operator chose to import the package's schedule into
    /// Projects. Not a section requirement: see
    /// [`super::configuration_package_projects`].
    fn projects_choice(&self) -> ProjectsChoice {
        ProjectsChoice::Skip
    }
    /// The operator's Projects request as the server stamped it (timezone
    /// decision and operator), recorded with the run so an Apply can be
    /// bound to the Preview that showed it.
    fn projects_request(&self) -> ProjectsRequest {
        ProjectsRequest::default()
    }
    /// The sections the operator chose to import, when they chose; `None`
    /// imports every section the package carries.
    fn selection(&self) -> Option<&Selection> {
        None
    }
    /// What importing Projects would do; changes nothing. `carries_event`
    /// is whether the delivery has an applicable election event.
    async fn preview_projects(&self, _carries_event: bool) -> Result<ProjectsStatus> {
        Ok(ProjectsStatus::NotSelected)
    }
    /// Turns Projects on and imports the plan in one transaction, or does
    /// nothing. An `Err` is a step whose effect is not known.
    async fn apply_projects(&self, _carries_event: bool) -> Result<ProjectsStatus> {
        Ok(ProjectsStatus::NotSelected)
    }
}

/// Where progress is saved: the task row of the application.
#[async_trait]
pub trait ProgressStore: Send + Sync {
    async fn save(&self, record: &ApplicationRecord) -> Result<()>;
    /// Optional UI guidance attached only to the rejected Preview, never to
    /// an application receipt. It grants no right to make a fresh request.
    async fn remember_retry_requirements(
        &self,
        _digest: &str,
        _requirements: &Requirements,
    ) -> Result<()> {
        Ok(())
    }
    /// Confirm the run still holds its claim. Asked before every step that
    /// submits or decides a submission, so a run that lost it stops.
    async fn hold(&self) -> Result<()> {
        Ok(())
    }
}

/// Where one section stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "state")]
pub enum SectionStatus {
    /// Not previewed yet.
    Pending,
    /// The package does not carry it and the profile does not require it.
    NotIncluded,
    /// The package carries it and the operator chose not to import it:
    /// nothing was previewed against or changed on the target.
    Skipped,
    /// Required and absent from the package.
    Missing,
    /// Previewed and, if the run stopped earlier, never started.
    Previewed { preview: SectionPreview },
    /// The preview found something that prevents applying it.
    Blocked { preview: SectionPreview },
    /// The target already matches; nothing was submitted.
    Unchanged { preview: SectionPreview },
    /// Begun and not yet confirmed. Saved before the submission starts, with
    /// its task, so an interrupted run finds it.
    Submitting { task_id: Option<String> },
    /// The target matches the package after a submission. `reconciled` when
    /// that was confirmed from the target rather than by the submission's own
    /// reply (a later run, or a reply that was lost).
    Applied {
        submission: Option<SectionSubmission>,
        reconciled: bool,
    },
    Failed {
        error: String,
        task_id: Option<String>,
    },
    /// The target, or an earlier submission, could not be settled. Nothing
    /// further is submitted for it until a later run settles it.
    Unknown {
        error: String,
        task_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionRecord {
    pub section: Section,
    pub members: Vec<String>,
    /// This run's view of the section.
    pub status: SectionStatus,
    /// What every run so far has done to it.
    #[serde(default)]
    pub history: SectionHistory,
}

/// What every run of the package on the tenant has done to a section. Each
/// record starts from the previous one's, so a preview, refusal or error in
/// between never hides a submission or an applied section.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SectionHistory {
    /// Every submission begun, oldest first.
    pub submissions: Vec<SectionSubmission>,
    /// The last submission's task while it is not settled.
    pub in_flight: Option<String>,
    /// Whether a run confirmed the target matching after a submission.
    pub applied: bool,
}

/// The saved state of one application of one package to one tenant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationRecord {
    pub format: String,
    pub tenant_id: String,
    pub package_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_roster_binding: Option<crate::services::managed_webauthn_roster::Binding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_preview_operator_binding: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_requirements: Option<Requirements>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messaging_plan_sha256: Option<String>,
    /// The sections the operator chose to import. Absent for a client that
    /// did not choose (it imports everything carried) and in older records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selection>,
    pub mode: ApplyMode,
    pub coverage: Coverage,
    pub sections: Vec<SectionRecord>,
    pub outcome: Outcome,
    /// The operator's Projects choice and what became of it. Absent in
    /// records written before Projects could be imported with a package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<ProjectsRecord>,
    /// The application whose applied sections this run took as they were,
    /// importing only Projects (see [`run_projects_only`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<String>,
}

/// How the run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Running,
    /// Preview finished; nothing was changed.
    Previewed,
    /// Every included section matches the package.
    Applied,
    /// A required section is missing or a preview found a blocker before
    /// this run submitted anything. Sections' history shows what earlier runs
    /// of the package applied.
    Refused,
    /// The run stopped at a section after earlier sections may have been
    /// applied; each section's status says which were.
    Failed,
    /// A section, or an earlier submission of it, could not be settled;
    /// later sections were not started.
    Unknown,
}

impl ApplicationRecord {
    fn status(&self, section: Section) -> Option<&SectionStatus> {
        self.sections
            .iter()
            .find(|r| r.section == section)
            .map(|r| &r.status)
    }

    fn set(&mut self, section: Section, status: SectionStatus) {
        if let Some(record) = self.sections.iter_mut().find(|r| r.section == section) {
            record.status = status;
        }
    }

    fn history(&mut self, section: Section) -> &mut SectionHistory {
        &mut self
            .sections
            .iter_mut()
            .find(|r| r.section == section)
            .expect("every section has a record")
            .history
    }

    fn history_of(&self, section: Section) -> SectionHistory {
        self.sections
            .iter()
            .find(|r| r.section == section)
            .map(|r| r.history.clone())
            .unwrap_or_default()
    }

    /// Every section of an Apply run converged (applied, unchanged or not
    /// included) with nothing in flight.
    pub fn sections_converged(&self) -> bool {
        self.mode == ApplyMode::Apply
            && self.sections.iter().all(|section| {
                section.history.in_flight.is_none()
                    && matches!(
                        section.status,
                        SectionStatus::Applied { .. }
                            | SectionStatus::Unchanged { .. }
                            | SectionStatus::NotIncluded
                            | SectionStatus::Skipped
                    )
            })
    }

    /// Whether this run (not an earlier one whose history it carries)
    /// submitted, settled or began nothing: every section stopped at or
    /// before its preview and no Projects write began. A refused, previewed
    /// or pending attempt; never proof of anything about the tenant, and
    /// never a reason to doubt an earlier receipt.
    pub fn submitted_nothing(&self) -> bool {
        self.sections.iter().all(|section| {
            matches!(
                section.status,
                SectionStatus::Pending
                    | SectionStatus::NotIncluded
                    | SectionStatus::Skipped
                    | SectionStatus::Missing
                    | SectionStatus::Previewed { .. }
                    | SectionStatus::Blocked { .. }
                    | SectionStatus::Unchanged { .. }
                    | SectionStatus::Unknown { task_id: None, .. }
            )
        }) && !(self.mode == ApplyMode::Apply
            && self.projects.as_ref().is_some_and(|projects| {
                matches!(
                    projects.status,
                    ProjectsStatus::Applied { .. }
                        | ProjectsStatus::Failed { .. }
                        | ProjectsStatus::Unknown { .. }
                ) || (self.outcome == Outcome::Running && projects.history.in_flight)
            }))
    }

    /// Whether the run chose Projects and left them unsettled.
    pub fn projects_pending(&self) -> bool {
        self.projects.as_ref().is_some_and(ProjectsRecord::pending)
    }

    /// An Apply whose every section converged and that stopped only at its
    /// Projects step: what [`run_projects_only`] resumes.
    pub fn stopped_at_projects(&self) -> bool {
        self.sections_converged()
            && self.projects_pending()
            && matches!(
                self.outcome,
                Outcome::Failed | Outcome::Unknown | Outcome::Refused
            )
    }

    /// Whether this record's Projects step is known to be incomplete: chosen
    /// and unsettled, or a write begun and never settled. Never reported as
    /// a successful receipt, whatever a later run chooses.
    pub fn projects_incomplete(&self) -> bool {
        self.projects.as_ref().is_some_and(|projects| {
            projects.history.in_flight
                || (projects.choice == ProjectsChoice::Import && !projects.status.settled())
        })
    }

    /// Whether this record settled Projects for a run choosing `choice`: a
    /// run that does not choose them asks nothing of it.
    pub fn projects_settled_for(&self, choice: ProjectsChoice) -> bool {
        match choice {
            ProjectsChoice::Skip => true,
            ProjectsChoice::Import => self.projects.as_ref().is_some_and(|projects| {
                projects.choice == ProjectsChoice::Import && projects.status.settled()
            }),
        }
    }

    fn projects_history(&self) -> super::configuration_package_projects::ProjectsHistory {
        self.projects
            .as_ref()
            .map(|projects| projects.history.clone())
            .unwrap_or_default()
    }
}

/// Previews Projects into `record` (preview phase). Returns whether the
/// preview refuses the application, or `None` when its state is unknown.
async fn preview_projects_into(
    record: &mut ApplicationRecord,
    plan: &PackagePlan,
    target: &dyn PackageTarget,
) -> Option<bool> {
    let Some(projects) = record.projects.as_mut() else {
        return Some(false);
    };
    if projects.choice != ProjectsChoice::Import {
        projects.status = ProjectsStatus::NotSelected;
        return Some(false);
    }
    let carries_event = plan.payloads.contains_key(&Section::ElectionEvent);
    match target.preview_projects(carries_event).await {
        Ok(status) => {
            let refuses = status.refuses();
            projects.status = status;
            Some(refuses)
        }
        Err(error) => {
            tracing::error!("Projects preview stopped: {error:#}");
            projects.status = ProjectsStatus::Unknown {
                error: PROJECTS_PREVIEW_UNKNOWN.into(),
            };
            None
        }
    }
}

/// What the record says when the Projects step stops on an internal error:
/// which step, what is known, and what to do. The cause is logged instead.
const PROJECTS_APPLY_UNKNOWN: &str = "The Projects import stopped on an internal error, so whether it was saved is not known. The sections applied before it stay applied, as their states say. Preview and apply the same package again with Import Projects selected: only Projects runs again, and it finds out what was saved";
const PROJECTS_PREVIEW_UNKNOWN: &str = "Projects could not be previewed because of an internal error; nothing was changed. Preview the package again, or clear Import Projects to continue without it";

/// Runs the Projects step of an Apply whose sections converged, records it,
/// and returns the outcome it stops the run with, if any.
async fn apply_projects_into(
    record: &mut ApplicationRecord,
    plan: &PackagePlan,
    target: &dyn PackageTarget,
    store: &dyn ProgressStore,
    changed: bool,
) -> Result<Option<Outcome>> {
    if !record
        .projects
        .as_ref()
        .is_some_and(|projects| projects.choice == ProjectsChoice::Import)
    {
        return Ok(None);
    }
    store.hold().await?;
    // A write an earlier run began and never settled (it was killed before
    // or after its Projects commit). This run's write settles it: a project
    // already planning exactly this package is reported as it is, unchanged
    // and already present. It is not claimed as this application's import:
    // the marker says only that a write began, and a standalone schedule
    // import of the same package may have committed in between, so who
    // wrote it is not known. Nothing is written or cleaned up twice.
    let resumed_in_flight = record
        .projects
        .as_ref()
        .is_some_and(|projects| projects.history.in_flight);
    // The phase marker, persisted before anything is written.
    record
        .projects
        .as_mut()
        .expect("checked above")
        .history
        .in_flight = true;
    store.save(record).await?;
    store.hold().await?;
    let carries_event = plan.payloads.contains_key(&Section::ElectionEvent);
    let status = match target.apply_projects(carries_event).await {
        Ok(status) => status,
        Err(error) => {
            // The cause may name internals: logged, never recorded.
            tracing::error!("Projects import stopped: {error:#}");
            ProjectsStatus::Unknown {
                error: PROJECTS_APPLY_UNKNOWN.into(),
            }
        }
    };
    let stop_with = match &status {
        status if status.settled() => None,
        ProjectsStatus::Unknown { .. } => Some(Outcome::Unknown),
        status if status.refuses() => Some(failed_or_refused(changed)),
        _ => Some(Outcome::Failed),
    };
    let projects = record.projects.as_mut().expect("checked above");
    match &status {
        ProjectsStatus::Applied { result } => {
            projects.history.applied = true;
            projects.history.project_id = Some(result.project_id.clone());
        }
        ProjectsStatus::Unchanged { preview } => {
            projects.history.project_id = Some(preview.project_id.clone());
        }
        _ => {}
    }
    // Settled, or this run's own write definitely did not happen (rolled
    // back or refused before it): the marker is cleared. Unknown keeps it,
    // and so does a refusal while an earlier run's write is still unsettled:
    // only a later re-preview inside a write can settle that one.
    if status.settled() || (!resumed_in_flight && !matches!(status, ProjectsStatus::Unknown { .. }))
    {
        projects.history.in_flight = false;
    }
    projects.status = status;
    store.save(record).await?;
    Ok(stop_with)
}

/// Imports only Projects for a package whose sections an earlier Apply of
/// it on this tenant (`original`) already converged, without submitting or
/// replaying any section: the retry of a Projects step that failed, or
/// Projects chosen after the package was applied without them. The package
/// was verified again by the caller, for the same tenant and digest.
///
/// The record carries the original's sections as they were and names it
/// in `resumed_from`, so its receipt is as complete as a full run's.
pub async fn run_projects_only(
    plan: &PackagePlan,
    tenant_id: &str,
    mode: ApplyMode,
    original_task: &str,
    original: &ApplicationRecord,
    target: &dyn PackageTarget,
    store: &dyn ProgressStore,
) -> Result<ApplicationRecord> {
    if original.package_sha256 != plan.package_sha256
        || original.tenant_id != tenant_id
        || !original.sections_converged()
    {
        return Err(anyhow!(
            "the earlier application of this package did not converge on this tenant; it cannot be resumed at Projects"
        ));
    }
    if target.projects_choice() != ProjectsChoice::Import {
        return Err(anyhow!("Projects were not chosen; nothing to resume"));
    }
    let mut record = ApplicationRecord {
        format: APPLICATION_FORMAT.to_string(),
        tenant_id: tenant_id.to_string(),
        package_sha256: plan.package_sha256.clone(),
        managed_roster_binding: target.managed_roster_binding().cloned(),
        managed_preview_operator_binding: target
            .managed_preview_operator_binding()
            .map(str::to_owned),
        managed_requirements: (target.managed_preview_operator_binding().is_some()
            || target.managed_roster_binding().is_some())
        .then(|| plan.requirements.clone()),
        messaging_plan_sha256: original.messaging_plan_sha256.clone(),
        selection: target.selection().cloned(),
        mode,
        coverage: plan.coverage.clone(),
        sections: original.sections.clone(),
        outcome: Outcome::Running,
        projects: Some(ProjectsRecord::requested(
            ProjectsChoice::Import,
            original.projects_history(),
            &target.projects_request(),
        )),
        resumed_from: Some(original_task.to_owned()),
    };
    match preview_projects_into(&mut record, plan, target).await {
        None => {
            record.outcome = Outcome::Unknown;
            store.save(&record).await?;
            return Ok(record);
        }
        Some(true) => {
            record.outcome = Outcome::Refused;
            store.save(&record).await?;
            return Ok(record);
        }
        Some(false) => {}
    }
    if mode == ApplyMode::Preview {
        record.outcome = Outcome::Previewed;
        store.save(&record).await?;
        return Ok(record);
    }
    store.save(&record).await?;
    if let Some(outcome) = apply_projects_into(&mut record, plan, target, store, false).await? {
        record.outcome = outcome;
        store.save(&record).await?;
        return Ok(record);
    }
    record.outcome = Outcome::Applied;
    store.save(&record).await?;
    Ok(record)
}

/// The target matches the package: nothing left to apply and nothing that
/// would prevent it.
fn converged(preview: &SectionPreview) -> bool {
    !preview.needs_apply && preview.blockers.is_empty()
}

fn application_started(record: &ApplicationRecord) -> bool {
    (record.mode == ApplyMode::Apply && record.outcome == Outcome::Running)
        || record.sections.iter().any(|section| {
            !section.history.submissions.is_empty()
                || section.history.in_flight.is_some()
                || section.history.applied
        })
}

/// A changed trust policy can invalidate a clean preview but cannot move a
/// partial application to a new authority, even via an intervening preview.
fn require_same_roster(
    mode: ApplyMode,
    prior: Option<&ApplicationRecord>,
    current: Option<&crate::services::managed_webauthn_roster::Binding>,
) -> Result<()> {
    let previous = prior.and_then(|record| record.managed_roster_binding.as_ref());
    if current == previous {
        return Ok(());
    }
    let started = prior.is_some_and(application_started);
    if started {
        return Err(anyhow!(
            "the receiver roster changed since this package application began; resolve the previous application before retrying"
        ));
    }
    if mode == ApplyMode::Apply {
        return Err(anyhow!(
            "preview the package again under the current receiver roster before applying"
        ));
    }
    Ok(())
}

/// Preview, and in [`ApplyMode::Apply`] apply, every section in order.
///
/// `prior` is the saved record of an earlier run of the same package on the
/// same tenant. A submission it left unsettled is never repeated while its
/// task may still be running: the caller holds the application's claim, so
/// the target can tell a running task from one interrupted with its run.
pub async fn run(
    plan: &PackagePlan,
    tenant_id: &str,
    mode: ApplyMode,
    prior: Option<&ApplicationRecord>,
    target: &dyn PackageTarget,
    store: &dyn ProgressStore,
) -> Result<ApplicationRecord> {
    if let Some(prior) = prior {
        if prior.package_sha256 != plan.package_sha256 || prior.tenant_id != tenant_id {
            return Err(anyhow!(
                "the saved application is of a different package or tenant; start a new one"
            ));
        }
    }
    require_same_roster(mode, prior, target.managed_roster_binding())?;
    if let Some(previous) = prior.filter(|record| {
        (target.managed_roster_binding().is_some()
            || target.managed_preview_operator_binding().is_some())
            && application_started(record)
    }) {
        if previous.managed_requirements.as_ref() != Some(&plan.requirements) {
            if let Some(original) = previous
                .managed_requirements
                .as_ref()
                .filter(|_| mode == ApplyMode::Preview && previous.format == APPLICATION_FORMAT)
            {
                store.hold().await?;
                // A failed hint write must not turn the refusal into a usable Preview.
                if store
                    .remember_retry_requirements(&plan.package_sha256, original)
                    .await
                    .is_err()
                {
                    tracing::warn!("Could not record configuration package retry requirements");
                }
            }
            return Err(anyhow!(
                "the required sections or census setting differ from the original application. This retry did not change the tenant; preview again with the original requirements"
            ));
        }
        if !same_coverage(&previous.coverage, &plan.coverage) {
            return Err(anyhow!(
                "the confirmed package coverage changed since application began. This retry did not change the tenant; resolve the previous application before retrying"
            ));
        }
    }
    // A Projects write an earlier run began and never settled is only ever
    // settled by a run that imports Projects again. A run that skips them
    // would carry the unresolved marker into a receipt reported as applied:
    // refuse before anything is previewed, submitted or saved, so the
    // interrupted record stays the newest receipt.
    if prior.is_some_and(|prior| prior.projects_history().in_flight)
        && target.projects_choice() != ProjectsChoice::Import
    {
        return Err(anyhow!(
            "an earlier application of this package was stopped while importing Projects, and that import is unresolved. Nothing was changed. Preview and apply again with Import Projects selected, with the same sections and timezone as that application, to finish it"
        ));
    }
    let mut record = ApplicationRecord {
        format: APPLICATION_FORMAT.to_string(),
        tenant_id: tenant_id.to_string(),
        package_sha256: plan.package_sha256.clone(),
        managed_roster_binding: target.managed_roster_binding().cloned(),
        managed_preview_operator_binding: target
            .managed_preview_operator_binding()
            .map(str::to_owned),
        managed_requirements: (target.managed_preview_operator_binding().is_some()
            || target.managed_roster_binding().is_some())
        .then(|| plan.requirements.clone()),
        messaging_plan_sha256: None,
        selection: target.selection().cloned(),
        mode,
        coverage: plan.coverage.clone(),
        sections: Section::APPLY_ORDER
            .iter()
            .map(|section| SectionRecord {
                section: *section,
                members: plan
                    .payloads
                    .get(section)
                    .map(|files| files.iter().map(|f| f.name.clone()).collect())
                    .unwrap_or_default(),
                status: SectionStatus::Pending,
                history: prior
                    .map(|prior| prior.history_of(*section))
                    .unwrap_or_default(),
            })
            .collect(),
        outcome: Outcome::Running,
        projects: Some(ProjectsRecord::requested(
            target.projects_choice(),
            prior
                .map(ApplicationRecord::projects_history)
                .unwrap_or_default(),
            &target.projects_request(),
        )),
        resumed_from: None,
    };

    // Every section is previewed before anything is applied, so the operator
    // sees the whole plan and one blocker stops the run before any change.
    // The target answers each preview knowing what earlier sections of the
    // same package will create (the groups the roles section adds).
    let mut refused = !plan.coverage.is_complete();
    for section in Section::APPLY_ORDER {
        let Some(files) = plan.payloads.get(&section) else {
            let missing = plan.coverage.missing().contains(&section);
            record.set(
                section,
                if missing {
                    SectionStatus::Missing
                } else if intentionally_skipped(plan, target.selection(), section) {
                    SectionStatus::Skipped
                } else {
                    SectionStatus::NotIncluded
                },
            );
            continue;
        };
        match target.preview(section, files).await {
            Ok(preview) if !preview.blockers.is_empty() => {
                refused = true;
                record.set(section, SectionStatus::Blocked { preview });
            }
            Ok(preview) => record.set(section, SectionStatus::Previewed { preview }),
            Err(error) => {
                record.set(
                    section,
                    SectionStatus::Unknown {
                        error: format!("{error:#}"),
                        task_id: None,
                    },
                );
                record.outcome = Outcome::Unknown;
                store.save(&record).await?;
                return Ok(record);
            }
        }
    }
    // Projects, when chosen, are previewed with the sections: a schedule
    // that cannot be planned refuses the application before any change,
    // while a package without one says so and applies the rest.
    match preview_projects_into(&mut record, plan, target).await {
        Some(refuses) => refused |= refuses,
        None => {
            record.outcome = Outcome::Unknown;
            store.save(&record).await?;
            return Ok(record);
        }
    }
    record.messaging_plan_sha256 = target.messaging_plan_sha256();
    if refused {
        record.outcome = Outcome::Refused;
        store.save(&record).await?;
        return Ok(record);
    }
    if mode == ApplyMode::Preview {
        record.outcome = Outcome::Previewed;
        store.save(&record).await?;
        return Ok(record);
    }
    store.save(&record).await?;

    let mut changed = false;
    for section in Section::APPLY_ORDER {
        let Some(files) = plan.payloads.get(&section) else {
            continue;
        };
        // Held across a tenant section's re-preview and application, so a
        // standalone signed import cannot commit a newer revision in between
        // and be rolled back. Not for the event: its own import takes the
        // same lock, and is checked under it.
        let _imports = if section == Section::ElectionEvent {
            None
        } else {
            match target.hold_imports().await {
                Ok(held) => Some(held),
                Err(error) => {
                    return stop(
                        record,
                        section,
                        failed_or_refused(changed),
                        format!("{error:#}"),
                        None,
                        store,
                    )
                    .await;
                }
            }
        };
        // An earlier submission left unsettled: settle it before anything
        // else, and never submit again while it may still be running.
        store.hold().await?;
        // A submission an interrupted run left open, settled by what the
        // target shows below.
        let mut interrupted = None;
        if let Some(task_id) = record.history_of(section).in_flight {
            match target.submission_state(&task_id).await {
                Ok(TaskState::Running) => {
                    return stop(
                        record,
                        section,
                        Outcome::Unknown,
                        format!("an earlier submission (task {task_id}) is still running"),
                        Some(task_id),
                        store,
                    )
                    .await;
                }
                Ok(TaskState::Succeeded | TaskState::Failed) => {
                    record.history(section).in_flight = None;
                    store.save(&record).await?;
                }
                Ok(TaskState::Interrupted) => interrupted = Some(task_id),
                Err(error) => {
                    return stop(
                        record,
                        section,
                        Outcome::Unknown,
                        format!(
                            "the earlier submission (task {task_id}) cannot be checked: {error:#}"
                        ),
                        Some(task_id),
                        store,
                    )
                    .await;
                }
            }
        }
        // Re-preview: an earlier section may have changed what this one
        // needs.
        let preview = match target.preview(section, files).await {
            Ok(preview) => preview,
            Err(error) => {
                let task_id = record.history_of(section).in_flight;
                return stop(
                    record,
                    section,
                    Outcome::Unknown,
                    format!("{error:#}"),
                    task_id,
                    store,
                )
                .await;
            }
        };
        if let Some(task_id) = interrupted.take() {
            // Converged: the interrupted import landed. Otherwise it did not,
            // and its row closes before anything is submitted again.
            let landed = converged(&preview);
            target.settle(&task_id, landed).await?;
            record.history(section).in_flight = None;
            store.save(&record).await?;
        }
        if !preview.blockers.is_empty() {
            record.set(section, SectionStatus::Blocked { preview });
            record.outcome = if changed {
                Outcome::Failed
            } else {
                Outcome::Refused
            };
            store.save(&record).await?;
            return Ok(record);
        }
        if !preview.needs_apply {
            let status = match record.history_of(section).submissions.last() {
                Some(submission) => SectionStatus::Applied {
                    submission: Some(submission.clone()),
                    reconciled: true,
                },
                None => SectionStatus::Unchanged { preview },
            };
            if matches!(status, SectionStatus::Applied { .. }) {
                record.history(section).applied = true;
            }
            record.set(section, status);
            store.save(&record).await?;
            continue;
        }
        store.hold().await?;
        let task_id = match target.begin(section).await {
            Ok(task_id) => task_id,
            Err(error) => {
                return stop(
                    record,
                    section,
                    failed_or_refused(changed),
                    format!("{error:#}"),
                    None,
                    store,
                )
                .await;
            }
        };
        record.set(
            section,
            SectionStatus::Submitting {
                task_id: task_id.clone(),
            },
        );
        {
            let history = record.history(section);
            history.submissions.push(SectionSubmission {
                task_id: task_id.clone(),
                detail: Value::Null,
            });
            history.in_flight = task_id.clone();
        }
        store.save(&record).await?;
        changed = true;
        store.hold().await?;
        let submitted = target.apply(section, files, task_id.as_deref()).await;
        // Success is what the target now says, not what the submission said;
        // a submission can also fail after its effect landed (a lost reply).
        let after = target.preview(section, files).await;
        let status = match (submitted, after) {
            (Ok(submission), Ok(after)) if converged(&after) => SectionStatus::Applied {
                submission: Some(submission),
                reconciled: false,
            },
            (Err(error), Ok(after)) if converged(&after) => SectionStatus::Applied {
                submission: Some(SectionSubmission {
                    task_id: task_id.clone(),
                    detail: json!({"reply": format!("{error:#}")}),
                }),
                reconciled: true,
            },
            // Say why: a blocker the re-preview found (another import of the
            // package committed meanwhile, for one) rather than a bare "differs".
            (Ok(_), Ok(after)) => SectionStatus::Failed {
                error: if after.blockers.is_empty() {
                    "the import finished but the target still differs from the package".into()
                } else {
                    format!(
                        "the import finished, and the target now refuses the package: {}",
                        after.blockers.join("; ")
                    )
                },
                task_id: task_id.clone(),
            },
            (Err(error), Ok(_)) => SectionStatus::Failed {
                error: format!("{error:#}"),
                task_id: task_id.clone(),
            },
            (submitted, Err(check)) => SectionStatus::Unknown {
                error: match submitted {
                    Ok(_) => format!("the target could not be checked afterwards: {check:#}"),
                    Err(error) => {
                        format!("{error:#}; the target could not be checked afterwards: {check:#}")
                    }
                },
                task_id: task_id.clone(),
            },
        };
        let stop_with = match status {
            SectionStatus::Applied { .. } => None,
            SectionStatus::Unknown { .. } => Some(Outcome::Unknown),
            _ => Some(Outcome::Failed),
        };
        {
            let history = record.history(section);
            match &status {
                SectionStatus::Applied { submission, .. } => {
                    history.applied = true;
                    history.in_flight = None;
                    if let (Some(last), Some(submission)) =
                        (history.submissions.last_mut(), submission)
                    {
                        *last = submission.clone();
                    }
                }
                // The submission returned: its task is over, whatever it did.
                SectionStatus::Failed { .. } => history.in_flight = None,
                // Not settled: the next run asks its task first.
                _ => {}
            }
        }
        if let Some(task_id) = &task_id {
            match &status {
                SectionStatus::Applied { .. } => target.settle(task_id, true).await?,
                SectionStatus::Failed { .. } => target.settle(task_id, false).await?,
                _ => {}
            }
        }
        record.set(section, status);
        store.save(&record).await?;
        if let Some(outcome) = stop_with {
            record.outcome = outcome;
            store.save(&record).await?;
            return Ok(record);
        }
    }
    // Last, once every section matches the package: the plan is imported
    // from the event the run just applied, and a failure here leaves every
    // section applied and the run resumable at Projects alone.
    if let Some(outcome) = apply_projects_into(&mut record, plan, target, store, changed).await? {
        record.outcome = outcome;
        store.save(&record).await?;
        return Ok(record);
    }
    record.outcome = Outcome::Applied;
    store.save(&record).await?;
    Ok(record)
}

fn failed_or_refused(changed: bool) -> Outcome {
    if changed {
        Outcome::Failed
    } else {
        Outcome::Refused
    }
}

async fn stop(
    mut record: ApplicationRecord,
    section: Section,
    outcome: Outcome,
    error: String,
    task_id: Option<String>,
    store: &dyn ProgressStore,
) -> Result<ApplicationRecord> {
    record.set(
        section,
        match outcome {
            Outcome::Unknown => SectionStatus::Unknown { error, task_id },
            _ => SectionStatus::Failed { error, task_id },
        },
    );
    record.outcome = outcome;
    store.save(&record).await?;
    Ok(record)
}

#[cfg(test)]
#[path = "configuration_package_apply_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "configuration_package_apply_projects_tests.rs"]
mod projects_tests;

#[cfg(test)]
mod managed_roster_binding_tests {
    use super::*;
    use crate::services::managed_webauthn_roster::Binding;
    use std::collections::BTreeMap;

    fn binding(generation: i64) -> Binding {
        Binding {
            sha256: "c".repeat(64),
            generation,
            required_approvals: 2,
        }
    }

    fn preview(generation: i64) -> ApplicationRecord {
        ApplicationRecord {
            format: APPLICATION_FORMAT.to_string(),
            tenant_id: "tenant".into(),
            package_sha256: "package".into(),
            managed_roster_binding: Some(binding(generation)),
            managed_preview_operator_binding: None,
            managed_requirements: Some(Requirements::default()),
            messaging_plan_sha256: None,
            selection: None,
            mode: ApplyMode::Preview,
            coverage: Coverage {
                members: vec![],
                sections: BTreeMap::new(),
                census: sequent_core::election_config::package_contract::SectionState::NotIncluded,
            },
            sections: vec![],
            outcome: Outcome::Previewed,
            projects: None,
            resumed_from: None,
        }
    }

    #[test]
    fn old_uuid_coverage_is_compatible_only_with_absent_optional_messaging() {
        let previous = preview(1).coverage;
        let mut current = previous.clone();
        current
            .sections
            .insert(Section::MessagingAccounts, SectionState::NotIncluded);
        assert!(same_coverage(&previous, &current));
        current
            .sections
            .insert(Section::MessagingAccounts, SectionState::Missing);
        assert!(!same_coverage(&previous, &current));
        current.sections.insert(
            Section::MessagingAccounts,
            SectionState::Present {
                members: vec!["tenant_messaging_accounts.json".into()],
            },
        );
        assert!(!same_coverage(&previous, &current));
    }

    #[test]
    fn managed_apply_needs_a_current_preview_even_after_same_digest_rotation() {
        assert!(require_same_roster(ApplyMode::Apply, None, Some(&binding(1))).is_err());
        let record = preview(1);
        assert!(require_same_roster(ApplyMode::Apply, Some(&record), Some(&binding(1))).is_ok());
        assert!(require_same_roster(ApplyMode::Apply, Some(&record), Some(&binding(2))).is_err());
        assert!(require_same_roster(ApplyMode::Preview, Some(&record), Some(&binding(2))).is_ok());
        let mut interrupted = record;
        interrupted.mode = ApplyMode::Apply;
        interrupted.outcome = Outcome::Running;
        assert!(
            require_same_roster(ApplyMode::Preview, Some(&interrupted), Some(&binding(2))).is_err()
        );
        assert!(require_same_roster(ApplyMode::Apply, Some(&interrupted), None).is_err());
        assert!(require_same_roster(ApplyMode::Apply, None, None).is_ok());
    }
}
