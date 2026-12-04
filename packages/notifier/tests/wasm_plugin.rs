// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The WASM host against the example plugin's component. Build it with
//! `cargo component build --release` in `packages/plugins/notifier-example`
//! and run with `NOTIFIER_TEST_PLUGIN_WASM=<its .wasm> cargo test -p notifier
//! --test wasm_plugin -- --include-ignored`.

use chrono::Utc;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use notifier::keys::{testing, KeyAlgorithm, KeyRing};
use notifier::plugin::{NotifierPlugin, Outcome, Response};
use notifier::wasm::{engine, load_directory, WasmPlugin};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

const CONFIG: &str = r#"{"url": "https://endpoint.invalid/notifications", "issuer": "voting"}"#;

fn component() -> PathBuf {
    PathBuf::from(
        std::env::var("NOTIFIER_TEST_PLUGIN_WASM").expect("the example plugin's component"),
    )
}

fn keys() -> Arc<KeyRing> {
    let mut keys = KeyRing::default();
    let alg = KeyAlgorithm::RS256;
    keys.add("key-1", alg, Utc::now(), &testing::generate(alg))
        .unwrap();
    Arc::new(keys)
}

fn claims(jws: &[u8], keys: &KeyRing) -> Value {
    let mut validation = Validation::new(Algorithm::RS256);
    validation.required_spec_claims.clear();
    validation.validate_exp = false;
    validation.validate_aud = false;
    let key = DecodingKey::from_rsa_pem(keys.public_keys()[0].pem.as_bytes()).unwrap();
    decode::<Value>(std::str::from_utf8(jws).unwrap(), &key, &validation)
        .unwrap()
        .claims
}

fn event(all_ballots_cast: bool) -> String {
    json!({
        "event_id": "8a5f3a1e-0000-4000-8000-000000000001",
        "type": "vote_cast",
        "tenant_id": "8a5f3a1e-0000-4000-8000-000000000002",
        "election_event_id": "8a5f3a1e-0000-4000-8000-000000000003",
        "election_id": "8a5f3a1e-0000-4000-8000-000000000004",
        "voter_id": "voter-1",
        "username": "username-1",
        "cast_at": "2026-01-01T00:00:00Z",
        "all_ballots_cast": all_ballots_cast,
    })
    .to_string()
}

fn response(status: u16, headers: &[(&str, &str)]) -> Response {
    Response {
        status,
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        body: Vec::new(),
    }
}

#[test]
#[ignore = "requires the example plugin's component"]
fn the_example_component_runs_every_hook_and_signs_through_the_host() {
    let engine = engine().unwrap();
    let plugin = WasmPlugin::from_file(&engine, &component()).unwrap();
    assert_eq!(plugin.name(), "notifier-example");

    assert_eq!(
        plugin.notification_key(&event(false), CONFIG).unwrap(),
        None
    );
    assert_eq!(
        plugin.notification_key(&event(true), CONFIG).unwrap(),
        Some("voter-1".to_string())
    );
    assert!(plugin.notification_key("not json", CONFIG).is_err());

    let keys = keys();
    let request = plugin
        .build_request("notification-1", &event(true), CONFIG, keys.clone())
        .unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.url, "https://endpoint.invalid/notifications");
    assert_eq!(
        request.headers,
        [("Content-Type".to_string(), "application/jose".to_string())]
    );
    let header = decode_header(std::str::from_utf8(&request.body).unwrap()).unwrap();
    assert_eq!(header.kid.as_deref(), Some("key-1"));
    assert_eq!(header.typ.as_deref(), Some("JWT"));
    assert_eq!(
        claims(&request.body, &keys),
        json!({
            "iss": "voting",
            "jti": "notification-1",
            "election_event_id": "8a5f3a1e-0000-4000-8000-000000000003",
            "username": "username-1",
        })
    );
    // Without a key the plugin's request fails instead of going out unsigned.
    assert!(plugin
        .build_request("n", &event(true), CONFIG, Arc::new(KeyRing::default()))
        .is_err());

    assert_eq!(
        plugin.classify_response(response(202, &[])).unwrap(),
        Outcome::Delivered(None)
    );
    assert_eq!(
        plugin
            .classify_response(response(429, &[("Retry-After", "30")]))
            .unwrap(),
        Outcome::Retry(Some(30))
    );
    assert_eq!(
        plugin.classify_response(response(503, &[])).unwrap(),
        Outcome::Retry(None)
    );
    assert_eq!(
        plugin.classify_response(response(422, &[])).unwrap(),
        Outcome::Failed(Some("422".to_string()))
    );

    let records = json!([
        {"notification_id": "n-1", "key": "voter-1", "status": "delivered",
         "delivered_at": "2026-01-01T00:00:01Z", "event": {"username": "username-1"}},
        {"notification_id": "n-2", "key": "voter-2", "status": "failed",
         "delivered_at": null, "event": {"username": "username-2"}},
    ]);
    let document = plugin
        .build_reconciliation(&records.to_string(), CONFIG, keys.clone())
        .unwrap();
    let reconciliation = claims(&document, &keys);
    assert_eq!(reconciliation["total"], json!(1));
    assert_eq!(reconciliation["notifications"][0]["jti"], json!("n-1"));
}

#[test]
#[ignore = "requires the example plugin's component"]
fn a_directory_is_loaded_and_what_is_not_a_plugin_is_refused() {
    let engine = engine().unwrap();
    let directory = std::env::temp_dir().join(format!("notifier-plugins-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::copy(component(), directory.join("example.wasm")).unwrap();
    std::fs::write(directory.join("notes.txt"), "not a plugin").unwrap();
    let plugins = load_directory(&engine, &directory).unwrap();
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0].name(), "notifier-example");

    std::fs::write(directory.join("broken.wasm"), "not a component").unwrap();
    assert!(load_directory(&engine, &directory).is_err());
    std::fs::remove_dir_all(&directory).unwrap();
}
