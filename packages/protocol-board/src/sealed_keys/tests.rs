// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The HSM service's trustee keys wire and rules, against literal JSON. Each
//! refusal starts from an accepted value and changes one thing.

use super::*;
use base64::engine::general_purpose::STANDARD;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use strum::IntoEnumIterator;

const TENANT: &str = "tenant-1";
const EVENT: &str = "event-1";
const TRUSTEE: &str = "alice";
const CEREMONY: &str = "ceremony-1";
const KEY_ID: &str = "trustee-keys/tenant-1/alice";
const TOKEN: &str = "MemberTokenValue3b8e";
/// Not real keys: a recognisable text to look for in debug output.
const KEYS: &str = "S2V5c1ZhbHVlOWQ0Yw==";

fn sealed_wire() -> Value {
    json!({
        "format": "sequent-trustee-keys-v1",
        "tenant_id": TENANT,
        "election_event_id": EVENT,
        "trustee": TRUSTEE,
        "keys_ceremony_id": CEREMONY,
        "key_id": KEY_ID,
        "key_version": 1,
        "sealed_at": "2026-11-28T10:00:00Z",
        "sealed": STANDARD.encode([7u8; 256]),
    })
}

fn seal_wire() -> Value {
    json!({
        "election_event_id": EVENT,
        "keys_ceremony_id": CEREMONY,
        "keys": KEYS,
    })
}

fn authorization_wire(purpose: Value) -> Value {
    json!({
        "token": TOKEN,
        "member": "member-1",
        "election_event_id": EVENT,
        "keys_ceremony_id": CEREMONY,
        "purpose": purpose,
    })
}

fn check_purpose() -> Value {
    json!({"type": "check"})
}

fn tally_purpose() -> Value {
    json!({"type": "tally", "tally_session_id": "tally-1"})
}

fn open_wire() -> Value {
    json!({
        "file": sealed_wire(),
        "authorization": authorization_wire(check_purpose()),
    })
}

fn reads<T: DeserializeOwned>(wire: Value) -> bool {
    serde_json::from_value::<T>(wire).is_ok()
}

/// `wire` with an extra field in the object at `path`.
fn with_unexpected_field(mut wire: Value, path: &[&str]) -> Value {
    let mut object = &mut wire;
    for key in path {
        object = &mut object[*key];
    }
    object["unexpected"] = json!(true);
    wire
}

fn file() -> SealedTrusteeKeys {
    serde_json::from_value(sealed_wire()).unwrap()
}

fn expected() -> SealedKeysFor<'static> {
    SealedKeysFor {
        tenant_id: TENANT,
        election_event_id: EVENT,
        trustee: TRUSTEE,
        keys_ceremony_id: CEREMONY,
    }
}

/// [`file`], changed by `change`, checked against [`expected`].
fn checked(
    change: impl FnOnce(&mut SealedTrusteeKeys),
) -> Result<(), SealedKeysRefusal> {
    let mut file = file();
    change(&mut file);
    file.check(&expected())
}

/// A file for these names and ids, under their key id, checked against the
/// same names and ids: only the service's rules can refuse it.
fn checked_for(
    tenant_id: &str,
    election_event_id: &str,
    trustee: &str,
    keys_ceremony_id: &str,
) -> Result<(), SealedKeysRefusal> {
    let mut file = file();
    file.tenant_id = tenant_id.to_string();
    file.election_event_id = election_event_id.to_string();
    file.trustee = trustee.to_string();
    file.keys_ceremony_id = keys_ceremony_id.to_string();
    file.key_id = format!("trustee-keys/{tenant_id}/{trustee}");
    file.check(&SealedKeysFor {
        tenant_id,
        election_event_id,
        trustee,
        keys_ceremony_id,
    })
}

/// Tenant ids and trustee names, and whether the service seals for them.
fn name_cases() -> Vec<(String, bool)> {
    vec![
        ("alice".to_string(), true),
        ("Alice Smith-2_x.y".to_string(), true),
        ("a".repeat(64), true),
        ("a".repeat(65), false),
        // Bytes, not characters: 32 two-byte characters are 64 bytes.
        ("é".repeat(32), true),
        (format!("{}a", "é".repeat(32)), false),
        (String::new(), false),
        ("alice/bob".to_string(), false),
        ("alice#1".to_string(), false),
        ("alice*".to_string(), false),
        ("alice\n".to_string(), false),
        ("alice\t".to_string(), false),
        ("\0".to_string(), false),
        ("alice\u{7f}".to_string(), false),
    ]
}

/// Election event and keys ceremony ids, and whether the service takes them.
fn id_cases() -> Vec<(String, bool)> {
    vec![
        ("event-1".to_string(), true),
        // Only `/` and control characters are refused in ids.
        ("event#1*".to_string(), true),
        ("e".repeat(128), true),
        ("e".repeat(129), false),
        ("é".repeat(64), true),
        (format!("{}e", "é".repeat(64)), false),
        (String::new(), false),
        ("event/1".to_string(), false),
        ("event\n1".to_string(), false),
        ("event\u{7f}".to_string(), false),
    ]
}

#[test]
fn requests_and_answers_keep_the_services_field_names() {
    let seal: TrusteeKeysSeal = serde_json::from_value(seal_wire()).unwrap();
    assert_eq!(serde_json::to_value(&seal).unwrap(), seal_wire());

    let sealed = file();
    assert_eq!(serde_json::to_value(&sealed).unwrap(), sealed_wire());

    let open: TrusteeKeysOpen = serde_json::from_value(open_wire()).unwrap();
    assert_eq!(open.file, sealed);
    assert_eq!(open.authorization.token, TOKEN);
    assert_eq!(open.authorization.purpose, TrusteeKeysPurpose::Check {});
    assert_eq!(serde_json::to_value(&open).unwrap(), open_wire());

    let opened: OpenedTrusteeKeys =
        serde_json::from_value(json!({"keys": KEYS})).unwrap();
    assert_eq!(opened.keys, KEYS);
    assert_eq!(
        serde_json::to_value(&opened).unwrap(),
        json!({"keys": KEYS})
    );
}

#[test]
fn purposes_have_the_services_wire_shapes() {
    for (purpose, wire) in [
        (TrusteeKeysPurpose::Check {}, check_purpose()),
        (
            TrusteeKeysPurpose::Tally {
                tally_session_id: "tally-1".to_string(),
            },
            tally_purpose(),
        ),
    ] {
        assert_eq!(serde_json::to_value(&purpose).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<TrusteeKeysPurpose>(wire).unwrap(),
            purpose
        );
    }
}

#[test]
fn every_request_refuses_fields_the_service_does_not_name() {
    assert!(reads::<TrusteeKeysSeal>(seal_wire()));
    assert!(!reads::<TrusteeKeysSeal>(with_unexpected_field(
        seal_wire(),
        &[]
    )));

    assert!(reads::<SealedTrusteeKeys>(sealed_wire()));
    assert!(!reads::<SealedTrusteeKeys>(with_unexpected_field(
        sealed_wire(),
        &[]
    )));

    for purpose in [check_purpose(), tally_purpose()] {
        let wire = authorization_wire(purpose);
        assert!(reads::<MemberAuthorization>(wire.clone()), "{wire}");
        for path in [&[][..], &["purpose"][..]] {
            assert!(
                !reads::<MemberAuthorization>(with_unexpected_field(
                    wire.clone(),
                    path
                )),
                "{wire} {path:?}"
            );
        }
    }

    assert!(reads::<TrusteeKeysOpen>(open_wire()));
    for path in [
        &[][..],
        &["file"][..],
        &["authorization"][..],
        &["authorization", "purpose"][..],
    ] {
        assert!(
            !reads::<TrusteeKeysOpen>(with_unexpected_field(open_wire(), path)),
            "{path:?}"
        );
    }
}

/// A unit `check` variant would read the first of these as a check; the
/// service refuses it, and so does this copy.
#[test]
fn a_check_naming_a_tally_session_and_other_malformed_purposes_are_refused() {
    for wire in [
        json!({"type": "check", "tally_session_id": "tally-1"}),
        json!({"tally_session_id": "tally-1"}),
        json!({}),
        json!({"type": "tally"}),
        json!({"type": "audit"}),
        json!({"type": "Check"}),
        json!("check"),
    ] {
        assert!(!reads::<TrusteeKeysPurpose>(wire.clone()), "{wire}");
    }
}

#[test]
fn a_key_version_outside_u32_is_refused() {
    let with_version = |version: Value| {
        let mut wire = sealed_wire();
        wire["key_version"] = version;
        wire
    };
    let read = serde_json::from_value::<SealedTrusteeKeys>(with_version(
        json!(u32::MAX),
    ))
    .unwrap();
    assert_eq!(read.key_version, u32::MAX);
    for version in [
        json!(-1),
        json!(4_294_967_296u64),
        json!(1.5),
        json!("1"),
        Value::Null,
    ] {
        assert!(
            !reads::<SealedTrusteeKeys>(with_version(version.clone())),
            "{version}"
        );
    }
}

/// Debug output is a logging boundary: the member's token and the keys stay
/// out of it, and what identifies the request stays in.
#[test]
fn debug_output_shows_no_token_and_no_keys() {
    let seal: TrusteeKeysSeal = serde_json::from_value(seal_wire()).unwrap();
    let opened = OpenedTrusteeKeys {
        keys: KEYS.to_string(),
    };
    let authorization: MemberAuthorization =
        serde_json::from_value(authorization_wire(tally_purpose())).unwrap();
    let open: TrusteeKeysOpen = serde_json::from_value(open_wire()).unwrap();
    for (debug, secret, kept) in [
        (format!("{seal:?}"), KEYS, CEREMONY),
        (format!("{opened:?}"), KEYS, "OpenedTrusteeKeys"),
        (format!("{authorization:?}"), TOKEN, "tally-1"),
        (format!("{open:?}"), TOKEN, KEY_ID),
    ] {
        assert!(!debug.contains(secret), "{debug}");
        assert!(debug.contains(REDACTED), "{debug}");
        assert!(debug.contains(kept), "{debug}");
    }
}

#[test]
fn the_open_answer_reads_fields_this_copy_does_not_know() {
    let opened: OpenedTrusteeKeys = serde_json::from_value(json!({
        "keys": KEYS,
        "key_version": 3,
    }))
    .unwrap();
    assert_eq!(opened.keys, KEYS);
}

#[test]
fn a_sealed_file_for_the_expected_trustee_and_ceremony_passes_the_check() {
    assert_eq!(file().check(&expected()), Ok(()));
    assert_eq!(checked(|file| file.key_version = u32::MAX), Ok(()));
    assert_eq!(
        checked(|file| file.sealed = STANDARD.encode([7u8; 2048])),
        Ok(())
    );
}

#[test]
fn the_check_refuses_each_mismatch_with_its_reason() {
    assert_eq!(
        checked(|file| file.format = "sequent-trustee-keys-v2".to_string()),
        Err(SealedKeysRefusal::Format)
    );
    assert_eq!(
        checked(|file| file.format = String::new()),
        Err(SealedKeysRefusal::Format)
    );
    assert_eq!(
        checked(|file| file.tenant_id = "tenant-2".to_string()),
        Err(SealedKeysRefusal::Tenant)
    );
    assert_eq!(
        checked(|file| file.election_event_id = "event-2".to_string()),
        Err(SealedKeysRefusal::ElectionEvent)
    );
    assert_eq!(
        checked(|file| file.trustee = "bob".to_string()),
        Err(SealedKeysRefusal::Trustee)
    );
    assert_eq!(
        checked(|file| file.keys_ceremony_id = "ceremony-2".to_string()),
        Err(SealedKeysRefusal::KeysCeremony)
    );
    for key_id in [
        "trustee-keys/tenant-1/bob",
        "trustee-keys/tenant-2/alice",
        "trustee-keys/tenant-1/alice/",
        "tenant-1/alice",
        "",
    ] {
        assert_eq!(
            checked(|file| file.key_id = key_id.to_string()),
            Err(SealedKeysRefusal::KeyId),
            "{key_id:?}"
        );
    }
    assert_eq!(
        checked(|file| file.key_version = 0),
        Err(SealedKeysRefusal::KeyVersion)
    );
    assert_eq!(
        checked(|file| file.sealed = "not base64!".to_string()),
        Err(SealedKeysRefusal::NotBase64)
    );
    // One byte over, and a text too long to be worth decoding.
    assert_eq!(
        checked(|file| file.sealed = STANDARD.encode([7u8; 2049])),
        Err(SealedKeysRefusal::TooLarge)
    );
    assert_eq!(
        checked(|file| file.sealed = "A".repeat(4000)),
        Err(SealedKeysRefusal::TooLarge)
    );
}

#[test]
fn sealable_names_are_1_to_64_bytes_without_slash_hash_star_or_control_characters(
) {
    for (name, sealable) in name_cases() {
        assert_eq!(is_sealable_name(&name), sealable, "{name:?}");
    }
}

/// The check refuses a tenant or trustee the service doesn't seal for, even
/// when it is the expected one.
#[test]
fn the_check_applies_the_name_rules_to_the_tenant_and_the_trustee() {
    for (name, sealable) in name_cases() {
        let (tenant, trustee) = if sealable {
            (Ok(()), Ok(()))
        } else {
            (
                Err(SealedKeysRefusal::Tenant),
                Err(SealedKeysRefusal::Trustee),
            )
        };
        assert_eq!(
            checked_for(&name, EVENT, TRUSTEE, CEREMONY),
            tenant,
            "tenant {name:?}"
        );
        assert_eq!(
            checked_for(TENANT, EVENT, &name, CEREMONY),
            trustee,
            "trustee {name:?}"
        );
    }
}

/// The check refuses an election event or keys ceremony id the service
/// doesn't take, even when it is the expected one.
#[test]
fn the_check_applies_the_id_rules_to_the_election_event_and_keys_ceremony() {
    for (id, taken) in id_cases() {
        let (event, ceremony) = if taken {
            (Ok(()), Ok(()))
        } else {
            (
                Err(SealedKeysRefusal::ElectionEvent),
                Err(SealedKeysRefusal::KeysCeremony),
            )
        };
        assert_eq!(
            checked_for(TENANT, &id, TRUSTEE, CEREMONY),
            event,
            "event {id:?}"
        );
        assert_eq!(
            checked_for(TENANT, EVENT, TRUSTEE, &id),
            ceremony,
            "ceremony {id:?}"
        );
    }
}

#[test]
fn error_codes_have_their_wire_names_and_http_statuses() {
    let codes = [
        ("forbidden", TrusteeKeysErrorCode::Forbidden, 403),
        ("not_found", TrusteeKeysErrorCode::NotFound, 404),
        ("bad_request", TrusteeKeysErrorCode::BadRequest, 400),
        ("conflict", TrusteeKeysErrorCode::Conflict, 409),
        ("step_up", TrusteeKeysErrorCode::StepUp, 401),
        ("device", TrusteeKeysErrorCode::Device, 503),
        ("device_error", TrusteeKeysErrorCode::DeviceError, 500),
        ("credentials", TrusteeKeysErrorCode::Credentials, 500),
        ("audit", TrusteeKeysErrorCode::Audit, 503),
        ("startup", TrusteeKeysErrorCode::Startup, 503),
        ("caller_unknown", TrusteeKeysErrorCode::CallerUnknown, 503),
    ];
    // A code added without a row here fails.
    assert_eq!(TrusteeKeysErrorCode::iter().count(), codes.len());
    for (name, code, status) in codes {
        assert_eq!(code.to_string(), name);
        assert_eq!(name.parse::<TrusteeKeysErrorCode>(), Ok(code));
        assert_eq!(serde_json::to_value(code).unwrap(), json!(name));
        assert_eq!(code.http_status(), status, "{name}");
    }
}

#[test]
fn an_error_answer_reads_with_a_known_code_an_unknown_code_or_none() {
    let known: ErrorBody = serde_json::from_value(json!({
        "error": "sign in again",
        "code": "step_up",
    }))
    .unwrap();
    assert_eq!(known.code.as_deref(), Some("step_up"));
    assert_eq!(known.known_code(), Some(TrusteeKeysErrorCode::StepUp));

    let unknown: ErrorBody = serde_json::from_value(json!({
        "error": "a newer refusal",
        "code": "quota",
    }))
    .unwrap();
    assert_eq!(unknown.error, "a newer refusal");
    assert_eq!(unknown.code.as_deref(), Some("quota"));
    assert_eq!(unknown.known_code(), None);

    for wire in [
        json!({"error": "no code"}),
        json!({"error": "no code", "code": null}),
    ] {
        let none: ErrorBody = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(none.error, "no code", "{wire}");
        assert_eq!(none.code, None, "{wire}");
        assert_eq!(none.known_code(), None, "{wire}");
    }
}

#[test]
fn a_seal_request_carries_its_keys_as_padded_base64() {
    let keys = b"a keys file's text";
    let seal =
        TrusteeKeysSeal::new(EVENT.to_string(), CEREMONY.to_string(), keys);
    assert_eq!(seal.election_event_id, EVENT);
    assert_eq!(seal.keys_ceremony_id, CEREMONY);
    assert_eq!(seal.keys, STANDARD.encode(keys));
}

#[test]
fn opened_keys_decode_up_to_the_limit_and_refuse_anything_else_unquoted() {
    let opened = |keys: String| OpenedTrusteeKeys { keys };
    let text = b"a keys file's text";
    let decoded = opened(STANDARD.encode(text)).decode().unwrap();
    assert_eq!(decoded.as_slice(), text);

    let at_limit = vec![7u8; MAX_TRUSTEE_KEYS_BYTES];
    let decoded = opened(STANDARD.encode(&at_limit)).decode().unwrap();
    assert_eq!(decoded.as_slice(), at_limit.as_slice());

    for bad in [
        STANDARD.encode(vec![7u8; MAX_TRUSTEE_KEYS_BYTES + 1]),
        "A".repeat(MAX_TRUSTEE_KEYS_BYTES * 2),
        "not base64, but a token-like value".to_string(),
        KEYS.trim_end_matches('=').to_string(),
    ] {
        match opened(bad.clone()).decode() {
            Ok(_) => panic!("decoded {bad}"),
            Err(error) => {
                let error = format!("{error:#}");
                assert!(!error.contains(&bad), "{error}");
            }
        }
    }
}
