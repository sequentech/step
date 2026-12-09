// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Golden round trips against the JSON files beyond writes from the wire
//! types of its HSM client, kept as beyond writes them in
//! `src/sealed_keys/fixtures/`. Every request and answer reads into its type
//! here and writes back as the same JSON, every error answer reads its code,
//! and every file under `refused/` is refused as its request type.

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use strum::IntoEnumIterator;

use super::*;

const SEAL: &str = include_str!("fixtures/trustee_keys_seal.json");
const SEALED: &str = include_str!("fixtures/sealed_trustee_keys.json");
const OPEN_CHECK: &str = include_str!("fixtures/trustee_keys_open.check.json");
const OPEN_TALLY: &str = include_str!("fixtures/trustee_keys_open.tally.json");
const OPENED: &str = include_str!("fixtures/opened_trustee_keys.json");

/// The error answer of each code, and the HTTP status the service sends it
/// with.
const ERROR_BODIES: [(&str, &str, u16); 11] = [
    (
        "forbidden",
        include_str!("fixtures/error_body.forbidden.json"),
        403,
    ),
    (
        "not_found",
        include_str!("fixtures/error_body.not_found.json"),
        404,
    ),
    (
        "bad_request",
        include_str!("fixtures/error_body.bad_request.json"),
        400,
    ),
    (
        "conflict",
        include_str!("fixtures/error_body.conflict.json"),
        409,
    ),
    (
        "step_up",
        include_str!("fixtures/error_body.step_up.json"),
        401,
    ),
    (
        "device",
        include_str!("fixtures/error_body.device.json"),
        503,
    ),
    (
        "device_error",
        include_str!("fixtures/error_body.device_error.json"),
        500,
    ),
    (
        "credentials",
        include_str!("fixtures/error_body.credentials.json"),
        500,
    ),
    ("audit", include_str!("fixtures/error_body.audit.json"), 503),
    (
        "startup",
        include_str!("fixtures/error_body.startup.json"),
        503,
    ),
    (
        "caller_unknown",
        include_str!("fixtures/error_body.caller_unknown.json"),
        503,
    ),
];
const UNKNOWN_CODE: &str =
    include_str!("fixtures/error_body.unknown_code.json");
const NO_CODE: &str = include_str!("fixtures/error_body.no_code.json");

const REFUSED_SEALS: [(&str, &str); 1] = [(
    "trustee_keys_seal.unknown_field",
    include_str!("fixtures/refused/trustee_keys_seal.unknown_field.json"),
)];
const REFUSED_OPENS: [(&str, &str); 6] = [
    (
        "trustee_keys_open.unknown_field",
        include_str!("fixtures/refused/trustee_keys_open.unknown_field.json"),
    ),
    (
        "trustee_keys_open.file_unknown_field",
        include_str!(
            "fixtures/refused/trustee_keys_open.file_unknown_field.json"
        ),
    ),
    (
        "trustee_keys_open.authorization_unknown_field",
        include_str!(
            "fixtures/refused/trustee_keys_open.authorization_unknown_field.json"
        ),
    ),
    (
        "trustee_keys_open.check_with_tally_session_id",
        include_str!(
            "fixtures/refused/trustee_keys_open.check_with_tally_session_id.json"
        ),
    ),
    (
        "trustee_keys_open.purpose_without_type",
        include_str!(
            "fixtures/refused/trustee_keys_open.purpose_without_type.json"
        ),
    ),
    (
        "trustee_keys_open.key_version_not_u32",
        include_str!(
            "fixtures/refused/trustee_keys_open.key_version_not_u32.json"
        ),
    ),
];

/// `text` read as a `T` and written back, compared with `text` as JSON
/// values. The two keys-carrying types have no `PartialEq`, so the written
/// value is what is compared, for every type alike.
fn round_trip<T: Serialize + DeserializeOwned>(name: &str, text: &str) -> T {
    let wire: Value = serde_json::from_str(text)
        .unwrap_or_else(|why| panic!("{name} is not JSON: {why}"));
    let read: T = serde_json::from_str(text)
        .unwrap_or_else(|why| panic!("{name} was refused: {why}"));
    assert_eq!(serde_json::to_value(&read).unwrap(), wire, "{name}");
    read
}

/// The tenant, election event, trustee and keys ceremony of the fixtures'
/// sealed file.
fn fixture_scope() -> SealedKeysFor<'static> {
    SealedKeysFor {
        tenant_id: "tenant-1",
        election_event_id: "event-1",
        trustee: "trustee-1",
        keys_ceremony_id: "ceremony-1",
    }
}

#[test]
fn the_seal_request_fixture_round_trips() {
    let seal = round_trip::<TrusteeKeysSeal>("trustee_keys_seal", SEAL);
    assert_eq!(seal.keys, "AQID");
}

#[test]
fn the_sealed_file_fixture_round_trips_and_passes_the_check() {
    let file = round_trip::<SealedTrusteeKeys>("sealed_trustee_keys", SEALED);
    assert_eq!(file.check(&fixture_scope()), Ok(()));
}

#[test]
fn both_open_request_fixtures_round_trip_with_their_purpose_and_the_sealed_file(
) {
    let sealed: SealedTrusteeKeys = serde_json::from_str(SEALED).unwrap();
    for (name, text, purpose) in [
        (
            "trustee_keys_open.check",
            OPEN_CHECK,
            TrusteeKeysPurpose::Check {},
        ),
        (
            "trustee_keys_open.tally",
            OPEN_TALLY,
            TrusteeKeysPurpose::Tally {
                tally_session_id: "tally-session-1".to_string(),
            },
        ),
    ] {
        let open = round_trip::<TrusteeKeysOpen>(name, text);
        assert_eq!(open.file, sealed, "{name}");
        assert_eq!(open.authorization.purpose, purpose, "{name}");
        assert_eq!(open.file.check(&fixture_scope()), Ok(()), "{name}");
    }
}

#[test]
fn the_open_answer_fixture_round_trips() {
    let opened = round_trip::<OpenedTrusteeKeys>("opened_trustee_keys", OPENED);
    assert_eq!(opened.keys, "AQID");
}

#[test]
fn every_error_body_fixture_reads_its_code_and_the_status_it_is_sent_with() {
    // A code without a fixture fails here.
    assert_eq!(TrusteeKeysErrorCode::iter().count(), ERROR_BODIES.len());
    for (code, text, status) in ERROR_BODIES {
        let body = round_trip::<ErrorBody>(code, text);
        let known = body
            .known_code()
            .unwrap_or_else(|| panic!("{code} is not a known code"));
        assert_eq!(known.to_string(), code);
        assert_eq!(known.http_status(), status, "{code}");
    }
    for (name, text, code) in [
        (
            "unknown_code",
            UNKNOWN_CODE,
            Some("a_code_from_a_newer_service"),
        ),
        ("no_code", NO_CODE, None),
    ] {
        let body = round_trip::<ErrorBody>(name, text);
        assert_eq!(body.code.as_deref(), code, "{name}");
        assert_eq!(body.known_code(), None, "{name}");
    }
}

#[test]
fn every_refused_fixture_is_json_that_its_request_type_refuses() {
    // Each is valid JSON, so the refusal is the type's.
    for (name, text) in REFUSED_SEALS.iter().chain(&REFUSED_OPENS) {
        serde_json::from_str::<Value>(text)
            .unwrap_or_else(|why| panic!("{name} is not JSON: {why}"));
    }
    for (name, text) in REFUSED_SEALS {
        assert!(
            serde_json::from_str::<TrusteeKeysSeal>(text).is_err(),
            "{name}"
        );
    }
    for (name, text) in REFUSED_OPENS {
        assert!(
            serde_json::from_str::<TrusteeKeysOpen>(text).is_err(),
            "{name}"
        );
    }
}
