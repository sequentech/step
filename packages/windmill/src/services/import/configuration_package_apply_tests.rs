// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use sequent_core::election_config::package_contract::CensusRequirement;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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

/// A synthetic delivery containing the six legacy sections.
fn delivery() -> Vec<u8> {
    delivery_with_messaging(false)
}

fn delivery_with_messaging(portable: bool) -> Vec<u8> {
    let event_json: &[u8] = if portable {
        br#"{"messaging_config":{"version":1,"channels":[{"channel":"EMAIL","account_id":"package:email","purposes":["OTP"]}]}}"#
    } else {
        b"{}"
    };
    let event = zip(&[
        ("export_election_event-e1.json", event_json),
        ("export_voters-e1.csv", b"username\nv1\n"),
    ]);
    let mut portal_members: Vec<(&str, &[u8])> = vec![
        (
            "tenant_platform-t1.json",
            br#"{"votingChannels":{"online":true}}"#,
        ),
        ("keycloak_admin-t1.json", br#"{"displayName":"X"}"#),
        ("export_permissions-t1.csv", b"role,permissions\nadmin,a\n"),
        ("admin_users.csv", b"username,group_name\nop,admin\n"),
        ("trustees_public.json", b"[]"),
        ("export_templates-t1.csv", b"alias\n"),
    ];
    if portable {
        portal_members.push((
            "tenant_messaging_accounts.json",
            br#"{"format":"sequent.tenant-messaging-accounts/1","accounts":[{"reference":"email","name":"Synthetic email","sender":{"provider":"AWS_SES","from_address":"demo@example.invalid"}}]}"#,
        ));
    }
    let portal = zip(&portal_members);
    zip(&[
        ("official_election_setup.zip", &event),
        ("admin_portal_settings.zip", &portal),
        ("blueprint.json", b"{}"),
    ])
}

const LEGACY_SECTIONS: [Section; 6] = [
    Section::TenantConfiguration,
    Section::TenantSettings,
    Section::RolePermissions,
    Section::AdminAccounts,
    Section::Trustees,
    Section::ElectionEvent,
];

fn legacy_requirements() -> Requirements {
    Requirements {
        sections: LEGACY_SECTIONS.to_vec(),
        census: CensusRequirement::Required,
    }
}

/// A target that holds one "applied" flag per section.
#[derive(Default)]
struct Fake {
    managed_roster: Option<crate::services::managed_webauthn_roster::Binding>,
    operator: Option<String>,
    applied: Mutex<BTreeSet<Section>>,
    submissions: Mutex<Vec<Section>>,
    fail: Option<Section>,
    /// The submission lands but its reply is lost.
    lost_reply: Option<Section>,
    /// Every preview of this section errors.
    unreachable: Option<Section>,
    blocked: Option<Section>,
    /// The submission "succeeds" without changing the target.
    no_effect: Option<Section>,
    /// After this section's submission the preview contradicts itself:
    /// nothing left to apply, yet a blocker.
    blocked_after_submit: Option<Section>,
    /// What an earlier run's task rows say.
    tasks: Mutex<BTreeMap<String, TaskState>>,
    settled: Mutex<Vec<(String, bool)>>,
    /// Whether the tenant's imports are held, and what each call saw.
    imports_held: Arc<AtomicBool>,
    calls: Mutex<Vec<(Section, &'static str, bool)>>,
    /// The operator's import selection, when they made one.
    selection: Option<Selection>,
}

/// Releases the fake's import hold when dropped.
struct Release(Arc<AtomicBool>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[async_trait]
impl PackageTarget for Fake {
    fn managed_roster_binding(&self) -> Option<&crate::services::managed_webauthn_roster::Binding> {
        self.managed_roster.as_ref()
    }

    fn managed_preview_operator_binding(&self) -> Option<&str> {
        self.operator.as_deref()
    }

    fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    async fn preview(&self, section: Section, files: &[Artifact]) -> Result<SectionPreview> {
        assert!(!files.is_empty(), "a section is previewed with its files");
        self.calls.lock().unwrap().push((
            section,
            "preview",
            self.imports_held.load(Ordering::SeqCst),
        ));
        if self.unreachable == Some(section) {
            return Err(anyhow!("target unreachable"));
        }
        let applied = self.applied.lock().unwrap().contains(&section);
        let contradicted = applied && self.blocked_after_submit == Some(section);
        Ok(SectionPreview {
            needs_apply: !applied,
            changes: json!({"files": files.iter().map(|f| f.name.clone()).collect::<Vec<_>>()}),
            blockers: if self.blocked == Some(section) || contradicted {
                vec!["unknown role".into()]
            } else {
                vec![]
            },
        })
    }

    async fn begin(&self, section: Section) -> Result<Option<String>> {
        Ok(Some(format!("task-{section:?}")))
    }

    async fn hold_imports(&self) -> Result<Box<dyn std::any::Any + Send>> {
        assert!(
            !self.imports_held.swap(true, Ordering::SeqCst),
            "the hold is released before the next section takes it"
        );
        Ok(Box::new(Release(self.imports_held.clone())))
    }

    async fn settle(&self, task_id: &str, succeeded: bool) -> Result<()> {
        self.settled
            .lock()
            .unwrap()
            .push((task_id.to_string(), succeeded));
        Ok(())
    }

    async fn submission_state(&self, task_id: &str) -> Result<TaskState> {
        self.tasks
            .lock()
            .unwrap()
            .get(task_id)
            .copied()
            .ok_or_else(|| anyhow!("no task {task_id}"))
    }

    async fn apply(
        &self,
        section: Section,
        _: &[Artifact],
        task_id: Option<&str>,
    ) -> Result<SectionSubmission> {
        assert_eq!(
            task_id,
            Some(format!("task-{section:?}").as_str()),
            "begun before applied"
        );
        self.submissions.lock().unwrap().push(section);
        self.calls.lock().unwrap().push((
            section,
            "apply",
            self.imports_held.load(Ordering::SeqCst),
        ));
        if self.fail == Some(section) {
            return Err(anyhow!("import failed"));
        }
        if self.no_effect != Some(section) {
            self.applied.lock().unwrap().insert(section);
        }
        if self.lost_reply == Some(section) {
            return Err(anyhow!("connection reset"));
        }
        Ok(SectionSubmission {
            task_id: Some(format!("task-{section:?}")),
            detail: json!({}),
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

/// A store whose claim is lost after `keep` checks.
struct Losing {
    saved: Saved,
    keep: Mutex<usize>,
}

#[async_trait]
impl ProgressStore for Losing {
    async fn save(&self, record: &ApplicationRecord) -> Result<()> {
        self.saved.save(record).await
    }
    async fn hold(&self) -> Result<()> {
        let mut keep = self.keep.lock().unwrap();
        if *keep == 0 {
            return Err(anyhow!("claim lost"));
        }
        *keep -= 1;
        Ok(())
    }
}

fn status(record: &ApplicationRecord, section: Section) -> &SectionStatus {
    record.status(section).unwrap()
}

fn plan() -> PackagePlan {
    plan_package(&delivery(), &legacy_requirements()).unwrap()
}

#[test]
fn a_delivery_is_read_into_each_sections_files() {
    let plan = plan();
    let names =
        |s: Section| -> Vec<String> { plan.payloads[&s].iter().map(|f| f.name.clone()).collect() };
    assert_eq!(
        names(Section::TenantConfiguration),
        ["tenant_platform-t1.json"]
    );
    assert_eq!(names(Section::TenantSettings), ["keycloak_admin-t1.json"]);
    assert_eq!(
        names(Section::RolePermissions),
        ["export_permissions-t1.csv"]
    );
    assert_eq!(names(Section::AdminAccounts), ["admin_users.csv"]);
    assert_eq!(names(Section::Trustees), ["trustees_public.json"]);
    assert_eq!(
        names(Section::ElectionEvent),
        ["official_election_setup.zip"]
    );
    // The templates CSV is applied; the readable copies beside it are not.
    assert_eq!(
        names(Section::MessageTemplates),
        ["export_templates-t1.csv"]
    );
    assert!(plan.coverage.is_complete());
}

#[tokio::test]
async fn portable_messaging_is_optional_for_legacy_but_can_be_required_and_applied() {
    let legacy = plan();
    assert_eq!(
        legacy.coverage.sections[&Section::MessagingAccounts],
        SectionState::NotIncluded
    );
    let mut requirements = legacy_requirements();
    requirements.sections.push(Section::MessagingAccounts);
    let missing = plan_package(&delivery(), &requirements).unwrap();
    assert_eq!(missing.coverage.missing(), [Section::MessagingAccounts]);

    let plan = plan_package(&delivery_with_messaging(true), &requirements).unwrap();
    assert!(plan.coverage.is_complete());
    let [account_file] = plan.payloads[&Section::MessagingAccounts].as_slice() else {
        panic!("the portable section needs exactly one member");
    };
    assert_eq!(account_file.name, "tenant_messaging_accounts.json");
    assert!(sequent_core::election_config::portable_messaging::parse(&account_file.bytes).is_ok());
    let target = Fake::default();
    let record = run(
        &plan,
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    assert_eq!(
        *target.submissions.lock().unwrap(),
        Section::APPLY_ORDER.to_vec()
    );
}

#[tokio::test]
async fn applying_runs_every_section_in_order_and_confirms_each_from_the_target() {
    let target = Fake::default();
    let store = Saved::default();
    let record = run(&plan(), "t1", ApplyMode::Apply, None, &target, &store)
        .await
        .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    assert_eq!(
        *target.submissions.lock().unwrap(),
        [
            Section::TenantConfiguration,
            Section::TenantSettings,
            Section::RolePermissions,
            Section::AdminAccounts,
            Section::Trustees,
            Section::MessageTemplates,
            Section::ElectionEvent,
        ]
    );
    assert_eq!(
        status(&record, Section::MessagingAccounts),
        &SectionStatus::NotIncluded
    );
    for section in LEGACY_SECTIONS {
        assert_eq!(
            *status(&record, section),
            SectionStatus::Applied {
                submission: Some(SectionSubmission {
                    task_id: Some(format!("task-{section:?}")),
                    detail: json!({}),
                }),
                reconciled: false
            }
        );
    }
    // Progress is saved before each submission, so an interruption leaves a
    // section marked as submitting.
    let saved = store.0.lock().unwrap();
    assert!(saved.iter().any(|r| *status(r, Section::Trustees)
        == SectionStatus::Submitting {
            task_id: Some("task-Trustees".into())
        }));
}

#[tokio::test]
async fn preview_changes_nothing() {
    let target = Fake::default();
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Preview,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Previewed);
    assert!(target.submissions.lock().unwrap().is_empty());
    assert!(matches!(
        status(&record, Section::ElectionEvent),
        SectionStatus::Previewed { .. }
    ));
}

#[tokio::test]
async fn one_blocker_refuses_the_whole_application_before_any_change() {
    // The blocked section is the fourth; nothing before it may be applied.
    let target = Fake {
        blocked: Some(Section::Trustees),
        ..Fake::default()
    };
    let record = run(
        &plan(),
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
        status(&record, Section::Trustees),
        SectionStatus::Blocked { .. }
    ));
}

#[tokio::test]
async fn a_missing_required_section_refuses_and_is_named() {
    let without_trustees = {
        let event = zip(&[
            ("export_election_event-e1.json", b"{}"),
            ("export_voters-e1.csv", b"username\nv1\n"),
        ]);
        let portal = zip(&[("keycloak_admin-t1.json", b"{}")]);
        zip(&[
            ("official_election_setup.zip", &event),
            ("admin_portal_settings.zip", &portal),
        ])
    };
    let plan = plan_package(&without_trustees, &legacy_requirements()).unwrap();
    let target = Fake::default();
    let record = run(
        &plan,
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
    assert_eq!(*status(&record, Section::Trustees), SectionStatus::Missing);
    assert_eq!(
        *status(&record, Section::AdminAccounts),
        SectionStatus::Missing
    );
}

/// The Settings default: everything selected except Trustees.
fn all_but_trustees() -> Selection {
    let names: Vec<String> = Selection::all()
        .names()
        .into_iter()
        .filter(|name| name != "trustees")
        .collect();
    Selection::parse(&names).unwrap()
}

#[tokio::test]
async fn skipped_trustees_are_never_previewed_or_submitted_even_when_carried() {
    // Control: the sample carries trustees, and an older client (no
    // selection) imports them.
    let carried = plan();
    assert!(carried.payloads.contains_key(&Section::Trustees));
    let selection = all_but_trustees();
    let plan = select(plan(), Some(&selection));
    assert!(!plan.payloads.contains_key(&Section::Trustees));
    // The coverage still says what the source carries.
    assert!(matches!(
        plan.coverage.sections[&Section::Trustees],
        SectionState::Present { .. }
    ));
    let target = Fake {
        selection: Some(selection.clone()),
        ..Fake::default()
    };
    let record = run(
        &plan,
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    assert_eq!(*status(&record, Section::Trustees), SectionStatus::Skipped);
    assert_eq!(record.selection, Some(selection));
    assert!(target
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|(section, _, _)| *section != Section::Trustees));
    assert_eq!(
        *target.submissions.lock().unwrap(),
        [
            Section::TenantConfiguration,
            Section::TenantSettings,
            Section::RolePermissions,
            Section::AdminAccounts,
            Section::MessageTemplates,
            Section::ElectionEvent,
        ]
    );
    assert!(record.sections_converged());
}

#[tokio::test]
async fn a_selected_optional_section_an_older_package_lacks_is_reported_not_required() {
    // The legacy sample has no portable messaging accounts.
    let selection = Selection::all();
    let mut requirements = legacy_requirements();
    requirements.sections.retain(|s| *s != Section::Trustees);
    let plan = select(
        plan_package(&delivery(), &requirements).unwrap(),
        Some(&selection),
    );
    assert!(plan.coverage.is_complete());
    let target = Fake {
        selection: Some(selection),
        ..Fake::default()
    };
    let record = run(
        &plan,
        "t1",
        ApplyMode::Preview,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Previewed);
    assert_eq!(
        *status(&record, Section::MessagingAccounts),
        SectionStatus::NotIncluded
    );
    assert!(matches!(
        status(&record, Section::Trustees),
        SectionStatus::Previewed { .. }
    ));
}

#[tokio::test]
async fn skipping_a_required_section_does_not_waive_the_requirement() {
    // Strictness and selection are separate: an absent required section
    // still refuses even though it was not selected.
    let selection = Selection::parse(&["tenant-settings"]).unwrap();
    let mut requirements = legacy_requirements();
    requirements.sections.push(Section::MessagingAccounts);
    let plan = select(
        plan_package(&delivery(), &requirements).unwrap(),
        Some(&selection),
    );
    let target = Fake {
        selection: Some(selection),
        ..Fake::default()
    };
    let record = run(
        &plan,
        "t1",
        ApplyMode::Preview,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Refused);
    assert_eq!(
        *status(&record, Section::MessagingAccounts),
        SectionStatus::Missing
    );
    assert_eq!(
        *status(&record, Section::ElectionEvent),
        SectionStatus::Skipped
    );
}

fn roster_linking_a_trustee() -> Vec<u8> {
    let event = zip(&[("export_election_event-e1.json", b"{}")]);
    let portal = zip(&[
        (
            "admin_users.csv",
            b"username,group_name,trustee\nop,admin,\nkeyholder,admin,T1\n",
        ),
        ("trustees_public.json", b"[]"),
    ]);
    zip(&[
        ("official_election_setup.zip", &event),
        ("admin_portal_settings.zip", &portal),
    ])
}

/// Skipping Trustees does not by itself refuse a selected roster whose rows
/// link to a trustee: the target's own check against the tenant's live
/// trustees decides, and the trustee member is never previewed or applied.
#[tokio::test]
async fn skipping_trustees_leaves_a_linked_roster_to_the_targets_registered_trustee_check() {
    let bytes = roster_linking_a_trustee();
    let selection = all_but_trustees();
    let plan = select(
        plan_package(&bytes, &Requirements::default()).unwrap(),
        Some(&selection),
    );
    let target = Fake {
        selection: Some(selection.clone()),
        ..Fake::default()
    };
    let record = run(
        &plan,
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    assert_eq!(*status(&record, Section::Trustees), SectionStatus::Skipped);
    assert!(target
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|(section, _, _)| *section != Section::Trustees));
    assert_eq!(
        *target.submissions.lock().unwrap(),
        [Section::AdminAccounts, Section::ElectionEvent]
    );

    // The target's blocker (an unregistered trustee, say) still refuses the
    // whole run before anything changes, and is the only blocker reported.
    let refusing = Fake {
        selection: Some(selection),
        blocked: Some(Section::AdminAccounts),
        ..Fake::default()
    };
    let record = run(
        &plan,
        "t1",
        ApplyMode::Apply,
        None,
        &refusing,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Refused);
    assert!(refusing.submissions.lock().unwrap().is_empty());
    let SectionStatus::Blocked { preview } = status(&record, Section::AdminAccounts) else {
        panic!("the roster is blocked by the target");
    };
    assert_eq!(preview.blockers, ["unknown role"]);
}

#[tokio::test]
async fn a_failure_stops_later_sections_and_a_rerun_resumes_without_resubmitting() {
    let store = Saved::default();
    let failing = Fake {
        fail: Some(Section::AdminAccounts),
        ..Fake::default()
    };
    let first = run(&plan(), "t1", ApplyMode::Apply, None, &failing, &store)
        .await
        .unwrap();
    assert_eq!(first.outcome, Outcome::Failed);
    assert!(matches!(
        status(&first, Section::AdminAccounts),
        SectionStatus::Failed { .. }
    ));
    // Previewed up front, never started.
    assert!(matches!(
        status(&first, Section::Trustees),
        SectionStatus::Previewed { preview } if preview.needs_apply
    ));
    assert_eq!(
        *failing.submissions.lock().unwrap(),
        [
            Section::TenantConfiguration,
            Section::TenantSettings,
            Section::RolePermissions,
            Section::AdminAccounts
        ]
    );

    // The same target, fixed: the first three sections are already in place
    // and must not be submitted again.
    let fixed = Fake::default();
    *fixed.applied.lock().unwrap() = failing.applied.lock().unwrap().clone();
    let second = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&first),
        &fixed,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(second.outcome, Outcome::Applied);
    assert_eq!(
        *fixed.submissions.lock().unwrap(),
        [
            Section::AdminAccounts,
            Section::Trustees,
            Section::MessageTemplates,
            Section::ElectionEvent
        ]
    );
    assert!(matches!(
        status(&second, Section::TenantSettings),
        SectionStatus::Applied {
            submission: Some(SectionSubmission { task_id: Some(id), .. }),
            reconciled: true
        } if id == "task-TenantSettings"
    ));
}

#[tokio::test]
async fn an_interrupted_submission_is_reconciled_from_the_target_not_resubmitted() {
    // A run stopped after saving "submitting" for the event, whose import had
    // in fact landed. The rerun asks the target and records it applied.
    let target = Fake::default();
    let store = Saved::default();
    let completed = run(&plan(), "t1", ApplyMode::Apply, None, &target, &store)
        .await
        .unwrap();
    let mut interrupted = completed.clone();
    interrupt(&mut interrupted, Section::ElectionEvent);
    let rerun_target = Fake::default();
    *rerun_target.applied.lock().unwrap() = target.applied.lock().unwrap().clone();
    rerun_target
        .tasks
        .lock()
        .unwrap()
        .insert("task-ElectionEvent".into(), TaskState::Succeeded);
    let rerun = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&interrupted),
        &rerun_target,
        &store,
    )
    .await
    .unwrap();
    assert_eq!(rerun.outcome, Outcome::Applied);
    assert!(rerun_target.submissions.lock().unwrap().is_empty());
    // The earlier submission's task id is kept, not replaced.
    assert!(matches!(
        status(&rerun, Section::ElectionEvent),
        SectionStatus::Applied {
            submission: Some(SectionSubmission { task_id: Some(id), .. }),
            reconciled: true
        } if id == "task-ElectionEvent"
    ));
}

#[tokio::test]
async fn a_lost_reply_whose_effect_landed_is_applied_and_not_retried() {
    let target = Fake {
        lost_reply: Some(Section::RolePermissions),
        ..Fake::default()
    };
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    assert_eq!(
        target
            .submissions
            .lock()
            .unwrap()
            .iter()
            .filter(|s| **s == Section::RolePermissions)
            .count(),
        1
    );
    assert!(matches!(
        status(&record, Section::RolePermissions),
        SectionStatus::Applied {
            submission: Some(SectionSubmission { task_id: Some(id), .. }),
            reconciled: true
        } if id == "task-RolePermissions"
    ));
}

#[tokio::test]
async fn a_section_the_target_cannot_be_asked_about_stops_as_unknown() {
    let target = Fake {
        unreachable: Some(Section::ElectionEvent),
        ..Fake::default()
    };
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Unknown);
    // Found during the up-front preview: nothing at all was submitted.
    assert!(target.submissions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_import_that_reports_success_without_effect_is_a_failure() {
    let target = Fake {
        no_effect: Some(Section::Trustees),
        ..Fake::default()
    };
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Failed);
    assert!(matches!(
        status(&record, Section::Trustees),
        SectionStatus::Failed { .. }
    ));
    assert!(matches!(
        status(&record, Section::ElectionEvent),
        SectionStatus::Previewed { preview } if preview.needs_apply
    ));
}

#[tokio::test]
async fn a_saved_application_of_another_package_is_not_resumed() {
    let target = Fake::default();
    let mut other = run(
        &plan(),
        "t1",
        ApplyMode::Preview,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    other.package_sha256 = "different".into();
    assert!(run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&other),
        &target,
        &Saved::default()
    )
    .await
    .is_err());
}

#[tokio::test]
async fn a_contradictory_preview_after_submission_is_not_applied() {
    // Nothing left to apply, but a blocker: not converged.
    let target = Fake {
        blocked_after_submit: Some(Section::Trustees),
        ..Fake::default()
    };
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Failed);
    assert!(matches!(
        status(&record, Section::Trustees),
        SectionStatus::Failed { task_id: Some(id), .. } if id == "task-Trustees"
    ));
}

#[tokio::test]
async fn a_lost_reply_with_a_contradictory_preview_is_not_applied() {
    let target = Fake {
        lost_reply: Some(Section::Trustees),
        blocked_after_submit: Some(Section::Trustees),
        ..Fake::default()
    };
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Failed);
    assert!(matches!(
        status(&record, Section::Trustees),
        SectionStatus::Failed { .. }
    ));
}

/// Make `record` look as a run leaves it when it stops right after saving the
/// submission of `section`: submitting, with its task in flight and not yet
/// known to have applied.
fn interrupt(record: &mut ApplicationRecord, section: Section) {
    let task = format!("task-{section:?}");
    record.set(
        section,
        SectionStatus::Submitting {
            task_id: Some(task.clone()),
        },
    );
    let history = record.history(section);
    history.in_flight = Some(task.clone());
    history.applied = false;
    history.submissions = vec![SectionSubmission {
        task_id: Some(task),
        detail: Value::Null,
    }];
    record.outcome = Outcome::Running;
}

/// A record whose run stopped while the event's import was submitted.
async fn interrupted_at_event(target: &Fake) -> ApplicationRecord {
    let failing = Fake {
        unreachable: None,
        ..Fake::default()
    };
    let mut record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &failing,
        &Saved::default(),
    )
    .await
    .unwrap();
    interrupt(&mut record, Section::ElectionEvent);
    let mut applied = failing.applied.lock().unwrap().clone();
    applied.remove(&Section::ElectionEvent);
    *target.applied.lock().unwrap() = applied;
    record
}

#[tokio::test]
async fn an_unsettled_submission_still_running_is_never_resubmitted() {
    let target = Fake::default();
    let interrupted = interrupted_at_event(&target).await;
    target
        .tasks
        .lock()
        .unwrap()
        .insert("task-ElectionEvent".into(), TaskState::Running);
    let rerun = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&interrupted),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(rerun.outcome, Outcome::Unknown);
    assert!(target.submissions.lock().unwrap().is_empty());
    assert!(matches!(
        status(&rerun, Section::ElectionEvent),
        SectionStatus::Unknown { task_id: Some(id), .. } if id == "task-ElectionEvent"
    ));

    // The task then completes and its import lands: the next run confirms it
    // from the target and still submits nothing.
    target
        .tasks
        .lock()
        .unwrap()
        .insert("task-ElectionEvent".into(), TaskState::Succeeded);
    target
        .applied
        .lock()
        .unwrap()
        .insert(Section::ElectionEvent);
    let settled = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&rerun),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(settled.outcome, Outcome::Applied);
    assert!(target.submissions.lock().unwrap().is_empty());
    assert!(matches!(
        status(&settled, Section::ElectionEvent),
        SectionStatus::Applied {
            reconciled: true,
            ..
        }
    ));
}

#[tokio::test]
async fn an_unsettled_submission_that_ended_without_effect_is_submitted_once() {
    let target = Fake::default();
    let interrupted = interrupted_at_event(&target).await;
    target
        .tasks
        .lock()
        .unwrap()
        .insert("task-ElectionEvent".into(), TaskState::Failed);
    let rerun = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&interrupted),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(rerun.outcome, Outcome::Applied);
    assert_eq!(
        *target.submissions.lock().unwrap(),
        [Section::ElectionEvent]
    );
}

#[tokio::test]
async fn an_unsettled_submission_that_cannot_be_checked_stops() {
    let target = Fake::default();
    let interrupted = interrupted_at_event(&target).await;
    // No task row answer at all.
    let rerun = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&interrupted),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(rerun.outcome, Outcome::Unknown);
    assert!(target.submissions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_saved_application_of_another_tenant_is_not_resumed() {
    let target = Fake::default();
    let other = run(
        &plan(),
        "t2",
        ApplyMode::Preview,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert!(run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&other),
        &target,
        &Saved::default()
    )
    .await
    .is_err());
}

#[tokio::test]
async fn a_blocker_after_earlier_sections_changed_is_a_partial_failure_not_a_refusal() {
    // Blocked only once the roles were applied (the second preview).
    struct LateBlock(Fake);
    #[async_trait]
    impl PackageTarget for LateBlock {
        async fn preview(&self, section: Section, files: &[Artifact]) -> Result<SectionPreview> {
            let mut preview = self.0.preview(section, files).await?;
            let roles_applied = self
                .0
                .applied
                .lock()
                .unwrap()
                .contains(&Section::RolePermissions);
            if section == Section::AdminAccounts && roles_applied {
                preview.blockers.push("group vanished".into());
            }
            Ok(preview)
        }
        async fn begin(&self, section: Section) -> Result<Option<String>> {
            self.0.begin(section).await
        }
        async fn apply(
            &self,
            s: Section,
            f: &[Artifact],
            t: Option<&str>,
        ) -> Result<SectionSubmission> {
            self.0.apply(s, f, t).await
        }
        async fn submission_state(&self, t: &str) -> Result<TaskState> {
            self.0.submission_state(t).await
        }
    }
    let target = LateBlock(Fake::default());
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Failed);
    assert!(matches!(
        status(&record, Section::RolePermissions),
        SectionStatus::Applied { .. }
    ));
    assert!(matches!(
        status(&record, Section::AdminAccounts),
        SectionStatus::Blocked { .. }
    ));
}

#[tokio::test]
async fn history_survives_a_preview_a_refusal_and_an_error_between_applications() {
    // Run 1 applies the first three sections and stops at administrators.
    let failing = Fake {
        fail: Some(Section::AdminAccounts),
        ..Fake::default()
    };
    let first = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &failing,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(first.outcome, Outcome::Failed);
    let target = Fake::default();
    *target.applied.lock().unwrap() = failing.applied.lock().unwrap().clone();

    // Run 2 only previews; run 3 is refused by a blocker; run 4 cannot reach
    // the target. None of them may lose what run 1 did.
    let preview = run(
        &plan(),
        "t1",
        ApplyMode::Preview,
        Some(&first),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    let blocked = Fake {
        blocked: Some(Section::Trustees),
        ..Fake::default()
    };
    *blocked.applied.lock().unwrap() = target.applied.lock().unwrap().clone();
    let refused = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&preview),
        &blocked,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(refused.outcome, Outcome::Refused);
    let unreachable = Fake {
        unreachable: Some(Section::Trustees),
        ..Fake::default()
    };
    let unknown = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&refused),
        &unreachable,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(unknown.outcome, Outcome::Unknown);
    for record in [&preview, &refused, &unknown] {
        let roles = record.history_of(Section::RolePermissions);
        assert!(roles.applied);
        assert_eq!(
            roles.submissions[0].task_id.as_deref(),
            Some("task-RolePermissions")
        );
        let admins = record.history_of(Section::AdminAccounts);
        assert!(!admins.applied);
        assert_eq!(admins.submissions.len(), 1, "the failed submission is kept");
    }

    // Run 5 resumes: only what is missing is submitted, and the applied
    // sections keep the task ids run 1 gave them.
    let resumed = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&unknown),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(resumed.outcome, Outcome::Applied);
    assert_eq!(
        *target.submissions.lock().unwrap(),
        [
            Section::AdminAccounts,
            Section::Trustees,
            Section::MessageTemplates,
            Section::ElectionEvent
        ]
    );
    assert!(matches!(
        status(&resumed, Section::RolePermissions),
        SectionStatus::Applied {
            submission: Some(SectionSubmission { task_id: Some(id), .. }),
            reconciled: true
        } if id == "task-RolePermissions"
    ));
    assert_eq!(
        resumed.history_of(Section::AdminAccounts).submissions.len(),
        2
    );
}

#[tokio::test]
async fn an_in_flight_submission_stays_in_flight_through_a_preview() {
    let target = Fake::default();
    let interrupted = interrupted_at_event(&target).await;
    let preview = run(
        &plan(),
        "t1",
        ApplyMode::Preview,
        Some(&interrupted),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        preview
            .history_of(Section::ElectionEvent)
            .in_flight
            .as_deref(),
        Some("task-ElectionEvent")
    );
    target
        .tasks
        .lock()
        .unwrap()
        .insert("task-ElectionEvent".into(), TaskState::Running);
    let rerun = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&preview),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(rerun.outcome, Outcome::Unknown);
    assert!(target.submissions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_run_that_loses_its_claim_submits_nothing_more() {
    // Two holds pass (tenant configuration's begin and apply), the third
    // (before the next section) fails: the run stops with an error.
    let target = Fake::default();
    let store = Losing {
        saved: Saved::default(),
        keep: Mutex::new(3),
    };
    let result = run(&plan(), "t1", ApplyMode::Apply, None, &target, &store).await;
    assert!(result.is_err());
    assert_eq!(
        *target.submissions.lock().unwrap(),
        [Section::TenantConfiguration]
    );
}

#[tokio::test]
async fn decided_sections_settle_their_task_rows() {
    let target = Fake {
        fail: Some(Section::RolePermissions),
        ..Fake::default()
    };
    run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        *target.settled.lock().unwrap(),
        [
            ("task-TenantConfiguration".to_string(), true),
            ("task-TenantSettings".to_string(), true),
            ("task-RolePermissions".to_string(), false),
        ]
    );
}

#[test]
fn an_event_zip_without_its_event_document_is_never_submitted() {
    let event = zip(&[("export_voters-e1.csv", b"username\nv1\n")]);
    let delivery = zip(&[("official_election_setup.zip", &event)]);
    let optional = Requirements::default();
    let plan = plan_package(&delivery, &optional).unwrap();
    assert!(plan.payloads.get(&Section::ElectionEvent).is_none());
}

#[test]
fn two_files_for_one_section_are_refused_before_the_target_is_asked() {
    let portal = zip(&[
        ("export_permissions-t1.csv", b"role,permissions\n"),
        ("export_permissions-t2.csv", b"role,permissions\n"),
    ]);
    let delivery = zip(&[("admin_portal_settings.zip", &portal)]);
    let error = plan_package(&delivery, &Requirements::default()).unwrap_err();
    assert!(error
        .to_string()
        .contains("2 files for the RolePermissions section"));
}

#[tokio::test]
async fn standalone_imports_are_held_across_each_tenant_sections_preview_and_apply() {
    let target = Fake::default();
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Applied);
    let calls = target.calls.lock().unwrap();
    // The first pass previews every section before anything is held; from
    // the first section's re-preview on, every tenant section is held.
    let first_apply = calls.iter().position(|c| c.1 == "apply").unwrap();
    assert!(!calls[..first_apply - 1].iter().any(|c| c.2));
    for (section, call, held) in &calls[first_apply - 1..] {
        // The event's own import takes the lock, so it is never held there.
        assert_eq!(
            *held,
            *section != Section::ElectionEvent,
            "{section:?} {call} held={held}"
        );
    }
    assert!(
        !target.imports_held.load(Ordering::SeqCst),
        "released at the end"
    );
}

#[tokio::test]
async fn an_interrupted_submission_that_landed_settles_as_success_without_resubmitting() {
    let target = Fake::default();
    let mut interrupted = interrupted_at_event(&target).await;
    interrupt(&mut interrupted, Section::Trustees);
    target
        .tasks
        .lock()
        .unwrap()
        .insert("task-ElectionEvent".into(), TaskState::Interrupted);
    target
        .tasks
        .lock()
        .unwrap()
        .insert("task-Trustees".into(), TaskState::Interrupted);
    // The event's import landed after all; the trustees' did not.
    target
        .applied
        .lock()
        .unwrap()
        .insert(Section::ElectionEvent);
    target.applied.lock().unwrap().remove(&Section::Trustees);
    let rerun = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&interrupted),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(rerun.outcome, Outcome::Applied);
    // Only the one that did not land is submitted again, after its row closed.
    assert_eq!(*target.submissions.lock().unwrap(), [Section::Trustees]);
    let settled = target.settled.lock().unwrap();
    assert_eq!(settled[0], ("task-Trustees".to_string(), false));
    assert!(settled.contains(&("task-ElectionEvent".to_string(), true)));
    assert!(matches!(
        status(&rerun, Section::ElectionEvent),
        SectionStatus::Applied {
            reconciled: true,
            ..
        }
    ));
}

/// The Admin Portal reads these records from the task row; this keeps its
/// fixture the bytes serde writes, not a hand-written guess. Regenerate with
/// SEQUENT_WRITE_PACKAGE_GOLDEN=1.
#[tokio::test]
async fn the_admin_portal_fixture_is_what_the_task_records() {
    let applied = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &Fake::default(),
        &Saved::default(),
    )
    .await
    .unwrap();
    let previewed = run(
        &plan(),
        "t1",
        ApplyMode::Preview,
        None,
        &Fake::default(),
        &Saved::default(),
    )
    .await
    .unwrap();
    let refused = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &Fake {
            blocked: Some(Section::RolePermissions),
            ..Fake::default()
        },
        &Saved::default(),
    )
    .await
    .unwrap();
    let failed = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &Fake {
            fail: Some(Section::AdminAccounts),
            ..Fake::default()
        },
        &Saved::default(),
    )
    .await
    .unwrap();
    // A run resumed while its earlier submission is still running: Unknown,
    // with the task id inside the variant.
    let target = Fake::default();
    let interrupted = interrupted_at_event(&target).await;
    target
        .tasks
        .lock()
        .unwrap()
        .insert("task-ElectionEvent".into(), TaskState::Running);
    let unknown = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&interrupted),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    // A record saved mid-run, with a section Submitting.
    let store = Saved::default();
    run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &Fake::default(),
        &store,
    )
    .await
    .unwrap();
    let submitting = store
        .0
        .lock()
        .unwrap()
        .iter()
        .find(|record| {
            record
                .sections
                .iter()
                .any(|section| matches!(section.status, SectionStatus::Submitting { .. }))
        })
        .cloned()
        .unwrap();
    // The synthetic delivery zip carries the time it was written, so its digest
    // differs on every run; the field and its shape are what the portal reads.
    let pin = |mut record: ApplicationRecord| {
        record.package_sha256 = "ae".repeat(32);
        record
    };
    let (applied, previewed, refused, failed, unknown, submitting) = (
        pin(applied),
        pin(previewed),
        pin(refused),
        pin(failed),
        pin(unknown),
        pin(submitting),
    );
    let golden = serde_json::to_string_pretty(&json!({
        "applied": applied,
        "previewed": previewed,
        "refused": refused,
        "failed": failed,
        "unknown": unknown,
        "submitting": submitting,
    }))
    .unwrap()
        + "\n";
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../admin-portal/src/resources/Settings/configurationPackage.golden.json"
    );
    if std::env::var("SEQUENT_WRITE_PACKAGE_GOLDEN").is_ok() {
        std::fs::write(path, &golden).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        golden,
        "the Admin Portal fixture is out of date; regenerate with SEQUENT_WRITE_PACKAGE_GOLDEN=1"
    );
}

// ---- format 2: a package is imported exactly once --------------------------
//
// `V2Admission` adds the platform's real admission rule
// (configuration_package_sections::admission_problem) to the fake target:
// `recorded` is the tenant's import record of this package (shared, as the
// database is between invocations), and `by_this_run` is set only when THIS
// invocation's event submission succeeded, as PlatformTarget does.

const DERIVED: &str = "00000000-0000-4000-8000-0000000000e9";

struct V2Admission {
    fake: Fake,
    recorded: Arc<Mutex<Option<String>>>,
    by_this_run: AtomicBool,
    /// Another invocation commits the import when this section is applied.
    concurrent_commit_at: Option<Section>,
    format: sequent_core::election_config::manifest::ManifestFormat,
}

impl V2Admission {
    fn new(recorded: Arc<Mutex<Option<String>>>) -> Self {
        V2Admission {
            fake: Fake::default(),
            recorded,
            by_this_run: AtomicBool::new(false),
            concurrent_commit_at: None,
            format: sequent_core::election_config::manifest::ManifestFormat::V2,
        }
    }
}

#[async_trait]
impl PackageTarget for V2Admission {
    async fn preview(&self, section: Section, files: &[Artifact]) -> Result<SectionPreview> {
        use sequent_core::election_config::package_verify::Freshness;
        let mut preview = self.fake.preview(section, files).await?;
        let last = self
            .recorded
            .lock()
            .unwrap()
            .clone()
            .map(|into| (Ok(Freshness::AlreadyImported), into));
        if let Some(blocker) =
            crate::services::import::configuration_package_sections::admission_problem(
                last.as_ref().map(|(f, into)| (f.clone(), into.as_str())),
                DERIVED,
                self.format,
                1,
                self.by_this_run.load(Ordering::SeqCst),
            )
        {
            preview.blockers.insert(0, blocker);
        }
        Ok(preview)
    }
    async fn begin(&self, section: Section) -> Result<Option<String>> {
        self.fake.begin(section).await
    }
    async fn apply(
        &self,
        s: Section,
        f: &[Artifact],
        t: Option<&str>,
    ) -> Result<SectionSubmission> {
        let submission = self.fake.apply(s, f, t).await?;
        if self.concurrent_commit_at == Some(s) {
            *self.recorded.lock().unwrap() = Some(DERIVED.to_string());
        }
        if s == Section::ElectionEvent {
            // The event import records the package, and this run knows it did.
            *self.recorded.lock().unwrap() = Some(DERIVED.to_string());
            self.by_this_run.store(true, Ordering::SeqCst);
        }
        Ok(submission)
    }
    async fn submission_state(&self, t: &str) -> Result<TaskState> {
        self.fake.submission_state(t).await
    }
    async fn settle(&self, t: &str, ok: bool) -> Result<()> {
        self.fake.settle(t, ok).await
    }
}

fn applied_everything(target: &V2Admission) {
    *target.fake.applied.lock().unwrap() = Section::APPLY_ORDER.iter().copied().collect();
}

#[tokio::test]
async fn format_2_the_same_run_completes_after_its_own_event_import_records_the_package() {
    // run() re-previews the event section after applying it; that re-preview
    // sees the package recorded, by THIS run, and must converge.
    let recorded = Arc::new(Mutex::new(None));
    let target = V2Admission::new(recorded.clone());
    let record = run(
        &plan(),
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
        status(&record, Section::ElectionEvent),
        SectionStatus::Applied { .. }
    ));
    assert_eq!(recorded.lock().unwrap().as_deref(), Some(DERIVED));
}

#[tokio::test]
async fn format_2_a_fresh_replay_is_refused_before_any_write_preview_and_apply() {
    let recorded = Arc::new(Mutex::new(Some(DERIVED.to_string())));
    for mode in [ApplyMode::Preview, ApplyMode::Apply] {
        let target = V2Admission::new(recorded.clone());
        applied_everything(&target);
        let record = run(&plan(), "t1", mode, None, &target, &Saved::default())
            .await
            .unwrap();
        assert_eq!(record.outcome, Outcome::Refused, "{mode:?}");
        assert!(
            target.fake.submissions.lock().unwrap().is_empty(),
            "{mode:?}: nothing submitted"
        );
        let blocked = match status(&record, Section::TenantConfiguration) {
            SectionStatus::Blocked { preview } => preview.blockers[0].clone(),
            other => panic!("{mode:?}: {other:?}"),
        };
        assert!(
            blocked.contains("a format-2 package is imported exactly once"),
            "{blocked}"
        );
    }
}

#[tokio::test]
async fn format_2_a_retry_after_the_import_committed_is_refused_and_writes_nothing() {
    // An earlier run committed the event import and stopped before settling.
    let earlier_recorded = Arc::new(Mutex::new(None));
    let earlier = V2Admission::new(earlier_recorded.clone());
    let mut interrupted = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &earlier,
        &Saved::default(),
    )
    .await
    .unwrap();
    interrupt(&mut interrupted, Section::ElectionEvent);
    // The retry, resuming that record (choose_prior), is a new invocation.
    let retry = V2Admission::new(earlier_recorded.clone());
    applied_everything(&retry);
    retry
        .fake
        .tasks
        .lock()
        .unwrap()
        .insert("task-ElectionEvent".into(), TaskState::Interrupted);
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        Some(&interrupted),
        &retry,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Refused);
    assert!(
        retry.fake.submissions.lock().unwrap().is_empty(),
        "no new writes"
    );
}

#[tokio::test]
async fn format_2_an_import_committed_by_another_invocation_stops_this_run_before_its_event() {
    // Another invocation records the package while this one is applying its
    // tenant sections: the event section's re-preview refuses it.
    let recorded = Arc::new(Mutex::new(None));
    let mut target = V2Admission::new(recorded.clone());
    target.concurrent_commit_at = Some(Section::Trustees);
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(record.outcome, Outcome::Failed);
    assert!(!target
        .fake
        .submissions
        .lock()
        .unwrap()
        .contains(&Section::ElectionEvent));
    // It stops at the first re-preview after the other commit (here the
    // trustees section's own convergence check), never reaching the event.
    assert!(!matches!(
        status(&record, Section::ElectionEvent),
        SectionStatus::Applied { .. }
    ));
    let blocked_for_replay = Section::APPLY_ORDER
        .iter()
        .any(|s| match record.status(*s) {
            Some(SectionStatus::Blocked { preview }) => preview
                .blockers
                .iter()
                .any(|b| b.contains("a format-2 package is imported exactly once")),
            Some(SectionStatus::Failed { error, .. }) => {
                error.contains("a format-2 package is imported exactly once")
            }
            _ => false,
        });
    assert!(
        blocked_for_replay,
        "a section is blocked because the package was imported elsewhere"
    );
}

#[tokio::test]
async fn format_1_keeps_its_same_event_resume() {
    let recorded = Arc::new(Mutex::new(Some(DERIVED.to_string())));
    let mut target = V2Admission::new(recorded);
    target.format = sequent_core::election_config::manifest::ManifestFormat::V1;
    applied_everything(&target);
    let record = run(
        &plan(),
        "t1",
        ApplyMode::Apply,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_ne!(record.outcome, Outcome::Refused);
    assert!(target.fake.submissions.lock().unwrap().is_empty());
}

#[derive(Default)]
struct RetrySaved {
    records: Saved,
    requirements: Mutex<Vec<(String, Requirements)>>,
}

#[async_trait]
impl ProgressStore for RetrySaved {
    async fn save(&self, record: &ApplicationRecord) -> Result<()> {
        self.records.save(record).await
    }

    async fn remember_retry_requirements(
        &self,
        digest: &str,
        requirements: &Requirements,
    ) -> Result<()> {
        self.requirements
            .lock()
            .unwrap()
            .push((digest.into(), requirements.clone()));
        Ok(())
    }
}

#[tokio::test]
async fn a_refused_resume_preview_offers_original_requirements_without_changing_the_journal() {
    let archive = delivery_with_messaging(true);
    let mut original = legacy_requirements();
    original
        .sections
        .retain(|section| *section != Section::Trustees);
    original.sections.insert(4, Section::MessagingAccounts);
    let original_plan = plan_package(&archive, &original).unwrap();
    let altered = plan_package(
        &archive,
        &Requirements {
            sections: vec![Section::ElectionEvent],
            census: CensusRequirement::Optional,
        },
    )
    .unwrap();
    let mut target = Fake {
        operator: Some("authorized-operator-stamp".into()),
        managed_roster: Some(crate::services::managed_webauthn_roster::Binding {
            sha256: "a".repeat(64),
            generation: 1,
            required_approvals: 2,
        }),
        fail: Some(Section::ElectionEvent),
        ..Fake::default()
    };

    // First Apply confirms the exact choices and stops on ElectionEvent.
    let preview = run(
        &original_plan,
        "tenant",
        ApplyMode::Preview,
        None,
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    let prior = run(
        &original_plan,
        "tenant",
        ApplyMode::Apply,
        Some(&preview),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(prior.outcome, Outcome::Failed);
    assert!(prior.history_of(Section::MessagingAccounts).applied);
    let prior_copy = prior.clone();
    let submitted_before = target.submissions.lock().unwrap().clone();
    target.calls.lock().unwrap().clear();

    let store = RetrySaved::default();
    let error = run(
        &altered,
        "tenant",
        ApplyMode::Preview,
        Some(&prior),
        &target,
        &store,
    )
    .await
    .unwrap_err();
    assert!(error
        .to_string()
        .contains("This retry did not change the tenant"));
    assert_eq!(
        *store.requirements.lock().unwrap(),
        [(original_plan.package_sha256.clone(), original)]
    );
    assert!(store.records.0.lock().unwrap().is_empty()); // no usable Preview/Apply record
    assert!(target.calls.lock().unwrap().is_empty()); // no target reads or changes
    assert_eq!(prior, prior_copy);

    // Same choices may take a fresh Preview but don't start another Apply.
    let restored = run(
        &original_plan,
        "tenant",
        ApplyMode::Preview,
        Some(&prior),
        &target,
        &Saved::default(),
    )
    .await
    .unwrap();
    assert_eq!(restored.outcome, Outcome::Previewed);
    assert!(restored.history_of(Section::MessagingAccounts).applied);
    assert_eq!(*target.submissions.lock().unwrap(), submitted_before);

    for (plan, tenant, mode) in [
        (&altered, "other-tenant", ApplyMode::Preview),
        (&plan(), "tenant", ApplyMode::Preview),
        (&altered, "tenant", ApplyMode::Apply),
    ] {
        let denied = RetrySaved::default();
        assert!(run(plan, tenant, mode, Some(&prior), &target, &denied)
            .await
            .is_err());
        assert!(denied.requirements.lock().unwrap().is_empty());
    }
    let mut changed_coverage = original_plan.clone();
    changed_coverage.coverage.census = SectionState::Missing;
    let denied = RetrySaved::default();
    assert!(run(
        &changed_coverage,
        "tenant",
        ApplyMode::Preview,
        Some(&prior),
        &target,
        &denied
    )
    .await
    .is_err());
    assert!(denied.requirements.lock().unwrap().is_empty());
    target.managed_roster.as_mut().unwrap().generation = 2;
    let denied = RetrySaved::default();
    assert!(run(
        &altered,
        "tenant",
        ApplyMode::Preview,
        Some(&prior),
        &target,
        &denied
    )
    .await
    .is_err());
    assert!(denied.requirements.lock().unwrap().is_empty());
}
