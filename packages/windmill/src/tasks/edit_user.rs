// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::election_event::{get_election_event_by_id, ElectionEventDatafix};
use crate::services::ballot_box::get_voter_ballot_state;
use crate::services::ballot_box_reads::get_event_ballot_box;
use crate::services::database::{get_hasura_pool, get_keycloak_pool};
use crate::services::electoral_log::{
    post_voter_password_change, ElectoralLog, ElectoralLogAdminContext, ScopeAdmission,
    VoterPasswordChangeSource,
};
use crate::services::electoral_log_deferral::scope_key;
use crate::services::external;
use crate::services::external::datafix_types::{
    SoapRequest, SoapRequestResponse, SoapRequestResult,
};
use crate::services::external::utils::{
    external_voter_lock_key, post_operation_result_to_electoral_log, voted_via_internet,
    voted_via_not_internet_channel, DATAFIX_VOTER_LOCK_SECS,
};
use crate::services::external::voterview_requests::SoapSendError;
use crate::services::pg_lock::PgLock;
use crate::services::tasks_execution::{update_complete, update_fail};
use crate::services::users::census_edit_refusal;
use crate::types::error::{Error, Result};
use anyhow::Context;
use celery::error::TaskError;
use chrono::Duration;
use deadpool_postgres::Client as DbClient;
use electoral_log::adapters::ballot_box_seal::is_sealed_refusal;
use electoral_log::adapters::ballot_box_status::{reject_voter_ballots_in, VoterBallotState};
use electoral_log::adapters::postgres::{append_in, PostgresStore};
use electoral_log::messages::newtypes::ExtApiRequestDirection;
use sequent_core::services::date::ISO8601;
use sequent_core::services::keycloak::{get_event_realm, KeycloakAdminClient};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::{ElectionEvent, TasksExecution};
use sequent_core::types::keycloak::{
    User, ATTR_RESET_VALUE, VOTED_CHANNEL, VOTED_CHANNEL_INTERNET_VALUE,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tokio_postgres::IsolationLevel;
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

/// Input for the `edit_user` task. Mirrors the fields the `/edit-user` route
/// forwards to Keycloak. Only launched for a Datafix election event, so
/// `election_event_id` is always present.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct EditUserTaskBody {
    pub tenant_id: String,
    pub user_id: String,
    pub election_event_id: String,
    pub enabled: Option<bool>,
    pub attributes: HashMap<String, Vec<String>>,
    pub email: Option<String>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub temporary: Option<bool>,
    /// The admin who requested the edit. Tasks queued by older versions name
    /// it only for a password change, as `password_change_initiator`.
    #[serde(default, alias = "password_change_initiator")]
    pub initiator: Option<ElectoralLogAdminContext>,
}

/// Response of the `/edit-user` route. For Datafix election events the edit is
/// deferred to the `edit_user` task and `task_execution` is returned (`user` is
/// `None`) so the admin portal can track the VoterView-coupled release in a task
/// widget; otherwise the voter is edited synchronously and returned in `user`
/// with `task_execution` set to `None`.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct EditUserOutput {
    pub user: Option<User>,
    pub task_execution: Option<TasksExecution>,
}

/// Edits a Datafix voter asynchronously so the admin's Save is not blocked by
/// the (potentially slow) VoterView round-trip. The release logic runs
/// in [`apply_datafix_voter_edit`]; its outcome is recorded on `task_execution`,
/// which backs the operator's task widget. A Datafix voter's ballots are
/// discarded and its voted-channel attribute reset after the Keycloak
/// disable. A retry also resumes a partial disable when Keycloak is already
/// disabled but active ballots remain. A voter owed a `SetNotVoted` carries
/// the Internet voted-channel attribute from before the discard until VoterView
/// agrees, so a run that stops or fails in between is completed by the next
/// save of the disabled voter.
#[instrument(
    skip_all,
    fields(
        tenant_id = %body.tenant_id,
        election_event_id = %body.election_event_id,
        user_id = %body.user_id
    ),
    err
)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0)]
pub async fn edit_user(body: EditUserTaskBody, task_execution: TasksExecution) -> Result<()> {
    match apply_datafix_voter_edit(&body).await {
        Ok(()) => {
            update_complete(&task_execution, None)
                .await
                .context("Failed to update the edit-user task execution status to COMPLETED")?;
            Ok(())
        }
        Err(message) => {
            update_fail(&task_execution, &message).await.ok();
            Err(Error::String(message))
        }
    }
}

/// A save that flips an enabled voter to disabled, which triggers the
/// discard → `SetNotVoted` release path.
#[instrument]
fn is_disable_transition(current: Option<bool>, requested: Option<bool>) -> bool {
    current == Some(true) && requested == Some(false)
}

/// A save that flips a disabled voter back to enabled; only allowed once the
/// voter's Datafix voting state is resolved.
#[instrument]
fn is_reenable_transition(current: Option<bool>, requested: Option<bool>) -> bool {
    current == Some(false) && requested == Some(true)
}

/// Context shared by every phase of a Datafix voter edit: the request body plus
/// the realm and per-voter lock the whole flow operates under.
struct DatafixEditCtx<'a> {
    body: &'a EditUserTaskBody,
    realm: String,
    lock: &'a PgLock,
}

/// The release actions a Datafix voter edit must take, derived from the
/// enabled-flag transition and the voter's current Keycloak attributes.
#[derive(Debug)]
struct VoterReleasePlan {
    /// The edit disables the voter, so its non-discarded ballots must be
    /// discarded.
    release_attempt: bool,
    /// The voter has an active ballot or is marked as having voted online, so
    /// VoterView may hold it as voted and the release owes it a `SetNotVoted`.
    owes_set_not_voted: bool,
}

/// Derives the [`VoterReleasePlan`] for an edit and enforces the state guards:
/// a re-enable is refused while the voting state is unresolved, and a release
/// is refused for a voter who voted through another channel.
#[instrument(skip(current_attributes), err, ret)]
fn plan_voter_release(
    current_enabled: Option<bool>,
    requested_enabled: Option<bool>,
    cast_vote_state: &VoterBallotState,
    current_attributes: &HashMap<String, Vec<String>>,
) -> std::result::Result<VoterReleasePlan, String> {
    let disable_transition = is_disable_transition(current_enabled, requested_enabled);
    let reenable_transition = is_reenable_transition(current_enabled, requested_enabled);
    let disable_requested = requested_enabled == Some(false);
    let may_be_voted_in_voterview =
        cast_vote_state.has_active_vote() || voted_via_internet(current_attributes);
    let release_attempt = disable_transition || (disable_requested && may_be_voted_in_voterview);

    if reenable_transition
        && (cast_vote_state.has_pending
            || cast_vote_state.has_valid
            || voted_via_not_internet_channel(current_attributes))
    {
        return Err(
            "Cannot re-enable a voter while its Datafix voting state is unresolved".to_string(),
        );
    }
    if release_attempt && voted_via_not_internet_channel(current_attributes) {
        return Err(
            "Cannot release a voter recorded as having voted through another channel".to_string(),
        );
    }

    Ok(VoterReleasePlan {
        release_attempt,
        owes_set_not_voted: release_attempt && may_be_voted_in_voterview,
    })
}

impl VoterReleasePlan {
    /// The voter owes a `SetNotVoted` but nothing but its ballots says so: with
    /// no Internet voted-channel attribute, a run that stops after the discard
    /// commits would leave the next run no signal to resend it. The attribute
    /// is set before the discard and reset only once VoterView agrees.
    fn needs_voted_channel_marker(
        &self,
        current_attributes: &HashMap<String, Vec<String>>,
    ) -> bool {
        self.owes_set_not_voted && !voted_via_internet(current_attributes)
    }
}

/// The admin a release's ballot discard is attributed to in the electoral log.
/// Checked before Keycloak is edited, so a task that names no admin changes
/// nothing.
#[instrument(skip_all, err)]
fn release_initiator<'a>(
    body: &'a EditUserTaskBody,
    plan: &VoterReleasePlan,
) -> std::result::Result<Option<&'a ElectoralLogAdminContext>, String> {
    if !plan.release_attempt {
        return Ok(None);
    }
    body.initiator
        .as_ref()
        .map(Some)
        .ok_or_else(|| "Missing initiating admin for the ballot-discard audit".to_string())
}

/// Rejects edits to the fields an admin may not change on a Datafix voter: the
/// username (the VoterView identifier) and the voted channel.
#[instrument(skip_all, err)]
fn validate_datafix_immutable_fields(
    body: &EditUserTaskBody,
    current_user: &User,
    current_attributes: &HashMap<String, Vec<String>>,
) -> std::result::Result<(), String> {
    if body.username.is_some() && body.username.as_ref() != current_user.username.as_ref() {
        return Err("A Datafix voter identifier cannot be changed in the admin portal".to_string());
    }
    if let Some(requested_channel) = body.attributes.get(VOTED_CHANNEL) {
        if current_attributes.get(VOTED_CHANNEL) != Some(requested_channel) {
            return Err("The Datafix voting channel cannot be edited directly".to_string());
        }
    }
    Ok(())
}

/// Loads the election event the edit targets, needed for its Datafix
/// configuration when rendering `SetNotVoted`.
#[instrument(err)]
async fn load_election_event(
    tenant_id: &str,
    election_event_id: &str,
) -> anyhow::Result<ElectionEvent> {
    let mut client: DbClient = get_hasura_pool().await.get().await?;
    let transaction = client.transaction().await?;
    get_election_event_by_id(&transaction, tenant_id, election_event_id).await
}

/// Single-round snapshot of the voter's ballot states, used to decide whether a
/// disable needs a release and whether a re-enable is safe.
#[instrument(err, ret)]
async fn voter_cast_vote_state(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
) -> anyhow::Result<VoterBallotState> {
    let mut client: DbClient = get_hasura_pool().await.get().await?;
    let transaction = client.build_transaction().read_only(true).start().await?;
    get_voter_ballot_state(&transaction, tenant_id, election_event_id, voter_id).await
}

/// Refuses an edit that changes a census attribute counting a valid or
/// in-progress ballot. A disable is not checked here: it releases the voter,
/// discarding those ballots.
#[instrument(skip_all, err)]
async fn ensure_census_edit_keeps_ballots(
    body: &EditUserTaskBody,
    current_user: &User,
) -> std::result::Result<(), String> {
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| format!("Error acquiring hasura db client from pool: {err}"))?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .map_err(|err| format!("Error acquiring hasura transaction: {err}"))?;
    let mut keycloak_db_client: DbClient = get_keycloak_pool()
        .await
        .get()
        .await
        .map_err(|err| format!("Error acquiring keycloak db client from pool: {err}"))?;
    let keycloak_transaction = keycloak_db_client
        .transaction()
        .await
        .map_err(|err| format!("Error acquiring keycloak transaction: {err}"))?;
    let refusal = census_edit_refusal(
        &hasura_transaction,
        &keycloak_transaction,
        &body.tenant_id,
        &body.election_event_id,
        current_user,
        None,
        &body.attributes,
    )
    .await
    .map_err(|err| format!("Error checking the ballots the edit affects: {err:?}"))?;
    match refusal {
        Some(reason) => Err(reason),
        None => Ok(()),
    }
}

/// Applies the requested Keycloak fields.
#[instrument(skip(ctx, client), err)]
async fn edit_keycloak_voter(
    ctx: &DatafixEditCtx<'_>,
    client: KeycloakAdminClient,
) -> std::result::Result<(), String> {
    let body = ctx.body;
    client
        .edit_user(
            &ctx.realm,
            &body.user_id,
            body.enabled,
            Some(body.attributes.clone()),
            body.email.clone(),
            body.first_name.clone(),
            body.last_name.clone(),
            body.username.clone(),
            body.password.clone(),
            body.temporary,
        )
        .await
        .map(|_| ())
        .map_err(|err| format!("Error editing Datafix voter in Keycloak: {err:?}"))
}

/// A release's ballot discard: the voter, the admin who disabled the voter and
/// the log that signs the discard's entry for that admin.
struct BallotDiscard<'a> {
    election_event_id: &'a str,
    voter_id: &'a str,
    voter_username: Option<&'a str>,
    admin: &'a ElectoralLogAdminContext,
    signer: &'a ElectoralLog,
}

/// Rejects the voter's pending and valid ballots in the event's ballot box and
/// records them, with the admin who disabled the voter, in the event's electoral
/// log, in one transaction of the event's database (see
/// [`reject_voter_ballots_outside_sealed_boxes`]). Keycloak and the ballot box
/// are updated sequentially; failures are traced by the caller and left for the
/// existing reconciliation process. The discard is admitted for its log's order
/// before anything is rejected or signed ([`ScopeAdmission`]): refused, the
/// ballots stay as they were and the next save of the disabled voter discards
/// them. A voter without pending or valid ballots needs no entry, so no
/// admission. Returns `false` when a ballot of the voter is in a sealed ballot
/// box (VOTE-FREEZE): the ballots in sealed ballot boxes stay as they were
/// sealed, and only the others are rejected (one `warn!` names the sealed boxes).
#[instrument(skip(admin), err)]
async fn discard_voter_ballots(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    voter_username: Option<&str>,
    admin: &ElectoralLogAdminContext,
) -> anyhow::Result<bool> {
    let (ballot_box, signer) = {
        let mut client: DbClient = get_hasura_pool().await.get().await?;
        let transaction = client.transaction().await?;
        if !get_voter_ballot_state(&transaction, tenant_id, election_event_id, voter_id)
            .await?
            .has_active_vote()
        {
            return Ok(true);
        }
        let ballot_box = get_event_ballot_box(&transaction, tenant_id, election_event_id).await?;
        let signer = ElectoralLog::for_admin_user(
            &transaction,
            &ballot_box.board,
            tenant_id,
            election_event_id,
            &admin.user_id,
            admin.username.clone(),
            admin.authorized_election_ids.clone(),
            admin.area_id.clone(),
        )
        .await
        .context("Failed to initialize the admin-signed ballot-discard electoral log")?;
        // Keeps a signing key the admin got now.
        transaction.commit().await?;
        (ballot_box, signer)
    };
    let discard = BallotDiscard {
        election_event_id,
        voter_id,
        voter_username,
        admin,
        signer: &signer,
    };
    let admission = ScopeAdmission::admit(&scope_key(tenant_id, election_event_id)).await?;
    let discarded =
        reject_voter_ballots_outside_sealed_boxes(&ballot_box.store, &ballot_box.board, &discard)
            .await;
    admission.end().await;
    discarded
}

/// Rejects the voter's pending and valid ballots, except those in sealed ballot
/// boxes, and records them on the event's `board`. Returns `false` when the
/// voter has ballots in a sealed box, or one was sealed meanwhile.
async fn reject_voter_ballots_outside_sealed_boxes(
    store: &PostgresStore,
    board: &str,
    discard: &BallotDiscard<'_>,
) -> anyhow::Result<bool> {
    let sealed = store
        .voter_sealed_boxes(discard.election_event_id, discard.voter_id)
        .await?;
    let Some(discarded) = reject_and_record(store, board, discard, &sealed).await? else {
        return Ok(false);
    };
    info!(?discarded, "Discarded active Datafix cast votes");
    if !sealed.is_empty() {
        let boxes: Vec<String> = sealed
            .iter()
            .map(|(election_id, area_id)| format!("election {election_id} area {area_id}"))
            .collect();
        warn!(
            "Kept the voter's ballots in sealed ballot boxes ({}): {}",
            boxes.join(", "),
            crate::services::ballot_box_seal::BALLOT_BOX_SEALED_MESSAGE
        );
        return Ok(false);
    }
    Ok(true)
}

/// Rejects the voter's pending and valid ballots outside the ballot boxes
/// `kept`, as (election, area), and appends the admin-signed entry naming them
/// to `board`, in one READ COMMITTED transaction of the event's database: the
/// discard and its entry commit or roll back together, and a discard of no
/// ballot records nothing. Returns the rejected ballots' IDs, or `None`, having
/// changed nothing, when a box that isn't kept is sealed.
async fn reject_and_record(
    store: &PostgresStore,
    board: &str,
    discard: &BallotDiscard<'_>,
    kept: &[(String, String)],
) -> anyhow::Result<Option<Vec<String>>> {
    let mut client = store.client().await?;
    let transaction = client
        .build_transaction()
        .isolation_level(IsolationLevel::ReadCommitted)
        .start()
        .await?;
    let discarded = match reject_voter_ballots_in(
        &transaction,
        discard.election_event_id,
        discard.voter_id,
        kept,
    )
    .await
    {
        Ok(discarded) => discarded,
        // A box sealed while this ran: the next edit discards the rest.
        Err(err) if is_sealed_refusal(&err) => {
            warn!("Not discarding the voter's ballots: {err}");
            return Ok(None);
        }
        Err(err) => return Err(err),
    };
    if !discarded.is_empty() {
        let entry = discard.signer.voter_ballots_discard_entry(
            discard.election_event_id,
            discard.voter_id,
            discard.voter_username,
            discard.admin,
            &discarded,
        )?;
        append_in(&transaction, board, &[entry])
            .await
            .context("Error recording the discarded ballots in the electoral log")?;
    }
    transaction.commit().await?;
    Ok(Some(discarded))
}

/// Resets `VOTED_CHANNEL` back to `NONE` after a release discards the voter's
/// ballots, mirroring the reset `unmark_voter_as_voted` already does for the
/// inbound `/unmark-voted` call. Without this the attribute — set when
/// VoterView accepts the voter's first online vote, and not touched by the
/// discard itself — stays stale after the ballot it described is gone, wrongly
/// blocking a later re-enable and feeding a stale channel into the
/// reconciliation patch for a voter Datafix has no record of. Only ever runs
/// after `plan_voter_release` has already confirmed the voter isn't recorded
/// as voted through another channel, so this can only be clearing a stale
/// `INTERNET` value or a no-op.
#[instrument(skip(ctx))]
async fn clear_voted_channel(ctx: &DatafixEditCtx<'_>) -> anyhow::Result<()> {
    set_voted_channel(ctx, ATTR_RESET_VALUE).await
}

/// Writes the voter's `VOTED_CHANNEL` attribute.
#[instrument(skip(ctx))]
async fn set_voted_channel(ctx: &DatafixEditCtx<'_>, value: &str) -> anyhow::Result<()> {
    let client = KeycloakAdminClient::new().await?;
    let attributes = HashMap::from([(VOTED_CHANNEL.to_string(), vec![value.to_string()])]);
    client
        .edit_user(
            &ctx.realm,
            &ctx.body.user_id,
            None,
            Some(attributes),
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .await
        .map(|_| ())
}

/// Records the outcome of a disabled-voter release in the electoral log.
/// Failures are logged and swallowed so auditing never fails the user edit.
#[instrument(skip(ctx))]
async fn audit_datafix_user_operation(ctx: &DatafixEditCtx<'_>, username: &str, operation: String) {
    let Ok(mut client) = get_hasura_pool().await.get().await else {
        error!("Unable to get a DB connection for the Datafix audit entry");
        return;
    };
    let Ok(transaction) = client.transaction().await else {
        error!("Unable to start a transaction for the Datafix audit entry");
        return;
    };
    if let Err(err) = post_operation_result_to_electoral_log(
        &transaction,
        &ctx.body.tenant_id,
        &ctx.body.election_event_id,
        Some(ctx.body.user_id.as_str()),
        username,
        ExtApiRequestDirection::Outbound,
        operation,
    )
    .await
    {
        error!("Unable to record the Datafix audit entry: {err}");
    }
}

/// Whether a `SetNotVoted` response means VoterView agrees the voter has not
/// voted; used only to pick the audited outcome label.
#[instrument]
fn set_not_voted_converged(response: &SoapRequestResponse) -> bool {
    matches!(
        response,
        SoapRequestResponse::Ok | SoapRequestResponse::AlreadyNotVoted
    )
}

/// Sends `SetNotVoted` to VoterView for the already-disabled, already-released
/// voter and records the outcome in the electoral log. Every outcome —
/// success, an application rejection, a SOAP fault, or a transport failure —
/// is logged and nothing is rolled back: the ballots are already discarded.
/// Returns whether VoterView agrees the voter has not voted; when it does not,
/// the caller keeps the voted-channel attribute so a later save of the
/// disabled voter plans the release, and so the `SetNotVoted`, again.
#[instrument(skip(ctx, election_event))]
async fn send_set_not_voted(
    ctx: &DatafixEditCtx<'_>,
    election_event: ElectionEvent,
    username: &str,
) -> bool {
    let prepared = match external::voterview_requests::prepare(
        SoapRequest::SetNotVoted,
        ElectionEventDatafix(election_event),
        &Some(username.to_string()),
    )
    .await
    {
        Ok(prepared) => prepared,
        Err(err) => {
            error!("Unable to prepare SetNotVoted: {err}");
            audit_datafix_user_operation(
                ctx,
                username,
                "SetNotVoted NotDispatched: pre-dispatch-error".to_string(),
            )
            .await;
            return false;
        }
    };
    let template_sha256 = prepared.template_sha256().to_string();
    let mut converged = false;
    let operation = match external::voterview_requests::send_prepared(prepared).await {
        Ok(SoapRequestResult {
            response,
            template_sha256,
        }) if set_not_voted_converged(&response) => {
            converged = true;
            format!("SetNotVoted Succeeded (template_sha256={template_sha256})")
        }
        Ok(SoapRequestResult {
            response,
            template_sha256,
        }) => {
            format!(
                "SetNotVoted Failed: {} (template_sha256={template_sha256})",
                response.classification()
            )
        }
        Err(SoapSendError::NotDispatched(err)) => {
            error!("SetNotVoted could not be dispatched: {err}");
            format!(
                "SetNotVoted NotDispatched: connection-error (template_sha256={template_sha256})"
            )
        }
        Err(SoapSendError::Ambiguous(err)) => {
            error!("SetNotVoted transport or response error: {err}");
            format!(
                "SetNotVoted Failed: transport-or-response-error (template_sha256={template_sha256})"
            )
        }
    };
    audit_datafix_user_operation(ctx, username, operation).await;
    converged
}

/// Runs the voter edit while the per-voter lock is held: validates the edit,
/// plans the release and, on a disable, edits Keycloak before discarding the
/// voter's ballots and sending `SetNotVoted` when required.
#[instrument(skip(ctx, election_event), err)]
async fn run_datafix_voter_edit(
    ctx: &DatafixEditCtx<'_>,
    election_event: ElectionEvent,
) -> std::result::Result<(), String> {
    let body = ctx.body;
    let client = KeycloakAdminClient::new()
        .await
        .map_err(|err| format!("{err:?}"))?;
    let current_user = client
        .get_user(&ctx.realm, &body.user_id)
        .await
        .map_err(|err| format!("{err:?}"))?;
    let current_attributes = current_user.attributes.clone().unwrap_or_default();
    validate_datafix_immutable_fields(body, &current_user, &current_attributes)?;
    ensure_census_edit_keeps_ballots(body, &current_user).await?;

    let needs_cast_vote_state =
        body.enabled == Some(false) || is_reenable_transition(current_user.enabled, body.enabled);
    let cast_vote_state = if needs_cast_vote_state {
        voter_cast_vote_state(&body.tenant_id, &body.election_event_id, &body.user_id)
            .await
            .map_err(|err| format!("Error checking unresolved cast votes: {err:?}"))?
    } else {
        VoterBallotState {
            has_pending: false,
            has_valid: false,
        }
    };
    let plan = plan_voter_release(
        current_user.enabled,
        body.enabled,
        &cast_vote_state,
        &current_attributes,
    )?;
    info!("Voter edit plan: {plan:?}, cast-vote state: {cast_vote_state:?}");

    let password_change_initiator = if body.password.is_some() {
        Some(
            body.initiator
                .as_ref()
                .ok_or("Missing initiating admin for voter password-change audit")?,
        )
    } else {
        None
    };
    let discard_initiator = release_initiator(body, &plan)?;

    edit_keycloak_voter(ctx, client).await?;

    if let Some(admin) = password_change_initiator {
        post_voter_password_change(
            &body.tenant_id,
            &body.election_event_id,
            &body.user_id,
            current_user.username.clone(),
            admin,
            VoterPasswordChangeSource::AdminPortal,
        )
        .await
        .map_err(|err| {
            format!("Voter password changed, but its electoral-log entry failed: {err:#}")
        })?;
    }

    let Some(admin) = discard_initiator else {
        return Ok(());
    };

    ctx.lock
        .update_expiry_for(DATAFIX_VOTER_LOCK_SECS)
        .await
        .map_err(|err| {
            format!("The Datafix voter lock was lost before discarding ballots: {err}")
        })?;
    if plan.needs_voted_channel_marker(&current_attributes) {
        // Nothing is discarded yet, so a failure here changes nothing.
        set_voted_channel(ctx, VOTED_CHANNEL_INTERNET_VALUE)
            .await
            .map_err(|err| {
                format!("Could not mark the voter's voted channel before the discard: {err}")
            })?;
    }
    let discarded = discard_voter_ballots(
        &body.tenant_id,
        &body.election_event_id,
        &body.user_id,
        current_user.username.as_deref(),
        admin,
    )
    .await
    .map_err(|err| format!("Error discarding Datafix cast votes: {err:?}"))?;
    if !discarded {
        // A ballot of the voter is in a sealed box: that vote stands, so the
        // voter stays marked as voted, here and in VoterView.
        return Ok(());
    }
    if !plan.owes_set_not_voted {
        return clear_voted_channel(ctx).await.map_err(|err| {
            format!("Could not reset the voter's voted-channel attribute after discard: {err}")
        });
    }
    let username = current_user
        .username
        .clone()
        .ok_or("Datafix voter has no username")?;
    if !send_set_not_voted(ctx, election_event, &username).await {
        // The attribute stays Internet: it is what makes the next save of this
        // disabled voter plan the release, and the `SetNotVoted`, again.
        return Ok(());
    }
    clear_voted_channel(ctx).await.map_err(|err| {
        format!("Could not reset the voter's voted-channel attribute after discard: {err}")
    })
}

/// Applies an admin edit to a Datafix voter under the per-voter lock. On a
/// disable it discards the voter's ballots, recording them in the electoral
/// log, and, when VoterView may hold the voter as voted, sends `SetNotVoted`,
/// logging whatever VoterView answers; a re-enable is refused while the voter's
/// Datafix voting state is unresolved. Returns `Ok(())` on success or a
/// human-readable failure reason recorded on the task widget.
#[instrument(skip(body), err)]
async fn apply_datafix_voter_edit(body: &EditUserTaskBody) -> std::result::Result<(), String> {
    let realm = get_event_realm(&body.tenant_id, &body.election_event_id);
    let election_event = load_election_event(&body.tenant_id, &body.election_event_id)
        .await
        .map_err(|err| format!("Error loading election event: {err:?}"))?;

    let user_id_uuid =
        parse_uuid_v4(&body.user_id).map_err(|err| format!("Invalid voter id: {err}"))?;
    let lock = PgLock::acquire(
        external_voter_lock_key(&body.tenant_id, &body.election_event_id, &user_id_uuid),
        Uuid::new_v4().to_string(),
        ISO8601::now() + Duration::seconds(DATAFIX_VOTER_LOCK_SECS),
    )
    .await
    .map_err(|err| format!("Another operation is updating this voter: {err}"))?;

    let ctx = DatafixEditCtx {
        body,
        realm,
        lock: &lock,
    };
    let result = run_datafix_voter_edit(&ctx, election_event).await;

    if let Err(err) = lock.release().await {
        if result.is_ok() {
            return Err(format!("Error releasing the Datafix voter lock: {err}"));
        }
        error!("Error releasing the Datafix voter lock: {err}");
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disable_requires_an_enabled_to_disabled_transition() {
        assert!(is_disable_transition(Some(true), Some(false)));
        assert!(!is_disable_transition(Some(false), Some(false)));
        assert!(!is_disable_transition(Some(true), None));
        assert!(!is_disable_transition(None, Some(false)));
    }

    #[test]
    fn reenable_requires_a_disabled_to_enabled_transition() {
        assert!(is_reenable_transition(Some(false), Some(true)));
        assert!(!is_reenable_transition(Some(true), Some(true)));
        assert!(!is_reenable_transition(Some(false), None));
        assert!(!is_reenable_transition(None, Some(true)));
    }

    #[test]
    fn already_not_voted_is_a_converged_release() {
        assert!(set_not_voted_converged(&SoapRequestResponse::Ok));
        assert!(set_not_voted_converged(
            &SoapRequestResponse::AlreadyNotVoted
        ));
        assert!(!set_not_voted_converged(&SoapRequestResponse::Rejected(
            "rejected".to_string()
        )));
    }

    fn no_cast_votes() -> VoterBallotState {
        VoterBallotState {
            has_pending: false,
            has_valid: false,
        }
    }

    fn internet_voter() -> HashMap<String, Vec<String>> {
        HashMap::from([(
            VOTED_CHANNEL.to_string(),
            vec![VOTED_CHANNEL_INTERNET_VALUE.to_string()],
        )])
    }

    #[test]
    fn disabling_a_clean_voter_releases_without_owing_set_not_voted() {
        let plan =
            plan_voter_release(Some(true), Some(false), &no_cast_votes(), &HashMap::new()).unwrap();
        assert!(plan.release_attempt);
        assert!(!plan.owes_set_not_voted);
    }

    #[test]
    fn disabling_an_internet_voter_owes_set_not_voted() {
        let plan = plan_voter_release(Some(true), Some(false), &no_cast_votes(), &internet_voter())
            .unwrap();
        assert!(plan.release_attempt);
        assert!(plan.owes_set_not_voted);
    }

    #[test]
    fn a_repeated_disable_plans_no_release() {
        let plan = plan_voter_release(Some(false), Some(false), &no_cast_votes(), &HashMap::new())
            .unwrap();
        assert!(!plan.release_attempt);
    }

    #[test]
    fn a_partial_disable_with_active_votes_retries_the_release() {
        let state = VoterBallotState {
            has_pending: true,
            has_valid: false,
        };
        let plan = plan_voter_release(Some(false), Some(false), &state, &HashMap::new()).unwrap();
        assert!(plan.release_attempt);
        assert!(plan.owes_set_not_voted);
    }

    #[test]
    fn disabling_a_voter_with_a_valid_ballot_owes_set_not_voted() {
        let state = VoterBallotState {
            has_valid: true,
            ..no_cast_votes()
        };
        let plan = plan_voter_release(Some(true), Some(false), &state, &HashMap::new()).unwrap();
        assert!(plan.release_attempt);
        assert!(plan.owes_set_not_voted);
    }

    #[test]
    fn disabling_a_voter_with_a_pending_ballot_owes_set_not_voted() {
        let state = VoterBallotState {
            has_pending: true,
            ..no_cast_votes()
        };
        let plan = plan_voter_release(Some(true), Some(false), &state, &HashMap::new()).unwrap();
        assert!(plan.release_attempt);
        assert!(plan.owes_set_not_voted);
    }

    #[test]
    fn a_partial_disable_with_an_internet_channel_retries_set_not_voted() {
        let plan = plan_voter_release(
            Some(false),
            Some(false),
            &no_cast_votes(),
            &internet_voter(),
        )
        .unwrap();
        assert!(plan.release_attempt);
        assert!(plan.owes_set_not_voted);
    }

    #[test]
    fn a_run_stopped_after_the_discard_commits_is_resent_by_the_next_run() {
        let valid_ballot = VoterBallotState {
            has_valid: true,
            ..no_cast_votes()
        };
        let first = plan_voter_release(Some(true), Some(false), &valid_ballot, &HashMap::new())
            .expect("plan");
        assert!(first.owes_set_not_voted);
        assert!(first.needs_voted_channel_marker(&HashMap::new()));

        // The marker is written, Keycloak is disabled and the discard commits;
        // the task stops before the SOAP call.
        let second = plan_voter_release(
            Some(false),
            Some(false),
            &no_cast_votes(),
            &internet_voter(),
        )
        .expect("plan");
        assert!(second.release_attempt);
        assert!(second.owes_set_not_voted);
        assert!(!second.needs_voted_channel_marker(&internet_voter()));

        // Without the marker the same state plans nothing.
        let unmarked =
            plan_voter_release(Some(false), Some(false), &no_cast_votes(), &HashMap::new())
                .expect("plan");
        assert!(!unmarked.release_attempt);
    }

    #[test]
    fn a_voter_owing_nothing_needs_no_voted_channel_marker() {
        let plan = plan_voter_release(Some(true), Some(false), &no_cast_votes(), &HashMap::new())
            .expect("plan");
        assert!(!plan.needs_voted_channel_marker(&HashMap::new()));
    }

    #[test]
    fn reenabling_is_refused_while_valid_votes_exist() {
        let state = VoterBallotState {
            has_valid: true,
            ..no_cast_votes()
        };
        assert!(plan_voter_release(Some(false), Some(true), &state, &HashMap::new()).is_err());
    }

    #[test]
    fn reenabling_a_voter_with_only_discarded_internet_ballots_is_allowed() {
        // A release resets the voted-channel attribute right after the
        // discard, but as a separate Keycloak write: if that write fails the
        // attribute may remain "Internet" with no active ballot behind it —
        // re-enable must key off the live `VoterBallotState`, not this stale
        // attribute, or a fully-resolved (discarded) voter could never be
        // re-enabled.
        let plan = plan_voter_release(Some(false), Some(true), &no_cast_votes(), &internet_voter())
            .unwrap();
        assert!(!plan.release_attempt);
    }

    #[test]
    fn reenabling_is_refused_while_marked_voted_via_another_channel() {
        // Unlike an internet ballot, a non-internet channel has no
        // corresponding ballot in the ballot box — the attribute is the only record of
        // it, and only Datafix's own `/unmark-voted` call may reverse it.
        let attributes = HashMap::from([(VOTED_CHANNEL.to_string(), vec!["PAPER".to_string()])]);
        assert!(
            plan_voter_release(Some(false), Some(true), &no_cast_votes(), &attributes).is_err()
        );
    }

    #[test]
    fn reenabling_a_clean_voter_plans_no_release() {
        let plan =
            plan_voter_release(Some(false), Some(true), &no_cast_votes(), &HashMap::new()).unwrap();
        assert!(!plan.release_attempt);
    }

    #[test]
    fn releasing_an_other_channel_voter_is_refused() {
        let attributes = HashMap::from([(VOTED_CHANNEL.to_string(), vec!["PAPER".to_string()])]);
        assert!(
            plan_voter_release(Some(true), Some(false), &no_cast_votes(), &attributes).is_err()
        );
    }

    fn edit_body(
        username: Option<&str>,
        attributes: HashMap<String, Vec<String>>,
    ) -> EditUserTaskBody {
        EditUserTaskBody {
            tenant_id: String::new(),
            user_id: String::new(),
            election_event_id: String::new(),
            enabled: None,
            attributes,
            email: None,
            first_name: None,
            last_name: None,
            username: username.map(str::to_string),
            password: None,
            temporary: None,
            initiator: None,
        }
    }

    fn admin() -> ElectoralLogAdminContext {
        ElectoralLogAdminContext {
            user_id: "admin-id".to_string(),
            username: Some("admin".to_string()),
            authorized_election_ids: None,
            area_id: None,
        }
    }

    #[test]
    fn a_release_without_an_initiating_admin_is_refused() {
        let plan =
            plan_voter_release(Some(true), Some(false), &no_cast_votes(), &HashMap::new()).unwrap();
        let body = edit_body(None, HashMap::new());
        assert!(release_initiator(&body, &plan).is_err());
    }

    #[test]
    fn a_release_is_attributed_to_the_initiating_admin() {
        let plan =
            plan_voter_release(Some(true), Some(false), &no_cast_votes(), &HashMap::new()).unwrap();
        let body = EditUserTaskBody {
            initiator: Some(admin()),
            ..edit_body(None, HashMap::new())
        };
        let initiator = release_initiator(&body, &plan).unwrap();
        assert_eq!(
            initiator.map(|admin| admin.user_id.as_str()),
            Some("admin-id")
        );
    }

    #[test]
    fn an_edit_without_a_release_needs_no_initiating_admin() {
        let plan =
            plan_voter_release(Some(true), Some(true), &no_cast_votes(), &HashMap::new()).unwrap();
        let body = edit_body(None, HashMap::new());
        assert!(release_initiator(&body, &plan).unwrap().is_none());
    }

    #[test]
    fn a_queued_body_with_a_password_change_initiator_still_names_the_admin() {
        let body: EditUserTaskBody = serde_json::from_value(serde_json::json!({
            "tenant_id": "tenant",
            "user_id": "voter",
            "election_event_id": "event",
            "enabled": null,
            "attributes": {},
            "email": null,
            "first_name": null,
            "last_name": null,
            "username": null,
            "password": "secret",
            "temporary": null,
            "password_change_initiator": admin(),
        }))
        .unwrap();
        assert_eq!(
            body.initiator.map(|admin| admin.user_id),
            Some("admin-id".to_string())
        );
    }

    #[test]
    fn a_queued_body_without_an_initiator_still_deserializes() {
        let body: EditUserTaskBody = serde_json::from_value(serde_json::json!({
            "tenant_id": "tenant",
            "user_id": "voter",
            "election_event_id": "event",
            "enabled": false,
            "attributes": {},
            "email": null,
            "first_name": null,
            "last_name": null,
            "username": null,
            "password": null,
            "temporary": null,
        }))
        .unwrap();
        assert!(body.initiator.is_none());
    }

    #[test]
    fn the_voter_identifier_is_immutable() {
        let current_user = User {
            username: Some("voter1".to_string()),
            ..User::default()
        };
        let renamed = edit_body(Some("voter2"), HashMap::new());
        assert!(
            validate_datafix_immutable_fields(&renamed, &current_user, &HashMap::new()).is_err()
        );
        let unchanged = edit_body(Some("voter1"), HashMap::new());
        assert!(
            validate_datafix_immutable_fields(&unchanged, &current_user, &HashMap::new()).is_ok()
        );
    }

    #[test]
    fn the_voted_channel_is_immutable() {
        let current_user = User::default();
        let channel_edit = edit_body(None, internet_voter());
        assert!(
            validate_datafix_immutable_fields(&channel_edit, &current_user, &HashMap::new())
                .is_err()
        );
        let echoed = edit_body(None, internet_voter());
        assert!(
            validate_datafix_immutable_fields(&echoed, &current_user, &internet_voter()).is_ok()
        );
    }
}

#[cfg(test)]
mod postgres_wiring_tests {
    use super::*;
    use crate::services::ballot_box::BallotFormat;
    use electoral_log::adapters::ballot_box::{AcceptBallot, AcceptOutcome, BallotStatus};
    use electoral_log::domain::LogQuery;
    use electoral_log::messages::message::Message;
    use electoral_log::messages::statement::StatementBody;
    use electoral_log::ports::ElectoralLogStore;
    use voting_crypto::signing::SigningKey;
    use voting_crypto::RecordDeserialize;

    struct ElectionArea {
        election: String,
        area: String,
    }

    impl ElectionArea {
        fn new() -> Self {
            Self {
                election: Uuid::new_v4().to_string(),
                area: Uuid::new_v4().to_string(),
            }
        }

        async fn accept(&self, store: &PostgresStore, event: &str, voter: &str) -> String {
            let format = BallotFormat::HashableBallot.to_string();
            let ballot_id = Uuid::new_v4().simple().to_string();
            let outcome = store
                .accept_ballot(&AcceptBallot {
                    election_event_id: event,
                    election_id: &self.election,
                    area_id: &self.area,
                    voter_id: voter,
                    ballot_id: &ballot_id,
                    format: &format,
                    content: "ciphertext",
                    voter_signature: None,
                    pseudonym_hash: &[0; 64],
                    ballot_hash: &[0; 64],
                    voting_channel: "ONLINE",
                    status: BallotStatus::Valid,
                    voter_ip: None,
                    voter_country: None,
                    username: None,
                    allowed_votes: 0,
                })
                .await
                .unwrap();
            match outcome {
                AcceptOutcome::Accepted { id, .. } => id,
                refused => panic!("ballot refused: {refused:?}"),
            }
        }

        /// A seal that failed is permanent as well: the box takes no more writes.
        async fn seal(&self, store: &PostgresStore, event: &str) {
            store
                .client()
                .await
                .unwrap()
                .execute(
                    "INSERT INTO ballot_box_seal (election_event_id, election_id, area_id, \
                     status, failure_reason, signed_message, log_delivery_id, log_uid, \
                     log_leaf_index) \
                     VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, 'failed', \
                     'test', '\\x00', 'test', gen_random_uuid(), 0)",
                    &[&event, &self.election, &self.area],
                )
                .await
                .unwrap();
        }
    }

    async fn status(store: &PostgresStore, event: &str, voter: &str, id: &str) -> BallotStatus {
        store
            .voter_ballots(event, voter)
            .await
            .unwrap()
            .into_iter()
            .find(|ballot| ballot.id == id)
            .unwrap()
            .status
    }

    /// Applying the schema takes locks that deadlock with the appends of tests
    /// running at the same time, so these tests apply it once.
    static SCHEMA: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

    async fn store() -> PostgresStore {
        let url = std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")
            .expect("ELECTORAL_LOG_TEST_DATABASE_URL names a disposable database");
        let store = PostgresStore::new(url.parse().unwrap()).unwrap();
        SCHEMA.get_or_try_init(|| store.initialize()).await.unwrap();
        store
    }

    /// An event's board and the admin-signed log that records its discards.
    struct Discards {
        board: String,
        signer: ElectoralLog,
        admin: ElectoralLogAdminContext,
    }

    impl Discards {
        async fn new(store: &PostgresStore) -> Self {
            let board = format!("discardtest{}", Uuid::new_v4().simple());
            store.create_board(&board).await.unwrap();
            let key = SigningKey::generate().unwrap();
            Self {
                signer: ElectoralLog::for_system_with_signing_key(&board, &key),
                board,
                admin: ElectoralLogAdminContext {
                    user_id: "admin-id".to_string(),
                    username: Some("admin".to_string()),
                    authorized_election_ids: None,
                    area_id: None,
                },
            }
        }

        fn of<'a>(&'a self, event: &'a str, voter: &'a str) -> BallotDiscard<'a> {
            BallotDiscard {
                election_event_id: event,
                voter_id: voter,
                voter_username: Some("voter-name"),
                admin: &self.admin,
                signer: &self.signer,
            }
        }

        /// The voter and the ballots each entry on the board names, oldest
        /// first.
        async fn recorded(&self, store: &PostgresStore) -> Vec<(String, Vec<String>)> {
            let mut stored = store
                .query(&self.board, &LogQuery::default())
                .await
                .unwrap();
            stored.reverse();
            stored
                .iter()
                .map(|stored| {
                    let message = Message::record_deserialize(&stored.message).unwrap();
                    let StatementBody::KeycloakUserEvent(details, _) = &message.statement.body
                    else {
                        panic!("not a Keycloak user event");
                    };
                    let details: serde_json::Value = serde_json::from_str(&details.0).unwrap();
                    assert_eq!(details["initiated_by"]["user_id"], "admin-id");
                    (
                        stored.user_id.clone().unwrap(),
                        serde_json::from_value(details["cast_vote_ids"].clone()).unwrap(),
                    )
                })
                .collect()
        }
    }

    #[tokio::test]
    #[ignore = "requires a disposable ELECTORAL_LOG_TEST_DATABASE_URL database"]
    async fn a_release_rejects_the_voters_ballots_outside_sealed_ballot_boxes() {
        let store = store().await;
        let event = Uuid::new_v4().to_string();
        store.create_ballot_box(&event).await.unwrap();
        let discards = Discards::new(&store).await;
        let (sealed, open) = (ElectionArea::new(), ElectionArea::new());
        let kept = sealed.accept(&store, &event, "voter").await;
        let rejected = open.accept(&store, &event, "voter").await;
        let other_voter = open.accept(&store, &event, "other-voter").await;
        sealed.seal(&store, &event).await;

        assert!(!reject_voter_ballots_outside_sealed_boxes(
            &store,
            &discards.board,
            &discards.of(&event, "voter")
        )
        .await
        .unwrap());
        assert_eq!(
            status(&store, &event, "voter", &kept).await,
            BallotStatus::Valid
        );
        assert_eq!(
            status(&store, &event, "voter", &rejected).await,
            BallotStatus::Rejected
        );
        assert_eq!(
            status(&store, &event, "other-voter", &other_voter).await,
            BallotStatus::Valid
        );
        assert_eq!(
            discards.recorded(&store).await,
            vec![("voter".to_string(), vec![rejected.clone()])]
        );

        assert!(reject_voter_ballots_outside_sealed_boxes(
            &store,
            &discards.board,
            &discards.of(&event, "other-voter")
        )
        .await
        .unwrap());
        assert_eq!(
            status(&store, &event, "other-voter", &other_voter).await,
            BallotStatus::Rejected
        );

        // A voter without active ballots: nothing to discard, nothing recorded.
        assert!(reject_voter_ballots_outside_sealed_boxes(
            &store,
            &discards.board,
            &discards.of(&event, "absent-voter")
        )
        .await
        .unwrap());
        assert_eq!(
            discards.recorded(&store).await,
            vec![
                ("voter".to_string(), vec![rejected]),
                ("other-voter".to_string(), vec![other_voter]),
            ]
        );
    }

    #[tokio::test]
    #[ignore = "requires a disposable ELECTORAL_LOG_TEST_DATABASE_URL database"]
    async fn a_box_sealed_after_the_check_refuses_the_whole_discard_and_records_nothing() {
        let store = store().await;
        let event = Uuid::new_v4().to_string();
        store.create_ballot_box(&event).await.unwrap();
        let discards = Discards::new(&store).await;
        let (sealed, open) = (ElectionArea::new(), ElectionArea::new());
        let in_sealed_box = sealed.accept(&store, &event, "voter").await;
        let in_open_box = open.accept(&store, &event, "voter").await;
        sealed.seal(&store, &event).await;

        // The sealed box was not known when the discard began.
        assert!(
            reject_and_record(&store, &discards.board, &discards.of(&event, "voter"), &[])
                .await
                .unwrap()
                .is_none()
        );
        for ballot in [&in_sealed_box, &in_open_box] {
            assert_eq!(
                status(&store, &event, "voter", ballot).await,
                BallotStatus::Valid
            );
        }
        assert!(discards.recorded(&store).await.is_empty());
    }

    #[tokio::test]
    #[ignore = "requires a disposable ELECTORAL_LOG_TEST_DATABASE_URL database"]
    async fn a_discard_whose_entry_cannot_be_recorded_rejects_nothing() {
        let store = store().await;
        let event = Uuid::new_v4().to_string();
        store.create_ballot_box(&event).await.unwrap();
        let discards = Discards::new(&store).await;
        let ballot = ElectionArea::new().accept(&store, &event, "voter").await;
        let missing_board = format!("missingboard{}", Uuid::new_v4().simple());

        assert!(reject_voter_ballots_outside_sealed_boxes(
            &store,
            &missing_board,
            &discards.of(&event, "voter")
        )
        .await
        .is_err());
        assert_eq!(
            status(&store, &event, "voter", &ballot).await,
            BallotStatus::Valid
        );
    }
}
