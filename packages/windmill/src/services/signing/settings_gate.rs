// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The gate on the Protected actions settings (sequentech/meta#15516).
//!
//! Saving a signing rule (or who can sign it) is itself a protected
//! action, [`GATE`]: the save route first answers a signing request whose
//! subject is exactly the change ([`SigningRuleChange`]), signed through
//! the normal approval flow by someone holding `sign-change-signing-rules`;
//! the requester then sends the same change with the request's id and
//! [`consume`] checks it, in the save's transaction and under its locks,
//! and marks it executed, so it applies once. The decision itself is
//! `sequent_core::signing::settings_gate`.
//!
//! The gate's own rule can be made stronger, never switched off, and an
//! event without a saved gate rule gets the default one (one signature)
//! saved before its first request, so server-managed signing finds it.

use super::guard::{guard, GuardOutcome, GuardRequest, RequestScope, SigningRequestSummary};
use super::log::{stage, LogStep, SystemOutcome};
use super::operational_policy::OperationalSigningMode;
use super::operational_quorum::has_operational_quorum;
use super::requests::{read_request, relock, stage_request_step};
use super::rules::SaveRuleInput;
use super::{action_title, log_scope, SigningCaller, SigningError, SigningResult};
use crate::postgres::signing::{
    get_signing_rule, list_signing_approvals, update_signing_request_status, upsert_signing_rule,
    SigningRequestTransition,
};
use anyhow::Context;
use chrono::Utc;
use deadpool_postgres::Transaction;
use electoral_log::messages::newtypes::SigningStatementKind;
use sequent_core::signing::{
    check_gate_floor, check_settings_approval, SettingsApproval, SettingsGateRefusal, SettingsUse,
    SigningAction, SigningRule, SigningRuleChange,
};
use serde_json::json;
use tracing::instrument;
use uuid::Uuid;

/// The action that gates changes to the Protected actions settings.
pub const GATE: SigningAction = SigningAction::ChangeSigningRules;

/// The signing error a refusal of the gate answers. A request of another
/// purpose or event is "not found", as `consume_gate` answers.
pub fn refusal(error: SettingsGateRefusal) -> SigningError {
    let message = error.to_string();
    match error {
        SettingsGateRefusal::InvalidChange(_) => SigningError::bad_input(message),
        SettingsGateRefusal::WrongPurpose | SettingsGateRefusal::WrongScope => {
            SigningError::NotFound("There is no such signing request.".into())
        }
        SettingsGateRefusal::NotCompleted(status) => SigningError::Closed { status, message },
        SettingsGateRefusal::DifferentChange
        | SettingsGateRefusal::AlreadyUsed
        | SettingsGateRefusal::Stale => SigningError::Conflict(message),
        SettingsGateRefusal::GateDisabled
        | SettingsGateRefusal::NotRequester
        | SettingsGateRefusal::TooFewSignatures { .. } => SigningError::Forbidden(message),
    }
}

/// The exact change a save makes, as a settings-change request signs it.
pub fn rule_change(
    tenant_id: Uuid,
    election_event_id: Uuid,
    input: &SaveRuleInput,
) -> SigningResult<SigningRuleChange> {
    let roles = input.roles.clone().unwrap_or_default();
    let rule = SigningRule {
        action: input.action,
        requirement: input.requirement,
        signatures: input.signatures,
        requester_signing: input.requester_signing,
        expires_minutes: input.expires_minutes,
        revision: input.expected_revision,
    };
    check_gate_floor(GATE, &rule).map_err(refusal)?;
    SigningRuleChange::new(
        &tenant_id.to_string(),
        &election_event_id.to_string(),
        &rule,
        input.expected_revision,
        &roles.add,
        &roles.remove,
    )
    .map_err(refusal)
}

/// Saves the default gate rule for an event that has none, so the gate is
/// a rule like any other (server-managed signing needs it saved). It only
/// writes what already applies, and is logged.
async fn ensure_gate_rule(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: Uuid,
    election_event_id: Uuid,
) -> SigningResult<()> {
    if get_signing_rule(hasura_transaction, tenant_id, election_event_id, GATE)
        .await?
        .is_some()
    {
        return Ok(());
    }
    let default = SigningRule::default_for(GATE);
    let Some(saved) = upsert_signing_rule(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &default,
        0,
        &caller.user_id,
        Some(&caller.display_name),
    )
    .await?
    else {
        // Saved meanwhile by another request.
        return Ok(());
    };
    stage(
        hasura_transaction,
        &LogStep {
            kind: SigningStatementKind::SigningRuleChanged,
            user: caller.actor(),
            system: SystemOutcome::Info,
            scope: log_scope(tenant_id, election_event_id, None, None),
            description: format!(
                "Saved the default signing rule of {}: {} signatures needed",
                action_title(GATE).to_lowercase(),
                saved.rule.required()
            ),
            details: json!({
                "action": GATE.to_string(),
                "old": null,
                "new": saved.rule,
                "cancelled": [],
            }),
        },
    )
    .await
    .context("Error logging the default settings gate rule")?;
    Ok(())
}

/// Starts (or answers the one already started) the settings-change request
/// for `change`. The caller holds `signing-rules-write`, and calls it
/// before taking any other lock in the transaction. The gate is never off:
/// if its rule would let the change through unsigned, it is refused.
#[instrument(skip(hasura_transaction, change), err)]
pub async fn request(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: Uuid,
    election_event_id: Uuid,
    change: &SigningRuleChange,
) -> SigningResult<SigningRequestSummary> {
    ensure_gate_rule(hasura_transaction, caller, tenant_id, election_event_id).await?;
    let outcome = guard(
        hasura_transaction,
        caller,
        &GuardRequest {
            action: GATE,
            scope: RequestScope {
                tenant_id,
                election_event_id,
                election_id: None,
                area_id: None,
                trustee_id: None,
                // One waiting change per rule.
                subject_key: Some(change.action.to_string()),
            },
            subject: change.subject(),
            document: None,
            config_revision: None,
        },
    )
    .await?;
    match outcome {
        GuardOutcome::SigningRequired(summary) => Ok(summary),
        GuardOutcome::Proceed => Err(refusal(SettingsGateRefusal::GateDisabled)),
    }
}

/// Uses the completed settings-change request `request_id` for `change`:
/// checks it (see `sequent_core::signing::settings_gate`) and marks it
/// executed, in the caller's transaction, which then saves the change. The
/// caller holds the event's signing lock already.
#[instrument(skip(hasura_transaction, change), err)]
pub async fn consume(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    tenant_id: Uuid,
    election_event_id: Uuid,
    request_id: Uuid,
    change: &SigningRuleChange,
) -> SigningResult<()> {
    let found = read_request(hasura_transaction, tenant_id, request_id).await?;
    if found.election_event_id != election_event_id || found.action != GATE {
        return Err(refusal(SettingsGateRefusal::WrongPurpose));
    }
    let mode = super::operational_policy::request_signing_mode(hasura_transaction, &found)
        .await
        .context("Operational signing policy unavailable")?;
    let request = relock(hasura_transaction, &found).await?;
    let approvals =
        list_signing_approvals(hasura_transaction, tenant_id, election_event_id, request.id)
            .await?;
    let gate_rule = get_signing_rule(hasura_transaction, tenant_id, election_event_id, GATE)
        .await?
        .map(|row| row.rule)
        .unwrap_or_else(|| SigningRule::default_for(GATE));
    let signers: Vec<String> = approvals
        .iter()
        .map(|approval| approval.user_id.clone())
        .collect();
    let tenant = tenant_id.to_string();
    let event = election_event_id.to_string();
    let request_tenant = request.tenant_id.to_string();
    let request_event = request.election_event_id.to_string();
    check_settings_approval(
        &SettingsApproval {
            tenant_id: &request_tenant,
            election_event_id: &request_event,
            action: request.action,
            status: request.status,
            subject: &request.subject,
            requested_by: &request.requested_by,
            rule_revision: request.rule_revision,
            required: u16::try_from(request.required).unwrap_or(u16::MAX),
            signers: &signers,
            created_at: request.created_at,
            expires_at: request.expires_at,
        },
        &SettingsUse {
            gate: GATE,
            tenant_id: &tenant,
            election_event_id: &event,
            caller: &caller.user_id,
            change,
            gate_rule: &gate_rule,
            now: Utc::now(),
        },
    )
    .map_err(refusal)?;
    // The rule the change was made from is still the rule now: the signed
    // revision, read under the event's signing lock the caller holds.
    let target_revision = get_signing_rule(
        hasura_transaction,
        tenant_id,
        election_event_id,
        change.action,
    )
    .await?
    .map_or(0, |row| row.rule.revision);
    if target_revision != change.expected_revision {
        return Err(refusal(SettingsGateRefusal::Stale));
    }
    if mode == OperationalSigningMode::HsmRequired
        && !has_operational_quorum(
            hasura_transaction,
            &request,
            &approvals,
            i64::from(gate_rule.required()),
        )
        .await?
    {
        return Err(SigningError::Forbidden(
            "This settings change lacks an applied server-managed signing quorum.".into(),
        ));
    }
    let executed = update_signing_request_status(
        hasura_transaction,
        tenant_id,
        election_event_id,
        request.id,
        &SigningRequestTransition::Execute {
            result: Some(json!({ "action": change.action.to_string() })),
        },
    )
    .await?
    .ok_or_else(|| refusal(SettingsGateRefusal::AlreadyUsed))?;
    stage_request_step(
        hasura_transaction,
        &executed,
        SigningStatementKind::SigningActionExecuted,
        caller.actor(),
        SystemOutcome::Info,
        format!(
            "Ran {} for signing request {}: the rule of {}",
            action_title(GATE).to_lowercase(),
            executed.code,
            action_title(change.action).to_lowercase()
        ),
        json!({ "status": executed.status.to_string() }),
    )
    .await?;
    Ok(())
}
