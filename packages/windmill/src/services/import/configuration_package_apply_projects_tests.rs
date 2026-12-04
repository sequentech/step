// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Projects chosen with a package application: previewed with the sections,
//! applied last, recorded honestly, and resumable alone.

use super::*;
use crate::services::import::configuration_package_projects::{ProjectsApplied, ProjectsPreview};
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
        }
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
            identical,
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
        Ok(SectionSubmission {
            task_id: task_id.map(str::to_owned),
            detail: json!({}),
        })
    }

    async fn submission_state(&self, _: &str) -> Result<TaskState> {
        Ok(TaskState::Succeeded)
    }

    fn projects_choice(&self) -> ProjectsChoice {
        self.choice
    }

    async fn preview_projects(&self, carries_event: bool) -> Result<ProjectsStatus> {
        *self.project_previews.lock().unwrap() += 1;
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
        let preview = self.preview();
        if preview.identical {
            return Ok(ProjectsStatus::Unchanged { preview });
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
            },
        })
    }
}

#[derive(Default)]
struct Saved(Mutex<Vec<ApplicationRecord>>);

#[async_trait]
impl ProgressStore for Saved {
    async fn save(&self, record: &ApplicationRecord) -> Result<()> {
        self.0.lock().unwrap().push(record.clone());
        Ok(())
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
    assert!(matches!(
        projects(&unknown).status,
        ProjectsStatus::Unknown { .. }
    ));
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
