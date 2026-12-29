// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

#![cfg(all(feature = "keycloak", feature = "default_features"))]

use keycloak::{KeycloakAdmin, KeycloakError};
use rocket::http::hyper::{
    body, server::conn::Http, service::service_fn, Response,
};
use sequent_core::services::keycloak::KeycloakAdminClient;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;

const REALM: &str = "GET /admin/realms/tenant-north";
const CLIENTS: &str =
    "GET /admin/realms/tenant-north/clients?clientId=api-key-client&search=false";
const READ: &str = "GET /admin/realms/tenant-north/clients/251dba87-0b1c-404e-87b0-c19eef2a08ec";
const UPDATE: &str =
    "PUT /admin/realms/tenant-north/clients/251dba87-0b1c-404e-87b0-c19eef2a08ec";
const SAVE: &str = "PUT /admin/realms/tenant-north";

// Exercise the public upsert through the actual Keycloak HTTP client.
// Require the exact sequence and record the JSON written at each endpoint.
async fn upsert(
    script: Vec<(&'static str, u16, Value)>,
) -> (anyhow::Result<()>, Vec<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let token = serde_json::from_value(json!({
        "access_token": "test", "expires_in": 300, "scope": "openid", "token_type": "Bearer"
    })).unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let client = KeycloakAdminClient {
        client: KeycloakAdmin::new(&url, token, http),
    };
    let template = json!({"clients": [{
        "clientId": "api-key-client", "id": "template-id", "enabled": true,
        "standardFlowEnabled": true, "implicitFlowEnabled": true,
        "authenticationFlowBindingOverrides": {"browser": "template-flow"}
    }]})
    .to_string();
    let replies = Arc::new(Mutex::new(script.into_iter()));
    let writes = Arc::new(Mutex::new(Vec::new()));
    let server = async {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let service = service_fn(|request| {
                let replies = replies.clone();
                let writes = writes.clone();
                async move {
                    let (parts, body) = request.into_parts();
                    let bytes = body::to_bytes(body).await.unwrap();
                    let (expected, status, reply) = replies
                        .lock()
                        .unwrap()
                        .next()
                        .expect("unexpected request");
                    assert_eq!(
                        format!("{} {}", parts.method, parts.uri),
                        expected
                    );
                    if !bytes.is_empty() {
                        writes
                            .lock()
                            .unwrap()
                            .push(serde_json::from_slice(&bytes).unwrap());
                    }
                    Response::builder().status(status).body(reply.to_string())
                }
            });
            Http::new().serve_connection(socket, service).await.unwrap();
        }
    };
    let result = tokio::select! {
        result = client.upsert_realm("tenant-north", &template, "north", false, None, None) => result,
        _ = server => unreachable!(),
    };
    assert!(replies.lock().unwrap().next().is_none());
    let writes = std::mem::take(&mut *writes.lock().unwrap());
    (result, writes)
}

#[tokio::test]
async fn realm_upsert_restricts_only_the_existing_api_client_and_propagates_errors(
) {
    // This integration test has its own process and a single test.
    std::env::set_var("VOTING_PORTAL_URL", "https://vote.example.invalid");
    std::env::set_var("ADMIN_PORTAL_URL", "https://admin.example.invalid");
    std::env::set_var("BALLOT_VERIFIER_URL", "https://verify.example.invalid");
    std::env::remove_var("RESULTS_PORTAL_URL");

    let live = json!({
        "id": "251dba87-0b1c-404e-87b0-c19eef2a08ec", "clientId": "api-key-client",
        "enabled": true, "directAccessGrantsEnabled": true, "secret": "**********",
        "serviceAccountsEnabled": false, "authorizationServicesEnabled": false,
        "webOrigins": ["https://original.example.invalid"], "protocolMappers": [{"name":"keep"}],
        "fullScopeAllowed": false, "redirectUris": ["https://keep.example.invalid/*"],
        "attributes": {"custom": "keep"}, "standardFlowEnabled": true, "implicitFlowEnabled": true,
        "authenticationFlowBindingOverrides": {"browser": "old", "direct_grant": "keep"}
    });
    // An administrator changes the client between lookup and update.
    let mut current = live.clone();
    current["enabled"] = json!(false);
    current["redirectUris"] = json!(["https://changed.example.invalid/*"]);
    current["serviceAccountsEnabled"] = json!(true);
    current["authorizationServicesEnabled"] = json!(true);
    current["webOrigins"] = json!([]);
    // Never echo enabled, redirects or unrelated settings, even from the
    // last read. An edit after that read must also survive the PUT.
    let expected = json!({
        "id": live["id"], "clientId": "api-key-client",
        "serviceAccountsEnabled": true, "authorizationServicesEnabled": true,
        "webOrigins": [], "standardFlowEnabled": false, "implicitFlowEnabled": false,
        "authenticationFlowBindingOverrides": {"browser": ""}
    });
    let exists = (REALM, 200, json!({}));
    let save = (SAVE, 204, Value::Null);
    let (result, writes) = upsert(vec![
        exists.clone(),
        (CLIENTS, 200, json!([{"clientId": "other"}, live])),
        (READ, 200, current),
        (UPDATE, 204, Value::Null),
        save.clone(),
    ])
    .await;
    result.unwrap();
    assert_eq!(writes[0], expected);
    assert!(writes[1].get("clients").is_none());

    let (result, writes) = upsert(vec![
        (REALM, 404, json!({})),
        ("POST /admin/realms", 201, Value::Null),
    ])
    .await;
    result.unwrap();
    let imported = &writes[0]["clients"][0];
    assert_eq!(imported["clientId"], "api-key-client");
    assert_eq!(imported["standardFlowEnabled"], false);
    assert_eq!(imported["implicitFlowEnabled"], false);
    assert_eq!(imported["authenticationFlowBindingOverrides"], json!({}));

    // Only the URL gets encoded, once. The client body keeps the stored ID.
    for (id, read, update) in [
        ("imported-client", "GET /admin/realms/tenant-north/clients/imported-client", "PUT /admin/realms/tenant-north/clients/imported-client"),
        (r"leg/acy%2F?#;\x", "GET /admin/realms/tenant-north/clients/leg%2Facy%252F%3F%23%3B%5Cx", "PUT /admin/realms/tenant-north/clients/leg%2Facy%252F%3F%23%3B%5Cx"),
    ] {
        let client = json!({
            "id": id, "clientId": "api-key-client", "standardFlowEnabled": true,
            "serviceAccountsEnabled": true, "webOrigins": ["https://keep.example.invalid"],
        });
        let (result, writes) = upsert(vec![
            exists.clone(), (CLIENTS, 200, json!([client])),
            (read, 200, client), (update, 204, Value::Null), save.clone(),
        ]).await;
        result.unwrap();
        assert_eq!(writes[0]["id"], id);
        assert_eq!(writes[0]["standardFlowEnabled"], false);
        assert!(writes[0].get("authenticationFlowBindingOverrides").is_none());
        assert!(writes[0].get("webOrigins").is_none());
    }
    for id in ["", ".", ".."] {
        let (result, writes) = upsert(vec![
            exists.clone(),
            (
                CLIENTS,
                200,
                json!([{"clientId":"api-key-client", "id":id}]),
            ),
        ])
        .await;
        assert_eq!(
            result.unwrap_err().to_string(),
            "Invalid api-key-client ID"
        );
        assert!(writes.is_empty());
    }

    let mut restricted = expected.clone();
    restricted["id"] = json!("imported-client");
    restricted["authenticationFlowBindingOverrides"] = json!({});
    for clients in [json!([]), json!([restricted])] {
        upsert(vec![exists.clone(), (CLIENTS, 200, clients), save.clone()])
            .await
            .0
            .unwrap();
    }
    let (result, writes) = upsert(vec![
        exists.clone(),
        (CLIENTS, 200, json!([{"clientId": "api-key-client"}])),
    ])
    .await;
    assert_eq!(result.unwrap_err().to_string(), "Missing api-key-client ID");
    assert!(writes.is_empty());

    let mut other = live.clone();
    other["clientId"] = json!("renamed-client");
    let (result, writes) = upsert(vec![
        exists.clone(),
        (CLIENTS, 200, json!([live])),
        (READ, 200, other),
    ])
    .await;
    assert_eq!(
        result.unwrap_err().to_string(),
        "Stored api-key-client identity changed"
    );
    assert!(writes.is_empty());

    let mut browser_only = expected;
    browser_only["authenticationFlowBindingOverrides"] =
        json!({"browser": "old"});
    for script in [
        vec![(REALM, 403, json!({}))],
        vec![exists.clone(), (CLIENTS, 403, json!({}))],
        vec![
            exists.clone(),
            (CLIENTS, 200, json!([live])),
            (READ, 403, json!({})),
        ],
        vec![
            exists,
            (CLIENTS, 200, json!([browser_only])),
            (READ, 200, browser_only),
            (UPDATE, 403, json!({})),
        ],
    ] {
        let (result, writes) = upsert(script).await;
        assert!(matches!(
            result.unwrap_err().downcast_ref::<KeycloakError>(),
            Some(KeycloakError::HttpFailure { status: 403, .. })
        ));
        if let Some(update) = writes.first() {
            assert_eq!(
                update["authenticationFlowBindingOverrides"],
                json!({"browser": ""})
            );
        }
    }
}
