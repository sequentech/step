// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use chrono::TimeZone;
use serde_json::json;

/// The gate action of these tests.
const GATE: SigningAction = SigningAction::ApproveConfiguration;
const TENANT: &str = "tenant-a";
const EVENT: &str = "event-a";
const ADMIN: &str = "admin-1";

fn at(minute: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 10, 0, 0).unwrap()
        + Duration::minutes(minute)
}

fn gate_rule(signatures: u16, requester: RequesterSigning) -> SigningRule {
    SigningRule {
        action: GATE,
        requirement: SigningRequirement::Required,
        signatures,
        requester_signing: requester,
        expires_minutes: Some(60),
        revision: 3,
    }
}

/// Close voting off: a weakening of a rule, the case the gate is for.
fn change() -> SigningRuleChange {
    let rule = SigningRule {
        action: SigningAction::CloseVoting,
        requirement: SigningRequirement::NotRequired,
        signatures: 1,
        requester_signing: RequesterSigning::NotAllowed,
        expires_minutes: Some(30),
        revision: 0,
    };
    SigningRuleChange::new(
        TENANT,
        EVENT,
        &rule,
        7,
        &["g2".into(), "g1".into(), "g2".into()],
        &[],
    )
    .unwrap()
}

struct Request {
    action: SigningAction,
    tenant: &'static str,
    event: &'static str,
    status: SigningRequestStatus,
    subject: Value,
    requested_by: &'static str,
    rule_revision: i64,
    required: u16,
    signers: Vec<String>,
    created_at: DateTime<Utc>,
    expires_at: Option<DateTime<Utc>>,
}

/// A completed request for [`change`], signed by its requester.
fn signed() -> Request {
    Request {
        action: GATE,
        tenant: TENANT,
        event: EVENT,
        status: SigningRequestStatus::Completed,
        subject: change().subject(),
        requested_by: ADMIN,
        rule_revision: 3,
        required: 1,
        signers: vec![ADMIN.into()],
        created_at: at(0),
        expires_at: Some(at(60)),
    }
}

fn check_with(
    request: &Request,
    caller: &str,
    wanted: &SigningRuleChange,
    rule: &SigningRule,
    now: DateTime<Utc>,
) -> Result<(), SettingsGateRefusal> {
    check_settings_approval(
        &SettingsApproval {
            tenant_id: request.tenant,
            election_event_id: request.event,
            action: request.action,
            status: request.status,
            subject: &request.subject,
            requested_by: request.requested_by,
            rule_revision: request.rule_revision,
            required: request.required,
            signers: &request.signers,
            created_at: request.created_at,
            expires_at: request.expires_at,
        },
        &SettingsUse {
            gate: GATE,
            tenant_id: TENANT,
            election_event_id: EVENT,
            caller,
            change: wanted,
            gate_rule: rule,
            now,
        },
    )
}

fn check(request: &Request) -> Result<(), SettingsGateRefusal> {
    check_with(
        request,
        ADMIN,
        &change(),
        &gate_rule(1, RequesterSigning::Allowed),
        at(5),
    )
}

#[test]
fn one_authorized_signature_over_the_exact_change_applies_it() {
    assert_eq!(check(&signed()), Ok(()));
}

#[test]
fn the_change_has_one_form() {
    let change = change();
    assert_eq!(change.purpose, SETTINGS_CHANGE_PURPOSE);
    assert_eq!(change.roles_add, vec!["g1".to_owned(), "g2".to_owned()]);
    assert_eq!(
        SigningRuleChange::from_subject(&change.subject()),
        Some(change)
    );
}

#[test]
fn an_ambiguous_change_is_refused() {
    let rule = gate_rule(1, RequesterSigning::Allowed);
    for (revision, add, remove) in [
        (-1, vec![], vec![]),
        (0, vec!["g1".to_owned()], vec!["g1".to_owned()]),
        (0, vec![" ".to_owned()], vec![]),
        (0, vec![], vec![String::new()]),
    ] {
        assert!(matches!(
            SigningRuleChange::new(
                TENANT,
                EVENT,
                &rule,
                revision,
                &add,
                &remove,
            ),
            Err(SettingsGateRefusal::InvalidChange(_))
        ));
    }
}

#[test]
fn an_unsigned_request_is_refused() {
    for state in [
        SigningRequestStatus::Waiting,
        SigningRequestStatus::Cancelled,
        SigningRequestStatus::Expired,
        SigningRequestStatus::Failed,
    ] {
        let request = Request {
            status: state,
            ..signed()
        };
        assert_eq!(
            check(&request),
            Err(SettingsGateRefusal::NotCompleted(state))
        );
    }
    let request = Request {
        signers: vec![],
        ..signed()
    };
    assert_eq!(
        check(&request),
        Err(SettingsGateRefusal::TooFewSignatures {
            needed: 1,
            signed: 0,
        })
    );
}

#[test]
fn a_request_applies_once() {
    let request = Request {
        status: SigningRequestStatus::Executed,
        ..signed()
    };
    assert_eq!(check(&request), Err(SettingsGateRefusal::AlreadyUsed));
}

#[test]
fn another_purpose_is_refused() {
    let request = Request {
        action: SigningAction::OpenVoting,
        ..signed()
    };
    assert_eq!(check(&request), Err(SettingsGateRefusal::WrongPurpose));

    let mut subject = change().subject();
    subject["purpose"] = json!("approve-configuration");
    let request = Request {
        subject,
        ..signed()
    };
    assert_eq!(check(&request), Err(SettingsGateRefusal::WrongPurpose));

    let mut subject = change().subject();
    subject["extra"] = json!(true);
    let request = Request {
        subject,
        ..signed()
    };
    assert_eq!(check(&request), Err(SettingsGateRefusal::WrongPurpose));

    let request = Request {
        subject: json!({"publication_id": "p"}),
        ..signed()
    };
    assert_eq!(check(&request), Err(SettingsGateRefusal::WrongPurpose));
}

#[test]
fn another_scope_is_refused() {
    let request = Request {
        event: "event-b",
        ..signed()
    };
    assert_eq!(check(&request), Err(SettingsGateRefusal::WrongScope));
    let request = Request {
        tenant: "tenant-b",
        ..signed()
    };
    assert_eq!(check(&request), Err(SettingsGateRefusal::WrongScope));

    // Signed for another event, carried by a request of this one.
    let mut subject = change().subject();
    subject["election_event_id"] = json!("event-b");
    let request = Request {
        subject,
        ..signed()
    };
    assert_eq!(check(&request), Err(SettingsGateRefusal::WrongScope));
}

#[test]
fn only_its_requester_applies_it() {
    assert_eq!(
        check_with(
            &signed(),
            "admin-2",
            &change(),
            &gate_rule(1, RequesterSigning::Allowed),
            at(5),
        ),
        Err(SettingsGateRefusal::NotRequester)
    );
}

#[test]
fn a_different_change_is_refused() {
    let rule = gate_rule(1, RequesterSigning::Allowed);
    let base = change();
    let variants = [
        SigningRuleChange {
            action: SigningAction::OpenVoting,
            ..base.clone()
        },
        SigningRuleChange {
            expected_revision: 8,
            ..base.clone()
        },
        SigningRuleChange {
            requirement: SigningRequirement::Required,
            ..base.clone()
        },
        SigningRuleChange {
            signatures: 2,
            ..base.clone()
        },
        SigningRuleChange {
            requester_signing: RequesterSigning::Allowed,
            ..base.clone()
        },
        SigningRuleChange {
            expires_minutes: None,
            ..base.clone()
        },
        SigningRuleChange {
            roles_add: vec!["g1".into()],
            ..base.clone()
        },
        SigningRuleChange {
            roles_remove: vec!["g3".into()],
            ..base.clone()
        },
    ];
    for wanted in variants {
        assert_eq!(
            check_with(&signed(), ADMIN, &wanted, &rule, at(5)),
            Err(SettingsGateRefusal::DifferentChange),
            "{wanted:?}"
        );
    }
}

#[test]
fn a_stale_request_is_refused() {
    let rule = gate_rule(1, RequesterSigning::Allowed);
    // Past its expiry.
    assert_eq!(
        check_with(&signed(), ADMIN, &change(), &rule, at(60)),
        Err(SettingsGateRefusal::Stale)
    );
    // No expiry, but older than the most a request stays usable.
    let request = Request {
        expires_at: None,
        ..signed()
    };
    assert_eq!(
        check_with(&request, ADMIN, &change(), &rule, at(24 * 60 - 1)),
        Ok(())
    );
    assert_eq!(
        check_with(&request, ADMIN, &change(), &rule, at(24 * 60)),
        Err(SettingsGateRefusal::Stale)
    );
    // Created after now: a clock that can't be trusted.
    assert_eq!(
        check_with(&signed(), ADMIN, &change(), &rule, at(-1)),
        Err(SettingsGateRefusal::Stale)
    );
    // The gate's rule changed since the request started.
    let changed = SigningRule {
        revision: 4,
        ..rule
    };
    assert_eq!(
        check_with(&signed(), ADMIN, &change(), &changed, at(5)),
        Err(SettingsGateRefusal::Stale)
    );
}

#[test]
fn a_stronger_rule_is_kept() {
    // The gate asks for two, the request was started asking for one.
    let rule = gate_rule(2, RequesterSigning::Allowed);
    assert_eq!(
        check_with(&signed(), ADMIN, &change(), &rule, at(5)),
        Err(SettingsGateRefusal::TooFewSignatures {
            needed: 2,
            signed: 1,
        })
    );
    // The same signer twice is one signature.
    let request = Request {
        signers: vec![ADMIN.into(), ADMIN.into()],
        ..signed()
    };
    assert_eq!(
        check_with(&request, ADMIN, &change(), &rule, at(5)),
        Err(SettingsGateRefusal::TooFewSignatures {
            needed: 2,
            signed: 1,
        })
    );
    // The request needed more than the gate asks now: it still needs them.
    let request = Request {
        required: 2,
        ..signed()
    };
    assert_eq!(
        check(&request),
        Err(SettingsGateRefusal::TooFewSignatures {
            needed: 2,
            signed: 1,
        })
    );
    // The requester can't count when the gate keeps them out.
    let rule = gate_rule(1, RequesterSigning::NotAllowed);
    assert_eq!(
        check_with(&signed(), ADMIN, &change(), &rule, at(5)),
        Err(SettingsGateRefusal::TooFewSignatures {
            needed: 1,
            signed: 0,
        })
    );
    let request = Request {
        signers: vec![ADMIN.into(), "admin-2".into()],
        ..signed()
    };
    assert_eq!(check_with(&request, ADMIN, &change(), &rule, at(5)), Ok(()));
}

#[test]
fn the_gate_cannot_switch_itself_off() {
    let gate_off = SigningRule {
        requirement: SigningRequirement::NotRequired,
        ..gate_rule(1, RequesterSigning::Allowed)
    };
    assert_eq!(
        check_gate_floor(GATE, &gate_off),
        Err(SettingsGateRefusal::GateDisabled)
    );
    let none = SigningRule {
        signatures: 0,
        ..gate_rule(1, RequesterSigning::Allowed)
    };
    assert_eq!(
        check_gate_floor(GATE, &none),
        Err(SettingsGateRefusal::GateDisabled)
    );
    assert_eq!(
        check_gate_floor(GATE, &gate_rule(1, RequesterSigning::Allowed)),
        Ok(())
    );
    // Other actions may be switched off (through the gate).
    let other = SigningRule {
        action: SigningAction::OpenVoting,
        ..gate_off.clone()
    };
    assert_eq!(check_gate_floor(GATE, &other), Ok(()));
    // A request is never usable while the gate's own rule is off.
    let gate_off = SigningRule {
        revision: 3,
        ..gate_off
    };
    assert_eq!(
        check_with(&signed(), ADMIN, &change(), &gate_off, at(5)),
        Err(SettingsGateRefusal::GateDisabled)
    );
    // Nor with the rule of another action standing in for the gate's.
    let other = SigningRule {
        revision: 3,
        ..other
    };
    assert_eq!(
        check_with(&signed(), ADMIN, &change(), &other, at(5)),
        Err(SettingsGateRefusal::WrongPurpose)
    );
}

#[test]
fn a_change_signed_from_another_target_revision_is_refused() {
    // Signed from revision 7 of the rule; the save reads revision 8.
    let stale = SigningRuleChange {
        expected_revision: 8,
        ..change()
    };
    assert_eq!(
        check_with(
            &signed(),
            ADMIN,
            &stale,
            &gate_rule(1, RequesterSigning::Allowed),
            at(5),
        ),
        Err(SettingsGateRefusal::DifferentChange)
    );
}

#[test]
fn a_replayed_request_is_refused_whatever_else_matches() {
    let used = Request {
        status: SigningRequestStatus::Executed,
        signers: vec![ADMIN.into(), "admin-2".into()],
        ..signed()
    };
    for rule in [
        gate_rule(1, RequesterSigning::Allowed),
        gate_rule(2, RequesterSigning::NotAllowed),
    ] {
        assert_eq!(
            check_with(&used, ADMIN, &change(), &rule, at(5)),
            Err(SettingsGateRefusal::AlreadyUsed)
        );
    }
}
