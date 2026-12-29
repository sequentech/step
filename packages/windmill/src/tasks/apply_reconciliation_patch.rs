// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Applies the `target = Sequent` diff of an already-computed reconciliation
//! round — the Sequent-patch document `generate_reconciliation_patches`
//! produced, not recomputed (spec: "calculated in the first diff, not
//! recalculated"). Per-voter atomic; failures are collected and reported at
//! the end rather than aborting (spec, "Implementation Requirements"). There
//! is no `datafix_reconciliation_import` row to mutate, and no downloadable
//! row-failures document either — the outcome is reported as a bounded,
//! structured task annotation and a single electoral log entry, not written
//! back onto anything else.

use crate::postgres::election_event::{get_election_event_by_id, ElectionEventDatafix};
use crate::services::audit_log::{AdminAction, AdminChange, AuditActor, AuditObject, FieldChange};
use crate::services::consolidation::eml_generator::ValidateAnnotations;
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::electoral_log_action::ActionLog;
use crate::services::external::reconciliation::apply::{apply_voter_changes, VoterApplyOutcome};
use crate::services::external::reconciliation::bulk_create::apply_voters_added_bulk;
use crate::services::external::reconciliation::diff::{DiffItem, ReconciliationApplyEnvelope};
use crate::services::external::reconciliation::patch::DiffItemArrayWriter;
use crate::services::external::reconciliation::round::{
    download_round_document, get_generated_round, load_round_envelope,
};
use crate::services::external::types::{
    ReconciliationChangeCategory, ReconciliationPatchSource, SequentReconciliationField,
};
use crate::services::external::utils::set_datafix_reconciliation_state;
use crate::services::serialize_tasks_logs::append_general_log;
use crate::services::task_audit;
use crate::services::tasks_execution::{update_fail, update_with_annotations};
use crate::tasks::audit_log_outbox::kick_audit_log_outbox;
use crate::types::error::{Error, Result};
use anyhow::Context;
use celery::error::TaskError;
use electoral_log::messages::newtypes::ExternalReconciliationKind;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::hasura::extra::TasksExecutionStatus;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::future::Future;
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;
use tracing::{error, info, instrument};

const VOTER_ADD_APPLY_BATCH_SIZE: usize = 5_000;
const MAX_RECONCILIATION_ROW_FAILURE_DETAILS: usize = 1_000;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ApplyReconciliationPatchBody {
    pub tenant_id: String,
    pub election_event_id: String,
    /// Which external system produced the round being applied — gates the
    /// source-specific bookkeeping below (e.g. Datafix's own `Sequence`
    /// tracking); the per-voter Sequent apply itself doesn't care.
    pub source: ReconciliationPatchSource,
    /// The `ReconciliationDiff` envelope document from the generate round
    /// being applied — re-fetched and re-parsed here, never trusted from the
    /// client, for the safety checks below (staleness, external side clean).
    /// Only the envelope of a successful generate task of this election
    /// event is read, and both it and the Sequent apply stream it references
    /// must match the hashes that task recorded.
    pub diff_document_id: String,
    pub applied_by_user_id: String,
    pub applied_by_username: Option<String>,
}

#[derive(Serialize)]
struct ReconciliationTaskRowFailure {
    voter_id: String,
    reason: String,
}

#[derive(Serialize)]
struct ApplyReconciliationTaskAnnotations {
    /// Reserved for task-result document compatibility. Row-failure details
    /// are currently carried as the bounded sample below.
    document_id: Option<String>,
    reconciliation_row_failure_count: usize,
    reconciliation_row_failures_truncated: bool,
    reconciliation_row_failures: Vec<ReconciliationTaskRowFailure>,
}

/// Bounded task-facing failure summary. Retry eligibility and operator-facing
/// totals use `total_count`; only the first N details are retained for the
/// task annotation and browser table.
#[derive(Debug, Default)]
struct RowFailureSummary {
    total_count: usize,
    details: Vec<(String, String)>,
}

impl RowFailureSummary {
    fn record(&mut self, voter_id: String, reason: String) {
        self.total_count += 1;
        if self.details.len() < MAX_RECONCILIATION_ROW_FAILURE_DETAILS {
            self.details.push((voter_id, reason));
        }
    }

    fn extend(&mut self, failures: impl IntoIterator<Item = (String, String)>) {
        for (voter_id, reason) in failures {
            self.record(voter_id, reason);
        }
    }

    fn has_failures(&self) -> bool {
        self.total_count > 0
    }

    fn is_truncated(&self) -> bool {
        self.total_count > self.details.len()
    }
}

/// Enforces the NDJSON contract while retaining only the completed voter ids.
/// A repeated non-contiguous voter is a malformed apply artifact, not another
/// independent row, because its old-value validation would observe mutations
/// made by the first group.
#[derive(Debug, Default)]
struct VoterGroupTracker {
    current: Option<String>,
    completed: HashSet<String>,
}

impl VoterGroupTracker {
    fn switch_to(&mut self, voter_id: &str) -> std::result::Result<Option<String>, String> {
        if self.current.as_deref() == Some(voter_id) {
            return Ok(None);
        }
        if self.completed.contains(voter_id) {
            return Err(format!(
                "Invalid Sequent apply stream: voter {voter_id} appears in more than one non-contiguous group"
            ));
        }

        let previous = self.current.replace(voter_id.to_string());
        if let Some(completed) = previous.as_ref() {
            self.completed.insert(completed.clone());
        }
        Ok(previous)
    }

    fn finish(self) -> Option<String> {
        self.current
    }
}

/// Applies every `target = Sequent` item of the round `diff_document_id`
/// points to, one voter at a time, per-row atomic (spec: "a row failure does
/// not abort the process" — every voter is still attempted). Row failures are
/// reported as structured task annotations and rendered by the wizard. A
/// completed per-row apply is `SUCCESS` even when some rows were safely
/// rejected; `FAILED` is reserved for an infrastructure/orchestration error.
/// Same-Sequence retry eligibility is tracked independently on the election
/// event whenever the complete row-failure count is non-zero.
#[instrument(
    skip_all,
    fields(
        tenant_id = %body.tenant_id,
        election_event_id = %body.election_event_id,
        diff_document_id = %body.diff_document_id
    ),
    err
)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0)]
pub async fn apply_reconciliation_patch(
    body: ApplyReconciliationPatchBody,
    task_execution: TasksExecution,
) -> Result<()> {
    let run = run_apply_reconciliation_patch(&body).await;
    // Once per run, failed or not: each applied voter's audit entry was
    // queued right after its edit.
    kick_audit_log_outbox();
    match run {
        Ok((applied_count, row_failures)) => {
            info!(
                "Reconciliation apply completed: {applied_count} row(s) applied, {} row failure(s)",
                row_failures.total_count
            );

            let mut logs = task_execution.logs.clone();
            logs = append_task_log(&logs, &format!("Applied {applied_count} row(s)."));
            let closing_message = if !row_failures.has_failures() {
                "Task completed successfully".to_string()
            } else {
                format!(
                    "Task completed with {} row failure(s). See the reconciliation result.",
                    row_failures.total_count
                )
            };
            logs = append_task_log(&logs, &closing_message);

            let failures_truncated = row_failures.is_truncated();
            let failure_count = row_failures.total_count;
            let annotations = serde_json::to_value(ApplyReconciliationTaskAnnotations {
                document_id: None,
                reconciliation_row_failure_count: failure_count,
                reconciliation_row_failures_truncated: failures_truncated,
                reconciliation_row_failures: row_failures
                    .details
                    .into_iter()
                    .map(|(voter_id, reason)| ReconciliationTaskRowFailure { voter_id, reason })
                    .collect(),
            })
            .map_err(|err| {
                Error::String(format!(
                    "Error serializing reconciliation task result: {err}"
                ))
            })?;
            update_with_annotations(
                &task_execution.tenant_id,
                &task_execution.id,
                TasksExecutionStatus::SUCCESS,
                logs.unwrap_or_else(|| serde_json::Value::Array(vec![])),
                annotations,
            )
            .await
            .map_err(|err| {
                Error::String(format!("Error storing reconciliation task result: {err}"))
            })?;
            Ok(())
        }
        Err(message) => {
            update_fail(&task_execution, &message).await.ok();
            Err(Error::String(message))
        }
    }
}

/// Appends one log line to `current_logs`, same shape `update_complete`/
/// `update_fail` write — but callable multiple times before a single terminal
/// `update`, since this task has more than one line to add (the applied
/// count and a final result summary) instead of the single summary message
/// those two helpers are built for.
fn append_task_log(
    current_logs: &Option<serde_json::Value>,
    message: &str,
) -> Option<serde_json::Value> {
    serde_json::to_value(append_general_log(current_logs, message)).ok()
}

#[instrument(skip(body), err)]
async fn run_apply_reconciliation_patch(
    body: &ApplyReconciliationPatchBody,
) -> std::result::Result<(usize, RowFailureSummary), String> {
    let mut hasura_client = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| format!("Error getting Hasura client: {err}"))?;
    let hasura_transaction = hasura_client
        .transaction()
        .await
        .map_err(|err| format!("Error starting Hasura transaction: {err}"))?;

    let round = get_generated_round(
        &hasura_transaction,
        &body.tenant_id,
        &body.election_event_id,
        &body.diff_document_id,
    )
    .await
    .map_err(|err| format!("Error loading the reconciliation round: {err:?}"))?
    .ok_or_else(|| {
        format!(
            "Reconciliation diff {} was not produced by a successful generate round of this election event",
            body.diff_document_id
        )
    })?;
    let envelope: ReconciliationApplyEnvelope = load_round_envelope(
        &hasura_transaction,
        &body.tenant_id,
        &body.election_event_id,
        &round,
    )
    .await
    .map_err(|err| format!("Error loading the reconciliation diff: {err:?}"))?;

    if envelope.external_patch_document_id.is_some() {
        return Err(
            "The external-side diff is not empty — apply the external patch and re-import first"
                .to_string(),
        );
    }

    // Source-specific bookkeeping: today only Datafix exists, tracking its
    // own last-applied `Sequence` per event annotation — a future
    // non-Datafix source would keep its own independent tracking here
    // instead, under its own arm, without touching the generic apply below.
    if let ReconciliationPatchSource::Datafix { .. } = &body.source {
        let election_event = get_election_event_by_id(
            &hasura_transaction,
            &body.tenant_id,
            &body.election_event_id,
        )
        .await
        .map_err(|err| format!("Error loading election event: {err:?}"))?;
        let datafix_annotations = ElectionEventDatafix(election_event)
            .get_annotations()
            .map_err(|err| format!("Error reading Datafix configuration: {err}"))?;

        // Apply-time Sequence check: reject only if this round is stale
        // relative to the current one. Unlike the earlier table-backed design,
        // there's no "already fully applied at this same Sequence" row to detect
        // a bare retry against — re-running apply against the same
        // diff_document_id simply re-applies the same Sequent-side items, which
        // is safe (the underlying per-voter operations are themselves
        // idempotent) but will post a second electoral log entry. Acceptable:
        // the frontend only calls apply when there's something outstanding to
        // apply in the first place, so an accidental retry here is a rare
        // double-click, not a normal path.
        match datafix_annotations.last_applied_sequence {
            Some(last_applied) if envelope.sequence < last_applied => {
                return Err(format!(
                    "Reconciliation round Sequence {} is older than the current round ({last_applied})",
                    envelope.sequence
                ));
            }
            Some(last_applied)
                if envelope.sequence == last_applied
                    && !datafix_annotations.last_apply_had_failures =>
            {
                return Err(format!(
                    "Reconciliation round Sequence {} was already applied successfully; this envelope is diff-only",
                    envelope.sequence
                ));
            }
            _ => {}
        }
    }

    if !envelope.apply_allowed {
        return Err(format!(
            "Reconciliation round Sequence {} is a diff-only convergence check and cannot be applied",
            envelope.sequence
        ));
    }

    let realm = get_event_realm(&body.tenant_id, &body.election_event_id);
    let patch_temp = download_round_document(
        &hasura_transaction,
        &body.tenant_id,
        &body.election_event_id,
        &envelope.sequent_patch_document_id,
        &round.sequent_patch_sha256,
    )
    .await
    .map_err(|err| format!("Error loading the Sequent apply stream: {err:?}"))?;

    let mut keycloak_client = get_keycloak_pool()
        .await
        .get()
        .await
        .map_err(|err| format!("Error getting Keycloak client: {err}"))?;
    let keycloak_transaction = keycloak_client
        .transaction()
        .await
        .map_err(|err| format!("Error starting Keycloak transaction: {err}"))?;

    let voter_group_name = std::env::var("KEYCLOAK_VOTER_GROUP_NAME")
        .map_err(|err| format!("Error getting env var KEYCLOAK_VOTER_GROUP_NAME: {err:?}"))?;
    let mut row_failures = RowFailureSummary::default();
    let mut applied_voters_count: usize = 0;
    let mut pending_voters_added: HashMap<String, Vec<DiffItem>> = HashMap::new();

    // Applied old/new values are also streamed to disk. The electoral-log
    // API ultimately needs one byte artifact, but no second Vec<DiffItem> is
    // retained while the apply itself runs.
    let audit_temp = tempfile::NamedTempFile::new()
        .map_err(|err| format!("Error creating reconciliation audit artifact: {err}"))?;
    let audit_file = audit_temp
        .reopen()
        .map_err(|err| format!("Error opening reconciliation audit artifact: {err}"))?;
    let mut audit_writer = DiffItemArrayWriter::start(BufWriter::new(audit_file))
        .map_err(|err| format!("Error starting reconciliation audit artifact: {err}"))?;

    // Consume one contiguous voter group at a time. `VoterGroupTracker`
    // rejects any voter that reappears after its first group, making the
    // generator/apply ordering contract self-enforcing.
    let patch_file = File::open(patch_temp.path())
        .map_err(|err| format!("Error opening the Sequent apply stream: {err}"))?;
    let stream =
        serde_json::Deserializer::from_reader(BufReader::new(patch_file)).into_iter::<DiffItem>();
    let mut voter_groups = VoterGroupTracker::default();
    let mut current_items: Vec<DiffItem> = Vec::new();
    for item in stream {
        let item = item.map_err(|err| format!("Invalid Sequent apply stream item: {err}"))?;
        if let Some(completed_voter) = voter_groups.switch_to(&item.voter_username)? {
            process_voter_group(
                &hasura_transaction,
                &keycloak_transaction,
                body,
                &realm,
                &voter_group_name,
                completed_voter,
                std::mem::take(&mut current_items),
                &mut pending_voters_added,
                &mut audit_writer,
                &mut applied_voters_count,
                &mut row_failures,
            )
            .await?;
        }
        current_items.push(item);
    }
    if let Some(voter_username) = voter_groups.finish() {
        process_voter_group(
            &hasura_transaction,
            &keycloak_transaction,
            body,
            &realm,
            &voter_group_name,
            voter_username,
            current_items,
            &mut pending_voters_added,
            &mut audit_writer,
            &mut applied_voters_count,
            &mut row_failures,
        )
        .await?;
    }
    flush_voters_added(
        &hasura_transaction,
        &keycloak_transaction,
        body,
        &realm,
        &voter_group_name,
        &mut pending_voters_added,
        &mut audit_writer,
        &mut applied_voters_count,
        &mut row_failures,
    )
    .await?;

    let mut audit_file = audit_writer
        .finish()
        .map_err(|err| format!("Error finishing reconciliation audit artifact: {err}"))?;
    audit_file
        .flush()
        .map_err(|err| format!("Error flushing reconciliation audit artifact: {err}"))?;

    if let ReconciliationPatchSource::Datafix { .. } = &body.source {
        set_datafix_reconciliation_state(
            &hasura_transaction,
            &body.tenant_id,
            &body.election_event_id,
            envelope.sequence,
            row_failures.has_failures(),
        )
        .await
        .map_err(|err| format!("Error storing Datafix reconciliation state: {err:?}"))?;
    }

    record_changes_applied(&hasura_transaction, body, &envelope, audit_temp.path())
        .await
        .map_err(|err| format!("Error storing reconciliation electoral log: {err:?}"))?;

    keycloak_transaction
        .commit()
        .await
        .map_err(|err| format!("Error committing Keycloak transaction: {err}"))?;

    // The voters added to Keycloak stay from here on, whatever becomes of this
    // commit.
    commit_or_record_alone(hasura_transaction, body, &envelope, audit_temp.path())
        .await
        .map_err(|err| format!("Error committing transaction: {err}"))?;
    Ok((applied_voters_count, row_failures))
}

/// Records the run-level entry of an apply attempt in `hasura_transaction`,
/// also when every row failed. `applied_items` is the JSON file of the old and
/// new values that were actually applied.
async fn record_changes_applied(
    hasura_transaction: &deadpool_postgres::Transaction<'_>,
    body: &ApplyReconciliationPatchBody,
    envelope: &ReconciliationApplyEnvelope,
    applied_items: &Path,
) -> anyhow::Result<()> {
    let artifact =
        std::fs::read(applied_items).context("Error reading reconciliation audit artifact")?;
    ActionLog::for_the_system(hasura_transaction, &body.tenant_id, &body.election_event_id)
        .await?
        .external_reconciliation(
            ExternalReconciliationKind::ChangesApplied,
            envelope.sequence,
            envelope.generated_at,
            envelope.source_sha256.clone(),
            None,
            Some(artifact),
            Some(body.applied_by_user_id.clone()),
            body.applied_by_username.clone(),
        )
        .await
}

/// Commits `hasura_transaction`, which recorded the run's entry
/// ([`record_changes_applied`]). If it fails, the entry is recorded on its own:
/// the voters are already committed in Keycloak. The failed commit is still
/// the result.
async fn commit_or_record_alone(
    hasura_transaction: deadpool_postgres::Transaction<'_>,
    body: &ApplyReconciliationPatchBody,
    envelope: &ReconciliationApplyEnvelope,
    applied_items: &Path,
) -> std::result::Result<(), tokio_postgres::Error> {
    let committed = hasura_transaction.commit().await;
    if committed.is_err() {
        if let Err(err) = record_changes_applied_alone(body, envelope, applied_items).await {
            error!("Unable to record the reconciliation applied in Keycloak: {err:#}");
        }
    }
    committed
}

/// [`record_changes_applied`] in a transaction of its own.
async fn record_changes_applied_alone(
    body: &ApplyReconciliationPatchBody,
    envelope: &ReconciliationApplyEnvelope,
    applied_items: &Path,
) -> anyhow::Result<()> {
    let mut client = get_hasura_pool().await.get().await?;
    let transaction = client.transaction().await?;
    record_changes_applied(&transaction, body, envelope, applied_items).await?;
    transaction.commit().await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn process_voter_group<W: Write>(
    hasura_transaction: &deadpool_postgres::Transaction<'_>,
    keycloak_transaction: &deadpool_postgres::Transaction<'_>,
    body: &ApplyReconciliationPatchBody,
    realm: &str,
    voter_group_name: &str,
    voter_username: String,
    voter_items: Vec<DiffItem>,
    pending_voters_added: &mut HashMap<String, Vec<DiffItem>>,
    audit_writer: &mut DiffItemArrayWriter<W>,
    applied_voters_count: &mut usize,
    row_failures: &mut RowFailureSummary,
) -> std::result::Result<(), String> {
    let generated_failures: Vec<String> = voter_items
        .iter()
        .filter(|item| item.category == ReconciliationChangeCategory::ROW_FAILURE)
        .map(|item| {
            item.failure_reason
                .clone()
                .unwrap_or_else(|| "Row was excluded while generating the diff".to_string())
        })
        .collect();
    if !generated_failures.is_empty() {
        row_failures.extend(
            generated_failures
                .into_iter()
                .map(|reason| (voter_username.clone(), reason)),
        );
        return Ok(());
    }

    if voter_items
        .iter()
        .all(|item| item.category == ReconciliationChangeCategory::VOTER_ADDED)
    {
        pending_voters_added.insert(voter_username, voter_items);
        if pending_voters_added.len() >= VOTER_ADD_APPLY_BATCH_SIZE {
            flush_voters_added(
                hasura_transaction,
                keycloak_transaction,
                body,
                realm,
                voter_group_name,
                pending_voters_added,
                audit_writer,
                applied_voters_count,
                row_failures,
            )
            .await?;
        }
        return Ok(());
    }

    match apply_voter_changes(
        hasura_transaction,
        &body.tenant_id,
        &body.election_event_id,
        realm,
        &voter_username,
        &voter_items,
    )
    .await
    {
        Ok(VoterApplyOutcome::Applied) => {
            *applied_voters_count += 1;
            let entry = async {
                match voter_reconciled(body, &voter_username, &voter_items) {
                    Ok(Some(change)) => task_audit::commit(change).await,
                    Ok(None) => Ok(()),
                    Err(err) => Err(err),
                }
            };
            finish_applied_voter(
                &voter_username,
                &voter_items,
                entry,
                audit_writer,
                row_failures,
            )
            .await?;
        }
        Ok(VoterApplyOutcome::Failed { reason }) => {
            row_failures.record(voter_username, reason);
        }
        Err(err) => row_failures.record(voter_username, format!("{err:?}")),
    }
    Ok(())
}

/// What follows one voter's applied Keycloak edit, which the run's transaction
/// cannot roll back: the electoral-log entry first, then the audit artifact,
/// whose failed write ends the run. A failed entry is a row failure, as a
/// failed edit is: the run goes on with the next voters and reports it with the
/// others.
async fn finish_applied_voter<W: Write>(
    voter_username: &str,
    voter_items: &[DiffItem],
    record_entry: impl Future<Output = anyhow::Result<()>>,
    audit_writer: &mut DiffItemArrayWriter<W>,
    row_failures: &mut RowFailureSummary,
) -> std::result::Result<(), String> {
    if let Err(err) = record_entry.await {
        row_failures.record(
            voter_username.to_string(),
            format!("Edited, but its audit entry could not be queued: {err:#}"),
        );
    }
    audit_writer
        .write_batch(voter_items.iter())
        .map_err(|err| format!("Error writing reconciliation audit artifact: {err}"))
}

/// The fields one voter's applied reconciliation items changed, by path.
fn reconciliation_field_changes(items: &[DiffItem]) -> Vec<FieldChange> {
    let mut changes = Vec::new();
    for field in items.iter().filter_map(|item| item.target.sequent_field()) {
        match field {
            SequentReconciliationField::AreaName(old, new) if old != new => changes.push(
                FieldChange::new("area_name", Some(&json!(old)), Some(&json!(new))),
            ),
            SequentReconciliationField::Enabled(old, new) if old != new => changes.push(
                FieldChange::new("enabled", Some(&json!(old)), Some(&json!(new))),
            ),
            SequentReconciliationField::KeycloakUA(old, new) => {
                for (key, value) in new {
                    let previous = old.get(key);
                    if previous != Some(value) {
                        changes.push(FieldChange::new(
                            &format!("attributes.{key}"),
                            previous.map(|previous| json!(previous)).as_ref(),
                            Some(&json!(value)),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    changes.sort_by(|left, right| left.path.cmp(&right.path));
    changes
}

/// The audit entry of one voter's applied reconciliation items, for the admin
/// who applied the file. `None` when they changed nothing.
fn voter_reconciled(
    body: &ApplyReconciliationPatchBody,
    voter_username: &str,
    items: &[DiffItem],
) -> anyhow::Result<Option<AdminChange>> {
    let changes = reconciliation_field_changes(items);
    if changes.is_empty() {
        return Ok(None);
    }
    let voter_id = items
        .iter()
        .find_map(|item| item.voter_id)
        .ok_or_else(|| anyhow::anyhow!("The applied items carry no voter id"))?;
    let actor = AuditActor {
        user_id: Some(body.applied_by_user_id.clone()),
        username: body.applied_by_username.clone(),
        role: None,
    };
    Ok(Some(
        task_audit::change(
            Some(actor),
            task_audit::target(&body.tenant_id, Some(&body.election_event_id))?,
            AuditObject::new(task_audit::VOTER, voter_id, Some(voter_username)),
            AdminAction::Update,
        )
        .with_changes(changes)
        .with_extra(json!({"source": "reconciliation"})),
    ))
}

#[allow(clippy::too_many_arguments)]
async fn flush_voters_added<W: Write>(
    hasura_transaction: &deadpool_postgres::Transaction<'_>,
    keycloak_transaction: &deadpool_postgres::Transaction<'_>,
    body: &ApplyReconciliationPatchBody,
    realm: &str,
    voter_group_name: &str,
    pending_voters_added: &mut HashMap<String, Vec<DiffItem>>,
    audit_writer: &mut DiffItemArrayWriter<W>,
    applied_voters_count: &mut usize,
    row_failures: &mut RowFailureSummary,
) -> std::result::Result<(), String> {
    if pending_voters_added.is_empty() {
        return Ok(());
    }
    let voters_added = std::mem::take(pending_voters_added);
    let voters_added_count = voters_added.len();
    let (bulk_applied, bulk_failures) = apply_voters_added_bulk(
        hasura_transaction,
        keycloak_transaction,
        &body.tenant_id,
        &body.election_event_id,
        realm,
        voter_group_name,
        &voters_added,
    )
    .await
    .map_err(|err| format!("Error bulk-creating added voters: {err:?}"))?;
    *applied_voters_count += voters_added_count - bulk_failures.len();
    audit_writer
        .write_batch(bulk_applied.iter())
        .map_err(|err| format!("Error writing reconciliation audit artifact: {err}"))?;
    row_failures.extend(bulk_failures);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::external::types::ReconciliationPatchTarget;

    #[test]
    fn apply_metadata_ignores_the_large_review_item_array() {
        let json = r#"{
            "items":[{"arbitrary":"review-only"}],
            "sequence":7,
            "generated_at":123,
            "source_sha256":"abc",
            "external_patch_document_id":null,
            "sequent_patch_document_id":"stream-id",
            "apply_allowed":true
        }"#;
        let envelope: ReconciliationApplyEnvelope = serde_json::from_str(json).unwrap();
        assert_eq!(envelope.sequence, 7);
        assert_eq!(envelope.sequent_patch_document_id, "stream-id");
    }

    #[test]
    fn task_annotations_expose_version_stable_structured_row_failures() {
        let annotations = serde_json::to_value(ApplyReconciliationTaskAnnotations {
            document_id: None,
            reconciliation_row_failure_count: 1,
            reconciliation_row_failures_truncated: false,
            reconciliation_row_failures: vec![ReconciliationTaskRowFailure {
                voter_id: "voter-1".to_string(),
                reason: "stale snapshot".to_string(),
            }],
        })
        .unwrap();

        assert_eq!(
            annotations["reconciliation_row_failures"][0]["voter_id"],
            "voter-1"
        );
        assert_eq!(
            annotations["reconciliation_row_failures"][0]["reason"],
            "stale snapshot"
        );
        assert_eq!(annotations["reconciliation_row_failure_count"], 1);
        assert_eq!(annotations["reconciliation_row_failures_truncated"], false);
    }

    #[test]
    fn row_failure_summary_caps_details_without_losing_the_total() {
        let mut summary = RowFailureSummary::default();
        for index in 0..MAX_RECONCILIATION_ROW_FAILURE_DETAILS + 2 {
            summary.record(format!("voter-{index}"), "failed".to_string());
        }

        assert_eq!(
            summary.total_count,
            MAX_RECONCILIATION_ROW_FAILURE_DETAILS + 2
        );
        assert_eq!(
            summary.details.len(),
            MAX_RECONCILIATION_ROW_FAILURE_DETAILS
        );
        assert!(summary.is_truncated());
    }

    #[test]
    fn voter_group_tracker_rejects_a_non_contiguous_repeat() {
        let mut tracker = VoterGroupTracker::default();
        assert_eq!(tracker.switch_to("voter-1").unwrap(), None);
        assert_eq!(tracker.switch_to("voter-1").unwrap(), None);
        assert_eq!(
            tracker.switch_to("voter-2").unwrap(),
            Some("voter-1".to_string())
        );
        assert!(tracker.switch_to("voter-1").is_err());
    }
    fn reconciled_item(field: SequentReconciliationField) -> DiffItem {
        use crate::services::external::types::ReconciliationPatchTarget;
        DiffItem {
            voter_username: "voter".to_string(),
            voter_id: Some(uuid::Uuid::nil()),
            target: ReconciliationPatchTarget::Sequent(Some(field)),
            category: ReconciliationChangeCategory::PROFILE_UPDATE,
            failure_reason: None,
        }
    }

    #[test]
    fn reconciliation_changes_name_every_applied_field_with_both_values() {
        let changes = reconciliation_field_changes(&[
            reconciled_item(SequentReconciliationField::KeycloakUA(
                HashMap::from([("date-of-birth".to_string(), "1990-01-01".to_string())]),
                HashMap::from([("date-of-birth".to_string(), "1991-01-01".to_string())]),
            )),
            reconciled_item(SequentReconciliationField::AreaName(
                "WARD1".to_string(),
                "WARD2".to_string(),
            )),
            reconciled_item(SequentReconciliationField::Enabled(true, true)),
        ]);

        let paths: Vec<&str> = changes.iter().map(|change| change.path.as_str()).collect();
        assert_eq!(paths, ["area_name", "attributes.date-of-birth"]);
        assert_eq!(changes[0].old, Some(json!("WARD1")));
        assert_eq!(changes[0].new, Some(json!("WARD2")));
        assert!(reconciliation_field_changes(&[]).is_empty());
    }

    #[test]
    fn reconciliation_changes_record_enabled_and_skip_an_attribute_that_kept_its_value() {
        let changes = reconciliation_field_changes(&[
            reconciled_item(SequentReconciliationField::Enabled(false, true)),
            reconciled_item(SequentReconciliationField::KeycloakUA(
                HashMap::from([
                    ("kept".to_string(), "1".to_string()),
                    ("changed".to_string(), "2".to_string()),
                ]),
                HashMap::from([
                    ("kept".to_string(), "1".to_string()),
                    ("changed".to_string(), "3".to_string()),
                ]),
            )),
        ]);

        let paths: Vec<&str> = changes.iter().map(|change| change.path.as_str()).collect();
        assert_eq!(paths, ["attributes.changed", "enabled"]);
        assert_eq!(changes[1].old, Some(json!(false)));
        assert_eq!(changes[1].new, Some(json!(true)));
    }

    const TENANT_ID: &str = "7d6f1c2a-5b0e-4e0a-9a43-2f6c1b8d9e10";
    const EVENT_ID: &str = "00000000-0000-4000-8000-00000000000e";

    fn reconciliation_body() -> ApplyReconciliationPatchBody {
        ApplyReconciliationPatchBody {
            tenant_id: TENANT_ID.to_string(),
            election_event_id: EVENT_ID.to_string(),
            source: ReconciliationPatchSource::Datafix {
                county_mun: "county".to_string(),
            },
            diff_document_id: "diff-document".to_string(),
            applied_by_user_id: "admin-id".to_string(),
            applied_by_username: Some("admin".to_string()),
        }
    }

    #[test]
    fn a_reconciled_voter_is_logged_in_the_event_log_for_the_admin_who_applied_the_file() {
        let change = voter_reconciled(
            &reconciliation_body(),
            "voter",
            &[reconciled_item(SequentReconciliationField::AreaName(
                "WARD1".to_string(),
                "WARD2".to_string(),
            ))],
        )
        .unwrap()
        .expect("an entry for a voter the file changed");

        assert_eq!(change.action, AdminAction::Update);
        assert_eq!(change.actor.user_id.as_deref(), Some("admin-id"));
        assert_eq!(change.actor.username.as_deref(), Some("admin"));
        assert_eq!(change.target.tenant_id.to_string(), TENANT_ID);
        assert_eq!(
            change.target.election_event_id.map(|id| id.to_string()),
            Some(EVENT_ID.to_string())
        );
        assert_eq!(change.object.kind, task_audit::VOTER);
        assert_eq!(change.object.id, uuid::Uuid::nil().to_string());
        assert_eq!(change.object.name.as_deref(), Some("voter"));
        assert_eq!(change.extra, json!({"source": "reconciliation"}));
        let [area] = change.changes.as_slice() else {
            panic!("{:?}", change.changes);
        };
        assert_eq!(area.path, "area_name");
    }

    #[test]
    fn a_reconciled_voter_whose_values_stayed_the_same_has_no_entry() {
        let entry = voter_reconciled(
            &reconciliation_body(),
            "voter",
            &[
                reconciled_item(SequentReconciliationField::Enabled(true, true)),
                reconciled_item(SequentReconciliationField::AreaName(
                    "WARD1".to_string(),
                    "WARD1".to_string(),
                )),
            ],
        )
        .unwrap();

        assert!(entry.is_none());
    }

    #[test]
    fn a_reconciled_change_without_a_voter_id_is_an_error() {
        let item = DiffItem {
            voter_id: None,
            ..reconciled_item(SequentReconciliationField::Enabled(false, true))
        };

        assert!(voter_reconciled(&reconciliation_body(), "voter", &[item]).is_err());
    }

    #[test]
    fn bulk_failures_are_counted_with_the_row_failures() {
        let mut summary = RowFailureSummary::default();
        assert!(!summary.has_failures());

        summary.record("voter-1".to_string(), "stale snapshot".to_string());
        summary.extend([("voter-2".to_string(), "duplicate voter".to_string())]);

        assert!(summary.has_failures());
        assert_eq!(summary.total_count, 2);
        assert_eq!(
            summary.details[1],
            ("voter-2".to_string(), "duplicate voter".to_string())
        );
        assert!(!summary.is_truncated());
    }

    #[test]
    fn voter_group_tracker_finishes_with_the_last_voter() {
        let mut tracker = VoterGroupTracker::default();
        tracker.switch_to("voter-1").unwrap();
        tracker.switch_to("voter-2").unwrap();

        assert_eq!(tracker.finish(), Some("voter-2".to_string()));
        assert_eq!(VoterGroupTracker::default().finish(), None);
    }

    /// Takes the opening of the audit artifact, then fails as a full disk does.
    #[derive(Default)]
    struct FullDisk {
        opened: bool,
    }

    impl Write for FullDisk {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if std::mem::replace(&mut self.opened, true) {
                return Err(std::io::Error::other("disk full"));
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_failed_audit_artifact_write_keeps_the_edited_voters_entry() {
        let items = [DiffItem {
            voter_username: "voter-1".to_string(),
            voter_id: Some(uuid::Uuid::new_v4()),
            target: ReconciliationPatchTarget::Sequent(Some(SequentReconciliationField::Enabled(
                true, false,
            ))),
            category: ReconciliationChangeCategory::PROFILE_UPDATE,
            failure_reason: None,
        }];
        let mut audit_writer = DiffItemArrayWriter::start(FullDisk::default()).unwrap();
        let mut row_failures = RowFailureSummary::default();
        let mut recorded = false;

        let result = finish_applied_voter(
            "voter-1",
            &items,
            async {
                recorded = true;
                Ok(())
            },
            &mut audit_writer,
            &mut row_failures,
        )
        .await;

        assert!(result.unwrap_err().contains("audit artifact"));
        assert!(recorded);
        assert_eq!(row_failures.total_count, 0);
    }
}

#[cfg(test)]
mod postgres_wiring_tests {
    use super::*;
    use crate::services::electoral_log_pending::PendingStatement;
    use electoral_log::messages::message::SigningData;
    use electoral_log::messages::statement::StatementBody;
    use uuid::Uuid;
    use voting_crypto::signing::SigningKey;

    #[test]
    #[ignore = "requires the migrated database of HASURA_DB__*"]
    fn a_runs_entry_survives_the_failed_commit_of_its_transaction() {
        crate::services::electoral_log_board::test_runtime().block_on(async {
            let (tenant, event) = (Uuid::new_v4(), Uuid::new_v4());
            let mut client = get_hasura_pool().await.get().await.unwrap();
            client
                .execute(
                    "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
                    &[&tenant, &format!("reconciliation-{tenant}")],
                )
                .await
                .unwrap();
            let body = ApplyReconciliationPatchBody {
                tenant_id: tenant.to_string(),
                election_event_id: event.to_string(),
                source: ReconciliationPatchSource::Datafix {
                    county_mun: "1234".to_string(),
                },
                diff_document_id: "diff".to_string(),
                applied_by_user_id: "admin-id".to_string(),
                applied_by_username: Some("admin".to_string()),
            };
            let envelope: ReconciliationApplyEnvelope = serde_json::from_value(json!({
                "sequence": 7,
                "generated_at": 123,
                "source_sha256": "abc",
                "external_patch_document_id": null,
                "sequent_patch_document_id": "stream-id",
            }))
            .unwrap();
            let applied_items = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(applied_items.path(), b"[]").unwrap();

            let transaction = client.transaction().await.unwrap();
            record_changes_applied(&transaction, &body, &envelope, applied_items.path())
                .await
                .unwrap();
            // Checked at the commit, which it makes fail.
            transaction
                .batch_execute(
                    "CREATE TEMP TABLE twin (
                         id INT PRIMARY KEY,
                         other INT REFERENCES twin DEFERRABLE INITIALLY DEFERRED
                     );
                     INSERT INTO twin VALUES (1, 2)",
                )
                .await
                .unwrap();
            assert!(
                commit_or_record_alone(transaction, &body, &envelope, applied_items.path())
                    .await
                    .is_err()
            );

            let rows = client
                .query(
                    "DELETE FROM sequent_backend.electoral_log_outbox
                      WHERE election_event_id = $1 RETURNING payload",
                    &[&event],
                )
                .await
                .unwrap();
            assert_eq!(rows.len(), 1);
            let pending: PendingStatement = serde_json::from_value(rows[0].get(0)).unwrap();
            let key = SigningKey::generate().unwrap();
            let message = pending
                .sign(&SigningData::new(key.clone(), "", key))
                .unwrap();
            assert_eq!(message.artifact.as_deref(), Some(&b"[]"[..]));
            assert_eq!(message.user_id.as_deref(), Some("admin-id"));
            assert!(matches!(
                message.statement.body,
                StatementBody::ExternalReconciliation(
                    _,
                    ExternalReconciliationKind::ChangesApplied,
                    ..
                )
            ));
        });
    }
}
