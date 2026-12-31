// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the database knows of the place and the device of somebody who has logged in, on a server with the options of our
//! installations.
#![allow(clippy::unwrap_used)]

use ik_testkit::{TestServer, set_options};
use ironkeep::{
    ik_core::event::{Actor, AdminEvent, Operation},
    ik_model::Map,
    ik_oidc,
};
use serde_json::json;
use std::net::{IpAddr, Ipv4Addr};

const TENANT: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const EVENT: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-6f1c3a6e-2a61-4d6b-9a52-3f0f8a3c2b10";
const BROWSER: &str = "Moonfish/7.3";
/// The requests of this test come from here.
const PLACE: &str = "127.0.0.1";

/// A server with a realm in which Ada mistypes her password, logs in with the right one, and is changed by somebody.
async fn server(realm: &str) -> TestServer {
    ironkeep::install(vec![sequent_operations::EXTENSION]);
    set_options(&[
        ("spi-events-store--provider-default", "sequent-privacy"),
        ("spi-user-sessions--provider-default", "sequent-privacy"),
    ]);
    let server = TestServer::new(ik_oidc::router()).await;
    server
        .app
        .create(json!({
            "realm": realm, "enabled": true, "bruteForceProtected": true,
            "eventsEnabled": true, "adminEventsEnabled": true, "adminEventsDetailsEnabled": true,
            "clients": [{ "clientId": "portal", "publicClient": true, "directAccessGrantsEnabled": true }],
            "users": [{
                "username": "ada", "enabled": true, "email": "ada@x.test", "firstName": "Ada", "lastName": "Test",
                "credentials": [{ "type": "password", "value": "right" }],
            }],
        }))
        .await;
    let loaded = server.app.load(realm).await;
    let ada = {
        let conn = server.app.store.get().await.unwrap();
        server.app.find_user(&conn, &loaded, "ada").await.unwrap().unwrap().id
    };
    let token = server.at(&format!("/realms/{realm}/protocol/openid-connect/token"));
    for (password, status) in [("wrong", 400), ("right", 200)] {
        let fields = [("grant_type", "password"), ("client_id", "portal"), ("username", "ada"), ("password", password)];
        let request = server.http.post(&token).header("user-agent", BROWSER).form(&fields);
        assert_eq!(request.send().await.unwrap().status().as_u16(), status, "{password}");
        if password == "wrong" {
            // It counts after the answer, and is forgotten with the next login.
            server.app.settle_failures(&ada).await.unwrap();
            assert_eq!(count(&server, "login_failures", "").await, 1);
            let places = count(&server, "login_failures", PLACE).await;
            assert_eq!(places, i64::from(realm == TENANT), "of the wrong password");
        }
    }
    let change = AdminEvent {
        operation: Operation::Update,
        resource: "USER",
        path: format!("users/{ada}"),
        actor: Actor {
            realm: loaded.id.clone(),
            client: "console".to_owned(),
            user: ada,
            ip: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        },
        representation: Some(json!({ "firstName": "Augusta", "attributes": { "ip_address": [PLACE] } })),
        details: Map::from([("user_agent".to_owned(), BROWSER.to_owned())]),
        at: 0,
    };
    server.app.record_admin(&loaded, change).await.unwrap();
    server.app.flush_events().await;
    server
}

/// How many rows of a table have this text in them, wherever it is. All have the empty one.
async fn count(server: &TestServer, table: &str, text: &str) -> i64 {
    let sql = format!("select count(*) from {table} row where position('{text}' in to_jsonb(row)::text) > 0");
    server.app.database.number(&sql).await
}

const TABLES: [(&str, i64); 3] = [("events", 2), ("admin_events", 1), ("sessions", 1)];

#[tokio::test]
async fn nothing_says_from_where_a_voter_came() {
    let server = server(EVENT).await;
    for (table, rows) in TABLES {
        assert_eq!(count(&server, table, "").await, rows, "{table}");
        assert_eq!(count(&server, table, PLACE).await, 0, "{table}");
        assert_eq!(count(&server, table, BROWSER).await, 0, "{table}");
    }
    // What happened is still there, and so is who it was.
    assert_eq!(count(&server, "events", "invalid_user_credentials").await, 1);
    assert_eq!(count(&server, "events", r#""username": "ada""#).await, 2);
    assert_eq!(count(&server, "admin_events", "Augusta").await, 1);
}

#[tokio::test]
async fn the_realm_of_a_tenant_knows_from_where_somebody_came() {
    let server = server(TENANT).await;
    for (table, rows) in TABLES {
        assert_eq!(count(&server, table, "").await, rows, "{table}");
        assert_eq!(count(&server, table, PLACE).await, rows, "{table}");
    }
    assert_eq!(count(&server, "sessions", BROWSER).await, 1);
}
