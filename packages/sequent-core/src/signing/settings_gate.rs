// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The gate on the Protected actions settings (sequentech/meta#15516).
//!
//! A change to a signing rule (its requirement, signatures, requester
//! signing, expiry, and who can sign it) is applied only with a completed
//! signing request of the gate action whose subject is exactly that change.
//! The request is made and signed through the normal approval flow; this
//! module decides, without I/O, whether such a request may be used for a
//! given change now, and whether a rule would switch the gate off.
//!
//! What a use binds:
//! - purpose: the request is of the gate action and its subject names
//!   [`SETTINGS_CHANGE_PURPOSE`], so no other action's signatures count;
//! - authorization: enough distinct signers for the stronger of the rule
//!   the request was started under and the gate's rule now, never fewer
//!   than one, and the requester only when the rule lets them sign;
//! - scope: the tenant, the election event, the rule's action and the
//!   person applying it (the one who started the request);
//! - exact change: the subject equals the change being applied, field by
//!   field, including the revision of the rule it was read from;
//! - freshness: completed, not expired, at most
//!   [`SETTINGS_CHANGE_MAX_AGE_MINUTES`] old, and started under the gate
//!   rule's current revision;
//! - once: an executed request is refused; the caller marks it executed
//!   in the transaction that saves the rule.
//!
//! Anything unexpected refuses ([`SettingsGateRefusal`]).

use super::types::{
    RequesterSigning, SigningAction, SigningRequestStatus, SigningRequirement,
    SigningRule,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt;

/// Names what a settings-change subject is for, so it can't be mistaken
/// for the subject of any other request.
pub const SETTINGS_CHANGE_PURPOSE: &str =
    "protected-actions-settings-change/v1";

/// How long a completed settings-change request stays usable when the
/// gate's rule sets no expiry, and the most it stays usable in any case.
pub const SETTINGS_CHANGE_MAX_AGE_MINUTES: i64 = 24 * 60;

/// The exact change a settings-change request signs: one rule save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SigningRuleChange {
    pub purpose: String,
    pub tenant_id: String,
    pub election_event_id: String,
    /// The action whose rule changes.
    pub action: SigningAction,
    /// The revision of the rule the change was made from; 0 for a rule
    /// never saved.
    pub expected_revision: i64,
    pub requirement: SigningRequirement,
    pub signatures: u16,
    pub requester_signing: RequesterSigning,
    pub expires_minutes: Option<u32>,
    /// Groups (by id) gaining the action's sign permission, sorted.
    pub roles_add: Vec<String>,
    /// Groups (by id) losing it, sorted.
    pub roles_remove: Vec<String>,
}

/// Why a settings change can't be applied, or a rule can't be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsGateRefusal {
    /// The change has no usable form (a group both added and removed, a
    /// negative revision, an empty group id).
    InvalidChange(String),
    /// The rule would no longer require signatures for changes to the
    /// Protected actions settings.
    GateDisabled,
    /// The request is of another action, or its subject is not a
    /// settings change.
    WrongPurpose,
    /// The request belongs to another tenant or election event.
    WrongScope,
    /// Only the person who started the request can apply it.
    NotRequester,
    /// The request signs a different change.
    DifferentChange,
    /// The request is still waiting, or was cancelled, expired or failed.
    NotCompleted(SigningRequestStatus),
    /// The request was applied already.
    AlreadyUsed,
    /// The request expired, is too old, or the gate's rule changed since
    /// it was started.
    Stale,
    /// Fewer distinct signers than the rule needs.
    TooFewSignatures { needed: u16, signed: u16 },
}

impl fmt::Display for SettingsGateRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettingsGateRefusal::InvalidChange(reason) => {
                write!(f, "The settings change is not valid: {reason}.")
            }
            SettingsGateRefusal::GateDisabled => {
                f.write_str("Settings changes always need a signature.")
            }
            SettingsGateRefusal::WrongPurpose => {
                f.write_str("The request does not approve a settings change.")
            }
            SettingsGateRefusal::WrongScope => {
                f.write_str("The request belongs to another election event.")
            }
            SettingsGateRefusal::NotRequester => {
                f.write_str("Only the person who started it can apply it.")
            }
            SettingsGateRefusal::DifferentChange => {
                f.write_str("The request approves a different change.")
            }
            SettingsGateRefusal::NotCompleted(status) => {
                write!(f, "The request is {status}, not completed.")
            }
            SettingsGateRefusal::AlreadyUsed => {
                f.write_str("The request was used already.")
            }
            SettingsGateRefusal::Stale => {
                f.write_str("The request is no longer current.")
            }
            SettingsGateRefusal::TooFewSignatures { needed, signed } => {
                write!(f, "It needs {needed} signatures and has {signed}.")
            }
        }
    }
}

impl std::error::Error for SettingsGateRefusal {}

fn normalized(
    ids: &[String],
    what: &str,
) -> Result<Vec<String>, SettingsGateRefusal> {
    if ids.iter().any(|id| id.trim().is_empty()) {
        return Err(SettingsGateRefusal::InvalidChange(format!(
            "an empty group id among the groups to {what}"
        )));
    }
    Ok(ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

impl SigningRuleChange {
    /// The change one rule save makes, in its one form: groups sorted and
    /// without repeats.
    pub fn new(
        tenant_id: &str,
        election_event_id: &str,
        rule: &SigningRule,
        expected_revision: i64,
        roles_add: &[String],
        roles_remove: &[String],
    ) -> Result<Self, SettingsGateRefusal> {
        if expected_revision < 0 {
            return Err(SettingsGateRefusal::InvalidChange(
                "a negative rule revision".into(),
            ));
        }
        let roles_add = normalized(roles_add, "add")?;
        let roles_remove = normalized(roles_remove, "remove")?;
        if roles_add.iter().any(|id| roles_remove.contains(id)) {
            return Err(SettingsGateRefusal::InvalidChange(
                "a group both added and removed".into(),
            ));
        }
        Ok(SigningRuleChange {
            purpose: SETTINGS_CHANGE_PURPOSE.to_owned(),
            tenant_id: tenant_id.to_owned(),
            election_event_id: election_event_id.to_owned(),
            action: rule.action,
            expected_revision,
            requirement: rule.requirement,
            signatures: rule.signatures,
            requester_signing: rule.requester_signing,
            expires_minutes: rule.expires_minutes,
            roles_add,
            roles_remove,
        })
    }

    /// The subject a settings-change request carries. A change that
    /// could not serialize would be `null`, which no request signs.
    pub fn subject(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The change a request's subject names; `None` when it names
    /// something else.
    pub fn from_subject(subject: &Value) -> Option<Self> {
        serde_json::from_value::<SigningRuleChange>(subject.clone())
            .ok()
            .filter(|change| change.purpose == SETTINGS_CHANGE_PURPOSE)
    }
}

/// Refuses a rule for `gate` that would stop it requiring signatures: the
/// gate can't switch itself off. Rules of other actions pass.
pub fn check_gate_floor(
    gate: SigningAction,
    rule: &SigningRule,
) -> Result<(), SettingsGateRefusal> {
    if rule.action == gate && (!rule.is_required() || rule.signatures < 1) {
        return Err(SettingsGateRefusal::GateDisabled);
    }
    Ok(())
}

/// A settings-change request as the server read it, locked, with its
/// approvals.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsApproval<'a> {
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    pub action: SigningAction,
    pub status: SigningRequestStatus,
    pub subject: &'a Value,
    pub requested_by: &'a str,
    /// The gate rule's revision when the request was started.
    pub rule_revision: i64,
    /// The signatures the request needed when it was started.
    pub required: u16,
    /// Who signed it, one entry per approval.
    pub signers: &'a [String],
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
}

/// The use of a settings-change request to save one change.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsUse<'a> {
    pub gate: SigningAction,
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    /// The person applying the change.
    pub caller: &'a str,
    pub change: &'a SigningRuleChange,
    /// The gate's rule now.
    pub gate_rule: &'a SigningRule,
    pub now: DateTime<Utc>,
}

/// Whether `approval` lets `using` apply its change now; see the module
/// documentation for what is bound.
pub fn check_settings_approval(
    approval: &SettingsApproval<'_>,
    using: &SettingsUse<'_>,
) -> Result<(), SettingsGateRefusal> {
    // Purpose.
    if approval.action != using.gate
        || using.gate_rule.action != using.gate
        || using.change.purpose != SETTINGS_CHANGE_PURPOSE
    {
        return Err(SettingsGateRefusal::WrongPurpose);
    }
    let Some(signed) = SigningRuleChange::from_subject(approval.subject) else {
        return Err(SettingsGateRefusal::WrongPurpose);
    };
    // Scope.
    if approval.tenant_id != using.tenant_id
        || approval.election_event_id != using.election_event_id
        || signed.tenant_id != using.tenant_id
        || signed.election_event_id != using.election_event_id
    {
        return Err(SettingsGateRefusal::WrongScope);
    }
    if approval.requested_by != using.caller {
        return Err(SettingsGateRefusal::NotRequester);
    }
    // Once.
    match approval.status {
        SigningRequestStatus::Completed => {}
        SigningRequestStatus::Executed => {
            return Err(SettingsGateRefusal::AlreadyUsed)
        }
        other => return Err(SettingsGateRefusal::NotCompleted(other)),
    }
    // The exact change.
    if &signed != using.change {
        return Err(SettingsGateRefusal::DifferentChange);
    }
    // Freshness.
    let oldest = approval.created_at
        + Duration::minutes(SETTINGS_CHANGE_MAX_AGE_MINUTES);
    if approval
        .expires_at
        .is_some_and(|expires_at| using.now >= expires_at)
        || using.now >= oldest
        || using.now < approval.created_at
        || approval.rule_revision != using.gate_rule.revision
    {
        return Err(SettingsGateRefusal::Stale);
    }
    // Authorization: the stronger of the rule it was started under and the
    // gate's rule now, and never none.
    check_gate_floor(using.gate, using.gate_rule)?;
    let needed = approval.required.max(using.gate_rule.required()).max(1);
    let requester_counts = using.gate_rule.requester_signing_effective()
        == RequesterSigning::Allowed;
    let distinct: BTreeSet<&str> = approval
        .signers
        .iter()
        .map(String::as_str)
        .filter(|signer| requester_counts || *signer != approval.requested_by)
        .collect();
    let signed_count = u16::try_from(distinct.len()).unwrap_or(u16::MAX);
    if signed_count < needed {
        return Err(SettingsGateRefusal::TooFewSignatures {
            needed,
            signed: signed_count,
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "settings_gate_tests.rs"]
mod settings_gate_tests;
