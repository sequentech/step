// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use serde_json::json;

const TENANT: &str = "tenant";
const NAME: &str = "trustee1";
const TRUSTEE_ID: &str = "trustee1-id";
const OTHER_TRUSTEE_ID: &str = "trustee2-id";

fn row(annotations: Option<Value>) -> Trustee {
    Trustee {
        id: TRUSTEE_ID.to_string(),
        public_key: Some("signing".to_string()),
        share_encryption_public_key: Some("encryption".to_string()),
        name: Some(NAME.to_string()),
        created_at: None,
        last_updated_at: None,
        labels: None,
        annotations,
        tenant_id: TENANT.to_string(),
    }
}

fn sealed_row() -> Trustee {
    row(Some(json!({"keys_custody": "HSM_SEALED"})))
}

/// A keys ceremony in `status` that lists `trustee_ids`.
fn ceremony(
    status: KeysCeremonyExecutionStatus,
    trustee_ids: &[&str],
    annotations: Option<Value>,
) -> KeysCeremony {
    KeysCeremony {
        id: "ceremony".to_string(),
        created_at: None,
        last_updated_at: None,
        tenant_id: TENANT.to_string(),
        election_event_id: "event".to_string(),
        trustee_ids: trustee_ids.iter().map(|id| id.to_string()).collect(),
        status: None,
        execution_status: Some(status.to_string()),
        labels: None,
        annotations,
        threshold: 2,
        name: None,
        settings: None,
        is_default: Some(true),
        permission_label: None,
    }
}

fn listing(status: KeysCeremonyExecutionStatus) -> KeysCeremony {
    ceremony(status, &[TRUSTEE_ID, OTHER_TRUSTEE_ID], None)
}

/// Annotations with the sealed-keys marker of `trustee_id`, set to `value`.
fn marker(trustee_id: &str, value: Value) -> Option<Value> {
    Some(Value::Object(Map::from_iter([(
        format!("trustee:sealed-keys:{trustee_id}"),
        value,
    )])))
}

fn marked(status: KeysCeremonyExecutionStatus) -> KeysCeremony {
    ceremony(
        status,
        &[TRUSTEE_ID, OTHER_TRUSTEE_ID],
        marker(TRUSTEE_ID, json!("sealed")),
    )
}

/// A registration of keys other than the rows' ones.
fn new_keys() -> TrusteeKeysRegistration {
    keys("new-signing", "new-encryption")
}

fn keys(signing: &str, encryption: &str) -> TrusteeKeysRegistration {
    TrusteeKeysRegistration {
        signing_public_key: signing.to_string(),
        share_encryption_public_key: encryption.to_string(),
        keys_custody: TrusteeKeysCustody::HSM_SEALED,
    }
}

fn decide(row: Option<&Trustee>, ceremonies: &[KeysCeremony]) -> RegistrationDecision {
    registration_decision(NAME, &new_keys(), row, ceremonies).unwrap()
}

fn decide_keys(
    keys: &TrusteeKeysRegistration,
    row: Option<&Trustee>,
    ceremonies: &[KeysCeremony],
) -> RegistrationDecision {
    registration_decision(NAME, keys, row, ceremonies).unwrap()
}

fn reconcile() -> RegistrationDecision {
    RegistrationDecision::Reconcile {
        trustee_id: TRUSTEE_ID.to_string(),
    }
}

fn replace() -> RegistrationDecision {
    RegistrationDecision::Replace {
        trustee_id: TRUSTEE_ID.to_string(),
    }
}

fn convert() -> RegistrationDecision {
    RegistrationDecision::Convert {
        trustee_id: TRUSTEE_ID.to_string(),
    }
}

const ALL_STATUSES: [KeysCeremonyExecutionStatus; 6] = [
    KeysCeremonyExecutionStatus::USER_CONFIGURATION,
    KeysCeremonyExecutionStatus::STARTED,
    KeysCeremonyExecutionStatus::IN_PROGRESS,
    KeysCeremonyExecutionStatus::SUCCESS,
    KeysCeremonyExecutionStatus::FAILED,
    KeysCeremonyExecutionStatus::CANCELLED,
];

#[test]
fn a_name_without_a_row_is_inserted() {
    assert_eq!(decide(None, &[]), RegistrationDecision::Insert);
}

#[test]
fn a_name_the_hsm_seals_no_keys_for_is_refused_first() {
    let too_long = "t".repeat(65);
    let sealed = sealed_row();
    let self_held = row(None);
    for name in ["", "trustee/1", "trustee#1", "trustee*1", too_long.as_str()] {
        for existing in [None, Some(&sealed), Some(&self_held)] {
            assert_eq!(
                registration_decision(name, &new_keys(), existing, &[]).unwrap(),
                RegistrationDecision::Refuse(RegistrationRefusal::NameNotSealable),
                "{name:?}"
            );
        }
    }
}

#[test]
fn a_sealed_trustee_in_no_running_ceremony_has_its_keys_replaced() {
    assert_eq!(decide(Some(&sealed_row()), &[]), replace());
    for status in [
        KeysCeremonyExecutionStatus::USER_CONFIGURATION,
        KeysCeremonyExecutionStatus::SUCCESS,
        KeysCeremonyExecutionStatus::FAILED,
        KeysCeremonyExecutionStatus::CANCELLED,
    ] {
        assert_eq!(
            decide(Some(&sealed_row()), &[listing(status.clone())]),
            replace(),
            "{status}"
        );
    }
}

#[test]
fn a_sealed_trustee_in_a_running_ceremony_without_its_marker_is_in_use() {
    for status in [
        KeysCeremonyExecutionStatus::STARTED,
        KeysCeremonyExecutionStatus::IN_PROGRESS,
    ] {
        assert_eq!(
            decide(
                Some(&sealed_row()),
                &[
                    listing(KeysCeremonyExecutionStatus::SUCCESS),
                    listing(status.clone())
                ]
            ),
            RegistrationDecision::Refuse(RegistrationRefusal::KeysInUse),
            "{status}"
        );
        // A marker that is null is no marker.
        let null_marker = ceremony(
            status.clone(),
            &[TRUSTEE_ID],
            marker(TRUSTEE_ID, Value::Null),
        );
        assert_eq!(
            decide(Some(&sealed_row()), &[null_marker]),
            RegistrationDecision::Refuse(RegistrationRefusal::KeysInUse),
            "{status}"
        );
    }
}

#[test]
fn a_sealed_trustee_whose_keys_are_sealed_for_the_running_ceremony_is_replaced() {
    for status in [
        KeysCeremonyExecutionStatus::STARTED,
        KeysCeremonyExecutionStatus::IN_PROGRESS,
    ] {
        assert_eq!(
            decide(Some(&sealed_row()), &[marked(status.clone())]),
            replace(),
            "{status}"
        );
    }
}

#[test]
fn another_trustees_marker_or_a_ceremony_without_the_trustee_does_not_count() {
    let other_marker = ceremony(
        KeysCeremonyExecutionStatus::IN_PROGRESS,
        &[TRUSTEE_ID, OTHER_TRUSTEE_ID],
        marker(OTHER_TRUSTEE_ID, json!("sealed")),
    );
    assert_eq!(
        decide(Some(&sealed_row()), &[other_marker]),
        RegistrationDecision::Refuse(RegistrationRefusal::KeysInUse)
    );
    let without = ceremony(
        KeysCeremonyExecutionStatus::IN_PROGRESS,
        &[OTHER_TRUSTEE_ID],
        None,
    );
    assert_eq!(decide(Some(&sealed_row()), &[without.clone()]), replace());
    assert_eq!(decide(Some(&row(None)), &[without]), convert());
}

/// A refresh after a tenant reset, or one that finds nothing to change: the
/// runner's current pair is already the row's, so the registration changes
/// no key and no ceremony that lists the trustee can be using other keys.
#[test]
fn the_same_current_pair_of_a_sealed_trustee_is_reconciled_in_any_ceremony() {
    let same = keys("signing", "encryption");
    assert_eq!(decide_keys(&same, Some(&sealed_row()), &[]), reconcile());
    for status in ALL_STATUSES {
        assert_eq!(
            decide_keys(&same, Some(&sealed_row()), &[listing(status.clone())]),
            reconcile(),
            "{status}"
        );
    }
}

/// Only both keys make the same pair: a different pair stays refused while a
/// running ceremony uses the row's keys.
#[test]
fn a_pair_that_differs_in_either_key_keeps_the_in_use_protection() {
    for different in [
        keys("signing", "new-encryption"),
        keys("new-signing", "encryption"),
        keys("encryption", "signing"),
    ] {
        for status in [
            KeysCeremonyExecutionStatus::STARTED,
            KeysCeremonyExecutionStatus::IN_PROGRESS,
        ] {
            assert_eq!(
                decide_keys(&different, Some(&sealed_row()), &[listing(status.clone())]),
                RegistrationDecision::Refuse(RegistrationRefusal::KeysInUse),
                "{status} {different:?}"
            );
        }
        assert_eq!(decide_keys(&different, Some(&sealed_row()), &[]), replace());
    }
}

/// A self-held row is never reconciled, even with the same public keys: its
/// public fields are no proof that the runner holds them.
#[test]
fn a_self_held_trustee_with_the_same_public_keys_is_not_reconciled() {
    let same = keys("signing", "encryption");
    assert_eq!(decide_keys(&same, Some(&row(None)), &[]), convert());
    assert_eq!(
        decide_keys(
            &same,
            Some(&row(None)),
            &[listing(KeysCeremonyExecutionStatus::IN_PROGRESS)]
        ),
        RegistrationDecision::Refuse(RegistrationRefusal::CustodyConflict)
    );
}

#[test]
fn a_self_held_trustee_only_in_failed_or_cancelled_ceremonies_is_converted() {
    for annotations in [
        None,
        Some(json!({})),
        Some(json!({"keys_custody": "SELF_HELD"})),
    ] {
        let self_held = row(annotations);
        assert_eq!(decide(Some(&self_held), &[]), convert());
        assert_eq!(
            decide(
                Some(&self_held),
                &[
                    listing(KeysCeremonyExecutionStatus::FAILED),
                    listing(KeysCeremonyExecutionStatus::CANCELLED),
                ]
            ),
            convert()
        );
    }
}

#[test]
fn a_self_held_trustee_in_any_other_ceremony_is_a_custody_conflict() {
    for status in ALL_STATUSES {
        let ended = matches!(
            status,
            KeysCeremonyExecutionStatus::FAILED | KeysCeremonyExecutionStatus::CANCELLED
        );
        let expected = if ended {
            convert()
        } else {
            RegistrationDecision::Refuse(RegistrationRefusal::CustodyConflict)
        };
        // A marker doesn't make a self-held trustee's ceremony its own.
        assert_eq!(
            decide(Some(&row(None)), &[marked(status.clone())]),
            expected,
            "{status}"
        );
    }
}

#[test]
fn a_custody_this_copy_does_not_know_is_an_error_not_a_decision() {
    for annotations in [
        json!({"keys_custody": "hsm_sealed"}),
        json!({"keys_custody": 1}),
    ] {
        let unknown = row(Some(annotations.clone()));
        assert!(trustee_custody(&unknown).is_err(), "{annotations}");
        let decided = registration_decision(NAME, &new_keys(), Some(&unknown), &[]);
        assert!(decided.is_err());
    }
    assert_eq!(
        trustee_custody(&sealed_row()).unwrap(),
        TrusteeKeysCustody::HSM_SEALED
    );
    assert_eq!(
        trustee_custody(&row(None)).unwrap(),
        TrusteeKeysCustody::SELF_HELD
    );
}

#[test]
fn a_registration_names_its_keys_and_custody_and_nothing_else() {
    let wire = json!({
        "signing_public_key": "signing",
        "share_encryption_public_key": "encryption",
        "keys_custody": "HSM_SEALED",
    });
    let registration: TrusteeKeysRegistration = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(
        registration,
        TrusteeKeysRegistration {
            signing_public_key: "signing".to_string(),
            share_encryption_public_key: "encryption".to_string(),
            keys_custody: TrusteeKeysCustody::HSM_SEALED,
        }
    );
    assert_eq!(serde_json::to_value(&registration).unwrap(), wire);

    for (field, value) in [("trustee", json!(NAME)), ("tenant_id", json!(TENANT))] {
        let mut extra = wire.clone();
        extra[field] = value;
        assert!(
            serde_json::from_value::<TrusteeKeysRegistration>(extra).is_err(),
            "{field}"
        );
    }
}

#[test]
fn refusals_carry_their_codes() {
    for (error, code) in [
        (TrusteeKeysError::KeysInUse, "TRUSTEE_KEYS_IN_USE"),
        (
            TrusteeKeysError::CustodyConflict,
            "TRUSTEE_CUSTODY_CONFLICT",
        ),
        (
            TrusteeKeysError::AutomatedCeremony,
            "SEALED_TRUSTEES_NEED_MEMBERS",
        ),
        (
            TrusteeKeysError::RunnerNotRegistered,
            "TRUSTEE_RUNNER_NOT_REGISTERED",
        ),
        (TrusteeKeysError::TenantResetting, "TENANT_RESETTING"),
    ] {
        assert!(error.to_string().starts_with(code), "{error}");
    }
    // A runner reads a registration refused during a reset as a status, and
    // registers again on a later cycle.
    assert_eq!(
        TrusteeKeysError::TenantResetting.registration_status(),
        Some("TENANT_RESETTING")
    );
}
