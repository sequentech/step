// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Preview or apply a whole delivery to a tenant. Its record — every
//! section's preview, submission, task row and outcome — is the task row's
//! annotations, saved before and after each step.

use crate::postgres::configuration_packages;
use crate::postgres::document::get_document;
use crate::postgres::tasks_execution::{get_task_by_id_with_transaction, get_tasks_by_annotation};
use crate::postgres::tenant_reset::ApplicationClaim;
use crate::services::audit_log::AuditActor;
use crate::services::browser_package_policy::{admit_with_policy, BrowserPolicy};
use crate::services::database::get_hasura_pool;
use crate::services::documents::read_configuration_package;
use crate::services::import::configuration_package::tenant_setting;
use crate::services::import::configuration_package_apply::{
    plan_members, run, run_projects_only, same_coverage, select, ApplicationRecord, ApplyMode,
    Outcome, PackagePlan, ProgressStore, SectionStatus, APPLICATION_FORMAT,
};
use crate::services::import::configuration_package_demo_credentials::VerifiedDemoLoginAdmission;
use crate::services::import::configuration_package_messaging::PackageMessaging;
use crate::services::import::configuration_package_projects::{
    ConfirmedProjects, ProjectsChoice, ProjectsHistory, ProjectsOperator, ProjectsRecord,
    ProjectsStatus, ProjectsStop,
};
use crate::services::import::configuration_package_sections::{read_admin_rows, read_group_roles};
use crate::services::import::configuration_package_selection::Selection;
use crate::services::import::configuration_package_target::{
    derived_event_id, event_chains_problem, ApplyContext, PlatformTarget,
};
use crate::services::managed_webauthn_roster::Binding;
use crate::services::tasks_execution::update_with_annotations;
use crate::tasks::import_election_event::ImportElectionEventBody;
use crate::types::error::Result;
use crate::types::tasks::ETasksExecution;
use anyhow::{anyhow, Context};
use async_trait::async_trait;
use celery::error::TaskError;
use deadpool_postgres::Client as DbClient;
use sequent_core::election_config::demo_credentials::DEMO_LOGIN_VERIFIERS_MEMBER;
use sequent_core::election_config::encrypted_delivery::{
    is_encrypted_signed_delivery, MAX_SIGNED_DELIVERY_BYTES,
};
use sequent_core::election_config::manifest::{read_zip, ManifestFormat};
use sequent_core::election_config::package_contract::{Requirements, Section};
use sequent_core::election_config::package_verify::{Admission, Freshness};
use sequent_core::election_config::portable_messaging;
use sequent_core::election_config::tenant_package::TrusteePublic;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::hasura::extra::TasksExecutionStatus;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use tracing::instrument;

/// The annotation key a run records its package under, so a later run of the
/// same package on the same tenant finds it.
pub const PACKAGE_SHA256_KEY: &str = "packageSha256";
/// The uploaded document the run read the package from, as the server
/// received it: the reference a project plan takes an applied package's
/// schedule from (meta#15513). The plan re-verifies its bytes every time.
pub const DOCUMENT_ID_KEY: &str = "documentId";
pub const APPLICATION_KEY: &str = "application";
/// Set on the task row as soon as its run holds the claim, before anything
/// else: a redelivery that finds it knows the row is a live run's.
pub const CLAIMED_KEY: &str = "claimed";

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ApplyConfigurationPackageBody {
    pub tenant_id: String,
    pub document_id: String,
    pub mode: ApplyMode,
    /// What the operator previewed. Required for portal-managed Apply.
    #[serde(default)]
    pub preview_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub keep_messaging_providers: BTreeSet<String>,
    /// Present for password-encrypted delivery; only these exact authenticated,
    /// signed inner bytes may be previewed or applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted_payload_sha256: Option<String>,
    /// Server-stamped preview-specific digest of the verified operator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_preview_operator_binding: Option<String>,
    /// Stamped by Harvest from the tenant administrator's authenticated rights.
    #[serde(default)]
    pub portable_messaging_authorized: bool,
    /// What the delivery must contain; a required section that is absent
    /// refuses the application.
    #[serde(default)]
    pub requirements: Requirements,
    /// The event import's body as the server stamped it from the requesting
    /// administrator's token.
    pub event_import: ImportElectionEventBody,
    #[serde(default)]
    pub audit_actor: Option<AuditActor>,
    pub executed_by: String,
    /// Whether the operator chose to import the package's schedule into
    /// Projects. Not a requirement: absent means not chosen.
    #[serde(default)]
    pub projects: ProjectsChoice,
    /// Stamped by Harvest from the verified token, only when Projects were
    /// chosen and the token holds tenant-write and projects-manage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_operator: Option<ProjectsOperator>,
    /// The operator's explicit timezone for a new project, validated by
    /// Harvest; only with Import Projects. Bound to Apply via the Preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_timezone: Option<String>,
    /// The sections the operator chose to import. `None` (an older client)
    /// imports every section carried. When present, an Apply must confirm a
    /// Preview by the same operator with exactly this selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selection>,
}

const STORE_RETRY_REQUIREMENTS: &str = "UPDATE sequent_backend.tasks_execution t
             SET annotations = COALESCE(t.annotations, '{}'::jsonb) || $3::jsonb
             WHERE t.tenant_id=$1 AND t.id=$2 AND t.type='APPLY_CONFIGURATION_PACKAGE'
               AND t.execution_status='IN_PROGRESS'
               AND NOT (COALESCE(t.annotations, '{}'::jsonb) ?| ARRAY['application','previouslyApplied'])
               AND (NOT $4 OR EXISTS (
                   SELECT 1 FROM sequent_backend.configuration_package_staging s
                    WHERE s.tenant_id=$1 AND s.document_id=$5 AND s.uploaded_by=$6
               ))";

/// Saves the record on the task row, keeping it in progress until the run
/// ends, and keeps the run's claim.
struct TaskRowStore<'a> {
    task: TasksExecution,
    /// The document the run reads, from the request the server stamped.
    document_id: &'a str,
    claim: &'a deadpool_postgres::Transaction<'a>,
    logs: tokio::sync::Mutex<Option<serde_json::Value>>,
    retry_document: Option<RetryDocument<'a>>,
}

/// The typed reason the run's Projects step stopped it, if it did: an
/// unknown preview (nothing written) is never logged as an unconfirmed write.
fn projects_stop(record: &ApplicationRecord) -> Option<ProjectsStop> {
    record.projects.as_ref().and_then(ProjectsRecord::stop)
}

/// An outcome with a Projects stop's fixed code and wording (never the
/// recorded cause): what the task's log and its error detail say.
fn outcome_text(outcome: Outcome, stop: Option<ProjectsStop>) -> String {
    match stop {
        Some(stop) if outcome != Outcome::Running => {
            format!("{outcome:?} · Projects {}: {}", stop.code(), stop.detail())
        }
        _ => format!("{outcome:?}"),
    }
}

/// The task log line for a saved record.
fn outcome_log(record: &ApplicationRecord) -> String {
    outcome_text(record.outcome, projects_stop(record))
}

/// The task wrapper's error for a run that did not preview or apply.
fn terminal_error(outcome: Outcome, stop: Option<ProjectsStop>) -> anyhow::Error {
    anyhow!("configuration package {}", outcome_text(outcome, stop))
}

/// What a run's task row keeps with its record.
fn saved_annotations(record: &ApplicationRecord, document_id: &str) -> serde_json::Value {
    json!({
        PACKAGE_SHA256_KEY: record.package_sha256,
        CLAIMED_KEY: true,
        APPLICATION_KEY: record,
        DOCUMENT_ID_KEY: document_id,
    })
}

/// Identity of the authorized request, not the preceding operator. For
/// a protected document the hint can only be issued to its actual uploader.
struct RetryDocument<'a> {
    id: &'a str,
    actor: &'a str,
    protected: bool,
}

#[async_trait]
impl ProgressStore for TaskRowStore<'_> {
    async fn save(&self, record: &ApplicationRecord) -> anyhow::Result<()> {
        let status = match record.outcome {
            Outcome::Running => TasksExecutionStatus::IN_PROGRESS,
            Outcome::Previewed | Outcome::Applied => TasksExecutionStatus::SUCCESS,
            Outcome::Refused | Outcome::Failed | Outcome::Unknown => TasksExecutionStatus::FAILED,
        };
        let mut logs = self.logs.lock().await;
        let updated = serde_json::to_value(
            crate::services::serialize_tasks_logs::append_general_log(&logs, &outcome_log(record)),
        )?;
        update_with_annotations(
            &self.task.tenant_id,
            &self.task.id,
            status,
            updated.clone(),
            saved_annotations(record, self.document_id),
        )
        .await?;
        *logs = Some(updated);
        Ok(())
    }

    async fn remember_retry_requirements(
        &self,
        digest: &str,
        requirements: &Requirements,
    ) -> anyhow::Result<()> {
        let Some(document) = &self.retry_document else {
            return Ok(()); // not an admitted, signed Admin Portal Preview
        };
        let tenant = uuid::Uuid::parse_str(&self.task.tenant_id)?;
        let task = uuid::Uuid::parse_str(&self.task.id)?;
        let document_id = uuid::Uuid::parse_str(document.id)?;
        let hint = json!({
            "packageRetry": {
                "tenantId": tenant,
                "packageSha256": digest,
                "requirements": requirements,
            }
        });
        let db = get_hasura_pool().await.get().await?;
        // Do not index this hint as an application or modify a prior receipt.
        // The tenant claim is held; match the new task and its active status
        // atomically, and recheck the stage owner without reading credentials.
        db.execute(
            STORE_RETRY_REQUIREMENTS,
            &[
                &tenant,
                &task,
                &hint,
                &document.protected,
                &document_id,
                &document.actor,
            ],
        )
        .await?;
        Ok(())
    }

    /// The claim is the open transaction's lock: if its connection is gone,
    /// so is the claim, and the run must not decide anything more.
    async fn hold(&self) -> anyhow::Result<()> {
        self.claim
            .query_one("SELECT 1", &[])
            .await
            .map(|_| ())
            .context("the application lost its claim; stopping without further changes")
    }
}

/// The record a run resumes from: the current task's own when it has saved
/// one (a redelivery), otherwise the newest record of this package on this
/// tenant. A record that cannot be read stops the run rather than falling
/// back to an older one.
async fn prior_record(
    tenant_id: &str,
    package_sha256: &str,
    own_task: &str,
) -> anyhow::Result<Option<ApplicationRecord>> {
    let mut db: DbClient = get_hasura_pool().await.get().await?;
    let transaction = db.transaction().await?;
    let rows = get_tasks_by_annotation(
        &transaction,
        tenant_id,
        &ETasksExecution::APPLY_CONFIGURATION_PACKAGE.to_string(),
        PACKAGE_SHA256_KEY,
        package_sha256,
    )
    .await?;
    choose_prior(rows, own_task)
}

/// The record to resume from among the package's task rows, newest first:
/// the own row's when it has one, else the newest that has one.
fn choose_prior(
    rows: Vec<TasksExecution>,
    own_task: &str,
) -> anyhow::Result<Option<ApplicationRecord>> {
    let with_record: Vec<(String, serde_json::Value)> = rows
        .into_iter()
        .filter_map(|row| {
            let record = row.annotations.as_ref()?.get(APPLICATION_KEY)?.clone();
            Some((row.id, record))
        })
        .collect();
    let chosen = with_record
        .iter()
        .find(|(id, _)| id == own_task)
        .or_else(|| with_record.first());
    let Some((id, record)) = chosen else {
        return Ok(None);
    };
    serde_json::from_value(record.clone())
        .map(Some)
        .with_context(|| format!("the saved application of task {id} cannot be read"))
}

/// Only called for a verified package at the current import-chain head, under
/// both tenant locks. A committed event alone says nothing about completion
/// of the other sections. A more recent unfinished Apply that submitted
/// anything takes precedence; one refused or stopped before it submitted
/// does not. A `Skipped` section counts only where the selection the receipt
/// was applied under (stored, see [`applied_selection`]) opted out of a
/// section the package carries.
fn completed_application(
    rows: &[TasksExecution],
    tenant_id: &str,
    plan: &PackagePlan,
    binding: Option<&Binding>,
    imported_event: &str,
) -> anyhow::Result<Option<String>> {
    if imported_event != derived_event_id(tenant_id, &plan.package_sha256)
        || !plan.coverage.is_complete()
        || !plan.payloads.contains_key(&Section::ElectionEvent)
    {
        return Ok(None);
    }
    for row in rows {
        let annotations = row.annotations.as_ref();
        let Some(value) = annotations.and_then(|a| a.get(APPLICATION_KEY)) else {
            if annotations.is_some_and(|a| a.get("previouslyApplied").is_some()) {
                continue;
            }
            return Ok(None);
        };
        let record: ApplicationRecord = serde_json::from_value(value.clone())
            .with_context(|| format!("the saved application of task {} cannot be read", row.id))?;
        if record.mode == ApplyMode::Preview {
            continue;
        }
        // A later Apply that was refused, or stopped before it submitted,
        // settled or began anything, changed nothing: it never hides (or
        // poisons) an earlier successful receipt. One that submitted
        // anything, finished or not, does: the tenant may differ from the
        // receipt since.
        if record.outcome != Outcome::Applied && record.submitted_nothing() {
            continue;
        }
        // A Projects-only supplement that did not finish (refused at apply
        // after its rights, the plugin's state or the source changed, failed
        // or was stopped) applied no section: it never hides the original
        // receipt, so a freshly authorized Preview and retry can resume from
        // it, rather than being taken for an ordinary already-imported replay.
        if record.resumed_from.is_some()
            && !(row.execution_status == TasksExecutionStatus::SUCCESS.to_string()
                && record.outcome == Outcome::Applied)
        {
            continue;
        }
        let messaging = plan.payloads.contains_key(&Section::MessagingAccounts);
        // The selector the receipt's sections were applied under: its own,
        // or for a Projects-only supplement (whose sections are copied from
        // the application it resumed) that original's, as stored. Never this
        // request's selection or today's UI defaults.
        let applied_under = applied_selection(rows, &record, tenant_id);
        // Every section converged: a run that then stopped at its Projects
        // step counts, so that step can be resumed alone (never by
        // submitting or replaying a section).
        let finished = (row.execution_status == TasksExecutionStatus::SUCCESS.to_string()
            && record.outcome == Outcome::Applied)
            || (row.execution_status == TasksExecutionStatus::FAILED.to_string()
                && record.stopped_at_projects());
        let complete = row.tenant_id == tenant_id
            && row.task_type == ETasksExecution::APPLY_CONFIGURATION_PACKAGE.to_string()
            && finished
            && record.format == APPLICATION_FORMAT
            && record.mode == ApplyMode::Apply
            && record.tenant_id == tenant_id
            && record.package_sha256 == plan.package_sha256
            && record.managed_roster_binding.as_ref() == binding
            && (record.managed_requirements.as_ref() == Some(&plan.requirements)
                || (record.managed_requirements.is_none()
                    && binding.is_none()
                    && !messaging
                    && record.managed_preview_operator_binding.is_none()))
            && same_coverage(&record.coverage, &plan.coverage)
            && (!messaging
                || record
                    .messaging_plan_sha256
                    .as_deref()
                    .is_some_and(valid_plan_digest))
            && record.sections.iter().all(|section| {
                // A section this run does not import (not carried, or not
                // selected) asks nothing more of the receipt than that it
                // settled: not carried, opted out then, or converged. A
                // section this run selects is checked below.
                section.history.in_flight.is_none()
                    && (section.status != SectionStatus::Skipped
                        || explicitly_deselected(
                            applied_under.as_ref(),
                            &record.coverage,
                            section.section,
                        ))
                    && (plan.payloads.contains_key(&section.section)
                        || matches!(
                            section.status,
                            SectionStatus::NotIncluded
                                | SectionStatus::Skipped
                                | SectionStatus::Applied { .. }
                                | SectionStatus::Unchanged { .. }
                        ))
            })
            && plan.payloads.iter().all(|(key, files)| {
                let mut matching = record.sections.iter().filter(|s| s.section == *key);
                let Some(section) = matching.next() else {
                    return false;
                };
                matching.next().is_none()
                    && section
                        .members
                        .iter()
                        .eq(files.iter().map(|file| &file.name))
                    && matches!(
                        section.status,
                        SectionStatus::Applied { .. } | SectionStatus::Unchanged { .. }
                    )
            });
        return Ok(complete.then(|| row.id.clone()));
    }
    Ok(None)
}

/// The selection a record's sections were applied under, as stored: its own
/// for a whole application; for a Projects-only supplement (which copies the
/// sections of the application it resumed and records the new request's
/// selection only to bind its Preview) the stored selection of that
/// original, followed through earlier supplements. `None` when it cannot be
/// read from this tenant's rows: nothing is then taken as opted out.
/// `Some(None)` is an application that did not choose (it imported every
/// section carried).
fn applied_selection(
    rows: &[TasksExecution],
    record: &ApplicationRecord,
    tenant_id: &str,
) -> Option<Option<Selection>> {
    let mut current = record.clone();
    // A supplement names a receipt that existed before it: a short chain.
    for _ in 0..8 {
        let Some(original) = current.resumed_from.clone() else {
            return Some(current.selection);
        };
        let row = rows
            .iter()
            .find(|row| row.id == original && row.tenant_id == tenant_id)?;
        let earlier = row_record(row).ok().flatten()?;
        if earlier.mode != ApplyMode::Apply
            || earlier.tenant_id != record.tenant_id
            || earlier.package_sha256 != record.package_sha256
        {
            return None;
        }
        current = earlier;
    }
    None
}

/// A receipt's `Skipped` section is legitimate only when the selection it
/// was applied under explicitly left out a section the package carries.
fn explicitly_deselected(
    applied_under: Option<&Option<Selection>>,
    coverage: &sequent_core::election_config::package_contract::Coverage,
    section: Section,
) -> bool {
    applied_under
        .and_then(Option::as_ref)
        .is_some_and(|selection| !selection.includes(section))
        && matches!(
            coverage.sections.get(&section),
            Some(sequent_core::election_config::package_contract::SectionState::Present { .. })
        )
}

/// The election-event import task an unfinished application of this package
/// on this tenant began, when that application is the work to resume: the
/// run's own record (a redelivery of the same task) or else the newest
/// whole Apply that submitted anything (a later run recovering work its
/// stopped run abandoned; the caller holds the application claim, so that
/// run is not running). It qualifies only while it never finished: still
/// in progress, or with its event submission unsettled. Any finished
/// successful receipt of the package on the tenant means the event import
/// is settled history and nothing is adopted: a replay stays refused.
#[cfg(test)]
fn unfinished_event_submission(
    rows: &[TasksExecution],
    own_task: &str,
    tenant_id: &str,
    package_sha256: &str,
) -> anyhow::Result<Option<String>> {
    Ok(
        unfinished_event_application(rows, own_task, tenant_id, package_sha256)?
            .map(|(task, _)| task),
    )
}

/// That event import task together with the interrupted application's own
/// record, whose scope (see [`same_recovery_scope`]) a run adopting its
/// proof must repeat exactly.
fn unfinished_event_application(
    rows: &[TasksExecution],
    own_task: &str,
    tenant_id: &str,
    package_sha256: &str,
) -> anyhow::Result<Option<(String, ApplicationRecord)>> {
    let success = TasksExecutionStatus::SUCCESS.to_string();
    for row in rows {
        let Some(annotations) = row.annotations.as_ref() else {
            continue;
        };
        let applied = annotations
            .pointer("/application/mode")
            .and_then(|mode| mode.as_str())
            == Some("apply")
            && annotations
                .pointer("/application/outcome")
                .and_then(|outcome| outcome.as_str())
                == Some("applied");
        let reported = annotations
            .pointer("/previouslyApplied/mode")
            .and_then(|mode| mode.as_str())
            == Some("apply");
        if row.execution_status == success && (applied || reported) {
            return Ok(None);
        }
    }
    // A Preview's own record is not work to resume: it falls back to the
    // application it previews.
    let own = rows
        .iter()
        .find(|row| row.id == own_task)
        .map(row_record)
        .transpose()?
        .flatten()
        .filter(|record| record.mode == ApplyMode::Apply);
    let candidate = match own {
        Some(own) => Some(own),
        None => {
            let mut newest = None;
            for row in rows {
                let Some(record) = row_record(row)? else {
                    continue;
                };
                if record.mode == ApplyMode::Apply && !record.submitted_nothing() {
                    newest = Some(record);
                    break;
                }
            }
            newest
        }
    };
    let Some(record) = candidate else {
        return Ok(None);
    };
    if record.format != APPLICATION_FORMAT
        || record.mode != ApplyMode::Apply
        || record.tenant_id != tenant_id
        || record.package_sha256 != package_sha256
        || record.resumed_from.is_some()
    {
        return Ok(None);
    }
    let Some(event) = record
        .sections
        .iter()
        .find(|section| section.section == Section::ElectionEvent)
    else {
        return Ok(None);
    };
    if record.outcome != Outcome::Running && event.history.in_flight.is_none() {
        return Ok(None);
    }
    let task = event.history.in_flight.clone().or_else(|| {
        event
            .history
            .submissions
            .last()
            .and_then(|s| s.task_id.clone())
    });
    Ok(task.map(|task| (task, record)))
}

/// Whether this request asks exactly what the interrupted application
/// `record` was applying, so it may adopt that application's committed event
/// as its own: the same sections with the same carried members (a legacy
/// `None` selection, every section carried, equals an explicit selection of
/// every carried section; a section not carried is the same either way), the
/// census with the event and the same census coverage, the same recorded
/// requirements, and the same Projects choice and, when imported, timezone.
fn same_recovery_scope(
    record: &ApplicationRecord,
    plan: &PackagePlan,
    projects: ProjectsChoice,
    timezone: Option<&str>,
) -> bool {
    let mut recorded = std::collections::BTreeMap::new();
    for section in record.sections.iter().filter(|s| !s.members.is_empty()) {
        if recorded
            .insert(section.section, section.members.clone())
            .is_some()
        {
            return false;
        }
    }
    let requested: std::collections::BTreeMap<Section, Vec<String>> = plan
        .payloads
        .iter()
        .map(|(section, files)| (*section, files.iter().map(|f| f.name.clone()).collect()))
        .filter(|(_, members): &(Section, Vec<String>)| !members.is_empty())
        .collect();
    let (recorded_projects, recorded_timezone) = record
        .projects
        .as_ref()
        .map_or((ProjectsChoice::Skip, None), |p| {
            (p.choice, p.timezone.as_deref())
        });
    recorded == requested
        && same_coverage(&record.coverage, &plan.coverage)
        && record
            .managed_requirements
            .as_ref()
            .is_none_or(|requirements| requirements == &plan.requirements)
        && recorded_projects == projects
        && (projects == ProjectsChoice::Skip || recorded_timezone == timezone)
}

/// Durable proof, read under the application claim and the tenant's import
/// lock, that this package's official and companion events were committed by
/// the same unfinished application this run resumes (a redelivery killed
/// after the event import committed, or abandoned work recovered later): its
/// record names the event import task it began, that task is this tenant's
/// election-event import, and every chain the verified manifest's event
/// members were recorded on ends exactly at this package's revision, digest
/// and derived event, all of which exist. Then the run may converge that
/// application's sections by re-preview; nothing is submitted again for an
/// event whose preview has converged, and nothing is taken as succeeded.
async fn committed_by_unfinished_application(
    tx: &deadpool_postgres::Transaction<'_>,
    target: &PlatformTarget,
    plan: &PackagePlan,
    own_task: &str,
    event: &str,
) -> anyhow::Result<bool> {
    let ctx = &target.context;
    let Some(verified) =
        seeks_interrupted_event(ctx.verified.as_deref(), &ctx.tenant_id, plan, event)
    else {
        return Ok(false);
    };
    let rows = get_tasks_by_annotation(
        tx,
        &ctx.tenant_id,
        &ETasksExecution::APPLY_CONFIGURATION_PACKAGE.to_string(),
        PACKAGE_SHA256_KEY,
        &plan.package_sha256,
    )
    .await?;
    let Some((event_task, interrupted)) =
        unfinished_event_application(&rows, own_task, &ctx.tenant_id, &plan.package_sha256)?
    else {
        return Ok(false);
    };
    let Ok(task) = get_task_by_id_with_transaction(tx, &ctx.tenant_id, &event_task).await else {
        return Ok(false);
    };
    if task.tenant_id != ctx.tenant_id
        || task.task_type != ETasksExecution::IMPORT_ELECTION_EVENT.to_string()
    {
        return Ok(false);
    }
    if event_chains_problem(tx, &ctx.tenant_id, &plan.package_sha256, verified)
        .await?
        .is_some()
    {
        return Ok(false);
    }
    require_recovery_scope(
        &interrupted,
        &event_task,
        plan,
        ctx.projects,
        ctx.projects_timezone.as_deref(),
    )?;
    Ok(true)
}

/// The signed package when the committed `event` is this package's derived
/// event on the tenant, so an interrupted application that committed it must
/// be looked for. Deliberately NOT conditioned on this request selecting the
/// event: a
/// request that drops it (classic signed V1 admits the committed event
/// without the browser anti-replay rule) must still meet the interrupted
/// application and be refused by [`require_recovery_scope`], never pass as
/// a fresh subset whose Projects step reads "no event" as no schedule.
fn seeks_interrupted_event<'a>(
    verified: Option<&'a sequent_core::election_config::package_verify::VerifiedPackage>,
    tenant_id: &str,
    plan: &PackagePlan,
    event: &str,
) -> Option<&'a sequent_core::election_config::package_verify::VerifiedPackage> {
    verified.filter(|_| event == derived_event_id(tenant_id, &plan.package_sha256))
}

/// The proof is that application's: a request with other sections (the
/// event dropped included), census or Projects never inherits it (it would
/// apply what was never part of the interrupted application, or skip what
/// was). Refused before any section is previewed or submitted; that record
/// stays the newest.
fn require_recovery_scope(
    interrupted: &ApplicationRecord,
    event_task: &str,
    plan: &PackagePlan,
    projects: ProjectsChoice,
    timezone: Option<&str>,
) -> anyhow::Result<()> {
    if !same_recovery_scope(interrupted, plan, projects, timezone) {
        return Err(anyhow!(
            "this package's earlier application on this tenant was interrupted after its election event was imported (event import task {event_task}), with different selected sections, census, Projects choice or timezone than this request. Nothing was submitted. Preview and apply again with exactly that application's selection, Projects choice and timezone to finish it"
        ));
    }
    Ok(())
}

fn historical_outcome(mode: ApplyMode, format: ManifestFormat, browser_signed: bool) -> Outcome {
    match mode {
        ApplyMode::Preview => Outcome::Previewed,
        ApplyMode::Apply if format == ManifestFormat::V2 || browser_signed => Outcome::Refused,
        ApplyMode::Apply => Outcome::Applied,
    }
}

fn historical_annotations(
    digest: &str,
    original: &str,
    event: &str,
    mode: ApplyMode,
) -> serde_json::Value {
    json!({
        PACKAGE_SHA256_KEY: digest,
        CLAIMED_KEY: true,
        "previouslyApplied": { "taskId": original, "electionEventId": event, "mode": mode },
    })
}

/// A duplicate queue delivery can observe the terminal task while another
/// request is using the tenant. Its outcome belongs to the original delivery.
fn finished_delivery(task: &TasksExecution) -> Option<Outcome> {
    let annotations = task.annotations.as_ref()?;
    if let Some(receipt) = annotations.get("previouslyApplied") {
        return match (
            task.execution_status.as_str(),
            receipt.get("mode")?.as_str()?,
        ) {
            ("SUCCESS", "preview") => Some(Outcome::Previewed),
            ("SUCCESS", "apply") => Some(Outcome::Applied),
            // A replay refusal, or the report of an earlier application
            // whose Projects step is incomplete, for either mode.
            ("FAILED", "apply" | "preview") => Some(Outcome::Refused),
            _ => None,
        };
    }
    (task.execution_status == TasksExecutionStatus::SUCCESS.to_string()
        && annotations.pointer("/application/outcome")?.as_str()? == "applied")
        .then_some(Outcome::Applied)
}

/// What an earlier, converged application of the same package means for
/// this run.
#[derive(Debug)]
enum Completed {
    /// Report it; nothing is submitted.
    Historical(Outcome),
    /// Its sections stand; import only Projects, which this run chose and
    /// it did not settle. Bound to that receipt's task and record.
    Resume {
        task: String,
        record: Box<ApplicationRecord>,
    },
}

/// The record a task row saved.
fn row_record(row: &TasksExecution) -> anyhow::Result<Option<ApplicationRecord>> {
    row.annotations
        .as_ref()
        .and_then(|annotations| annotations.get(APPLICATION_KEY))
        .map(|value| {
            serde_json::from_value(value.clone())
                .with_context(|| format!("the saved application of task {} cannot be read", row.id))
        })
        .transpose()
}

/// The Projects history of the newest Apply that supplemented `original`
/// with Projects alone, if one did. Rows are newest first.
fn supplement_history(
    rows: &[TasksExecution],
    original: &str,
) -> anyhow::Result<Option<ProjectsHistory>> {
    for row in rows {
        let Some(record) = row_record(row)? else {
            continue;
        };
        if record.mode == ApplyMode::Apply && record.resumed_from.as_deref() == Some(original) {
            return Ok(record.projects.map(|projects| projects.history));
        }
    }
    Ok(None)
}

/// How an application's Projects step is incomplete, in the operator's
/// words, or `None` when it is settled or was never chosen. Records written
/// before Projects existed (no `projects`) chose none and are complete.
fn incomplete_projects(record: &ApplicationRecord) -> Option<&'static str> {
    let projects = record.projects.as_ref()?;
    if projects.history.in_flight {
        return Some("unsettled: a run was stopped while importing it");
    }
    if projects.choice != ProjectsChoice::Import || projects.status.settled() {
        return None;
    }
    Some(match projects.status {
        ProjectsStatus::Failed { .. } => "failed and was rolled back",
        ProjectsStatus::Unknown { .. } if !projects.write_unconfirmed() => {
            "not previewed: nothing was written to Projects"
        }
        ProjectsStatus::Unknown { .. } => "of unknown outcome",
        ProjectsStatus::Blocked { .. } | ProjectsStatus::NeedsTimezone { .. } => "refused",
        _ => "pending",
    })
}

/// What a confirmed Preview binds an opt-in Projects Apply to: a
/// successful Preview, written by the server, of exactly this tenant and
/// package, by the same authenticated operator, with Import Projects and the
/// same timezone decision, and of the same kind (a Projects-only supplement
/// of the same original receipt, or a whole application). `None` refuses.
fn confirmed_projects_preview(
    row: &TasksExecution,
    tenant_id: &str,
    package_sha256: &str,
    operator: Option<&str>,
    timezone: Option<&str>,
    resumed_from: Option<&str>,
) -> Option<ConfirmedProjects> {
    let operator = operator.filter(|operator| !operator.is_empty())?;
    if row.tenant_id != tenant_id
        || row.task_type != ETasksExecution::APPLY_CONFIGURATION_PACKAGE.to_string()
        || row.execution_status != TasksExecutionStatus::SUCCESS.to_string()
    {
        return None;
    }
    let record = row_record(row).ok().flatten()?;
    if record.format != APPLICATION_FORMAT
        || record.tenant_id != tenant_id
        || record.package_sha256 != package_sha256
        || record.mode != ApplyMode::Preview
        || record.outcome != Outcome::Previewed
        || record.resumed_from.as_deref() != resumed_from
    {
        return None;
    }
    let projects = record.projects?;
    if projects.choice != ProjectsChoice::Import
        || projects.operator.as_deref() != Some(operator)
        || projects.timezone.as_deref() != timezone
    {
        return None;
    }
    match projects.status {
        ProjectsStatus::Previewed { preview } => Some(ConfirmedProjects::Planned(preview.plugin())),
        ProjectsStatus::NoSchedule { .. } => Some(ConfirmedProjects::NoSchedule),
        _ => None,
    }
}

/// Whether the named Preview's server-written record chose Import Projects.
fn previewed_projects_import(row: &TasksExecution) -> bool {
    row_record(row)
        .ok()
        .flatten()
        .and_then(|record| record.projects)
        .is_some_and(|projects| projects.choice == ProjectsChoice::Import)
}

/// Whether a confirmed Preview chose Projects the way this Apply does: an
/// Apply never imports Projects its operator did not preview, nor skips
/// Projects they previewed. A record from before the choice existed chose
/// none.
fn confirms_projects_choice(row: &TasksExecution, choice: ProjectsChoice) -> bool {
    row_record(row).ok().flatten().is_some_and(|record| {
        record
            .projects
            .as_ref()
            .map_or(ProjectsChoice::Skip, |projects| projects.choice)
            == choice
    })
}

/// Whether a confirmed Preview selected exactly the sections this Apply
/// does: an explicit selection cannot change between Preview and Apply, and
/// an Apply without one never confirms a Preview that made one.
fn confirms_selection(row: &TasksExecution, selection: Option<&Selection>) -> bool {
    row_record(row)
        .ok()
        .flatten()
        .is_some_and(|record| record.selection.as_ref() == selection)
}

/// Whether the named Preview's server-written record made an explicit
/// selection. An Apply without one may not confirm it: dropping the
/// selection would import the sections its operator opted out of.
fn previewed_selection(row: &TasksExecution) -> bool {
    row_record(row)
        .ok()
        .flatten()
        .is_some_and(|record| record.selection.is_some())
}

/// Report the historical result without publishing another usable Preview or
/// submitting a section. Format 2 and security-key deliveries retain their
/// replay refusal, including the task's failure status. When this run chose
/// Projects and the earlier application did not settle them, it resumes at
/// Projects instead.
async fn report_completed_application(
    tx: &deadpool_postgres::Transaction<'_>,
    target: &PlatformTarget,
    plan: &PackagePlan,
    task: &TasksExecution,
    event: &str,
    mode: ApplyMode,
) -> anyhow::Result<Option<Completed>> {
    let ctx = &target.context;
    let package = ctx.verified.as_ref().context("missing verified package")?;
    let rows = get_tasks_by_annotation(
        tx,
        &ctx.tenant_id,
        &ETasksExecution::APPLY_CONFIGURATION_PACKAGE.to_string(),
        PACKAGE_SHA256_KEY,
        &plan.package_sha256,
    )
    .await?;
    if let Some(own) = row_record(task)? {
        // A redelivery settles its own unfinished application: a resumed
        // one goes on resuming from the same receipt.
        let Some(original) = own
            .resumed_from
            .filter(|_| ctx.projects == ProjectsChoice::Import)
        else {
            return Ok(None);
        };
        let mut record = rows
            .iter()
            .find(|row| row.id == original && row.tenant_id == ctx.tenant_id)
            .map(row_record)
            .transpose()?
            .flatten()
            .context("the application this run resumed is no longer recorded")?;
        // This task's own Projects history (a write it began before it was
        // stopped) goes on, so the redelivery settles it rather than
        // starting from the original's.
        if let Some(history) = own.projects.map(|projects| projects.history) {
            record
                .projects
                .get_or_insert_with(|| {
                    ProjectsRecord::new(ProjectsChoice::Skip, Default::default())
                })
                .history = history;
        }
        return Ok(Some(Completed::Resume {
            task: original,
            record: Box::new(record),
        }));
    }
    let Some(original) = completed_application(
        &rows,
        &ctx.tenant_id,
        plan,
        ctx.managed_roster_binding.as_ref(),
        event,
    )?
    else {
        return Ok(None);
    };
    let mut original_record = rows
        .iter()
        .find(|row| row.id == original)
        .map(row_record)
        .transpose()?
        .flatten()
        .context("the completed application's record is missing")?;
    // What a later, unfinished Projects-only supplement of it did (a write
    // it began and never settled is not lost with it).
    if let Some(history) = supplement_history(&rows, &original)? {
        original_record
            .projects
            .get_or_insert_with(|| ProjectsRecord::new(ProjectsChoice::Skip, Default::default()))
            .history = history;
    }
    if !original_record.projects_settled_for(ctx.projects) {
        return Ok(Some(Completed::Resume {
            task: original,
            record: Box::new(original_record),
        }));
    }
    crate::postgres::election_event::get_election_event_by_id(tx, &ctx.tenant_id, event)
        .await
        .context("the committed package destination could not be confirmed")?;
    // Opting out of Projects later never turns an application whose Projects
    // step failed, is pending or was stopped mid-write into a successful
    // receipt: the real, incomplete prior state is reported, and failed.
    if let Some(state) = incomplete_projects(&original_record) {
        let message = format!(
            "Task {original} applied every section of this package to election event {event}, but its Projects import is {state}. It is not reported as a successful application, and nothing was submitted. Preview with Import Projects to finish it."
        );
        let logs = crate::services::serialize_tasks_logs::append_general_log(&task.logs, &message);
        let mut annotations = historical_annotations(&plan.package_sha256, &original, event, mode);
        annotations["previouslyApplied"]["projectsIncomplete"] = json!(state);
        update_with_annotations(
            &ctx.tenant_id,
            &task.id,
            TasksExecutionStatus::FAILED,
            serde_json::to_value(logs)?,
            annotations,
        )
        .await?;
        return Ok(Some(Completed::Historical(Outcome::Refused)));
    }
    if plan.payloads.contains_key(&Section::MessagingAccounts) {
        target.require_portable_messaging_permissions().await?;
    }
    let outcome = historical_outcome(
        mode,
        package.manifest.format,
        sequent_core::election_config::webauthn_package::is_browser_verified(package),
    );
    let message = format!("Task {original} previously applied this package to election event {event}. No sections were submitted.");
    let logs = crate::services::serialize_tasks_logs::append_general_log(&task.logs, &message);
    let status = if outcome == Outcome::Refused {
        TasksExecutionStatus::FAILED
    } else {
        TasksExecutionStatus::SUCCESS
    };
    update_with_annotations(
        &ctx.tenant_id,
        &task.id,
        status,
        serde_json::to_value(logs)?,
        historical_annotations(&plan.package_sha256, &original, event, mode),
    )
    .await?;
    Ok(Some(Completed::Historical(outcome)))
}

/// A managed application names the exact successful preview it confirmed.
fn confirms_managed_preview(
    row: &TasksExecution,
    tenant_id: &str,
    package_sha256: &str,
    binding: Option<&Binding>,
    operator_binding: &str,
    plan: &crate::services::import::configuration_package_apply::PackagePlan,
) -> bool {
    if row.tenant_id != tenant_id
        || row.task_type != ETasksExecution::APPLY_CONFIGURATION_PACKAGE.to_string()
        || row.execution_status != TasksExecutionStatus::SUCCESS.to_string()
    {
        return false;
    }
    row.annotations
        .as_ref()
        .and_then(|annotations| annotations.get(APPLICATION_KEY))
        .and_then(|value| serde_json::from_value::<ApplicationRecord>(value.clone()).ok())
        .is_some_and(|record| {
            record.format
                == crate::services::import::configuration_package_apply::APPLICATION_FORMAT
                && record.tenant_id == tenant_id
                && record.package_sha256 == package_sha256
                && record.mode == ApplyMode::Preview
                && record.outcome == Outcome::Previewed
                && record.managed_roster_binding.as_ref() == binding
                && record.managed_preview_operator_binding.as_deref() == Some(operator_binding)
                && record.managed_requirements.as_ref() == Some(&plan.requirements)
                && same_coverage(&record.coverage, &plan.coverage)
        })
}

fn valid_plan_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn messaging_preview_digest(preview: &TasksExecution) -> Option<String> {
    preview
        .annotations
        .as_ref()?
        .get(APPLICATION_KEY)?
        .get("messagingPlanSha256")?
        .as_str()
        .filter(|sha| valid_plan_digest(sha))
        .map(str::to_owned)
}

/// A run that stopped before it held the claim: the row may be a live run's.
#[derive(Debug)]
struct Unclaimed(anyhow::Error);

impl std::fmt::Display for Unclaimed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#}", self.0)
    }
}

impl std::error::Error for Unclaimed {}

fn unclaimed(error: impl Into<anyhow::Error>) -> anyhow::Error {
    anyhow::Error::new(Unclaimed(error.into()))
}

/// Check claim and status in the same update as the failure. A competing
/// delivery may have claimed or finished this task since our lock attempt.
async fn fail_delivery(
    tx: &deadpool_postgres::Transaction<'_>,
    task: &TasksExecution,
    error: &anyhow::Error,
) -> anyhow::Result<u64> {
    let logs = crate::services::serialize_tasks_logs::append_general_log(
        &task.logs,
        &format!("Error applying the configuration package: {error:#}"),
    );
    Ok(tx.execute(
        "UPDATE sequent_backend.tasks_execution SET execution_status='FAILED', end_at=now(), logs=$3
         WHERE tenant_id=$1 AND id=$2 AND type='APPLY_CONFIGURATION_PACKAGE'
           AND execution_status='IN_PROGRESS'
           AND (NOT $4 OR NOT (COALESCE(annotations, '{}'::jsonb) ? $5))",
        &[
            &uuid::Uuid::parse_str(&task.tenant_id)?,
            &uuid::Uuid::parse_str(&task.id)?,
            &serde_json::to_value(logs)?,
            &error.is::<Unclaimed>(),
            &CLAIMED_KEY,
        ],
    ).await?)
}

/// The signed administrator roster the verified package carries, read from
/// the plan of everything it carries (before the operator's selection), so
/// demo verifiers are admitted against the authenticated roster even when
/// Administrators are not imported.
fn carried_admin_roster(carried: &PackagePlan) -> anyhow::Result<&[u8]> {
    carried
        .payloads
        .get(&Section::AdminAccounts)
        .and_then(|files| files.first())
        .map(|file| file.bytes.as_slice())
        .ok_or_else(|| anyhow!("signed demo verifiers require the signed administrator roster"))
}

/// A staged document ID is not a password-handling channel. Detect the actual
/// transfer bytes (not a caller filename) before ZIP parsing for both modes.
fn require_unwrapped_package(bytes: &[u8]) -> anyhow::Result<()> {
    if is_encrypted_signed_delivery(bytes) {
        return Err(anyhow!(
            "This document is an encrypted configuration package (.ezip), not a signed ZIP. Use Upload configuration package, select the original .ezip, and enter its password there before Preview or Apply. An existing document ID cannot unlock it."
        ));
    }
    Ok(())
}

async fn execute(
    body: &ApplyConfigurationPackageBody,
    task_execution: &TasksExecution,
) -> anyhow::Result<(Outcome, Option<ProjectsStop>)> {
    // The application's claim first: one package application per tenant at a
    // time, whatever the package. Held by an open transaction on a connection
    // of its own, so it ends with the run, or with the worker if that dies;
    // while it is held, an earlier submission still marked in progress cannot
    // be running any more. Checked again before every submission. Anything
    // that fails before it is held leaves the task row to its owner.
    let mut claim_db: DbClient = get_hasura_pool().await.get().await.map_err(unclaimed)?;
    let claim = claim_db.transaction().await.map_err(unclaimed)?;
    match crate::postgres::tenant_reset::claim_application(&claim, &body.tenant_id)
        .await
        .map_err(unclaimed)?
    {
        ApplicationClaim::Claimed => {}
        ApplicationClaim::Busy => {
            return Err(unclaimed(anyhow!(
                "another configuration package application on this tenant is running; wait for it to finish"
            )));
        }
        // Queued behind a reset's claim: the reset deletes what this would
        // read and change.
        ApplicationClaim::Resetting => {
            return Err(anyhow!(
                "the tenant is being reset; apply the package again once the reset has finished"
            ));
        }
    }
    // What a reset returns the tenant to, if its upload did not record it:
    // without it, this import could never be undone. Only on Apply: a
    // Preview changes nothing, and a later setting change must be kept.
    if body.mode == ApplyMode::Apply && crate::services::tenant_reset::enabled() {
        crate::services::tenant_reset::ensure_baseline(&body.tenant_id, Some(&task_execution.id))
            .await
            .context("recording the tenant's reset baseline")?;
    }
    let task_execution =
        get_task_by_id_with_transaction(&claim, &body.tenant_id, &task_execution.id)
            .await
            .map_err(unclaimed)?;
    // Leave a finished task's successful receipt or replay explanation intact.
    // Failed and unfinished applications still use the existing exact retry path.
    if let Some(outcome) = finished_delivery(&task_execution) {
        // The original delivery's outcome: no Projects step ran here.
        return Ok((outcome, None));
    }
    let mut annotations = task_execution
        .annotations
        .clone()
        .unwrap_or_else(|| json!({}));
    annotations[CLAIMED_KEY] = json!(true);
    update_with_annotations(
        &task_execution.tenant_id,
        &task_execution.id,
        TasksExecutionStatus::IN_PROGRESS,
        task_execution.logs.clone().unwrap_or(json!([])),
        annotations,
    )
    .await?;

    let mut db: DbClient = get_hasura_pool().await.get().await?;
    let transaction = db.transaction().await?;
    let document = get_document(&transaction, &body.tenant_id, None, &body.document_id)
        .await?
        .ok_or_else(|| anyhow!("document {} not found", body.document_id))?;
    if body.encrypted_payload_sha256.is_some()
        && document
            .size
            .is_some_and(|size| size > MAX_SIGNED_DELIVERY_BYTES as i64)
    {
        return Err(anyhow!("decrypted signed package exceeds the size limit"));
    }
    let (file, protected_stage) =
        read_configuration_package(&transaction, &body.tenant_id, &document).await?;
    if body.encrypted_payload_sha256.is_some()
        && file.as_file().metadata()?.len() > MAX_SIGNED_DELIVERY_BYTES as u64
    {
        return Err(anyhow!("decrypted signed package exceeds the size limit"));
    }
    let bytes = std::fs::read(file.path()).context("could not read the package")?;
    require_unwrapped_package(&bytes)?;
    // Verified against the tenant's signing trust. Its freshness against the
    // tenant's imports is the target's to check, before each section.
    configuration_packages::lock_imports(&transaction, &body.tenant_id).await?;
    let package_sha256 = format!("{:x}", Sha256::digest(&bytes));
    if let Some(expected) = body.encrypted_payload_sha256.as_deref() {
        if !package_sha256.eq_ignore_ascii_case(expected) {
            return Err(anyhow!(
                "configuration package bytes do not match the authenticated encrypted delivery"
            ));
        }
    }
    let policy = BrowserPolicy::load_with_db(&transaction, &body.tenant_id).await;
    let setting = tenant_setting(&transaction, &body.tenant_id).await?;
    let lists = configuration_packages::revocation_lists(&transaction, &body.tenant_id).await?;
    let (mut members, signed_package, verified) =
        // Revalidated against the tenant's current policy immediately
        // before any section applies: a policy changed since preview refuses.
        match admit_with_policy(&bytes, setting.as_ref(), &body.tenant_id, lists, chrono::Utc::now(), &policy) {
            Ok(Admission::Unsigned) if body.encrypted_payload_sha256.is_some() => {
                return Err(anyhow!("an encrypted configuration package must be signed"));
            }
            Ok(Admission::Unsigned) => (
                read_zip(&bytes, "package").map_err(|p| anyhow!("{p}"))?,
                None,
                None,
            ),
            Ok(Admission::Verified(verified)) => (
                verified.members.clone(),
                Some(bytes.clone()),
                Some(std::sync::Arc::new(*verified)),
            ),
            Err(report) => {
                return Err(anyhow::Error::new(
                    sequent_core::election_config::Rejected::new("configuration package", report),
                ))
            }
        };
    let imported_event = if let Some(package) = &verified {
        let last = configuration_packages::last_import_with_event(
            &transaction,
            &body.tenant_id,
            &package.manifest.configuration.external_id,
        )
        .await?;
        match crate::services::browser_package_policy::freshness(
            package,
            last.as_ref().map(|(head, _)| head),
        )
        .map_err(|problem| anyhow!("{problem}"))?
        {
            Freshness::New => None,
            Freshness::AlreadyImported => {
                let (head, event) =
                    last.context("the committed configuration revision is missing")?;
                anyhow::ensure!(
                    head.revision == package.manifest.configuration.revision,
                    "the committed configuration revision conflicts with the signed manifest"
                );
                Some(event)
            }
        }
    } else {
        None
    };
    if !protected_stage
        && members
            .iter()
            .any(|member| member.name == DEMO_LOGIN_VERIFIERS_MEMBER)
    {
        return Err(anyhow!(
            "upload this delivery using protected configuration package staging"
        ));
    }
    let demo_login = VerifiedDemoLoginAdmission::take_member(
        &mut members,
        verified.as_deref(),
        &body.tenant_id,
        &policy,
        body.event_import.privileges,
    )?
    .map(std::sync::Arc::new);
    let carried = plan_members(&members, package_sha256.clone(), &body.requirements)?;
    // Signed demo verifiers are checked against the signed, authenticated
    // administrator roster the package carries, whether or not the operator
    // imports Administrators: deselecting that section skips its mutation,
    // never this admission check.
    if let Some(admitted) = &demo_login {
        admitted.verify_roster(&read_admin_rows(carried_admin_roster(&carried)?)?)?;
    }
    // Unselected sections leave the plan here, before anything (trustee
    // names, messaging) is derived from it.
    let plan = select(carried, body.selection.as_ref());
    // Seeding demo logins is part of applying Administrators alone: a run
    // that skips them keeps no verifier to write with.
    let demo_login = demo_login.filter(|_| plan.payloads.contains_key(&Section::AdminAccounts));
    let portable_accounts = plan.payloads.get(&Section::MessagingAccounts).map(|files| {
        if verified.as_ref().is_none_or(|package| {
            package.manifest.content.ballot_design_digest_algorithm
                != sequent_core::election_config::design::DesignDigestAlgorithm::V2
        }) || !plan.payloads.contains_key(&Section::ElectionEvent) {
            return Err(anyhow!("portable messaging accounts require a verified V2 package with an election event"));
        }
        if !body.portable_messaging_authorized {
            return Err(anyhow!("previewing or provisioning package messaging accounts needs tenant messaging-account-read, messaging-account-write and messaging-config-write"));
        }
        let [file] = files.as_slice() else {
            return Err(anyhow!("the signed package must carry exactly one portable messaging accounts member"));
        };
        portable_messaging::parse(&file.bytes).map_err(|_| anyhow!("invalid portable messaging accounts in the signed package"))
    }).transpose()?;
    // An explicit selection is bound to its operator's own Preview.
    let needs_operator = policy.managed_binding().is_some()
        || portable_accounts.is_some()
        || body.selection.is_some();
    let operator_binding = needs_operator.then(|| {
        body.managed_preview_operator_binding.as_deref().filter(|stamp| {
            valid_plan_digest(stamp)
        }).ok_or_else(|| anyhow!("sign in to this tenant's Admin Portal to preview or apply the signed delivery"))
    }).transpose()?;
    // The event importer atomically persists the authoritative chain anchor.
    // Without that section this application could mutate tenant state without
    // ever recording the browser manifest, allowing a later replay.
    if verified.as_ref().is_some_and(|package| {
        sequent_core::election_config::webauthn_package::is_browser_verified(package)
    }) && !plan.payloads.contains_key(&Section::ElectionEvent)
    {
        return Err(anyhow!("a security-key package must include an applicable election event so its revision is recorded"));
    }
    let package_groups: BTreeSet<String> = match plan.payloads.get(&Section::RolePermissions) {
        Some(files) => files
            .iter()
            .map(|f| read_group_roles(&f.bytes))
            .collect::<anyhow::Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .map(|row| row.group)
            .collect(),
        None => BTreeSet::new(),
    };
    let package_trustees: BTreeSet<String> = match plan.payloads.get(&Section::Trustees) {
        Some(files) => files
            .iter()
            .map(|f| serde_json::from_slice::<Vec<TrusteePublic>>(&f.bytes))
            .collect::<std::result::Result<Vec<_>, _>>()
            .context("the trustees file is not the public trustee list")?
            .into_iter()
            .flatten()
            .map(|t| t.name)
            .collect(),
        None => BTreeSet::new(),
    };
    let mut target = PlatformTarget {
        event_imported_by_this_run: Default::default(),
        context: ApplyContext {
            tenant_id: body.tenant_id.clone(),
            executed_by: body.executed_by.clone(),
            audit_actor: body.audit_actor.clone(),
            event_import: body.event_import.clone(),
            package_sha256: package_sha256.clone(),
            signed_package,
            protected_document_id: protected_stage.then(|| body.document_id.clone()),
            managed_roster_binding: policy.managed_binding().cloned(),
            managed_preview_operator_binding: operator_binding.map(str::to_owned),
            package_groups,
            package_trustees,
            verified,
            demo_login,
            package_messaging: None,
            projects: body.projects,
            // Only ever the operator Harvest stamped for this same tenant.
            projects_operator: body
                .projects_operator
                .clone()
                .filter(|_| body.projects == ProjectsChoice::Import),
            projects_timezone: body
                .projects_timezone
                .clone()
                .filter(|_| body.projects == ProjectsChoice::Import),
            // Set below from the confirmed Preview, for an opt-in Apply.
            projects_confirmed: None,
            selection: body.selection.clone(),
        },
    };
    let mut resume = None;
    if let Some(event) = &imported_event {
        match report_completed_application(
            &transaction,
            &target,
            &plan,
            &task_execution,
            event,
            body.mode,
        )
        .await?
        {
            // A report of an earlier application: no Projects step ran here.
            Some(Completed::Historical(outcome)) => return Ok((outcome, None)),
            Some(Completed::Resume { task, record }) => resume = Some((task, record)),
            None => {
                // Not a finished receipt. If the event was committed by
                // this same unfinished application (killed after the event
                // import, or after Projects, before its receipt), its own
                // run converges by re-preview instead of being refused as
                // a replay; otherwise the replay refusal stands.
                if committed_by_unfinished_application(
                    &transaction,
                    &target,
                    &plan,
                    &task_execution.id,
                    event,
                )
                .await?
                {
                    target
                        .event_imported_by_this_run
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
        }
    }
    let mut confirmed_messaging = None;
    if let (ApplyMode::Apply, Some(operator_binding)) = (body.mode, operator_binding) {
        let refuse = || {
            anyhow!("confirm your successful preview of this package under the current receiver policy before applying")
        };
        let preview_id = body.preview_task_id.as_deref().ok_or_else(refuse)?;
        let preview = get_task_by_id_with_transaction(&transaction, &body.tenant_id, preview_id)
            .await
            .map_err(|_| refuse())?;
        let canonical_tenant =
            sequent_core::services::uuid_validation::parse_uuid_v4(&body.tenant_id)?.to_string();
        if !confirms_managed_preview(
            &preview,
            &canonical_tenant,
            &package_sha256,
            policy.managed_binding(),
            operator_binding,
            &plan,
        ) || !confirms_projects_choice(&preview, body.projects)
            || !confirms_selection(&preview, body.selection.as_ref())
        {
            return Err(refuse());
        }
        if portable_accounts.is_some() {
            confirmed_messaging = Some(messaging_preview_digest(&preview).ok_or_else(refuse)?);
        }
    }
    // An Apply naming a Preview that chose sections cannot quietly widen
    // them by omitting its own selection (then no operator binding is
    // required above). A legacy Preview without a record keeps working.
    if let (ApplyMode::Apply, None, Some(preview_id)) = (
        body.mode,
        body.selection.as_ref(),
        body.preview_task_id.as_deref(),
    ) {
        let preview =
            get_task_by_id_with_transaction(&transaction, &body.tenant_id, preview_id).await;
        if preview.as_ref().is_ok_and(previewed_selection) {
            return Err(anyhow!(
                "confirm your successful preview of this package with the same selected sections before applying"
            ));
        }
    }
    // Projects, for every Apply whatever the package's own proofs: an
    // opt-in Apply (a whole one, a legacy-signed one or a Projects-only
    // supplement) needs its operator's fresh successful Preview; an Apply
    // naming a Preview that chose Import Projects cannot quietly skip them.
    // An older or CLI client sending neither is untouched.
    if body.mode == ApplyMode::Apply
        && (body.projects == ProjectsChoice::Import || body.preview_task_id.is_some())
    {
        let refuse = || {
            anyhow!("confirm your successful Preview of this package with the same Import Projects choice and timezone before applying")
        };
        let preview_id = body.preview_task_id.as_deref().ok_or_else(refuse)?;
        let preview =
            get_task_by_id_with_transaction(&transaction, &body.tenant_id, preview_id).await;
        if body.projects == ProjectsChoice::Skip {
            // Only a Preview that chose Import Projects refuses a Skip; a
            // legacy or historical Preview without a record keeps working.
            if preview.as_ref().is_ok_and(previewed_projects_import) {
                return Err(refuse());
            }
        } else {
            let preview = preview.map_err(|_| refuse())?;
            let canonical_tenant =
                sequent_core::services::uuid_validation::parse_uuid_v4(&body.tenant_id)?
                    .to_string();
            let context = &target.context;
            let confirmed = confirmed_projects_preview(
                &preview,
                &canonical_tenant,
                &package_sha256,
                context
                    .projects_operator
                    .as_ref()
                    .map(|operator| operator.user_id.as_str()),
                context.projects_timezone.as_deref(),
                resume.as_ref().map(|(original, _)| original.as_str()),
            )
            .ok_or_else(refuse)?;
            target.context.projects_confirmed = Some(confirmed);
        }
    }
    target.context.package_messaging = portable_accounts
        .map(|definitions| {
            // Delivered AWS key pairs live in the vault under the protected
            // staging document only; an ordinary document carries none.
            let staged_document = if protected_stage {
                Some(uuid::Uuid::parse_str(&body.document_id)?)
            } else {
                None
            };
            // What the package says its accounts were checked for: taken
            // as checked here, without asking a provider.
            let declared =
                crate::services::import::configuration_package_messaging::declared_languages(
                    &definitions,
                    plan.payloads
                        .get(&Section::ElectionEvent)
                        .and_then(|files| files.first())
                        .map(|file| file.bytes.as_slice()),
                    &plan
                        .payloads
                        .get(&Section::MessageTemplates)
                        .and_then(|files| files.first())
                        .and_then(|file| {
                            sequent_core::election_config::package_templates::read(&file.bytes).ok()
                        })
                        .map(|templates| {
                            sequent_core::election_config::package_templates::notice_languages(
                                &templates,
                            )
                        })
                        .unwrap_or_default(),
                );
            Ok::<_, anyhow::Error>(std::sync::Arc::new(
                PackageMessaging::new(
                    sequent_core::services::uuid_validation::parse_uuid_v4(&body.tenant_id)?,
                    package_sha256.clone(),
                    definitions,
                    confirmed_messaging,
                    staged_document,
                    // Harvest sets this from the verified JWT (audit::actor), never
                    // from the request body: staged credentials need their uploader.
                    body.audit_actor
                        .as_ref()
                        .and_then(|actor| actor.user_id.clone()),
                    &declared,
                )
                .with_confirmed_providers(body.keep_messaging_providers.clone()),
            ))
        })
        .transpose()?;
    transaction.commit().await?;
    let prior = prior_record(&body.tenant_id, &package_sha256, &task_execution.id).await?;
    let store = TaskRowStore {
        task: task_execution.clone(),
        document_id: &body.document_id,
        claim: &claim,
        logs: tokio::sync::Mutex::new(task_execution.logs.clone()),
        retry_document: body
            .audit_actor
            .as_ref()
            .and_then(|actor| actor.user_id.as_deref())
            .filter(|actor| {
                !actor.is_empty()
                    && body.mode == ApplyMode::Preview
                    && operator_binding.is_some()
                    && target.context.verified.is_some()
            })
            .map(|actor| RetryDocument {
                id: &body.document_id,
                actor,
                protected: protected_stage,
            }),
    };
    let record = match &resume {
        // Its sections stand as that receipt recorded them; only Projects
        // are previewed or imported, for this tenant and verified package.
        Some((original, record)) => {
            run_projects_only(
                &plan,
                &body.tenant_id,
                body.mode,
                original,
                record,
                &target,
                &store,
            )
            .await
        }
        None => {
            run(
                &plan,
                &body.tenant_id,
                body.mode,
                prior.as_ref(),
                &target,
                &store,
            )
            .await
        }
    };
    drop(store);
    claim.rollback().await?;
    record.map(|record| (record.outcome, projects_stop(&record)))
}

#[instrument(err, skip(body))]
#[wrap_map_err::wrap_map_err(TaskError)]
// Never retried by the queue: a run that stops is resumed by an operator
// running it again, which settles what the last one left first.
#[celery::task(max_retries = 0)]
pub async fn apply_configuration_package(
    body: ApplyConfigurationPackageBody,
    task_execution: TasksExecution,
) -> Result<()> {
    match execute(&body, &task_execution).await {
        Ok((outcome, stop)) => match outcome {
            Outcome::Previewed | Outcome::Applied => Ok(()),
            outcome => Err(terminal_error(outcome, stop).into()),
        },
        Err(error) => {
            let mut db: DbClient = get_hasura_pool()
                .await
                .get()
                .await
                .context("opening the task failure transaction")?;
            let tx = db.transaction().await?;
            fail_delivery(&tx, &task_execution, &error).await?;
            tx.commit().await?;
            Err(error.into())
        }
    }
}

#[cfg(test)]
#[path = "../../tests/support/schema.rs"]
mod apply_test_schema;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::postgres::trustee::{get_all_trustees, insert_trustee};
    use crate::services::import::configuration_package_apply::{ApplyMode, Outcome};
    use crate::services::import::configuration_package_projects::ProjectsStep;
    use sequent_core::election_config::package_contract::Coverage;
    use std::collections::BTreeMap;

    #[test]
    fn existing_document_id_rejects_encrypted_transfer_before_zip_for_preview_and_apply() {
        use sequent_core::election_config::archive::{zip, Artifact};
        use sequent_core::election_config::encrypted_delivery::{
            decrypt_signed_delivery, encrypt_signed_delivery,
        };
        let inner = zip(&[Artifact {
            name: "sample.txt".into(),
            bytes: b"demo".to_vec(),
        }])
        .unwrap();
        let wire = encrypt_signed_delivery(&inner, "synthetic test passphrase").unwrap();
        let error = require_unwrapped_package(&wire).unwrap_err().to_string();
        assert!(
            error.contains("Upload configuration package")
                && error.contains("existing document ID")
        );
        assert!(
            !error.contains("central directory") && !error.contains("synthetic test passphrase")
        );
        let unlocked = decrypt_signed_delivery(&wire, "synthetic test passphrase").unwrap();
        assert_eq!(unlocked, inner);
        require_unwrapped_package(&unlocked).unwrap(); // normal admission performs the signature check
    }

    #[test]
    fn demo_verifiers_see_the_signed_roster_even_when_administrators_are_not_imported() {
        use sequent_core::election_config::archive::{zip, Artifact, ADMIN_PORTAL_MEMBER};
        let roster = b"username,group\nada,admins\n".to_vec();
        let portal = zip(&[
            Artifact {
                name: sequent_core::election_config::package_contract::ADMIN_USERS_MEMBER.into(),
                bytes: roster.clone(),
            },
            Artifact {
                name: "trustees_public.json".into(),
                bytes: b"[]".to_vec(),
            },
        ])
        .unwrap();
        let members = [Artifact {
            name: ADMIN_PORTAL_MEMBER.into(),
            bytes: portal,
        }];
        let carried = plan_members(&members, "p".into(), &Requirements::default()).unwrap();
        let selection = Selection::parse(&["trustees"]).unwrap();
        let imported = select(carried.clone(), Some(&selection));
        // Not imported: the mutation leaves the plan...
        assert!(!imported.payloads.contains_key(&Section::AdminAccounts));
        assert!(carried_admin_roster(&imported).is_err());
        // ...while admission still reads the exact signed roster bytes.
        assert_eq!(carried_admin_roster(&carried).unwrap(), roster.as_slice());
        // A package without a roster still refuses signed verifiers.
        let mut without = carried.clone();
        without.payloads.remove(&Section::AdminAccounts);
        assert!(carried_admin_roster(&without).is_err());
    }

    fn row(id: &str, record: Option<&ApplicationRecord>) -> TasksExecution {
        serde_json::from_value(json!({
            "id": id, "tenant_id": "t", "name": "Apply", "task_type": "APPLY_CONFIGURATION_PACKAGE",
            "execution_status": "SUCCESS", "executed_by_user": "ada",
            "created_at": "2026-10-25T00:00:00Z",
            "annotations": record.map(|r| json!({APPLICATION_KEY: r})),
        }))
        .unwrap()
    }

    #[test]
    fn a_run_keeps_the_document_it_read_with_its_record() {
        let applied = record(Outcome::Applied);
        let saved = saved_annotations(&applied, "document-1");
        assert_eq!(saved[DOCUMENT_ID_KEY], json!("document-1"));
        assert_eq!(saved[PACKAGE_SHA256_KEY], json!(applied.package_sha256));
        assert_eq!(saved[APPLICATION_KEY]["outcome"], json!("applied"));
        assert_eq!(saved[CLAIMED_KEY], json!(true));
    }

    fn record(outcome: Outcome) -> ApplicationRecord {
        ApplicationRecord {
            format: "sequent.package-application/1".into(),
            tenant_id: "t".into(),
            package_sha256: "p".into(),
            managed_roster_binding: None,
            managed_preview_operator_binding: None,
            managed_requirements: None,
            messaging_plan_sha256: None,
            selection: None,
            mode: ApplyMode::Apply,
            coverage: Coverage {
                members: vec![],
                sections: BTreeMap::new(),
                census: sequent_core::election_config::package_contract::SectionState::NotIncluded,
            },
            sections: vec![],
            outcome,
            projects: None,
            resumed_from: None,
        }
    }

    #[test]
    fn the_task_log_names_a_projects_stop_without_its_cause() {
        let mut stopped = record(Outcome::Unknown);
        // A write begun (its marker saved first) whose result is unknown.
        let mut projects = ProjectsRecord::new(
            ProjectsChoice::Import,
            ProjectsHistory {
                in_flight: true,
                ..ProjectsHistory::default()
            },
        );
        projects.status = ProjectsStatus::Unknown {
            error: "db-host:5432 refused".into(),
            step: Some(ProjectsStep::Write),
        };
        stopped.projects = Some(projects);
        let line = outcome_log(&stopped);
        assert!(line.starts_with("Unknown · "), "{line}");
        assert!(line.contains("not-confirmed"), "{line}");
        assert!(line.contains("not known"), "{line}");
        assert!(!line.contains("db-host"), "{line}");
        // The task wrapper's error carries the same fixed reason.
        assert_eq!(
            terminal_error(Outcome::Unknown, projects_stop(&stopped)).to_string(),
            format!("configuration package {line}"),
        );
        // No Projects stop: the outcome alone, as before.
        assert_eq!(outcome_log(&record(Outcome::Failed)), "Failed");
        assert_eq!(
            terminal_error(Outcome::Failed, None).to_string(),
            "configuration package Failed"
        );
    }

    /// A read-only Projects preview that stopped on an internal error, in a
    /// Preview or in an Apply's preflight: nothing was written, so the log
    /// never says the import may have been saved.
    #[test]
    fn an_unknown_projects_preview_is_logged_as_not_previewed_not_as_maybe_saved() {
        let preview_unknown = |mode: ApplyMode, step: Option<ProjectsStep>| {
            let mut stopped = record(Outcome::Unknown);
            stopped.mode = mode;
            let mut projects =
                ProjectsRecord::new(ProjectsChoice::Import, ProjectsHistory::default());
            projects.status = ProjectsStatus::Unknown {
                error: "db-host:5432 refused".into(),
                step,
            };
            stopped.projects = Some(projects);
            stopped
        };
        // Recorded at the preview step, or (a record from before the step
        // was recorded) with no write marker: the mode does not decide.
        for mode in [ApplyMode::Preview, ApplyMode::Apply] {
            for step in [Some(ProjectsStep::Preview), None] {
                let stopped = preview_unknown(mode, step);
                assert_eq!(projects_stop(&stopped), Some(ProjectsStop::NotPreviewed));
                let line = outcome_log(&stopped);
                assert!(line.contains("not-previewed"), "{line}");
                assert!(line.contains("wrote nothing"), "{line}");
                assert!(!line.contains("not-confirmed"), "{line}");
                assert!(!line.contains("saved"), "{line}");
                assert!(!line.contains("db-host"), "{line}");
                assert_eq!(
                    terminal_error(Outcome::Unknown, projects_stop(&stopped)).to_string(),
                    format!("configuration package {line}"),
                );
                // It submitted nothing: an earlier receipt stays the receipt.
                assert!(stopped.submitted_nothing(), "{mode:?} {step:?}");
            }
        }
        // A record from before the step was recorded, with its write marker
        // still set: a write may have happened, so it is not confirmed.
        let mut legacy_write = preview_unknown(ApplyMode::Apply, None);
        legacy_write.projects.as_mut().unwrap().history.in_flight = true;
        assert_eq!(
            projects_stop(&legacy_write),
            Some(ProjectsStop::NotConfirmed)
        );
        assert!(!legacy_write.submitted_nothing());
        // An unknown write is never taken for a preview, marker or not.
        let mut write = preview_unknown(ApplyMode::Apply, Some(ProjectsStep::Write));
        assert_eq!(projects_stop(&write), Some(ProjectsStop::NotConfirmed));
        assert!(!write.submitted_nothing());
        write.projects.as_mut().unwrap().history.in_flight = true;
        assert_eq!(projects_stop(&write), Some(ProjectsStop::NotConfirmed));
    }

    #[test]
    fn a_managed_apply_requires_the_exact_successful_preview_not_a_newer_unconfirmed_one() {
        let active = Binding {
            sha256: "a".repeat(64),
            generation: 2,
            required_approvals: 2,
        };
        let mut preview = record(Outcome::Previewed);
        preview.mode = ApplyMode::Preview;
        preview.managed_requirements = Some(Requirements::default());
        let operator = "b".repeat(64);
        preview.managed_preview_operator_binding = Some(operator.clone());
        let mut plan = crate::services::import::configuration_package_apply::PackagePlan {
            package_sha256: "p".into(),
            requirements: Requirements::default(),
            coverage: preview.coverage.clone(),
            payloads: BTreeMap::new(),
        };
        preview.managed_roster_binding = Some(Binding {
            generation: 1,
            ..active.clone()
        });
        let old_row = row("old", Some(&preview));
        assert!(!confirms_managed_preview(
            &old_row,
            "t",
            "p",
            Some(&active),
            &operator,
            &plan
        ));
        preview.managed_roster_binding = Some(active.clone());
        let current_row = row("confirmed", Some(&preview));
        assert!(!confirms_managed_preview(
            &current_row,
            "t",
            "p",
            Some(&active),
            &"c".repeat(64),
            &plan
        ));
        let mut unstamped = preview.clone();
        unstamped.managed_preview_operator_binding = None;
        assert!(!confirms_managed_preview(
            &row("old-unstamped", Some(&unstamped)),
            "t",
            "p",
            Some(&active),
            &operator,
            &plan
        ));
        assert!(confirms_managed_preview(
            &current_row,
            "t",
            "p",
            Some(&active),
            &operator,
            &plan
        ));
        plan.requirements.sections = vec![Section::Trustees];
        assert!(!confirms_managed_preview(
            &current_row,
            "t",
            "p",
            Some(&active),
            &operator,
            &plan
        ));
        plan.requirements = Requirements::default();
        assert!(!confirms_managed_preview(
            &current_row,
            "other",
            "p",
            Some(&active),
            &operator,
            &plan
        ));
        assert!(!confirms_managed_preview(
            &current_row,
            "t",
            "other",
            Some(&active),
            &operator,
            &plan
        ));
        preview.mode = ApplyMode::Apply;
        assert!(!confirms_managed_preview(
            &row("not-preview", Some(&preview)),
            "t",
            "p",
            Some(&active),
            &operator,
            &plan
        ));
    }

    #[test]
    fn the_recipient_plan_must_be_in_the_server_preview_receipt() {
        let mut preview = record(Outcome::Previewed);
        preview.mode = ApplyMode::Preview;
        let digest = "0a".repeat(32);
        preview.messaging_plan_sha256 = Some(digest.clone());
        assert_eq!(
            messaging_preview_digest(&row("preview", Some(&preview))),
            Some(digest)
        );
        for value in ["short".to_owned(), "z".repeat(64)] {
            preview.messaging_plan_sha256 = Some(value);
            assert_eq!(
                messaging_preview_digest(&row("preview", Some(&preview))),
                None
            );
        }
        preview.messaging_plan_sha256 = None;
        assert_eq!(
            messaging_preview_digest(&row("legacy-preview", Some(&preview))),
            None
        );
    }

    #[test]
    fn portable_nonmanaged_preview_is_still_bound_to_exact_operator_tenant_and_package() {
        let mut preview = record(Outcome::Previewed);
        preview.mode = ApplyMode::Preview;
        let operator = "bc".repeat(32);
        preview.managed_preview_operator_binding = Some(operator.clone());
        preview.managed_requirements = Some(Requirements::default());
        preview.messaging_plan_sha256 = Some("ad".repeat(32));
        let plan = crate::services::import::configuration_package_apply::PackagePlan {
            package_sha256: "p".into(),
            requirements: Requirements::default(),
            coverage: preview.coverage.clone(),
            payloads: BTreeMap::new(),
        };
        assert!(confirms_managed_preview(
            &row("preview", Some(&preview)),
            "t",
            "p",
            None,
            &operator,
            &plan,
        ));
        for (tenant, digest, actor) in [
            ("different", "p", operator.as_str()),
            ("t", "other-package", operator.as_str()),
            ("t", "p", "other-authorized-operator"),
        ] {
            assert!(!confirms_managed_preview(
                &row("preview", Some(&preview)),
                tenant,
                digest,
                None,
                actor,
                &plan,
            ));
        }
        preview.outcome = Outcome::Refused;
        assert!(!confirms_managed_preview(
            &row("failed-preview", Some(&preview)),
            "t",
            "p",
            None,
            &operator,
            &plan,
        ));
    }

    #[tokio::test]
    async fn retry_hint_can_only_annotate_a_new_active_task_with_the_matching_protected_uploader() {
        let pool = super::apply_test_schema::pool().await;
        let mut client = pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let tenant = uuid::Uuid::new_v4();
        let other = uuid::Uuid::new_v4();
        for tenant in [tenant, other] {
            tx.execute(
                "INSERT INTO sequent_backend.tenant (id, slug, is_active) VALUES ($1, $2, true)",
                &[&tenant, &format!("retry-test-{tenant}")],
            )
            .await
            .unwrap();
        }
        let document: uuid::Uuid = tx
            .query_one(
                "INSERT INTO sequent_backend.document (tenant_id, name, is_public) VALUES ($1, 'test.zip', false) RETURNING id",
                &[&tenant],
            )
            .await
            .unwrap()
            .get(0);
        tx.execute(
            "INSERT INTO sequent_backend.configuration_package_staging (tenant_id, document_id, uploaded_by) VALUES ($1, $2, 'uploader')",
            &[&tenant, &document],
        )
        .await
        .unwrap();
        let task = uuid::Uuid::new_v4();
        let completed = uuid::Uuid::new_v4();
        let own_record = uuid::Uuid::new_v4();
        for (id, status, annotations) in [
            (task, "IN_PROGRESS", json!({CLAIMED_KEY: true})),
            (
                completed,
                "SUCCESS",
                json!({"previouslyApplied": {"mode": "preview"}}),
            ),
            (
                own_record,
                "IN_PROGRESS",
                json!({APPLICATION_KEY: {"outcome": "applied"}}),
            ),
        ] {
            tx.execute(
                "INSERT INTO sequent_backend.tasks_execution (id, tenant_id, name, type, execution_status, annotations, executed_by_user)
                 VALUES ($1, $2, 'retry test', 'APPLY_CONFIGURATION_PACKAGE', $3, $4, 'uploader')",
                &[&id, &tenant, &status, &annotations],
            )
            .await
            .unwrap();
        }

        let hint = json!({"packageRetry":{"sections":["election-event"],"census":"required"}});
        for (id, tenant, actor, wanted) in [
            (task, other, "uploader", 0),
            (task, tenant, "someone-else", 0),
            (completed, tenant, "uploader", 0),
            (own_record, tenant, "uploader", 0),
            (task, tenant, "uploader", 1),
        ] {
            let changed = tx
                .execute(
                    STORE_RETRY_REQUIREMENTS,
                    &[&tenant, &id, &hint, &true, &document, &actor],
                )
                .await
                .unwrap();
            assert_eq!(changed, wanted);
        }
        let annotations: serde_json::Value = tx
            .query_one(
                "SELECT annotations FROM sequent_backend.tasks_execution WHERE id = $1",
                &[&task],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(
            annotations,
            json!({CLAIMED_KEY: true, "packageRetry": hint["packageRetry"]})
        );
        let mut hinted_task = row("hint-only", None);
        hinted_task.annotations = Some(annotations);
        assert!(choose_prior(vec![hinted_task], "other").unwrap().is_none());
        tx.rollback().await.unwrap();
    }

    #[test]
    fn a_run_resumes_from_its_own_record_before_a_newer_one() {
        let own = record(Outcome::Unknown);
        let newer = record(Outcome::Applied);
        // Newest first, as the lookup orders them.
        let rows = vec![
            row("newer", Some(&newer)),
            row("own", Some(&own)),
            row("fresh", None),
        ];
        assert_eq!(
            choose_prior(rows.clone(), "own").unwrap().unwrap().outcome,
            Outcome::Unknown
        );
        // A new run (its row has no record yet) takes the newest record.
        assert_eq!(
            choose_prior(rows, "fresh").unwrap().unwrap().outcome,
            Outcome::Applied
        );
        assert!(choose_prior(vec![row("fresh", None)], "fresh")
            .unwrap()
            .is_none());
    }

    #[test]
    fn an_unreadable_record_stops_the_run() {
        let mut broken = row("own", None);
        broken.annotations = Some(json!({APPLICATION_KEY: {"format": 1}}));
        assert!(choose_prior(vec![broken], "own").is_err());
    }

    #[test]
    fn historical_preview_and_strict_apply_have_distinct_terminal_results() {
        for (mode, format, browser, expected, status) in [
            (
                ApplyMode::Preview,
                ManifestFormat::V2,
                true,
                Outcome::Previewed,
                "SUCCESS",
            ),
            (
                ApplyMode::Apply,
                ManifestFormat::V2,
                false,
                Outcome::Refused,
                "FAILED",
            ),
            (
                ApplyMode::Apply,
                ManifestFormat::V1,
                true,
                Outcome::Refused,
                "FAILED",
            ),
            (
                ApplyMode::Apply,
                ManifestFormat::V1,
                false,
                Outcome::Applied,
                "SUCCESS",
            ),
        ] {
            let outcome = historical_outcome(mode, format, browser);
            assert_eq!(outcome, expected);
            let mut task = row("repeat", None);
            task.execution_status = status.into();
            task.annotations = Some(historical_annotations("digest", "original", "event", mode));
            let annotations = task.annotations.as_ref().unwrap();
            assert_eq!(annotations[CLAIMED_KEY], true);
            assert!(annotations.get(APPLICATION_KEY).is_none());
            assert_eq!(finished_delivery(&task), Some(expected));
            task.execution_status = "IN_PROGRESS".into();
            assert_eq!(finished_delivery(&task), None);
        }
    }

    #[test]
    fn repeat_delivery_needs_the_committed_destination_and_a_completed_exact_apply() {
        use crate::services::import::configuration_package_apply::{
            PackagePlan, SectionHistory, SectionRecord, SectionStatus,
        };
        use crate::services::import::configuration_package_target::derived_event_id;
        let mut applied = record(Outcome::Applied);
        let binding = Binding {
            sha256: "ef".repeat(32),
            generation: 4,
            required_approvals: 2,
        };
        applied.managed_roster_binding = Some(binding.clone());
        applied.managed_requirements = Some(Requirements::default());
        applied.managed_preview_operator_binding = Some("ba".repeat(32));
        applied.messaging_plan_sha256 = Some("ab".repeat(32));
        let plan = PackagePlan {
            package_sha256: applied.package_sha256.clone(),
            requirements: Requirements::default(),
            coverage: applied.coverage.clone(),
            payloads: BTreeMap::from([
                (Section::ElectionEvent, vec![]),
                (Section::MessagingAccounts, vec![]),
            ]),
        };
        let event = derived_event_id("t", &plan.package_sha256);
        applied.sections.push(SectionRecord {
            section: Section::ElectionEvent,
            members: vec![],
            status: SectionStatus::Applied {
                submission: None,
                reconciled: true,
            },
            history: SectionHistory {
                applied: true,
                ..Default::default()
            },
        });
        // R5 recorded the reviewed messaging plan. Its submission has no installation fingerprint.
        let mut messaging = applied.sections[0].clone();
        messaging.section = Section::MessagingAccounts;
        messaging.history.submissions.push(
            crate::services::import::configuration_package_apply::SectionSubmission {
                task_id: None,
                detail: json!({"accounts": 1}),
            },
        );
        applied.sections.push(messaging);
        let completed = row("original", Some(&applied));
        for changed in [
            None,
            Some(Binding {
                required_approvals: 1,
                ..binding.clone()
            }),
            Some(Binding {
                generation: 5,
                ..binding.clone()
            }),
        ] {
            assert!(completed_application(
                std::slice::from_ref(&completed),
                "t",
                &plan,
                changed.as_ref(),
                &event
            )
            .unwrap()
            .is_none());
        }
        let mut changed_plan = plan.clone();
        changed_plan.requirements.sections.push(Section::Trustees);
        assert!(completed_application(
            std::slice::from_ref(&completed),
            "t",
            &changed_plan,
            Some(&binding),
            &event
        )
        .unwrap()
        .is_none());
        let receipt = |rows: &[TasksExecution], tenant: &str, event: &str| {
            completed_application(rows, tenant, &plan, Some(&binding), event).unwrap()
        };
        assert_eq!(
            receipt(std::slice::from_ref(&completed), "t", &event).as_deref(),
            Some("original")
        );
        for (tenant, destination) in [("other", event.as_str()), ("t", "another-event")] {
            assert_eq!(
                receipt(std::slice::from_ref(&completed), tenant, destination),
                None
            );
        }
        for outcome in [
            Outcome::Failed,
            Outcome::Running,
            Outcome::Refused,
            Outcome::Unknown,
        ] {
            let mut partial = applied.clone();
            partial.outcome = outcome;
            assert_eq!(
                receipt(
                    &[row("later", Some(&partial)), completed.clone()],
                    "t",
                    &event
                ),
                None
            );
        }
        let mut preview = applied.clone();
        preview.mode = ApplyMode::Preview;
        preview.outcome = Outcome::Previewed;
        assert_eq!(
            receipt(&[row("preview", Some(&preview))], "t", &event),
            None
        );
        let mut failed = completed.clone();
        failed.execution_status = "FAILED".into();
        assert_eq!(receipt(&[failed], "t", &event), None);
        let mut other_digest = applied.clone();
        other_digest.package_sha256 = "different bytes".into();
        assert_eq!(
            receipt(&[row("different", Some(&other_digest))], "t", &event),
            None
        );
        applied.sections[0].history.in_flight = Some("unsettled".into());
        assert_eq!(
            receipt(&[row("interrupted", Some(&applied))], "t", &event),
            None
        );
    }

    fn converged_with_projects(
        outcome: Outcome,
        status: crate::services::import::configuration_package_projects::ProjectsStatus,
    ) -> (ApplicationRecord, PackagePlan, String) {
        use crate::services::import::configuration_package_apply::{SectionHistory, SectionRecord};
        use crate::services::import::configuration_package_projects::{
            ProjectsHistory, ProjectsRecord,
        };
        use crate::services::import::configuration_package_target::derived_event_id;
        let mut record = record(outcome);
        record.sections.push(SectionRecord {
            section: Section::ElectionEvent,
            members: vec![],
            status: SectionStatus::Applied {
                submission: None,
                reconciled: false,
            },
            history: SectionHistory {
                applied: true,
                ..Default::default()
            },
        });
        record.projects = Some(ProjectsRecord {
            choice: ProjectsChoice::Import,
            status,
            history: ProjectsHistory::default(),
            timezone: None,
            operator: None,
        });
        let plan = PackagePlan {
            package_sha256: record.package_sha256.clone(),
            requirements: Requirements::default(),
            coverage: record.coverage.clone(),
            payloads: BTreeMap::from([(Section::ElectionEvent, vec![])]),
        };
        let event = derived_event_id("t", &plan.package_sha256);
        (record, plan, event)
    }

    #[test]
    fn an_apply_binds_the_exact_selection_its_preview_made() {
        let only_settings = Selection::parse(&["tenant-settings"]).unwrap();
        let mut preview = record(Outcome::Previewed);
        preview.mode = ApplyMode::Preview;
        preview.selection = Some(only_settings.clone());
        let chose = row("chose", Some(&preview));
        assert!(confirms_selection(&chose, Some(&only_settings)));
        // Widening, narrowing or dropping the selection is refused.
        assert!(!confirms_selection(&chose, Some(&Selection::all())));
        assert!(!confirms_selection(&chose, None));
        assert!(previewed_selection(&chose));
        // A Preview that did not choose binds only an Apply that does not.
        preview.selection = None;
        let all = row("all", Some(&preview));
        assert!(confirms_selection(&all, None));
        assert!(!confirms_selection(&all, Some(&only_settings)));
        assert!(!previewed_selection(&all));
        // A legacy row without a record neither chose nor confirms one.
        assert!(!previewed_selection(&row("legacy", None)));
        assert!(!confirms_selection(&row("legacy", None), None));
    }

    #[test]
    fn a_selected_receipt_resumes_at_projects_without_replaying_a_section() {
        use crate::services::import::configuration_package_apply::{SectionHistory, SectionRecord};
        use crate::services::import::configuration_package_projects::ProjectsStatus;
        let (mut stopped, mut plan, event) = converged_with_projects(
            Outcome::Failed,
            ProjectsStatus::Failed {
                error: "rolled back".into(),
            },
        );
        // The package carries Trustees.
        let carried = sequent_core::election_config::package_contract::SectionState::Present {
            members: vec!["trustees_public.json".into()],
        };
        stopped
            .coverage
            .sections
            .insert(Section::Trustees, carried.clone());
        plan.coverage.sections.insert(Section::Trustees, carried);
        // The original opted out of the Trustees it carried and applied its
        // templates; Projects then failed.
        stopped.selection =
            Some(Selection::parse(&["message-templates", "election-event", "census"]).unwrap());
        stopped.sections.push(SectionRecord {
            section: Section::Trustees,
            members: vec![],
            status: SectionStatus::Skipped,
            history: SectionHistory::default(),
        });
        stopped.sections.push(SectionRecord {
            section: Section::MessageTemplates,
            members: vec![],
            status: SectionStatus::Applied {
                submission: None,
                reconciled: false,
            },
            history: SectionHistory {
                applied: true,
                ..Default::default()
            },
        });
        assert!(stopped.stopped_at_projects());
        let mut failed_row = row("original", Some(&stopped));
        failed_row.execution_status = "FAILED".into();
        // A supplement selecting only the event (templates already applied,
        // Trustees still opted out) resumes from the receipt: no section is
        // submitted or replayed.
        assert_eq!(
            completed_application(std::slice::from_ref(&failed_row), "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("original")
        );
        // `Skipped` is proof of an explicit opt-out only under the selector
        // the receipt stored: one that did not choose (or chose Trustees)
        // never skipped them, whatever this request selects now.
        for selector in [None, Some(Selection::all())] {
            let mut inconsistent = stopped.clone();
            inconsistent.selection = selector;
            let mut inconsistent_row = row("original", Some(&inconsistent));
            inconsistent_row.execution_status = "FAILED".into();
            assert_eq!(
                completed_application(&[inconsistent_row], "t", &plan, None, &event).unwrap(),
                None
            );
        }
        // Selecting a section the receipt skipped is new work, not a receipt.
        let mut wider = plan.clone();
        wider.payloads.insert(Section::Trustees, vec![]);
        assert_eq!(
            completed_application(std::slice::from_ref(&failed_row), "t", &wider, None, &event)
                .unwrap(),
            None
        );
        // An unsettled submission of a section this run does not import still
        // keeps the receipt from counting.
        let mut unsettled = stopped.clone();
        unsettled
            .sections
            .iter_mut()
            .find(|section| section.section == Section::MessageTemplates)
            .unwrap()
            .history
            .in_flight = Some("open".into());
        let mut unsettled_row = row("unsettled", Some(&unsettled));
        unsettled_row.execution_status = "FAILED".into();
        assert_eq!(
            completed_application(&[unsettled_row], "t", &plan, None, &event).unwrap(),
            None
        );
        // A failed or pending section this run does not import is not settled.
        let mut failed_section = stopped.clone();
        failed_section
            .sections
            .iter_mut()
            .find(|section| section.section == Section::MessageTemplates)
            .unwrap()
            .status = SectionStatus::Failed {
            error: "import failed".into(),
            task_id: None,
        };
        let mut failed_section_row = row("failed-section", Some(&failed_section));
        failed_section_row.execution_status = "FAILED".into();
        assert_eq!(
            completed_application(&[failed_section_row], "t", &plan, None, &event).unwrap(),
            None
        );
    }

    #[test]
    fn an_apply_that_stopped_only_at_projects_is_a_receipt_to_resume_from() {
        use crate::services::import::configuration_package_projects::ProjectsStatus;
        let (stopped, plan, event) = converged_with_projects(
            Outcome::Failed,
            ProjectsStatus::Failed {
                error: "rolled back".into(),
            },
        );
        assert!(stopped.stopped_at_projects());
        let mut failed_row = row("original", Some(&stopped));
        failed_row.execution_status = "FAILED".into();
        assert_eq!(
            completed_application(std::slice::from_ref(&failed_row), "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("original")
        );
        // Recorded SUCCESS with a failed Projects step is not a receipt: the
        // statuses disagree.
        assert_eq!(
            completed_application(
                &[row("mislabelled", Some(&stopped))],
                "t",
                &plan,
                None,
                &event
            )
            .unwrap(),
            None
        );
        // A section that did not converge is never resumed at Projects.
        let mut partial = stopped.clone();
        partial.sections[0].status = SectionStatus::Failed {
            error: "import failed".into(),
            task_id: None,
        };
        let mut partial_row = row("partial", Some(&partial));
        partial_row.execution_status = "FAILED".into();
        assert_eq!(
            completed_application(&[partial_row], "t", &plan, None, &event).unwrap(),
            None
        );
        // Another tenant's receipt, or another destination, is none.
        assert_eq!(
            completed_application(
                std::slice::from_ref(&failed_row),
                "other",
                &plan,
                None,
                &event
            )
            .unwrap(),
            None
        );

        // Settled Projects need no resume; unsettled ones do, only when chosen.
        let (settled, _, _) = converged_with_projects(
            Outcome::Applied,
            ProjectsStatus::NoSchedule {
                reason: "none".into(),
            },
        );
        assert!(settled.projects_settled_for(ProjectsChoice::Import));
        assert!(!stopped.projects_settled_for(ProjectsChoice::Import));
        assert!(stopped.projects_settled_for(ProjectsChoice::Skip));
        let mut without = settled.clone();
        without.projects = None;
        assert!(!without.projects_settled_for(ProjectsChoice::Import));
    }

    #[test]
    fn an_apply_imports_projects_only_as_its_confirmed_preview_chose() {
        use crate::services::import::configuration_package_projects::{
            ProjectsHistory, ProjectsRecord,
        };
        let mut preview = record(Outcome::Previewed);
        preview.mode = ApplyMode::Preview;
        // Written before the choice existed: chose none.
        assert!(confirms_projects_choice(
            &row("legacy", Some(&preview)),
            ProjectsChoice::Skip
        ));
        assert!(!confirms_projects_choice(
            &row("legacy", Some(&preview)),
            ProjectsChoice::Import
        ));
        preview.projects = Some(ProjectsRecord::new(
            ProjectsChoice::Import,
            ProjectsHistory::default(),
        ));
        assert!(confirms_projects_choice(
            &row("chosen", Some(&preview)),
            ProjectsChoice::Import
        ));
        assert!(!confirms_projects_choice(
            &row("chosen", Some(&preview)),
            ProjectsChoice::Skip
        ));
        assert!(!confirms_projects_choice(
            &row("none", None),
            ProjectsChoice::Skip
        ));
    }

    #[test]
    fn a_request_without_a_projects_choice_imports_none_and_carries_no_operator() {
        let body: ApplyConfigurationPackageBody = serde_json::from_value(json!({
            "tenant_id": "t", "document_id": "d", "mode": "apply",
            "event_import": {"tenant_id": "t", "document_id": "d"},
            "executed_by": "ada",
        }))
        .unwrap();
        assert_eq!(body.projects, ProjectsChoice::Skip);
        assert!(body.projects_operator.is_none());
        let serialized = serde_json::to_value(&body).unwrap();
        assert!(serialized.get("projects_operator").is_none());
    }

    fn projects_preview_row(
        operator: Option<&str>,
        timezone: Option<&str>,
        resumed_from: Option<&str>,
        status: ProjectsStatus,
    ) -> TasksExecution {
        let mut preview = record(Outcome::Previewed);
        preview.mode = ApplyMode::Preview;
        preview.resumed_from = resumed_from.map(str::to_owned);
        preview.projects = Some(ProjectsRecord {
            choice: ProjectsChoice::Import,
            status,
            history: ProjectsHistory::default(),
            timezone: timezone.map(str::to_owned),
            operator: operator.map(str::to_owned),
        });
        row("preview", Some(&preview))
    }

    fn planned(enabled: bool, version: i32) -> ProjectsStatus {
        use crate::services::import::configuration_package_projects::ProjectsPreview;
        ProjectsStatus::Previewed {
            preview: ProjectsPreview {
                project_id: "p".into(),
                project_exists: false,
                name: "Plan".into(),
                timezone: Some("Asia/Manila".into()),
                source: json!({}),
                previous_source: None,
                counts: json!({}),
                plugin_enabled: enabled,
                plugin_version: version,
                identical: false,
                timezone_source: None,
            },
        }
    }

    #[test]
    fn an_opt_in_apply_is_bound_to_its_operators_exact_successful_preview() {
        use crate::services::import::configuration_package_projects::PluginSnapshot;
        let good = projects_preview_row(Some("ada"), Some("UTC"), None, planned(false, 2));
        assert_eq!(
            confirmed_projects_preview(&good, "t", "p", Some("ada"), Some("UTC"), None),
            Some(ConfirmedProjects::Planned(PluginSnapshot {
                enabled: false,
                version: 2
            }))
        );
        // Another tenant, package, operator, timezone decision, kind of run
        // (supplement vs whole) or no authenticated operator at all.
        for (tenant, digest, operator, timezone, resumed) in [
            ("other", "p", Some("ada"), Some("UTC"), None),
            ("t", "other", Some("ada"), Some("UTC"), None),
            ("t", "p", Some("eve"), Some("UTC"), None),
            ("t", "p", None, Some("UTC"), None),
            ("t", "p", Some(""), Some("UTC"), None),
            ("t", "p", Some("ada"), None, None),
            ("t", "p", Some("ada"), Some("Europe/Madrid"), None),
            ("t", "p", Some("ada"), Some("UTC"), Some("original")),
        ] {
            assert_eq!(
                confirmed_projects_preview(&good, tenant, digest, operator, timezone, resumed),
                None,
                "{tenant} {digest} {operator:?} {timezone:?} {resumed:?}"
            );
        }
        // A supplement's Preview binds the same original receipt only.
        let supplement =
            projects_preview_row(Some("ada"), None, Some("original"), planned(true, 1));
        assert!(confirmed_projects_preview(
            &supplement,
            "t",
            "p",
            Some("ada"),
            None,
            Some("original")
        )
        .is_some());
        assert!(confirmed_projects_preview(
            &supplement,
            "t",
            "p",
            Some("ada"),
            None,
            Some("another")
        )
        .is_none());
        // A refused Preview, one that needed a timezone, or a failed row.
        for status in [
            ProjectsStatus::Blocked { errors: vec![] },
            ProjectsStatus::NeedsTimezone { errors: vec![] },
            ProjectsStatus::Pending,
        ] {
            let row = projects_preview_row(Some("ada"), None, None, status);
            assert!(confirmed_projects_preview(&row, "t", "p", Some("ada"), None, None).is_none());
        }
        let mut failed = projects_preview_row(Some("ada"), None, None, planned(false, 0));
        failed.execution_status = "FAILED".into();
        assert!(confirmed_projects_preview(&failed, "t", "p", Some("ada"), None, None).is_none());
        // A Preview that found no schedule binds an Apply that writes nothing.
        let none = projects_preview_row(
            Some("ada"),
            None,
            None,
            ProjectsStatus::NoSchedule {
                reason: "none".into(),
            },
        );
        assert_eq!(
            confirmed_projects_preview(&none, "t", "p", Some("ada"), None, None),
            Some(ConfirmedProjects::NoSchedule)
        );
        // Switching from an Import Preview to Skip is refused; a legacy
        // Preview without the choice is not.
        assert!(previewed_projects_import(&good));
        assert!(!previewed_projects_import(&row(
            "legacy",
            Some(&record(Outcome::Previewed))
        )));
        assert!(!previewed_projects_import(&row("historical", None)));
    }

    #[test]
    fn a_refused_supplement_never_hides_the_original_receipt() {
        let (mut original, plan, event) =
            converged_with_projects(Outcome::Applied, ProjectsStatus::NotSelected);
        original.projects.as_mut().unwrap().choice = ProjectsChoice::Skip;
        let original_row = row("original", Some(&original));
        let mut supplement = original.clone();
        supplement.outcome = Outcome::Refused;
        supplement.resumed_from = Some("original".into());
        supplement.projects = Some(ProjectsRecord {
            choice: ProjectsChoice::Import,
            status: ProjectsStatus::Blocked {
                errors: vec!["rights changed".into()],
            },
            history: ProjectsHistory::default(),
            timezone: None,
            operator: Some("ada".into()),
        });
        let mut supplement_row = row("supplement", Some(&supplement));
        supplement_row.execution_status = "FAILED".into();
        let rows = [supplement_row.clone(), original_row.clone()];
        assert_eq!(
            completed_application(&rows, "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("original")
        );
        // A stopped (still running) supplement does not either, and its
        // unsettled write is carried to the next run from the original.
        supplement.outcome = Outcome::Running;
        supplement.projects.as_mut().unwrap().history.in_flight = true;
        let mut running = row("running", Some(&supplement));
        running.execution_status = "IN_PROGRESS".into();
        let rows = [running, original_row.clone()];
        assert_eq!(
            completed_application(&rows, "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("original")
        );
        assert!(
            supplement_history(&rows, "original")
                .unwrap()
                .unwrap()
                .in_flight
        );
        assert!(supplement_history(&[original_row], "original")
            .unwrap()
            .is_none());
        // A finished supplement is itself a complete receipt.
        supplement.outcome = Outcome::Applied;
        supplement.projects.as_mut().unwrap().status = ProjectsStatus::NoSchedule {
            reason: "none".into(),
        };
        supplement.projects.as_mut().unwrap().history.in_flight = false;
        assert_eq!(
            completed_application(&[row("done", Some(&supplement))], "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("done")
        );
    }

    #[test]
    fn opting_out_later_never_reports_an_incomplete_projects_step_as_success() {
        for (status, words) in [
            (
                ProjectsStatus::Failed {
                    error: "rolled back".into(),
                },
                "failed",
            ),
            (
                ProjectsStatus::Unknown {
                    error: "lost".into(),
                    step: Some(ProjectsStep::Write),
                },
                "unknown",
            ),
            // A preview that stopped wrote nothing: never "unknown outcome".
            (
                ProjectsStatus::Unknown {
                    error: "lost".into(),
                    step: Some(ProjectsStep::Preview),
                },
                "nothing was written",
            ),
            (ProjectsStatus::Pending, "pending"),
            (ProjectsStatus::Blocked { errors: vec![] }, "refused"),
        ] {
            let (record, _, _) = converged_with_projects(Outcome::Failed, status);
            assert!(incomplete_projects(&record).unwrap().contains(words));
        }
        // A write begun and never settled, even with a settled-looking state.
        let (mut stopped, _, _) = converged_with_projects(
            Outcome::Running,
            ProjectsStatus::Previewed {
                preview: match planned(false, 0) {
                    ProjectsStatus::Previewed { preview } => preview,
                    _ => unreachable!(),
                },
            },
        );
        stopped.projects.as_mut().unwrap().history.in_flight = true;
        assert!(incomplete_projects(&stopped).unwrap().contains("unsettled"));
        // Settled, unchosen, or written before Projects existed: complete.
        let (settled, _, _) = converged_with_projects(
            Outcome::Applied,
            ProjectsStatus::NoSchedule {
                reason: "none".into(),
            },
        );
        assert_eq!(incomplete_projects(&settled), None);
        let mut legacy = settled.clone();
        legacy.projects = None;
        assert_eq!(incomplete_projects(&legacy), None);
        // The truthful report is a terminal failure for Preview and Apply.
        for mode in [ApplyMode::Preview, ApplyMode::Apply] {
            let mut task = row("repeat", None);
            task.execution_status = "FAILED".into();
            let mut annotations = historical_annotations("digest", "original", "event", mode);
            annotations["previouslyApplied"]["projectsIncomplete"] = json!("failed");
            task.annotations = Some(annotations);
            assert_eq!(finished_delivery(&task), Some(Outcome::Refused));
        }
    }

    /// A whole Apply of a package carrying Trustees and an event, with each
    /// section in `statuses` (Trustees first, then the event).
    fn with_sections(
        outcome: Outcome,
        selection: Option<Selection>,
        trustees: SectionStatus,
        event: SectionStatus,
        event_history: crate::services::import::configuration_package_apply::SectionHistory,
    ) -> ApplicationRecord {
        use crate::services::import::configuration_package_apply::{SectionHistory, SectionRecord};
        let mut record = record(outcome);
        record.selection = selection;
        record.coverage.sections.insert(
            Section::Trustees,
            sequent_core::election_config::package_contract::SectionState::Present {
                members: vec!["trustees_public.json".into()],
            },
        );
        let applied = matches!(trustees, SectionStatus::Applied { .. });
        record.sections.push(SectionRecord {
            section: Section::Trustees,
            members: vec![],
            status: trustees,
            history: SectionHistory {
                applied,
                ..Default::default()
            },
        });
        record.sections.push(SectionRecord {
            section: Section::ElectionEvent,
            members: vec![],
            status: event,
            history: event_history,
        });
        record
    }

    fn applied_status() -> SectionStatus {
        SectionStatus::Applied {
            submission: None,
            reconciled: false,
        }
    }

    fn event_submitted(
        in_flight: bool,
    ) -> crate::services::import::configuration_package_apply::SectionHistory {
        crate::services::import::configuration_package_apply::SectionHistory {
            submissions: vec![
                crate::services::import::configuration_package_apply::SectionSubmission {
                    task_id: Some("event-import".into()),
                    detail: json!({}),
                },
            ],
            in_flight: in_flight.then(|| "event-import".to_owned()),
            applied: !in_flight,
        }
    }

    fn event_only_plan(record: &ApplicationRecord) -> (PackagePlan, String) {
        let plan = PackagePlan {
            package_sha256: record.package_sha256.clone(),
            requirements: Requirements::default(),
            coverage: record.coverage.clone(),
            payloads: BTreeMap::from([(Section::ElectionEvent, vec![])]),
        };
        let event = derived_event_id("t", &plan.package_sha256);
        (plan, event)
    }

    fn without_trustees() -> Selection {
        Selection::parse(&[
            "tenant-configuration",
            "tenant-settings",
            "role-permissions",
            "admin-accounts",
            "message-templates",
            "messaging-accounts",
            "election-event",
            "census",
        ])
        .unwrap()
    }

    #[test]
    fn a_legacy_all_sections_receipt_takes_a_default_projects_supplement_without_replaying() {
        // Applied before selections existed: every section, Trustees too.
        let mut legacy = with_sections(
            Outcome::Applied,
            None,
            applied_status(),
            applied_status(),
            event_submitted(false),
        );
        legacy.projects = None;
        let original = row("original", Some(&legacy));
        // Today's default request leaves Trustees out: they leave the plan,
        // and the legacy receipt is still the proof, so the event is never
        // submitted again and only Projects are resumed.
        let (plan, event) = event_only_plan(&legacy);
        assert_eq!(
            completed_application(std::slice::from_ref(&original), "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("original")
        );
        // The supplement copies the legacy sections and stores the request's
        // selection for its Preview binding; its sections were applied under
        // the legacy selector, which is what a later reader judges.
        let mut supplement = legacy.clone();
        supplement.selection = Some(without_trustees());
        supplement.resumed_from = Some("original".into());
        supplement.projects = Some(ProjectsRecord {
            choice: ProjectsChoice::Import,
            status: ProjectsStatus::NoSchedule {
                reason: "none".into(),
            },
            history: ProjectsHistory::default(),
            timezone: None,
            operator: Some("ada".into()),
        });
        let rows = [row("supplement", Some(&supplement)), original.clone()];
        assert_eq!(applied_selection(&rows, &supplement, "t"), Some(None));
        assert_eq!(
            completed_application(&rows, "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("supplement")
        );
    }

    #[test]
    fn an_old_receipt_that_skipped_present_trustees_is_judged_by_its_own_selector() {
        let skipped = with_sections(
            Outcome::Applied,
            Some(without_trustees()),
            SectionStatus::Skipped,
            applied_status(),
            event_submitted(false),
        );
        let original = row("original", Some(&skipped));
        let (plan, event) = event_only_plan(&skipped);
        assert_eq!(
            completed_application(std::slice::from_ref(&original), "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("original")
        );
        // A finished supplement of it, whose request happened to select
        // Trustees for its Preview binding, is judged by the original's
        // stored selector, not its own...
        let mut supplement = skipped.clone();
        supplement.selection = Some(Selection::all());
        supplement.resumed_from = Some("original".into());
        let rows = [row("supplement", Some(&supplement)), original];
        assert_eq!(
            applied_selection(&rows, &supplement, "t"),
            Some(Some(without_trustees()))
        );
        assert_eq!(
            completed_application(&rows, "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("supplement")
        );
        // ...and without that original on record the opt-out is unproven.
        assert_eq!(
            completed_application(&rows[..1], "t", &plan, None, &event).unwrap(),
            None
        );
    }

    #[test]
    fn refused_or_pending_attempts_never_poison_the_original_receipt() {
        let original = with_sections(
            Outcome::Applied,
            None,
            applied_status(),
            applied_status(),
            event_submitted(false),
        );
        let (plan, event) = event_only_plan(&original);
        let original_row = row("original", Some(&original));
        let preview = || SectionStatus::Previewed {
            preview: crate::services::import::configuration_package_apply::SectionPreview {
                needs_apply: true,
                changes: json!([]),
                blockers: vec![],
            },
        };
        // Refused at its Preview phase, or stopped before submitting: newer,
        // carrying the original's history, and still no reason to doubt it.
        let mut refused = with_sections(
            Outcome::Refused,
            Some(without_trustees()),
            SectionStatus::Skipped,
            SectionStatus::Blocked {
                preview: match preview() {
                    SectionStatus::Previewed { preview } => preview,
                    _ => unreachable!(),
                },
            },
            event_submitted(false),
        );
        refused.mode = ApplyMode::Apply;
        let mut refused_row = row("refused", Some(&refused));
        refused_row.execution_status = "FAILED".into();
        let pending = with_sections(
            Outcome::Running,
            None,
            SectionStatus::Pending,
            preview(),
            event_submitted(false),
        );
        let mut pending_row = row("pending", Some(&pending));
        pending_row.execution_status = "IN_PROGRESS".into();
        assert!(refused.submitted_nothing() && pending.submitted_nothing());
        let rows = [pending_row, refused_row, original_row.clone()];
        assert_eq!(
            completed_application(&rows, "t", &plan, None, &event)
                .unwrap()
                .as_deref(),
            Some("original")
        );
        // A later attempt that submitted anything does hide it: the tenant
        // may differ from the receipt now.
        let submitting = with_sections(
            Outcome::Running,
            None,
            SectionStatus::Submitting {
                task_id: Some("trustees".into()),
            },
            preview(),
            event_submitted(false),
        );
        assert!(!submitting.submitted_nothing());
        assert_eq!(
            completed_application(
                &[row("submitting", Some(&submitting)), original_row],
                "t",
                &plan,
                None,
                &event
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn only_an_unfinished_application_that_began_the_event_import_is_resumed_past_it() {
        let running = |history| {
            with_sections(
                Outcome::Running,
                None,
                applied_status(),
                SectionStatus::Submitting {
                    task_id: Some("event-import".into()),
                },
                history,
            )
        };
        let in_progress = |id: &str, record: &ApplicationRecord| {
            let mut row = row(id, Some(record));
            row.execution_status = "IN_PROGRESS".into();
            row
        };
        let find = |rows: &[TasksExecution], own: &str| {
            unfinished_event_submission(rows, own, "t", "p").unwrap()
        };
        // Killed after the event import committed: the same task redelivered.
        let killed = running(event_submitted(true));
        let rows = [in_progress("own", &killed)];
        assert_eq!(find(&rows, "own").as_deref(), Some("event-import"));
        // Killed after the event section was recorded applied, before the
        // Projects step or the final receipt.
        let mut after_event = running(event_submitted(false));
        after_event.sections[1].status = applied_status();
        assert_eq!(
            find(&[in_progress("own", &after_event)], "own").as_deref(),
            Some("event-import")
        );
        // Abandoned, then recovered by a later Preview and Apply: a newer
        // Preview record (carrying the history) or a refused attempt does
        // not hide the abandoned work.
        let mut preview = killed.clone();
        preview.mode = ApplyMode::Preview;
        preview.outcome = Outcome::Previewed;
        let rows = [
            row("preview", Some(&preview)),
            in_progress("abandoned", &killed),
        ];
        assert_eq!(find(&rows, "new-task").as_deref(), Some("event-import"));
        assert_eq!(find(&rows, "preview").as_deref(), Some("event-import"));
        // Never once a receipt finished, nor for an application that ended
        // with its event settled, nor a supplement, nor another package.
        let mut finished = after_event.clone();
        finished.outcome = Outcome::Applied;
        let rows = [
            row("done", Some(&finished)),
            in_progress("abandoned", &killed),
        ];
        assert_eq!(find(&rows, "new-task"), None);
        let mut reported = row("report", None);
        reported.annotations = Some(historical_annotations("p", "done", "e", ApplyMode::Apply));
        assert_eq!(
            find(&[reported, in_progress("abandoned", &killed)], "new-task"),
            None
        );
        let mut ended = after_event.clone();
        ended.outcome = Outcome::Failed;
        let mut ended_row = row("ended", Some(&ended));
        ended_row.execution_status = "FAILED".into();
        assert_eq!(find(&[ended_row], "new-task"), None);
        let mut supplement = after_event.clone();
        supplement.resumed_from = Some("done".into());
        assert_eq!(find(&[in_progress("own", &supplement)], "own"), None);
        assert_eq!(
            unfinished_event_submission(&[in_progress("own", &killed)], "own", "t", "other")
                .unwrap(),
            None
        );
        // A run killed before it began the event import has nothing to adopt.
        let mut early = running(Default::default());
        early.sections[1].status = SectionStatus::Pending;
        assert_eq!(find(&[in_progress("own", &early)], "own"), None);
    }

    #[test]
    fn an_interrupted_applications_event_proof_binds_its_exact_scope() {
        use crate::services::import::configuration_package_apply::SectionRecord;
        use sequent_core::election_config::archive::Artifact;
        use sequent_core::election_config::package_contract::{CensusRequirement, SectionState};
        let carried = [
            (Section::TenantSettings, "tenant_settings.json"),
            (Section::Trustees, "trustees_public.json"),
            (Section::ElectionEvent, "official_election_setup.zip"),
        ];
        let requirements = Requirements {
            sections: vec![Section::ElectionEvent],
            census: CensusRequirement::Required,
        };
        let mut coverage = record(Outcome::Running).coverage;
        for (section, member) in carried {
            coverage.sections.insert(
                section,
                SectionState::Present {
                    members: vec![member.into()],
                },
            );
        }
        coverage.census = SectionState::Present {
            members: vec!["export_voters-e1.csv".into()],
        };
        // The plan a request makes: the carried sections it selects.
        let request = |sections: &[Section]| PackagePlan {
            package_sha256: "p".into(),
            requirements: requirements.clone(),
            coverage: coverage.clone(),
            payloads: carried
                .iter()
                .filter(|(section, _)| sections.contains(section))
                .map(|(section, member)| {
                    (
                        *section,
                        vec![Artifact {
                            name: (*member).into(),
                            bytes: vec![],
                        }],
                    )
                })
                .collect(),
        };
        // The first whole Apply skipped Tenant Settings, chose Projects with
        // a timezone, and was killed after its event import committed.
        let original = request(&[Section::Trustees, Section::ElectionEvent]);
        let mut interrupted = record(Outcome::Running);
        interrupted.coverage = coverage.clone();
        interrupted.managed_requirements = Some(requirements.clone());
        interrupted.selection =
            Some(Selection::parse(&["trustees", "election-event", "census"]).unwrap());
        interrupted.sections = Section::APPLY_ORDER
            .iter()
            .map(|section| SectionRecord {
                section: *section,
                members: original
                    .payloads
                    .get(section)
                    .map(|files| files.iter().map(|f| f.name.clone()).collect())
                    .unwrap_or_default(),
                status: match section {
                    Section::TenantSettings => SectionStatus::Skipped,
                    Section::ElectionEvent => SectionStatus::Submitting {
                        task_id: Some("event-import".into()),
                    },
                    Section::Trustees => applied_status(),
                    _ => SectionStatus::NotIncluded,
                },
                history: if *section == Section::ElectionEvent {
                    event_submitted(true)
                } else {
                    Default::default()
                },
            })
            .collect();
        interrupted.projects = Some(ProjectsRecord {
            choice: ProjectsChoice::Import,
            status: ProjectsStatus::Pending,
            history: ProjectsHistory::default(),
            timezone: Some("Asia/Manila".into()),
            operator: Some("ada".into()),
        });
        let mut abandoned = row("abandoned", Some(&interrupted));
        abandoned.execution_status = "IN_PROGRESS".into();
        // A newer Preview that chose other sections is not the record the
        // proof is bound to: the interrupted Apply's own is.
        let mut wider = interrupted.clone();
        wider.mode = ApplyMode::Preview;
        wider.outcome = Outcome::Previewed;
        wider.selection = Some(Selection::all());
        let rows = [row("wider-preview", Some(&wider)), abandoned];
        let (task, bound) = unfinished_event_application(&rows, "new-task", "t", "p")
            .unwrap()
            .expect("the interrupted application is found");
        assert_eq!(task, "event-import");
        assert_eq!(bound, interrupted);
        let zone = Some("Asia/Manila");
        let import = ProjectsChoice::Import;

        // The same scope replays: the stored selector's sections over carried
        // members, census with the event, Projects and timezone.
        assert!(same_recovery_scope(&bound, &original, import, zone));
        // A legacy record without a selector compares by what it carried.
        let mut legacy = bound.clone();
        legacy.selection = None;
        assert!(same_recovery_scope(&legacy, &original, import, zone));
        // An older record without the optional messaging key is the same.
        let mut older = bound.clone();
        older.coverage.sections.remove(&Section::MessagingAccounts);
        let mut current = original.clone();
        current
            .coverage
            .sections
            .insert(Section::MessagingAccounts, SectionState::NotIncluded);
        assert!(same_recovery_scope(&older, &current, import, zone));

        // A changed scope never inherits the proof: previously skipped
        // Tenant Settings newly selected, Trustees dropped, the event (and
        // its census) dropped, Projects unchecked, another timezone, other
        // requirements or census coverage.
        let all = request(&[
            Section::TenantSettings,
            Section::Trustees,
            Section::ElectionEvent,
        ]);
        assert!(!same_recovery_scope(&bound, &all, import, zone));
        assert!(!same_recovery_scope(
            &bound,
            &request(&[Section::ElectionEvent]),
            import,
            zone
        ));
        assert!(!same_recovery_scope(
            &bound,
            &request(&[Section::Trustees]),
            import,
            zone
        ));
        assert!(!same_recovery_scope(
            &bound,
            &original,
            ProjectsChoice::Skip,
            None
        ));
        assert!(!same_recovery_scope(
            &bound,
            &original,
            import,
            Some("Europe/Madrid")
        ));
        let mut optional = original.clone();
        optional.requirements.census = CensusRequirement::Optional;
        assert!(!same_recovery_scope(&bound, &optional, import, zone));
        let mut no_census = original.clone();
        no_census.coverage.census = SectionState::NotIncluded;
        assert!(!same_recovery_scope(&bound, &no_census, import, zone));
        // ...including a legacy all-sections interruption retried with
        // today's default, which leaves Trustees out.
        let mut legacy_all = legacy.clone();
        legacy_all.projects = None;
        for section in legacy_all.sections.iter_mut() {
            if section.section == Section::TenantSettings {
                section.members = vec!["tenant_settings.json".into()];
            }
        }
        assert!(same_recovery_scope(
            &legacy_all,
            &all,
            ProjectsChoice::Skip,
            None
        ));
        let default = request(&[Section::TenantSettings, Section::ElectionEvent]);
        assert!(!same_recovery_scope(
            &legacy_all,
            &default,
            ProjectsChoice::Skip,
            None
        ));
    }

    #[test]
    fn a_legacy_signed_v1_subset_dropping_the_committed_event_still_meets_its_interrupted_application(
    ) {
        use crate::services::import::configuration_package_apply::SectionRecord;
        use crate::services::import::configuration_package_target::tests::verified;
        use sequent_core::election_config::archive::Artifact;
        // Classic signed V1, no portable messaging member: admitted without
        // the browser anti-replay rule.
        let v1 = verified(json!([]));
        assert!(v1.members.is_empty());
        let carried = [
            (Section::Trustees, "trustees_public.json"),
            (Section::ElectionEvent, "official_election_setup.zip"),
        ];
        let coverage = record(Outcome::Running).coverage;
        let request = |sections: &[Section]| PackagePlan {
            package_sha256: "p".into(),
            requirements: Requirements::default(),
            coverage: coverage.clone(),
            payloads: carried
                .iter()
                .filter(|(section, _)| sections.contains(section))
                .map(|(section, member)| {
                    (
                        *section,
                        vec![Artifact {
                            name: (*member).into(),
                            bytes: vec![],
                        }],
                    )
                })
                .collect(),
        };
        let whole = request(&[Section::Trustees, Section::ElectionEvent]);
        let subset = request(&[Section::Trustees]);
        let zone = Some("Asia/Manila");
        // A whole Apply (Projects chosen) committed the event, then stopped:
        // before its Projects write began, and after it began.
        let interrupted = |projects_in_flight: bool| {
            let mut stopped = record(Outcome::Running);
            stopped.coverage = coverage.clone();
            stopped.sections = Section::APPLY_ORDER
                .iter()
                .map(|section| SectionRecord {
                    section: *section,
                    members: whole
                        .payloads
                        .get(section)
                        .map(|files| files.iter().map(|f| f.name.clone()).collect())
                        .unwrap_or_default(),
                    status: match section {
                        Section::Trustees | Section::ElectionEvent => applied_status(),
                        _ => SectionStatus::NotIncluded,
                    },
                    history: if *section == Section::ElectionEvent {
                        event_submitted(false)
                    } else {
                        Default::default()
                    },
                })
                .collect();
            stopped.projects = Some(ProjectsRecord {
                choice: ProjectsChoice::Import,
                status: ProjectsStatus::Pending,
                history: ProjectsHistory {
                    in_flight: projects_in_flight,
                    ..Default::default()
                },
                timezone: zone.map(str::to_owned),
                operator: Some("ada".into()),
            });
            let mut row = row("abandoned", Some(&stopped));
            row.execution_status = "IN_PROGRESS".into();
            row
        };
        let event = derived_event_id("t", "p");
        // The gate's own steps in its order (the task-type and chain reads
        // between them are database lookups), with Projects still requested.
        let gate = |rows: &[TasksExecution], plan: &PackagePlan| -> anyhow::Result<bool> {
            if seeks_interrupted_event(Some(&v1), "t", plan, &event).is_none() {
                return Ok(false);
            }
            let Some((task, stopped)) = unfinished_event_application(rows, "new-task", "t", "p")?
            else {
                return Ok(false);
            };
            require_recovery_scope(&stopped, &task, plan, ProjectsChoice::Import, zone)?;
            Ok(true)
        };

        // The fresh request's lack of the event no longer short-circuits.
        assert!(seeks_interrupted_event(Some(&v1), "t", &subset, &event).is_some());
        for projects_in_flight in [false, true] {
            let rows = [interrupted(projects_in_flight)];
            // Dropping the event is refused, never a fresh subset whose
            // Projects step could settle the marker as no schedule.
            let refused = gate(&rows, &subset).unwrap_err().to_string();
            assert!(refused.contains("interrupted after its election event was imported"));
            assert!(refused.contains("event-import"));
            // The consistent V1 request resumes it.
            assert!(gate(&rows, &whole).unwrap());
        }
        // Without an interrupted application, a request without the event
        // proceeds as before (nothing adopted, nothing refused here).
        assert!(!gate(&[], &subset).unwrap());
        // Unsigned deliveries never look.
        assert!(seeks_interrupted_event(None, "t", &whole, &event).is_none());
        // Nor for another event.
        assert!(seeks_interrupted_event(Some(&v1), "t", &whole, "other").is_none());
    }

    #[test]
    fn the_projects_write_rechecks_the_exact_source_and_every_chain_under_the_lock() {
        use crate::services::import::configuration_package_target::{
            derived_companion_event_id, projects_source_drift, ChainHead,
        };
        use sequent_core::election_config::companion::CompanionRole;
        use sequent_core::election_config::package_verify::LastImport;
        let manifest = "ab".repeat(32);
        let official = derived_event_id("t", "pkg");
        let rehearsal = derived_companion_event_id("t", "pkg", CompanionRole::Rehearsal);
        let at = |revision: u64, digest: &str, event: &str| {
            Some((
                LastImport {
                    revision,
                    manifest_sha256: digest.to_owned(),
                },
                event.to_owned(),
            ))
        };
        let chains = |official_head, companion_head| {
            vec![
                ChainHead {
                    expected_event_id: official.clone(),
                    head: official_head,
                },
                ChainHead {
                    expected_event_id: rehearsal.clone(),
                    head: companion_head,
                },
            ]
        };
        let exact = chains(at(7, &manifest, &official), at(7, &manifest, &rehearsal));
        let drift = |readmitted: Option<&str>, chains: &[ChainHead], found: usize| {
            projects_source_drift(&manifest, 7, readmitted, chains, found)
        };
        assert_eq!(drift(Some(&manifest), &exact, 2), None);
        // Trust changed (no longer verifies) or other bytes.
        assert!(drift(None, &exact, 2).is_some());
        assert!(drift(Some(&"cd".repeat(32)), &exact, 2).is_some());
        // A newer import of the configuration committed meanwhile, or its
        // chain row is gone.
        let newer = "ef".repeat(32);
        assert!(drift(
            Some(&manifest),
            &chains(at(8, &newer, &official), at(7, &manifest, &rehearsal)),
            2
        )
        .is_some());
        assert!(drift(
            Some(&manifest),
            &chains(None, at(7, &manifest, &rehearsal)),
            2
        )
        .is_some());
        // A newer companion-only revision: the official head is unchanged,
        // and still the plan's source is not current.
        assert!(drift(
            Some(&manifest),
            &chains(at(7, &manifest, &official), at(8, &newer, &rehearsal)),
            2
        )
        .is_some());
        assert!(drift(
            Some(&manifest),
            &chains(at(7, &manifest, &official), None),
            2
        )
        .is_some());
        // A chain row names another event (even the official one for the
        // companion's chain): history is not proof.
        assert!(drift(
            Some(&manifest),
            &chains(at(7, &manifest, &official), at(7, &manifest, &official)),
            2
        )
        .is_some());
        assert!(drift(
            Some(&manifest),
            &chains(
                at(7, &manifest, "another-event"),
                at(7, &manifest, &rehearsal)
            ),
            2
        )
        .is_some());
        // An official or companion election was deleted; no chain at all.
        assert!(drift(Some(&manifest), &exact, 1).is_some());
        assert!(drift(Some(&manifest), &[], 0).is_some());
    }

    #[test]
    fn a_request_timezone_is_carried_only_with_import() {
        let body: ApplyConfigurationPackageBody = serde_json::from_value(json!({
            "tenant_id": "t", "document_id": "d", "mode": "preview",
            "event_import": {"tenant_id": "t", "document_id": "d"},
            "executed_by": "ada", "projects": "import", "projects_timezone": "Asia/Manila",
        }))
        .unwrap();
        assert_eq!(body.projects_timezone.as_deref(), Some("Asia/Manila"));
        let older: ApplyConfigurationPackageBody = serde_json::from_value(json!({
            "tenant_id": "t", "document_id": "d", "mode": "apply",
            "event_import": {"tenant_id": "t", "document_id": "d"},
            "executed_by": "ada",
        }))
        .unwrap();
        assert!(older.projects_timezone.is_none());
        assert!(serde_json::to_value(&older)
            .unwrap()
            .get("projects_timezone")
            .is_none());
    }

    /// Whether another connection could take the tenant's import lock now.
    async fn import_lock_is_free(pool: &deadpool_postgres::Pool, tenant: &str) -> bool {
        let key = crate::postgres::configuration_packages::import_lock_key(tenant).unwrap();
        let mut client = pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let free: bool = tx
            .query_one(
                "SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0))",
                &[&key],
            )
            .await
            .unwrap()
            .get(0);
        tx.rollback().await.unwrap();
        free
    }

    /// Needs the PostgreSQL server `HASURA_DB__*` names.
    #[tokio::test]
    async fn holding_imports_blocks_other_connections_until_dropped_and_never_returns_to_the_pool()
    {
        use crate::postgres::configuration_packages::hold_imports;
        let pool = super::apply_test_schema::pool().await;
        let tenant = uuid::Uuid::new_v4().to_string();
        assert!(import_lock_is_free(&pool, &tenant).await);

        let size = pool.status().size;
        let held = hold_imports(&pool, &tenant).await.unwrap();
        // Its connection left the pool: nothing else can be handed it, held.
        assert_eq!(pool.status().size, size.saturating_sub(1));
        assert!(!import_lock_is_free(&pool, &tenant).await);
        // Another tenant's imports are not held back.
        assert!(import_lock_is_free(&pool, &uuid::Uuid::new_v4().to_string()).await);

        // Probe once while held, then drop it: closing the connection releases
        // the lock asynchronously. This exercises the retry path regardless of
        // how quickly PostgreSQL observes the closed connection.
        let mut held = Some(held);
        let mut free = false;
        for _ in 0..50 {
            if import_lock_is_free(&pool, &tenant).await {
                assert!(held.is_none(), "the lock was released before its hold");
                free = true;
                break;
            }
            drop(held.take());
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(free, "the lock outlived its hold");

        // A refused hold takes no connection at all.
        let size = pool.status().size;
        assert!(hold_imports(&pool, "not-a-uuid").await.is_err());
        assert_eq!(pool.status().size, size);
    }

    /// Needs the PostgreSQL server `HASURA_DB__*` names; rolls back.
    #[tokio::test]
    async fn the_tenant_record_update_writes_only_its_four_fields_under_a_lock() {
        use crate::postgres::tenant::{lock_tenant, update_tenant_configuration};
        let pool = super::apply_test_schema::pool().await;
        let mut client = pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let tenant = uuid::Uuid::new_v4();
        crate::postgres::tenant::allow_configuration_signing_change(&tx, &tenant.to_string())
            .await
            .unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.tenant (id, slug, is_active, settings, test) VALUES ($1, $2, true, $3, 1)",
            &[&tenant, &format!("keep-{tenant}"), &json!({"configuration_signing": {"policy": "required"}, "gapi_key": {"k": "v"}})],
        )
        .await
        .unwrap();
        let mut current = lock_tenant(&tx, &tenant.to_string()).await.unwrap();
        current.slug = "ignored".into();
        current.is_active = false;
        current.test = Some(9);
        current.settings = Some(
            json!({"configuration_signing": {"policy": "required"}, "gapi_key": {"k": "v"}, "i18n": {}}),
        );
        current.voting_channels = Some(json!({"online": true}));
        update_tenant_configuration(&tx, &current).await.unwrap();
        let row = tx
            .query_one("SELECT slug, is_active, test, settings, voting_channels FROM sequent_backend.tenant WHERE id = $1", &[&tenant])
            .await
            .unwrap();
        assert_eq!(row.get::<_, String>(0), format!("keep-{tenant}"));
        assert!(row.get::<_, bool>(1));
        assert_eq!(row.get::<_, Option<i32>>(2), Some(1));
        assert_eq!(
            row.get::<_, serde_json::Value>(3)["gapi_key"],
            json!({"k": "v"})
        );
        assert_eq!(row.get::<_, serde_json::Value>(4), json!({"online": true}));
        tx.rollback().await.unwrap();
    }

    /// Needs the PostgreSQL server `HASURA_DB__*` names (see
    /// tests/support/schema.rs); rolls back everything it writes.
    #[tokio::test]
    async fn earlier_runs_and_registered_trustees_are_read_back_per_tenant() {
        let pool = super::apply_test_schema::pool().await;
        let mut client = pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let (tenant, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        for id in [tenant, other] {
            tx.execute(
                "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
                &[&id, &format!("apply-{id}")],
            )
            .await
            .unwrap();
        }
        let kind = ETasksExecution::APPLY_CONFIGURATION_PACKAGE.to_string();
        for (id, owner, sha) in [
            (uuid::Uuid::new_v4(), tenant, "aaaa"),
            (uuid::Uuid::new_v4(), tenant, "bbbb"),
            (uuid::Uuid::new_v4(), other, "aaaa"),
        ] {
            tx.execute(
                "INSERT INTO sequent_backend.tasks_execution (id, tenant_id, name, type, execution_status, executed_by_user, annotations) VALUES ($1, $2, 'Apply', $3, 'SUCCESS', 'ada', $4)",
                &[&id, &owner, &kind, &serde_json::json!({PACKAGE_SHA256_KEY: sha})],
            )
            .await
            .unwrap();
        }
        let found =
            get_tasks_by_annotation(&tx, &tenant.to_string(), &kind, PACKAGE_SHA256_KEY, "aaaa")
                .await
                .unwrap();
        assert_eq!(found.len(), 1, "only this tenant's runs of this package");
        let task = &found[0];
        let task_id = uuid::Uuid::parse_str(&task.id).unwrap();
        let receipt = historical_annotations("aaaa", "original", "event", ApplyMode::Preview);
        let busy = unclaimed(anyhow!("another delivery holds the claim"));
        // The same conditional UPDATE runs for a competing delivery. Neither
        // a live owner's marker nor either terminal outcome may be overwritten.
        for status in ["IN_PROGRESS", "SUCCESS", "FAILED"] {
            tx.execute("UPDATE sequent_backend.tasks_execution SET execution_status=$2, annotations=$3 WHERE id=$1",
                &[&task_id, &status, &receipt]).await.unwrap();
            assert_eq!(fail_delivery(&tx, task, &busy).await.unwrap(), 0);
            let saved = get_task_by_id_with_transaction(&tx, &task.tenant_id, &task.id)
                .await
                .unwrap();
            assert_eq!(saved.execution_status, status);
            assert_eq!(saved.annotations.as_ref(), Some(&receipt));
        }
        tx.execute("UPDATE sequent_backend.tasks_execution SET execution_status='IN_PROGRESS', annotations=NULL WHERE id=$1", &[&task_id]).await.unwrap();
        assert_eq!(fail_delivery(&tx, task, &busy).await.unwrap(), 1);
        assert_eq!(found[0].tenant_id, tenant.to_string());

        let id = insert_trustee(&tx, &tenant.to_string(), "t1", "c2lnbg==", "c2hhcmU=", None)
            .await
            .unwrap();
        let trustees = get_all_trustees(&tx, &tenant.to_string()).await.unwrap();
        assert_eq!(trustees.len(), 1);
        assert_eq!(trustees[0].id, id);
        assert_eq!(trustees[0].public_key.as_deref(), Some("c2lnbg=="));
        assert_eq!(
            trustees[0].share_encryption_public_key.as_deref(),
            Some("c2hhcmU=")
        );
        assert!(get_all_trustees(&tx, &other.to_string())
            .await
            .unwrap()
            .is_empty());
        tx.rollback().await.unwrap();
    }
}
