// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The protected actions the existing routes start: opening and closing
//! voting, initializing it, approving a configuration version, approving
//! a voter, generating the election returns and other reports, and
//! transmitting the results.
//!
//! A route asks its gate before it acts. With the action's rule
//! `NotRequired` the route runs as it always did; otherwise it answers the
//! signing request. Each of these actions reaches outside the database (the
//! bulletin board, Keycloak, messages, object storage), so its executor only
//! records a task in the approve transaction ([`DispatchedExecutor`]).
//!
//! The task, sent after the commit, runs in three steps:
//!
//! 1. [`claim`]: claims the execution for the task and gets its token (the
//!    claim time); a copy that can't claim does nothing.
//! 2. The effect, in its own transaction without the event's signing lock:
//!    it locks the request and needs it still claimed with the same token,
//!    checks that everything it needs is as signed before its first call
//!    outside the database, then acts, and keeps its result on the request.
//! 3. The report, under the event's signing lock: `finish_dispatched`, and
//!    what executing the action cancels.
//!
//! A refusal before acting (the state is not what was signed) fails the
//! request at once. A failure before the first call outside the database
//! leaves the request completed for the sweeper to try again. A failure
//! after one fails the request (`effect-partial`, logged as an error): a
//! person decides what to do.

pub mod configuration;
pub mod design;
pub mod eml;
pub mod initialize;
pub mod manual_verification;
pub mod reports;
pub mod transmission;
pub mod voter;
pub mod voting;
pub mod vvpat;

use super::executors::{ExecutionOutcome, PostCommit, PostCommitTask, SigningExecutor};
use super::guard::{effective_rule, effective_rule_in_mode, guard, GuardOutcome, GuardRequest};
use super::operational_policy::local_scope::request_mode_and_latch;
use super::operational_policy::{lock_signing_policy, OperationalSigningMode};
use super::operational_quorum::has_operational_quorum;
use super::requests::{claim_dispatched, finish_dispatched, DispatchedResult};
use super::{SigningCaller, SigningError, SigningResult};
use crate::postgres::signing::{
    get_signing_post, get_signing_request, list_signing_approvals, lock_signing_event,
    lock_signing_request, SigningApprovalRow, SigningRequestRow,
};
use crate::postgres::signing_actions::{
    annotate_signed_action_task, insert_signed_action_task, set_signed_action_task_status,
    set_signing_effect_result,
};
use crate::services::consolidation::signed_transmission_package::StoredPackages;
use crate::services::signing::pdf::S3RevisionStore;
use crate::tasks::signing_log_outbox::kick_signing_log_outbox;
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deadpool_postgres::{Client, Transaction};
use sequent_core::signing::{SigningAction, SigningRequestStatus};
use sequent_core::types::hasura::extra::TasksExecutionStatus;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tracing::{error, instrument, warn};
use uuid::Uuid;

/// The actions this module runs.
pub const ACTIONS: [SigningAction; 11] = [
    SigningAction::InitializeVoting,
    SigningAction::OpenVoting,
    SigningAction::CloseVoting,
    SigningAction::ApproveConfiguration,
    SigningAction::ApproveVoter,
    SigningAction::AuthorizeManualVerification,
    SigningAction::TransmitResults,
    SigningAction::GenerateElectionReturns,
    SigningAction::GenerateReports,
    SigningAction::PublishDesign,
    SigningAction::GenerateVvpat,
];

/// The code of a failure after a call outside the database.
pub const EFFECT_PARTIAL: &str = "effect-partial";

/// The tenant and event of a route's input; `None` when they are not UUIDs,
/// so the route fails as it always did.
pub fn event_ids(tenant_id: &str, election_event_id: &str) -> Option<(Uuid, Uuid)> {
    Some((
        Uuid::parse_str(tenant_id).ok()?,
        Uuid::parse_str(election_event_id).ok()?,
    ))
}

/// Whether `action` can run now: `Proceed` when its rule needs no
/// signatures, else the signing request for what `build` describes.
///
/// The rule is read without a lock, and `build` (which may be costly) runs
/// only when signatures are needed. Call it before the route takes any
/// other lock: the guard takes the event's signing lock. For a Post-scoped
/// request, the caller must reach the Post.
pub async fn gate<F, Fut>(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    action: SigningAction,
    tenant_id: Uuid,
    election_event_id: Uuid,
    build: F,
) -> SigningResult<GuardOutcome>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = SigningResult<GuardRequest>>,
{
    // Initialize's early Proceed decision must see *all* selected Posts.
    if action == SigningAction::InitializeVoting {
        return Err(SigningError::bad_input(
            "Initialize requires a Post selection.",
        ));
    }
    if !is_required(hasura_transaction, tenant_id, election_event_id, action).await? {
        return Ok(GuardOutcome::Proceed);
    }
    gate_required(
        hasura_transaction,
        caller,
        tenant_id,
        election_event_id,
        build,
    )
    .await
}

async fn gate_required<F, Fut>(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: Uuid,
    election_event_id: Uuid,
    build: F,
) -> SigningResult<GuardOutcome>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = SigningResult<GuardRequest>>,
{
    let request = build().await?;
    if let Some(election_id) = request.scope.election_id {
        let post = get_signing_post(
            hasura_transaction,
            tenant_id,
            election_event_id,
            election_id,
        )
        .await?
        .ok_or_else(|| SigningError::NotFound("There is no such Post.".into()))?;
        if !caller.reaches(post.permission_label.as_deref()) {
            return Err(SigningError::Forbidden(
                "You can't start this action for this Post.".into(),
            ));
        }
    }
    guard(hasura_transaction, caller, &request).await
}

/// Whether `action`'s rule needs signatures in the event.
pub async fn is_required(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    action: SigningAction,
) -> Result<bool> {
    Ok(
        effective_rule(hasura_transaction, tenant_id, election_event_id, action)
            .await?
            .is_required(),
    )
}

/// Reads an action's subject from a request.
pub fn subject_of<T: for<'de> Deserialize<'de>>(request: &SigningRequestRow) -> Result<T> {
    serde_json::from_value(request.subject.clone())
        .with_context(|| format!("Error reading the subject of {}", request.code))
}

/// The task that runs a signed action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedActionTask {
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub request_id: Uuid,
    pub task_execution_id: Uuid,
}

impl SignedActionTask {
    /// The task from its Celery arguments.
    pub fn parse(
        tenant_id: &str,
        election_event_id: &str,
        request_id: &str,
        task_execution_id: &str,
    ) -> Result<Self> {
        let uuid = |text: &str, name: &str| {
            Uuid::parse_str(text).map_err(|_| anyhow!("{name} is not a UUID: {text}"))
        };
        Ok(SignedActionTask {
            tenant_id: uuid(tenant_id, "tenant_id")?,
            election_event_id: uuid(election_event_id, "election_event_id")?,
            request_id: uuid(request_id, "request_id")?,
            task_execution_id: uuid(task_execution_id, "task_execution_id")?,
        })
    }
}

/// Sends the task of a signed action, after the approve transaction
/// commits.
pub trait SignedActionDispatcher: Send + Sync {
    fn task(&self, task: SignedActionTask) -> PostCommit;
}

/// Sends `run_signed_action` to the workers.
#[derive(Debug, Clone, Copy, Default)]
pub struct CeleryDispatcher;

struct CeleryTask(SignedActionTask);

#[async_trait]
impl PostCommitTask for CeleryTask {
    async fn send(&self) -> Result<()> {
        let task = self.0;
        crate::services::celery_app::try_get_celery_app()
            .await?
            .send_task(crate::tasks::run_signed_action::run_signed_action::new(
                task.tenant_id.to_string(),
                task.election_event_id.to_string(),
                task.request_id.to_string(),
                task.task_execution_id.to_string(),
            ))
            .await
            .map_err(|error| anyhow!("Error sending the signed action's task: {error:?}"))?;
        Ok(())
    }
}

impl SignedActionDispatcher for CeleryDispatcher {
    fn task(&self, task: SignedActionTask) -> PostCommit {
        PostCommit::SendTask(Box::new(CeleryTask(task)))
    }
}

/// The task name of a held report's release.
pub fn release_task_name(title: &str) -> String {
    format!("Release signed {title}")
}

/// What the task of an executed report request adds to its annotations:
/// the released document, which the task offers to download.
pub fn released_task_annotations(action: SigningAction, result: &Value) -> Option<Value> {
    if !matches!(
        action,
        SigningAction::GenerateElectionReturns
            | SigningAction::GenerateReports
            | SigningAction::GenerateVvpat
    ) {
        return None;
    }
    let document_id = result.get("document_id").filter(|id| id.is_string())?;
    Some(json!({
        "document_id": document_id,
        "protected": result.get("protected").cloned().unwrap_or(Value::Bool(false)),
    }))
}

/// The executor of an action that reaches outside the database: it records
/// the task in the approve transaction and leaves the effect to it.
pub struct DispatchedExecutor {
    action: SigningAction,
    dispatcher: Arc<dyn SignedActionDispatcher>,
}

impl DispatchedExecutor {
    pub fn new(action: SigningAction, dispatcher: Arc<dyn SignedActionDispatcher>) -> Self {
        DispatchedExecutor { action, dispatcher }
    }
}

#[async_trait]
impl SigningExecutor for DispatchedExecutor {
    fn action(&self) -> SigningAction {
        self.action
    }

    async fn execute(
        &self,
        hasura_transaction: &Transaction<'_>,
        request: &SigningRequestRow,
        _approvals: &[SigningApprovalRow],
    ) -> Result<ExecutionOutcome> {
        // A held report's release is named for what it releases, so it is
        // never released silently.
        let name = reports::request_report_title(hasura_transaction, request)
            .await?
            .map(|title| release_task_name(&title));
        let task_execution_id = insert_signed_action_task(
            hasura_transaction,
            request.tenant_id,
            request.election_event_id,
            &request.requested_by_username,
            &json!({
                "signing_request_id": request.id,
                "action": request.action,
                "code": request.code,
            }),
            name.as_deref(),
            request.election_id,
        )
        .await?;
        Ok(ExecutionOutcome::Dispatched {
            task_execution_id,
            task: self.dispatcher.task(SignedActionTask {
                tenant_id: request.tenant_id,
                election_event_id: request.election_event_id,
                request_id: request.id,
                task_execution_id,
            }),
        })
    }

    async fn redispatch(&self, request: &SigningRequestRow) -> Result<Option<PostCommit>> {
        let task_execution_id = request
            .task_execution_id
            .ok_or_else(|| anyhow!("signing request {} has no task", request.id))?;
        Ok(Some(self.dispatcher.task(SignedActionTask {
            tenant_id: request.tenant_id,
            election_event_id: request.election_event_id,
            request_id: request.id,
            task_execution_id,
        })))
    }
}

/// The executors of [`ACTIONS`].
pub fn executors(dispatcher: Arc<dyn SignedActionDispatcher>) -> Vec<Arc<dyn SigningExecutor>> {
    ACTIONS
        .iter()
        .map(|action| {
            Arc::new(DispatchedExecutor::new(*action, dispatcher.clone()))
                as Arc<dyn SigningExecutor>
        })
        .collect()
}

/// Why a signed action stopped before acting: what it needs is not as it
/// was signed. It is not tried again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectRefused {
    /// A stable code, kept as the request's result.
    pub code: String,
    pub message: String,
    /// What people are shown of why, kept with the code in the request's
    /// result: configuration checks they can act on, never an internal error.
    pub reasons: Vec<String>,
}

impl fmt::Display for EffectRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for EffectRefused {}

/// A refusal before acting; see [`EffectRefused`].
pub fn refuse(code: &str, message: impl Into<String>) -> anyhow::Error {
    refuse_with_reasons(code, message, Vec::new())
}

/// A refusal that shows people `reasons`; see [`EffectRefused::reasons`].
pub fn refuse_with_reasons(
    code: &str,
    message: impl Into<String>,
    reasons: Vec<String>,
) -> anyhow::Error {
    anyhow::Error::new(EffectRefused {
        code: code.to_owned(),
        message: message.into(),
        reasons,
    })
}

/// The point of no return of an effect: whether it has called outside the
/// database. An effect marks it right before its first such call.
#[derive(Debug, Default)]
pub struct EffectProgress {
    outside: AtomicBool,
}

impl EffectProgress {
    /// Marks that the effect is about to call outside the database.
    pub fn reach_outside(&self) {
        self.outside.store(true, Ordering::SeqCst);
    }

    pub fn reached_outside(&self) -> bool {
        self.outside.load(Ordering::SeqCst)
    }
}

/// What a signed action does once it runs, in the effect's transaction.
#[async_trait]
pub trait SignedActionEffects: Send + Sync {
    /// Checks that everything is as signed, then runs the action of
    /// `request`; its answer is kept as the request's result. It calls
    /// [`EffectProgress::reach_outside`] before its first call outside the
    /// database, and answers [`refuse`] for a state that changed.
    async fn run(
        &self,
        hasura_transaction: &Transaction<'_>,
        request: &SigningRequestRow,
        approvals: &[SigningApprovalRow],
        progress: &EffectProgress,
    ) -> Result<Value>;
}

/// Today's services.
#[derive(Clone)]
pub struct ProductionEffects {
    pub voters: Arc<dyn voter::VoterApprover>,
}

impl Default for ProductionEffects {
    fn default() -> Self {
        ProductionEffects {
            voters: Arc::new(voter::KeycloakVoterApprover),
        }
    }
}

#[async_trait]
impl SignedActionEffects for ProductionEffects {
    async fn run(
        &self,
        hasura_transaction: &Transaction<'_>,
        request: &SigningRequestRow,
        approvals: &[SigningApprovalRow],
        progress: &EffectProgress,
    ) -> Result<Value> {
        match request.action {
            SigningAction::OpenVoting | SigningAction::CloseVoting => {
                voting::change_status(hasura_transaction, request, progress).await
            }
            SigningAction::InitializeVoting => {
                initialize::create_report_tally(hasura_transaction, request, progress).await
            }
            SigningAction::ApproveConfiguration => {
                configuration::publish(hasura_transaction, request, progress).await
            }
            // Never publishes: records the signed design, not for voting.
            SigningAction::PublishDesign => {
                design::execute(hasura_transaction, request, progress).await
            }
            SigningAction::AuthorizeManualVerification => {
                manual_verification::settle(hasura_transaction, request).await
            }
            SigningAction::ApproveVoter => {
                voter::approve(
                    hasura_transaction,
                    request,
                    approvals,
                    self.voters.as_ref(),
                    progress,
                )
                .await
            }
            SigningAction::TransmitResults => {
                transmission::sign_package(
                    hasura_transaction,
                    &StoredPackages,
                    request,
                    approvals,
                    progress,
                )
                .await
            }
            SigningAction::GenerateElectionReturns | SigningAction::GenerateReports => {
                let released = reports::release_report(
                    hasura_transaction,
                    &S3RevisionStore,
                    &reports::StoredReports,
                    request,
                    progress,
                )
                .await;
                // A direct approval is of the original PDF. It is never a
                // CMS signature. The existing official release path can
                // still release legitimate independently signed revisions.
                match released {
                    Err(error)
                        if approvals.iter().any(|a| a.action_direct_proof.is_some())
                            && error.downcast_ref::<EffectRefused>().is_some_and(|e|
                                matches!(e.code.as_str(), "no-signed-revision" | "signatures-missing")) =>
                    {
                        Err(refuse(
                            "official-artifact-certification-unavailable",
                            "Demo HSM approvals were recorded, but the required officially signed PDF is not available.",
                        ))
                    }
                    result => result,
                }
            }
            SigningAction::GenerateVvpat => vvpat::generate(hasura_transaction, request).await,
            other => Err(refuse(
                "no-effect",
                format!("{other} is not run by a signed action task"),
            )),
        }
    }
}

/// The seal record's hook for VOTE-FREEZE. The close
/// (`update_election_status`) has already sealed, in this same transaction;
/// the hook hands the closing record (its signatures) to those seals and
/// answers what the record shows of them, one summary per country seal. It
/// must not seal: it runs only when a signed close ran, and every close
/// seals. Like an executor, it writes only to the database; anything that
/// leaves it (a signed log entry) is posted after commit.
#[async_trait]
pub trait SealRecordSink: Send + Sync {
    /// Feeds `record` to the seals the close made; what the record shows of
    /// each.
    async fn feed(
        &self,
        hasura_transaction: &Transaction<'_>,
        record: &voting::SealRecord,
    ) -> Result<Vec<voting::SealSummary>>;
}

/// A sink that records nothing, for tests of the signing flow; production
/// runs pass VOTE-FREEZE's `PendingSealSink`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSeal;

#[async_trait]
impl SealRecordSink for NoSeal {
    async fn feed(
        &self,
        _hasura_transaction: &Transaction<'_>,
        _record: &voting::SealRecord,
    ) -> Result<Vec<voting::SealSummary>> {
        Ok(vec![])
    }
}

/// What a run of the task did.
#[derive(Debug, Clone, PartialEq)]
pub enum RunOutcome {
    /// Another copy holds the execution, or it ran already.
    NotClaimed,
    Executed(Value),
    /// The effect refused or failed after acting: the request failed with
    /// this code.
    Failed(String),
    /// The effect failed before acting: the request stays completed for the
    /// sweeper.
    Retry(String),
}

/// Runs the effect of `request` and the parts every action shares: when
/// voting closed, the seal record. The close comes first and the seal hook
/// after it, in the same transaction, so the hook sees the close's seals.
async fn run_effect(
    hasura_transaction: &Transaction<'_>,
    effects: &dyn SignedActionEffects,
    seal: &dyn SealRecordSink,
    request: &SigningRequestRow,
    approvals: &[SigningApprovalRow],
    progress: &EffectProgress,
) -> Result<Value> {
    let result = effects
        .run(hasura_transaction, request, approvals, progress)
        .await?;
    if request.action != SigningAction::CloseVoting || !voting::transitioned(&result) {
        return Ok(result);
    }
    let closed_at: DateTime<Utc> = hasura_transaction
        .query_one("SELECT clock_timestamp()", &[])
        .await?
        .try_get(0)?;
    let mut record = voting::SealRecord::new(request, approvals, &result, closed_at);
    record.seals = seal.feed(hasura_transaction, &record).await?;
    Ok(serde_json::to_value(&record)?)
}

/// Claims the execution of `task`: its token (the claim time), or `None`
/// when another copy holds it or it ran. The task row is in progress again,
/// so the sweeper doesn't take a running retry for a failed one.
#[instrument(skip(client), err)]
pub async fn claim(client: &mut Client, task: &SignedActionTask) -> Result<Option<DateTime<Utc>>> {
    let transaction = client.transaction().await?;
    if !claim_dispatched(
        &transaction,
        task.tenant_id,
        task.election_event_id,
        task.request_id,
        task.task_execution_id,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(None);
    }
    let token = get_signing_request(
        &transaction,
        task.tenant_id,
        task.election_event_id,
        task.request_id,
    )
    .await?
    .and_then(|request| request.execution_started_at);
    set_signed_action_task_status(
        &transaction,
        task.tenant_id,
        task.task_execution_id,
        TasksExecutionStatus::IN_PROGRESS,
    )
    .await?;
    transaction.commit().await?;
    Ok(token)
}

/// Whether `request` is still the execution `task` claimed with `token`.
fn holds(request: &SigningRequestRow, task: &SignedActionTask, token: DateTime<Utc>) -> bool {
    request.status == SigningRequestStatus::Completed
        && request.executed_at.is_none()
        && request.task_execution_id == Some(task.task_execution_id)
        && request.execution_started_at == Some(token)
}

/// What the task does after [`claim`]; see the module documentation.
#[instrument(skip(client, effects, seal), err)]
pub async fn run_claimed(
    client: &mut Client,
    effects: &dyn SignedActionEffects,
    seal: &dyn SealRecordSink,
    task: &SignedActionTask,
    token: DateTime<Utc>,
) -> Result<RunOutcome> {
    let SignedActionTask {
        tenant_id,
        election_event_id,
        request_id,
        task_execution_id,
    } = *task;

    // The effect: the request's row lock, not the event's signing lock.
    let transaction = client.transaction().await?;
    lock_signing_policy(&transaction).await?;
    let Some(request) =
        lock_signing_request(&transaction, tenant_id, election_event_id, request_id).await?
    else {
        transaction.rollback().await?;
        return Ok(RunOutcome::NotClaimed);
    };
    if !holds(&request, task, token) {
        transaction.rollback().await?;
        return Ok(RunOutcome::NotClaimed);
    }
    let (mode, direct) = request_mode_and_latch(&transaction, &request).await?;
    let result =
        match request.execution_result.clone() {
            // The effect committed before; only its report is missing.
            Some(result) => {
                transaction.rollback().await?;
                result
            }
            None => {
                let approvals =
                    list_signing_approvals(&transaction, tenant_id, election_event_id, request_id)
                        .await?;
                let progress = EffectProgress::default();
                if direct.is_none() && approvals.iter().any(SigningApprovalRow::is_direct_demo) {
                    transaction.rollback().await?;
                    return settle_failure(
                        client,
                        task,
                        refuse(
                            "scope-unavailable",
                            "The stored proof has no active direct HSM scope.",
                        ),
                        &progress,
                        request.action,
                    )
                    .await;
                }
                if mode == OperationalSigningMode::HsmRequired {
                    let current = effective_rule_in_mode(
                        &transaction,
                        tenant_id,
                        election_event_id,
                        request.action,
                        mode,
                    )
                    .await?;
                    if !has_operational_quorum(
                        &transaction,
                        &request,
                        &approvals,
                        i64::from(current.required()),
                    )
                    .await?
                    {
                        transaction.rollback().await?;
                        return settle_failure(
                            client,
                            task,
                            refuse(
                                "hardware-signatures-missing",
                                "The request lacks an applied server-managed signing quorum.",
                            ),
                            &progress,
                            request.action,
                        )
                        .await;
                    }
                }
                let committed =
                    match run_effect(&transaction, effects, seal, &request, &approvals, &progress)
                        .await
                    {
                        Ok(result) => match set_signing_effect_result(
                            &transaction,
                            tenant_id,
                            election_event_id,
                            request_id,
                            &result,
                        )
                        .await
                        {
                            Ok(()) => transaction
                                .commit()
                                .await
                                .map(|_| result)
                                .map_err(anyhow::Error::from),
                            Err(error) => {
                                let _ = transaction.rollback().await;
                                Err(error)
                            }
                        },
                        Err(error) => {
                            let _ = transaction.rollback().await;
                            Err(error)
                        }
                    };
                match committed {
                    Ok(result) => result,
                    Err(error) => {
                        return settle_failure(client, task, error, &progress, request.action).await
                    }
                }
            }
        };

    // finish_dispatched takes the policy lock first, then the event/row lock.
    let transaction = client.transaction().await?;
    if !finish_dispatched(
        &transaction,
        tenant_id,
        election_event_id,
        request_id,
        task_execution_id,
        DispatchedResult::Executed(Some(result.clone())),
    )
    .await?
    {
        transaction.rollback().await?;
        return Ok(RunOutcome::NotClaimed);
    }
    if matches!(
        request.action,
        SigningAction::OpenVoting | SigningAction::CloseVoting
    ) {
        voting::cancel_opposite(&transaction, &request).await?;
    }
    // An executed approval can cover scheduled openings and closings.
    if request.action == SigningAction::ApproveConfiguration {
        let requester = super::requests::requester(&request);
        // Not in the effect, which runs without the event's signing lock.
        configuration::cancel_unpublishable_requests(
            &transaction,
            &tenant_id.to_string(),
            &election_event_id.to_string(),
            &requester,
        )
        .await?;
        crate::services::scheduled_outcome::recompute_predictions(
            &transaction,
            &tenant_id.to_string(),
            &election_event_id.to_string(),
            &requester,
        )
        .await?;
    }
    // The task of a released report downloads what it released.
    if let Some(annotations) = released_task_annotations(request.action, &result) {
        annotate_signed_action_task(&transaction, tenant_id, task_execution_id, &annotations)
            .await?;
    }
    set_signed_action_task_status(
        &transaction,
        tenant_id,
        task_execution_id,
        TasksExecutionStatus::SUCCESS,
    )
    .await?;
    transaction.commit().await?;
    kick_signing_log_outbox();
    Ok(RunOutcome::Executed(result))
}

/// How a failed effect settles: the code that fails the request, with the
/// reasons it shows, or `None` to leave it for the sweeper. A refusal fails
/// it with its code; a failure after acting fails it as [`EFFECT_PARTIAL`],
/// except when the electoral log's key service could not sign for an action
/// that [`retries_when_signer_unavailable`]: its effect rolled back whole,
/// so the sweeper may run it again (meta#15867, meta#15852).
pub fn failure_code(
    error: &anyhow::Error,
    reached_outside: bool,
    action: SigningAction,
) -> Option<(String, Vec<String>)> {
    if let Some(refused) = error.downcast_ref::<EffectRefused>() {
        return Some((refused.code.clone(), refused.reasons.clone()));
    }
    let retryable = retries_when_signer_unavailable(action)
        && electoral_log::signer::is_signer_unavailable(error);
    (reached_outside && !retryable).then(|| (EFFECT_PARTIAL.to_owned(), Vec::new()))
}

/// The actions whose effect, failing after acting because the electoral
/// log's key service could not sign, may run again: every effect before the
/// failing post is in the effect's transaction (rolled back), and the post
/// that failed appended nothing (an entry is signed before it is appended).
///
/// - A report release (meta#15867): the document and release rows and the
///   stored manifest's row roll back; a repeated report entry appends
///   nothing; the e-mail waits for the commit.
/// - Opening and closing voting, at a Post or event-wide (open, resume,
///   close; meta#15852): the channel statuses, the cast vote key's
///   completion and the ballot boxes' seals are rows of the transaction; the
///   cast vote key's board pin has a fixed delivery ID and is read before
///   it is posted, so it posts once. The board entries go last, after every
///   row is written. A retry checks the signed "from" statuses again under
///   the status locks (refused if they changed). When the key service stops
///   between two entries of one change (several channels), the entries
///   before it are on the log and a retry posts them again, as a new signed
///   request would. The checkpoint task is queued only once every entry is
///   posted, and the opposite request is cancelled after the commit.
///
/// Left out: approving a voter (Keycloak changes outside the transaction),
/// transmitting results (the package leaves the server), approving a
/// configuration (writes the voter files, and its board post's error drops
/// the cause), initializing voting (the tally ceremony's audit posts are
/// unchecked). Actions that never [`EffectProgress::reach_outside`] are
/// left for the sweeper anyway.
pub fn retries_when_signer_unavailable(action: SigningAction) -> bool {
    reports::releases_a_report(action)
        || matches!(
            action,
            SigningAction::OpenVoting | SigningAction::CloseVoting
        )
}

/// A failed effect: a refusal, or a failure after acting, fails the request;
/// a failure before acting leaves it for the sweeper ([`failure_code`]).
async fn settle_failure(
    client: &mut Client,
    task: &SignedActionTask,
    error: anyhow::Error,
    progress: &EffectProgress,
    action: SigningAction,
) -> Result<RunOutcome> {
    let (code, reasons) = match failure_code(&error, progress.reached_outside(), action) {
        Some((code, reasons)) => (Some(code), reasons),
        None => (None, Vec::new()),
    };
    let transaction = client.transaction().await?;
    let Some(code) = code else {
        warn!(request_id = %task.request_id, "the signed action failed and is left to try again: {error:#}");
        set_signed_action_task_status(
            &transaction,
            task.tenant_id,
            task.task_execution_id,
            TasksExecutionStatus::FAILED,
        )
        .await?;
        transaction.commit().await?;
        return Ok(RunOutcome::Retry(format!("{error:#}")));
    };
    if code == EFFECT_PARTIAL {
        error!(request_id = %task.request_id, "the signed action failed after acting: {error:#}");
    } else {
        warn!(request_id = %task.request_id, "the signed action was refused: {error:#}");
    }
    lock_signing_event(&transaction, task.tenant_id, task.election_event_id).await?;
    finish_dispatched(
        &transaction,
        task.tenant_id,
        task.election_event_id,
        task.request_id,
        task.task_execution_id,
        DispatchedResult::Failed {
            code: code.clone(),
            reasons,
        },
    )
    .await?;
    set_signed_action_task_status(
        &transaction,
        task.tenant_id,
        task.task_execution_id,
        TasksExecutionStatus::FAILED,
    )
    .await?;
    transaction.commit().await?;
    kick_signing_log_outbox();
    Ok(RunOutcome::Failed(code))
}

/// What the task of a dispatched execution does: [`claim`], then
/// [`run_claimed`].
pub async fn run_dispatched(
    client: &mut Client,
    effects: &dyn SignedActionEffects,
    seal: &dyn SealRecordSink,
    task: &SignedActionTask,
) -> Result<RunOutcome> {
    match claim(client, task).await? {
        Some(token) => run_claimed(client, effects, seal, task, token).await,
        None => Ok(RunOutcome::NotClaimed),
    }
}

#[cfg(test)]
#[path = "actions_tests.rs"]
mod actions_tests;

#[cfg(test)]
mod release_task_tests {
    use super::{release_task_name, released_task_annotations};
    use sequent_core::signing::SigningAction;
    use serde_json::json;

    #[test]
    fn a_released_report_s_task_downloads_it() {
        assert_eq!(
            release_task_name("Election Results (Election Return) – BANGKOK PCG"),
            "Release signed Election Results (Election Return) – BANGKOK PCG"
        );
        let result = json!({"document_id": "4f1c", "protected": true, "sha256": "ab"});
        assert_eq!(
            released_task_annotations(SigningAction::GenerateElectionReturns, &result),
            Some(json!({"document_id": "4f1c", "protected": true}))
        );
        assert_eq!(
            released_task_annotations(SigningAction::GenerateReports, &json!({"document_id": "d"})),
            Some(json!({"document_id": "d", "protected": false}))
        );
        // Another action's result, or none released: nothing to download.
        assert_eq!(
            released_task_annotations(SigningAction::OpenVoting, &result),
            None
        );
        assert_eq!(
            released_task_annotations(SigningAction::GenerateReports, &json!({})),
            None
        );
    }
}
