// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Projects chosen with a package application: previewed with the sections,
//! applied last, recorded honestly, and resumable alone.

use super::*;
use crate::services::import::configuration_package_projects::{
    ProjectsApplied, ProjectsPreview, ProjectsStop,
};
use sequent_core::election_config::package_contract::CensusRequirement;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::Mutex;

fn zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in members {
        out.start_file(
            *name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .last_modified_time(zip::DateTime::default()),
        )
        .unwrap();
        out.write_all(bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn delivery(with_event: bool) -> Vec<u8> {
    let event = zip(&[
        ("export_election_event-e1.json", b"{}"),
        ("export_voters-e1.csv", b"username\nv1\n"),
    ]);
    let portal = zip(&[
        (
            "tenant_platform-t1.json",
            br#"{"votingChannels":{"online":true}}"#,
        ),
        ("trustees_public.json", b"[]"),
    ]);
    let mut members: Vec<(&str, &[u8])> = vec![("admin_portal_settings.zip", &portal)];
    if with_event {
        members.push(("official_election_setup.zip", &event));
    }
    zip(&members)
}

fn plan(with_event: bool) -> PackagePlan {
    plan_package(
        &delivery(with_event),
        &Requirements {
            // Trustees are carried but not required: still applied.
            sections: vec![Section::TenantConfiguration],
            census: CensusRequirement::Optional,
        },
    )
    .unwrap()
}

/// What the package offers Projects in the fake.
#[derive(Clone, Copy, PartialEq)]
enum Schedule {
    Ready,
    Invalid,
}

const SOURCE: &str = "CFG-PH-2028@7";

struct Fake {
    choice: ProjectsChoice,
    schedule: Schedule,
    applied: Mutex<BTreeSet<Section>>,
    submissions: Mutex<Vec<String>>,
    /// The tenant's Projects: whether on, and the source its project plans.
    enabled: Mutex<bool>,
    planned: Mutex<Option<&'static str>>,
    imports: Mutex<u32>,
    project_previews: Mutex<u32>,
    /// Imports that fail (and roll back) before one succeeds.
    failures: Mutex<u32>,
    /// The next import's outcome cannot be known.
    lost: Mutex<bool>,
    /// The next (read-only) Projects preview stops on an internal error.
    preview_down: Mutex<bool>,
    /// The worker is killed during the next Projects write.
    crash: Mutex<Option<Crash>>,
    /// The next apply's recheck refuses (rights, plugin state or source
    /// changed since the Preview): nothing is written.
    refuse_apply: Mutex<bool>,
    /// The worker is killed right after this section's import commits,
    /// before its reply: its task row stays open.
    crash_after: Mutex<Option<Section>>,
    open_tasks: Mutex<BTreeSet<String>>,
}

/// Where a hard kill lands in the Projects write.
#[derive(Clone, Copy, PartialEq)]
enum Crash {
    /// Before the Projects transaction commits: nothing landed.
    BeforeCommit,
    /// After the Projects transaction committed, before its reply.
    AfterCommit,
}

impl Fake {
    fn new(choice: ProjectsChoice) -> Self {
        Fake {
            choice,
            schedule: Schedule::Ready,
            applied: Mutex::default(),
            submissions: Mutex::default(),
            enabled: Mutex::new(false),
            planned: Mutex::new(None),
            imports: Mutex::new(0),
            project_previews: Mutex::new(0),
            failures: Mutex::new(0),
            lost: Mutex::new(false),
            preview_down: Mutex::new(false),
            crash: Mutex::new(None),
            refuse_apply: Mutex::new(false),
            crash_after: Mutex::new(None),
            open_tasks: Mutex::default(),
        }
    }

    fn submitted(&self, section: Section) -> usize {
        let name = format!("{section:?}");
        self.submissions
            .lock()
            .unwrap()
            .iter()
            .filter(|s| **s == name)
            .count()
    }

    fn sections_submitted(&self) -> usize {
        self.submissions
            .lock()
            .unwrap()
            .iter()
            .filter(|s| *s != "Projects")
            .count()
    }

    fn preview(&self) -> ProjectsPreview {
        let identical = *self.planned.lock().unwrap() == Some(SOURCE);
        ProjectsPreview {
            project_id: "project-1".into(),
            project_exists: identical,
            name: "Overseas voting 2028".into(),
            timezone: Some("Asia/Manila".into()),
            source: json!(SOURCE),
            previous_source: self.planned.lock().unwrap().map(|source| json!(source)),
            counts: json!({"create": if identical { 0 } else { 2 }}),
            plugin_enabled: *self.enabled.lock().unwrap(),
            plugin_version: 0,
            identical,
            timezone_source: None,
        }
    }

    fn status(&self, carries_event: bool) -> Option<ProjectsStatus> {
        if !carries_event {
            return Some(ProjectsStatus::NoSchedule {
                reason: "no event".into(),
            });
        }
        if self.schedule == Schedule::Invalid {
            return Some(ProjectsStatus::Blocked {
                errors: vec!["line 2: unknown processor".into()],
            });
        }
        None
    }
}

#[async_trait]
impl PackageTarget for Fake {
    async fn preview(&self, section: Section, _: &[Artifact]) -> Result<SectionPreview> {
        Ok(SectionPreview {
            needs_apply: !self.applied.lock().unwrap().contains(&section),
            changes: json!({}),
            blockers: vec![],
        })
    }

    async fn begin(&self, section: Section) -> Result<Option<String>> {
        Ok(Some(format!("task-{section:?}")))
    }

    async fn apply(
        &self,
        section: Section,
        _: &[Artifact],
        task_id: Option<&str>,
    ) -> Result<SectionSubmission> {
        self.submissions
            .lock()
            .unwrap()
            .push(format!("{section:?}"));
        self.applied.lock().unwrap().insert(section);
        // Taken (and the guard dropped) before the kill: nothing is poisoned.
        let crashed = self.crash_after.lock().unwrap().take_if(|s| *s == section);
        if crashed.is_some() {
            if let Some(task_id) = task_id {
                self.open_tasks.lock().unwrap().insert(task_id.to_owned());
            }
            panic!("worker killed after the {section:?} import committed");
        }
        Ok(SectionSubmission {
            task_id: task_id.map(str::to_owned),
            detail: json!({}),
        })
    }

    async fn submission_state(&self, task_id: &str) -> Result<TaskState> {
        // Under the claim, a row its killed run left open is interrupted.
        Ok(if self.open_tasks.lock().unwrap().contains(task_id) {
            TaskState::Interrupted
        } else {
            TaskState::Succeeded
        })
    }

    async fn settle(&self, task_id: &str, _succeeded: bool) -> Result<()> {
        self.open_tasks.lock().unwrap().remove(task_id);
        Ok(())
    }

    fn projects_choice(&self) -> ProjectsChoice {
        self.choice
    }

    async fn preview_projects(&self, carries_event: bool) -> Result<ProjectsStatus> {
        *self.project_previews.lock().unwrap() += 1;
        if std::mem::take(&mut *self.preview_down.lock().unwrap()) {
            return Err(anyhow!("db-host:5432 refused the preview"));
        }
        if let Some(status) = self.status(carries_event) {
            return Ok(status);
        }
        Ok(ProjectsStatus::Previewed {
            preview: self.preview(),
        })
    }

    async fn apply_projects(&self, carries_event: bool) -> Result<ProjectsStatus> {
        self.submissions.lock().unwrap().push("Projects".into());
        if let Some(status) = self.status(carries_event) {
            return Ok(status);
        }
        if std::mem::take(&mut *self.refuse_apply.lock().unwrap()) {
            return Ok(ProjectsStatus::Blocked {
                errors: vec!["Projects was turned on or off since your Preview".into()],
            });
        }
        let preview = self.preview();
        if preview.identical {
            return Ok(ProjectsStatus::Unchanged { preview });
        }
        let crash = self.crash.lock().unwrap().take();
        if crash == Some(Crash::BeforeCommit) {
            panic!("worker killed before the Projects commit");
        }
        if crash == Some(Crash::AfterCommit) {
            // The transaction committed (plugin on, project planned) and the
            // worker died before anything was returned or recorded.
            *self.enabled.lock().unwrap() = true;
            *self.planned.lock().unwrap() = Some(SOURCE);
            *self.imports.lock().unwrap() += 1;
            panic!("worker killed after the Projects commit");
        }
        if std::mem::take(&mut *self.lost.lock().unwrap()) {
            return Err(anyhow!("connection lost while committing"));
        }
        let mut failures = self.failures.lock().unwrap();
        if *failures > 0 {
            *failures -= 1;
            // One transaction: nothing was turned on or written.
            return Ok(ProjectsStatus::Failed {
                error: "Projects storage failed; nothing was imported".into(),
            });
        }
        let mut enabled = self.enabled.lock().unwrap();
        let enabled_plugin = !*enabled;
        *enabled = true;
        *self.planned.lock().unwrap() = Some(SOURCE);
        *self.imports.lock().unwrap() += 1;
        Ok(ProjectsStatus::Applied {
            result: ProjectsApplied {
                project_id: preview.project_id,
                enabled_plugin,
                source: preview.source,
                counts: preview.counts,
                reconciled: false,
            },
        })
    }
}

#[derive(Default)]
struct Saved(Mutex<Vec<ApplicationRecord>>, Mutex<bool>, Mutex<bool>);

impl Saved {
    /// Kill the worker right after the save that records the event section
    /// applied, before the Projects step begins.
    fn kill_after_event_saved(&self) {
        *self.2.lock().unwrap() = true;
    }

    /// The receipt a redelivery finds: the last record that reached storage.
    fn last(&self) -> ApplicationRecord {
        self.0.lock().unwrap().last().cloned().expect("saved")
    }

    /// Kill the worker right after the save that records a settled Projects
    /// step on a run still in progress (before the run's final save).
    fn kill_after_projects_saved(&self) {
        *self.1.lock().unwrap() = true;
    }
}

#[async_trait]
impl ProgressStore for Saved {
    async fn save(&self, record: &ApplicationRecord) -> Result<()> {
        self.0.lock().unwrap().push(record.clone());
        let kill = record.outcome == Outcome::Running
            && record
                .projects
                .as_ref()
                .is_some_and(|projects| projects.status.settled())
            && std::mem::take(&mut *self.1.lock().unwrap());
        if kill {
            panic!("worker killed after the Projects receipt was saved");
        }
        let event_applied = record.outcome == Outcome::Running
            && matches!(
                record.status(Section::ElectionEvent),
                Some(SectionStatus::Applied { .. })
            )
            && std::mem::take(&mut *self.2.lock().unwrap());
        if event_applied {
            panic!("worker killed after the event section was recorded, before Projects");
        }
        Ok(())
    }
}

/// Runs a whole application on its own task, as a worker would, and returns
/// whether it was killed (panicked) rather than finished.
async fn killed(
    target: &std::sync::Arc<Fake>,
    store: &std::sync::Arc<Saved>,
    prior: Option<ApplicationRecord>,
) -> bool {
    let (target, store) = (target.clone(), store.clone());
    let joined = tokio::spawn(async move {
        run(
            &plan(true),
            "t1",
            ApplyMode::Apply,
            prior.as_ref(),
            &*target,
            &*store,
        )
        .await
        .map(|record| record.outcome)
    })
    .await;
    match joined {
        Err(error) => error.is_panic(),
        Ok(outcome) => {
            outcome.unwrap();
            false
        }
    }
}

fn projects(record: &ApplicationRecord) -> &ProjectsRecord {
    record.projects.as_ref().expect("every new record says")
}

#[tokio::test]
async fn unchosen_projects_are_never_read_and_say_so() {
    let target = Fake::new(ProjectsChoice::Skip);
    let record = run(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    assert_eq!(projects(&record).choice, ProjectsChoice::Skip);
    assert_eq!(projects(&record).status, ProjectsStatus::NotSelected);
    assert_eq!(*target.project_previews.lock().unwrap(), 0);
    assert!(!target
        .submissions
        .lock()
        .unwrap()
        .contains(&"Projects".into()));
    assert!(!*target.enabled.lock().unwrap());
    // Not chosen is never pending, so it never asks for a resume.
    assert!(!record.projects_pending());
    assert!(record.projects_settled_for(ProjectsChoice::Skip));
    assert!(!record.projects_settled_for(ProjectsChoice::Import));
}

#[tokio::test]
async fn a_preview_shows_projects_and_changes_nothing() {
    let target = Fake::new(ProjectsChoice::Import);
    let record = run(
        &plan(true),
        "t1",
        ApplyMode::Preview,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Previewed);
    let ProjectsStatus::Previewed { preview } = &projects(&record).status else {
        panic!("{:?}", projects(&record).status);
    };
    assert!(preview.enables_plugin());
    assert!(target.submissions.lock().unwrap().is_empty());
    assert!(!*target.enabled.lock().unwrap());
    assert_eq!(*target.imports.lock().unwrap(), 0);
}

#[tokio::test]
async fn chosen_projects_are_imported_last_once_every_section_matches() {
    let target = Fake::new(ProjectsChoice::Import);
    let record = run(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    let submissions = target.submissions.lock().unwrap().clone();
    assert_eq!(submissions.last().map(String::as_str), Some("Projects"));
    assert_eq!(submissions.iter().filter(|s| *s == "Projects").count(), 1);
    // Trustees were carried but not required: applied all the same.
    assert!(submissions.contains(&"Trustees".to_string()));
    let ProjectsStatus::Applied { result } = &projects(&record).status else {
        panic!("{:?}", projects(&record).status);
    };
    assert!(result.enabled_plugin);
    assert!(projects(&record).history.applied);
    assert_eq!(
        projects(&record).history.project_id.as_deref(),
        Some("project-1")
    );
    assert!(record.projects_settled_for(ProjectsChoice::Import));
}

#[tokio::test]
async fn an_identical_reapplication_writes_nothing_and_keeps_planners_edits() {
    let target = Fake::new(ProjectsChoice::Import);
    let store = Saved::default();
    let first = run(&plan(true), "t1", ApplyMode::Apply, None, &target, &store)
        .await
        .unwrap();
    // The operator turned Projects off after the first import.
    *target.enabled.lock().unwrap() = false;
    let again = run(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        Some(&first),
        &target,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(again.outcome, Outcome::Applied);
    let ProjectsStatus::Unchanged { preview } = &projects(&again).status else {
        panic!("{:?}", projects(&again).status);
    };
    assert!(preview.identical);
    assert_eq!(*target.imports.lock().unwrap(), 1);
    // Not turned back on behind the operator.
    assert!(!*target.enabled.lock().unwrap());
    // History carries over: the earlier import is still on record.
    assert!(projects(&again).history.applied);
}

#[tokio::test]
async fn a_package_without_a_schedule_enables_nothing_and_applies_the_rest() {
    let target = Fake::new(ProjectsChoice::Import);
    let record = run(
        &plan(false),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    assert!(matches!(
        projects(&record).status,
        ProjectsStatus::NoSchedule { .. }
    ));
    assert!(!*target.enabled.lock().unwrap());
    assert_eq!(*target.imports.lock().unwrap(), 0);
    assert!(record.projects_settled_for(ProjectsChoice::Import));
}

#[tokio::test]
async fn an_unplannable_schedule_refuses_before_any_section_changes() {
    let mut target = Fake::new(ProjectsChoice::Import);
    target.schedule = Schedule::Invalid;
    let record = run(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Refused);
    assert!(target.submissions.lock().unwrap().is_empty());
    assert!(matches!(
        projects(&record).status,
        ProjectsStatus::Blocked { .. }
    ));
    // Deselected, the same package applies without Projects.
    let mut skipped = Fake::new(ProjectsChoice::Skip);
    skipped.schedule = Schedule::Invalid;
    let record = run(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        None,
        &skipped,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    assert_eq!(projects(&record).status, ProjectsStatus::NotSelected);
}

#[tokio::test]
async fn a_failed_import_keeps_the_sections_and_resumes_at_projects_alone() {
    let target = Fake::new(ProjectsChoice::Import);
    *target.failures.lock().unwrap() = 1;
    let store = Saved::default();
    let failed = run(&plan(true), "t1", ApplyMode::Apply, None, &target, &store)
        .await
        .unwrap();
    assert_eq!(failed.outcome, Outcome::Failed);
    assert!(matches!(
        projects(&failed).status,
        ProjectsStatus::Failed { .. }
    ));
    // Rolled back whole: nothing turned on, no project.
    assert!(!*target.enabled.lock().unwrap());
    assert_eq!(*target.imports.lock().unwrap(), 0);
    assert!(failed.sections_converged());
    assert!(failed.stopped_at_projects());
    let sections_submitted = target.submissions.lock().unwrap().len();

    // Resumed: no section is submitted again, Projects alone is imported.
    let resumed = run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        "original-task",
        &failed,
        &target,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(resumed.outcome, Outcome::Applied);
    assert_eq!(resumed.resumed_from.as_deref(), Some("original-task"));
    assert_eq!(resumed.sections, failed.sections);
    assert!(matches!(
        projects(&resumed).status,
        ProjectsStatus::Applied { .. }
    ));
    let submissions = target.submissions.lock().unwrap().clone();
    assert_eq!(submissions.len(), sections_submitted + 1);
    assert_eq!(submissions.last().map(String::as_str), Some("Projects"));
    assert!(!resumed.stopped_at_projects());

    // Resuming the finished one again converges without importing twice.
    let again = run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        "resumed-task",
        &resumed,
        &target,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(again.outcome, Outcome::Applied);
    assert!(matches!(
        projects(&again).status,
        ProjectsStatus::Unchanged { .. }
    ));
    assert_eq!(*target.imports.lock().unwrap(), 1);
}

#[tokio::test]
async fn an_import_whose_commit_is_unknown_stops_as_unknown_and_resumes() {
    let target = Fake::new(ProjectsChoice::Import);
    *target.lost.lock().unwrap() = true;
    let store = Saved::default();
    let unknown = run(&plan(true), "t1", ApplyMode::Apply, None, &target, &store)
        .await
        .unwrap();
    assert_eq!(unknown.outcome, Outcome::Unknown);
    let ProjectsStatus::Unknown { error, step } = &projects(&unknown).status else {
        panic!("the commit's outcome is not known");
    };
    // Recorded as a write that may have committed, with its marker kept.
    assert_eq!(*step, Some(ProjectsStep::Write));
    assert!(projects(&unknown).history.in_flight);
    assert_eq!(projects(&unknown).stop(), Some(ProjectsStop::NotConfirmed));
    assert!(!unknown.submitted_nothing());
    // Safe and actionable: names Projects and what to do, never the
    // internal cause (that is logged), and claims no rollback.
    assert!(!error.contains("connection lost"), "{error}");
    assert!(error.contains("Projects"), "{error}");
    assert!(error.contains("again"), "{error}");
    assert!(!error.contains("rolled back"), "{error}");
    // The sections it applied stay applied, as their states say.
    assert!(unknown.sections_converged());
    assert!(unknown.stopped_at_projects());
    let resumed = run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Preview,
        "original-task",
        &unknown,
        &target,
        &store,
    )
    .await
    .unwrap();
    // A resumed preview changes nothing either.
    assert_eq!(resumed.outcome, Outcome::Previewed);
    assert_eq!(*target.imports.lock().unwrap(), 0);
}

#[tokio::test]
async fn an_unknown_projects_preview_wrote_nothing_in_a_preview_or_an_applys_preflight() {
    for mode in [ApplyMode::Preview, ApplyMode::Apply] {
        let target = Fake::new(ProjectsChoice::Import);
        *target.preview_down.lock().unwrap() = true;
        let store = Saved::default();
        let stopped = run(&plan(true), "t1", mode, None, &target, &store)
            .await
            .unwrap();
        assert_eq!(stopped.outcome, Outcome::Unknown, "{mode:?}");
        let ProjectsStatus::Unknown { error, step } = &projects(&stopped).status else {
            panic!("the preview's result is not known");
        };
        // Recorded as the read-only preview: no write marker, nothing
        // submitted or imported, whatever the run's mode.
        assert_eq!(*step, Some(ProjectsStep::Preview), "{mode:?}");
        assert!(!projects(&stopped).history.in_flight, "{mode:?}");
        assert_eq!(projects(&stopped).stop(), Some(ProjectsStop::NotPreviewed));
        assert!(!projects(&stopped).write_unconfirmed());
        assert!(stopped.submitted_nothing(), "{mode:?}");
        assert!(target.submissions.lock().unwrap().is_empty(), "{mode:?}");
        assert_eq!(*target.imports.lock().unwrap(), 0);
        // Fixed wording: says nothing changed, never the cause.
        assert!(error.contains("nothing was changed"), "{error}");
        assert!(!error.contains("db-host"), "{error}");
        assert!(!error.contains("saved"), "{error}");
    }
}

#[tokio::test]
async fn a_kill_after_the_projects_commit_is_recovered_by_redelivery_without_replaying() {
    let target = std::sync::Arc::new(Fake::new(ProjectsChoice::Import));
    let store = std::sync::Arc::new(Saved::default());
    *target.crash.lock().unwrap() = Some(Crash::AfterCommit);
    assert!(killed(&target, &store, None).await, "the worker was killed");
    // What reached storage: every section converged, the phase marker was
    // saved before the write, and the run is still in progress.
    let interrupted = store.last();
    assert_eq!(interrupted.outcome, Outcome::Running);
    assert!(interrupted.sections_converged());
    assert!(projects(&interrupted).history.in_flight);
    assert!(!projects(&interrupted).history.applied);
    assert!(!matches!(
        projects(&interrupted).status,
        ProjectsStatus::Applied { .. } | ProjectsStatus::Unchanged { .. }
    ));
    // In progress is not success, and not a resumable failure either.
    assert!(!interrupted.stopped_at_projects());
    assert!(interrupted.projects_incomplete());
    assert_eq!(*target.imports.lock().unwrap(), 1);
    let sections = target.sections_submitted();

    // The same task redelivered: nothing is submitted or imported again, and
    // the plan found is reported as it is, already present. The in-flight
    // marker is not proof this application wrote it (a standalone import of
    // the same package could have committed in between), so it is not
    // claimed as this application's import.
    assert!(!killed(&target, &store, Some(interrupted)).await);
    let recovered = store.last();
    assert_eq!(recovered.outcome, Outcome::Applied);
    assert_eq!(target.sections_submitted(), sections);
    assert_eq!(*target.imports.lock().unwrap(), 1);
    let ProjectsStatus::Unchanged { preview } = &projects(&recovered).status else {
        panic!("{:?}", projects(&recovered).status);
    };
    assert!(preview.identical);
    assert!(!projects(&recovered).history.applied);
    assert!(!projects(&recovered).history.in_flight);
    assert!(!recovered.projects_incomplete());
    assert!(recovered.projects_settled_for(ProjectsChoice::Import));
}

#[tokio::test]
async fn a_whole_apply_killed_after_its_election_committed_converges_on_redelivery() {
    let target = std::sync::Arc::new(Fake::new(ProjectsChoice::Import));
    let store = std::sync::Arc::new(Saved::default());
    *target.crash_after.lock().unwrap() = Some(Section::ElectionEvent);
    assert!(killed(&target, &store, None).await, "the worker was killed");
    // The event import committed; the record still says it was submitting.
    let interrupted = store.last();
    assert_eq!(interrupted.outcome, Outcome::Running);
    assert!(matches!(
        interrupted.status(Section::ElectionEvent),
        Some(SectionStatus::Submitting { .. })
    ));
    assert!(interrupted
        .history_of(Section::ElectionEvent)
        .in_flight
        .is_some());
    // In progress is not success, nor a receipt to resume at Projects.
    assert!(!interrupted.sections_converged());
    assert!(!interrupted.stopped_at_projects());
    assert_eq!(target.submitted(Section::ElectionEvent), 1);
    assert_eq!(*target.imports.lock().unwrap(), 0);
    let sections = target.sections_submitted();

    // Redelivered: the open import task is settled from the target, the
    // election is never imported again, and Projects are imported once.
    assert!(!killed(&target, &store, Some(interrupted)).await);
    let recovered = store.last();
    assert_eq!(recovered.outcome, Outcome::Applied);
    assert_eq!(target.submitted(Section::ElectionEvent), 1);
    assert_eq!(target.sections_submitted(), sections);
    assert!(target.open_tasks.lock().unwrap().is_empty());
    assert!(matches!(
        recovered.status(Section::ElectionEvent),
        Some(SectionStatus::Applied {
            reconciled: true,
            ..
        })
    ));
    assert!(recovered
        .history_of(Section::ElectionEvent)
        .in_flight
        .is_none());
    assert!(recovered.sections_converged());
    let ProjectsStatus::Applied { result } = &projects(&recovered).status else {
        panic!("{:?}", projects(&recovered).status);
    };
    assert!(!result.reconciled);
    assert_eq!(*target.imports.lock().unwrap(), 1);
}

#[tokio::test]
async fn a_whole_apply_killed_before_its_projects_step_imports_them_once_on_redelivery() {
    let target = std::sync::Arc::new(Fake::new(ProjectsChoice::Import));
    let store = std::sync::Arc::new(Saved::default());
    store.kill_after_event_saved();
    assert!(killed(&target, &store, None).await);
    let interrupted = store.last();
    assert_eq!(interrupted.outcome, Outcome::Running);
    assert!(matches!(
        interrupted.status(Section::ElectionEvent),
        Some(SectionStatus::Applied { .. })
    ));
    // The Projects step never began.
    assert!(!projects(&interrupted).history.in_flight);
    assert_eq!(*target.imports.lock().unwrap(), 0);
    let sections = target.sections_submitted();

    assert!(!killed(&target, &store, Some(interrupted)).await);
    let recovered = store.last();
    assert_eq!(recovered.outcome, Outcome::Applied);
    assert_eq!(target.sections_submitted(), sections);
    assert_eq!(target.submitted(Section::ElectionEvent), 1);
    assert!(matches!(
        projects(&recovered).status,
        ProjectsStatus::Applied { .. }
    ));
    assert_eq!(*target.imports.lock().unwrap(), 1);
}

#[tokio::test]
async fn an_unresolved_projects_write_is_never_applied_away_by_deselecting_projects() {
    let target = std::sync::Arc::new(Fake::new(ProjectsChoice::Import));
    let store = std::sync::Arc::new(Saved::default());
    *target.crash.lock().unwrap() = Some(Crash::AfterCommit);
    assert!(killed(&target, &store, None).await);
    let interrupted = store.last();
    assert_eq!(interrupted.outcome, Outcome::Running);
    assert!(projects(&interrupted).history.in_flight);
    let saves = store.0.lock().unwrap().len();
    let sections = target.sections_submitted();

    // A later Preview and Apply with Projects unchecked, on the same tenant
    // state: refused before anything is previewed, submitted or saved, so
    // no receipt claims success and the interrupted one stays the newest.
    let unchecked = Fake::new(ProjectsChoice::Skip);
    *unchecked.applied.lock().unwrap() = target.applied.lock().unwrap().clone();
    for mode in [ApplyMode::Preview, ApplyMode::Apply] {
        let error = run(
            &plan(true),
            "t1",
            mode,
            Some(&interrupted),
            &unchecked,
            &*store,
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("Import Projects"), "{error}");
        assert!(error.contains("unresolved"), "{error}");
    }
    // The same holds when the newest record is a Preview carrying it.
    let mut preview = interrupted.clone();
    preview.mode = ApplyMode::Preview;
    preview.outcome = Outcome::Previewed;
    assert!(run(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        Some(&preview),
        &unchecked,
        &*store
    )
    .await
    .is_err());
    assert!(unchecked.submissions.lock().unwrap().is_empty());
    assert_eq!(*unchecked.project_previews.lock().unwrap(), 0);
    assert_eq!(store.0.lock().unwrap().len(), saves);
    assert_eq!(store.last(), interrupted);

    // The original selection with Import Projects still converges: no
    // section or election submitted again, the plan the killed write left
    // is found unchanged and not written twice.
    assert!(!killed(&target, &store, Some(interrupted)).await);
    let recovered = store.last();
    assert_eq!(recovered.outcome, Outcome::Applied);
    assert_eq!(target.sections_submitted(), sections);
    assert_eq!(target.submitted(Section::ElectionEvent), 1);
    assert_eq!(*target.imports.lock().unwrap(), 1);
    assert!(matches!(
        projects(&recovered).status,
        ProjectsStatus::Unchanged { .. }
    ));
    assert!(!projects(&recovered).history.in_flight);
}

#[tokio::test]
async fn a_kill_before_the_projects_commit_imports_once_on_the_next_run() {
    let target = std::sync::Arc::new(Fake::new(ProjectsChoice::Import));
    let store = std::sync::Arc::new(Saved::default());
    *target.crash.lock().unwrap() = Some(Crash::BeforeCommit);
    assert!(killed(&target, &store, None).await);
    let interrupted = store.last();
    assert_eq!(interrupted.outcome, Outcome::Running);
    assert!(projects(&interrupted).history.in_flight);
    // Nothing landed: the plugin is off, no project.
    assert!(!*target.enabled.lock().unwrap());
    assert_eq!(*target.imports.lock().unwrap(), 0);
    let sections = target.sections_submitted();

    assert!(!killed(&target, &store, Some(interrupted)).await);
    let recovered = store.last();
    assert_eq!(recovered.outcome, Outcome::Applied);
    assert_eq!(target.sections_submitted(), sections);
    assert_eq!(*target.imports.lock().unwrap(), 1);
    let ProjectsStatus::Applied { result } = &projects(&recovered).status else {
        panic!("{:?}", projects(&recovered).status);
    };
    // This run's own import: its reply says it turned the plugin on.
    assert!(!result.reconciled);
    assert!(result.enabled_plugin);
}

#[tokio::test]
async fn a_kill_after_the_projects_receipt_but_before_finalizing_converges_on_redelivery() {
    let target = std::sync::Arc::new(Fake::new(ProjectsChoice::Import));
    let store = std::sync::Arc::new(Saved::default());
    store.kill_after_projects_saved();
    assert!(killed(&target, &store, None).await);
    let interrupted = store.last();
    // Projects Applied was saved, the run itself was not finalized.
    assert_eq!(interrupted.outcome, Outcome::Running);
    assert!(matches!(
        projects(&interrupted).status,
        ProjectsStatus::Applied { .. }
    ));
    assert!(!projects(&interrupted).history.in_flight);
    let sections = target.sections_submitted();

    assert!(!killed(&target, &store, Some(interrupted)).await);
    let finished = store.last();
    assert_eq!(finished.outcome, Outcome::Applied);
    assert_eq!(target.sections_submitted(), sections);
    assert_eq!(*target.imports.lock().unwrap(), 1);
    assert!(projects(&finished).history.applied);
    assert!(projects(&finished).status.settled());
}

#[tokio::test]
async fn a_supplement_refused_at_apply_keeps_the_original_and_succeeds_after_correction() {
    // The package was applied with Projects unchecked.
    let target = Fake::new(ProjectsChoice::Skip);
    let store = Saved::default();
    let original = run(&plan(true), "t1", ApplyMode::Apply, None, &target, &store)
        .await
        .unwrap();
    assert_eq!(original.outcome, Outcome::Applied);
    assert!(!original.projects_settled_for(ProjectsChoice::Import));
    let sections = target.sections_submitted();

    // Later selected: the Preview of the supplement passes...
    let mut chosen = Fake::new(ProjectsChoice::Import);
    chosen.applied = Mutex::new(target.applied.lock().unwrap().clone());
    let preview = run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Preview,
        "original-task",
        &original,
        &chosen,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(preview.outcome, Outcome::Previewed);
    // ...then the recheck at apply refuses (state changed after Preview).
    *chosen.refuse_apply.lock().unwrap() = true;
    let refused = run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        "original-task",
        &original,
        &chosen,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(refused.outcome, Outcome::Refused);
    assert!(matches!(
        projects(&refused).status,
        ProjectsStatus::Blocked { .. }
    ));
    // Refused before any write: nothing is left in flight to settle.
    assert!(!projects(&refused).history.in_flight);
    assert!(!*chosen.enabled.lock().unwrap());
    assert_eq!(*chosen.imports.lock().unwrap(), 0);
    // The original receipt is untouched and still the proof to resume from.
    assert!(original.sections_converged());

    // Corrected and previewed again: the retry from the same original
    // imports Projects alone; no section is replayed.
    let retried = run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        "original-task",
        &original,
        &chosen,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(retried.outcome, Outcome::Applied);
    assert_eq!(retried.resumed_from.as_deref(), Some("original-task"));
    assert_eq!(retried.sections, original.sections);
    assert_eq!(*chosen.imports.lock().unwrap(), 1);
    assert_eq!(chosen.sections_submitted(), 0);
    assert_eq!(target.sections_submitted(), sections);
}

#[tokio::test]
async fn a_pre_feature_receipt_is_never_taken_as_having_a_project() {
    let target = Fake::new(ProjectsChoice::Skip);
    let store = Saved::default();
    let mut original = run(&plan(true), "t1", ApplyMode::Apply, None, &target, &store)
        .await
        .unwrap();
    // Written before Projects could be imported with a package.
    original.projects = None;
    assert!(!original.projects_settled_for(ProjectsChoice::Import));
    assert!(!original.projects_incomplete());
    let chosen = Fake::new(ProjectsChoice::Import);
    let supplemented = run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        "legacy-task",
        &original,
        &chosen,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(supplemented.outcome, Outcome::Applied);
    assert!(projects(&supplemented).history.applied);
    assert_eq!(*chosen.imports.lock().unwrap(), 1);
}

#[tokio::test]
async fn only_a_converged_application_of_the_same_package_can_be_resumed() {
    let target = Fake::new(ProjectsChoice::Import);
    let store = Saved::default();
    let previewed = run(&plan(true), "t1", ApplyMode::Preview, None, &target, &store)
        .await
        .unwrap();
    assert!(!previewed.sections_converged());
    assert!(run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        "p",
        &previewed,
        &target,
        &store
    )
    .await
    .is_err());
    *target.failures.lock().unwrap() = 1;
    let failed = run(&plan(true), "t1", ApplyMode::Apply, None, &target, &store)
        .await
        .unwrap();
    for (tenant, plan) in [("t2", plan(true)), ("t1", plan(false))] {
        assert!(
            run_projects_only(
                &plan,
                tenant,
                ApplyMode::Apply,
                "o",
                &failed,
                &target,
                &store
            )
            .await
            .is_err(),
            "{tenant}"
        );
    }
    let skipping = Fake::new(ProjectsChoice::Skip);
    assert!(run_projects_only(
        &plan(true),
        "t1",
        ApplyMode::Apply,
        "o",
        &failed,
        &skipping,
        &store
    )
    .await
    .is_err());
    assert_eq!(*target.imports.lock().unwrap(), 0);
}
