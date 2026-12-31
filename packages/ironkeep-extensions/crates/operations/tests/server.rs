// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the platform asks this server for, over HTTP.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use ik_testkit::TestServer;
use serde_json::{Value, json};

/// A realm with the client of the phone line, whose account may read what to ask.
fn realm(more: Value) -> Value {
    let mut realm = json!({
        "realm": "r", "enabled": true,
        "roles": { "realm": [{ "name": "ivr-config-read" }] },
        "clients": [
            { "clientId": "ivr-voting", "publicClient": true, "directAccessGrantsEnabled": true, "fullScopeAllowed": true },
        ],
        "users": [
            { "username": "line", "enabled": true, "realmRoles": ["ivr-config-read"] },
            { "username": "ada", "enabled": true },
        ],
    });
    realm.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    realm
}

async fn server(more: Value) -> TestServer {
    ironkeep::install(vec![sequent_operations::EXTENSION]);
    let routes = sequent_operations::EXTENSION.routes.unwrap();
    let server = TestServer::new(routes()).await;
    server.create(realm(more)).await;
    server
}

async fn ask(server: &TestServer, user: Option<&str>) -> (u16, Value) {
    let mut request = server.http.get(server.at("/realms/r/ivr-config"));
    if let Some(user) = user {
        request = request.bearer_auth(server.login("r", "ivr-voting", user).await.access_token.unwrap());
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.json().await.unwrap())
}

#[tokio::test]
async fn the_phone_line_asks_for_what_the_realm_wants() {
    let server = server(json!({})).await;
    let wanted = json!({ "steps": [
        { "field": "voter_id", "max_digits": 8, "kind": "identifier", "maps_to": "username" },
        { "field": "pin", "max_digits": 8, "kind": "secret", "maps_to": "password" },
    ]});
    assert_eq!(ask(&server, Some("line")).await, (200, wanted));
    assert_eq!(ask(&server, Some("ada")).await.0, 403);
    assert_eq!(ask(&server, None).await.0, 401);
    let request = server.http.get(server.at("/realms/r/ivr-config")).bearer_auth("nonsense");
    assert_eq!(request.send().await.unwrap().status().as_u16(), 401);
}
