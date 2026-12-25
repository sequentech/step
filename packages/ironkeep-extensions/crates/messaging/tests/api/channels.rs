// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The address `messaging-channels` of a realm.

use ik_testkit::{Answer, TestServer, set_options};
use serde_json::{Value, json};

/// A realm for each of these offers and lists of couriers, one for each step that sends codes. A step without one has no
/// settings.
async fn server(realms: &[(&str, Option<&str>, &[Option<&str>])], users: Value) -> TestServer {
    ironkeep::install(vec![sequent_messaging::EXTENSION]);
    // Another part of the platform sends to messaging apps, except to Viber.
    set_options(&[
        ("spi-message-sender--harvest--url", "http://127.0.0.1:9"),
        ("spi-message-sender--harvest--channels", "WHATSAPP"),
    ]);
    let server = TestServer::new(sequent_messaging::EXTENSION.routes.unwrap()()).await;
    for (name, offer, couriers) in realms {
        let steps = couriers.iter().enumerate().map(|(at, courier)| {
            json!({
                "requirement": "REQUIRED", "priority": at, "authenticator": "message-otp-authenticator",
                "authenticatorFlow": false, "authenticatorConfig": courier.map(|_| format!("step {at}")),
            })
        });
        let configs = couriers.iter().enumerate().filter_map(|(at, courier)| {
            Some(json!({"alias": format!("step {at}"), "config": {"messageCourierAttribute": (*courier)?}}))
        });
        let realm = json!({
            "realm": name, "enabled": true, "attributes": offer.map(|offer| json!({"sequent.messaging": offer})),
            "authenticationFlows": [{
                "alias": "mine", "providerId": "basic-flow", "topLevel": true, "builtIn": false,
                "authenticationExecutions": steps.collect::<Vec<_>>(),
            }],
            "authenticatorConfig": configs.collect::<Vec<_>>(),
            "clients": [{"clientId": "portal", "publicClient": true}],
            "users": users,
        });
        server.create(realm).await;
    }
    server
}

async fn ask(server: &TestServer, realm: &str, token: Option<&str>) -> Value {
    let mut request = server.http.get(server.at(&format!("/realms/{realm}/messaging-channels")));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let answer = Answer::of(request).await;
    assert_eq!(["access-control-allow-origin", "cache-control"].map(|name| &answer.headers[name]), ["*", "no-store"]);
    answer.expect(200)
}

const OFFER: &str = r#"{"version": 1, "channels": [
    {"channel": "EMAIL", "purposes": ["OTP", "NOTICE"]}, {"channel": "VIBER", "purposes": ["NOTICE"]},
    {"channel": "WHATSAPP", "purposes": ["OTP"], "sender_label": "Synthetic"}
], "election_channels": {"election-a": ["WHATSAPP"], "election-b": []}}"#;

#[tokio::test]
async fn anybody_sees_the_channels_for_codes_of_an_election_event() {
    let realms: [(&str, _, &[_]); 5] = [
        ("open", Some(OFFER), &[Some("CHOSEN"), Some("CHOSEN")]),
        ("without-offer", None, &[Some("BOTH")]),
        ("elsewhere", Some(OFFER), &[Some("CHOSEN"), Some("BOTH")]),
        ("without-settings", Some(OFFER), &[None]),
        ("unreadable", Some("{\"version\": 2}"), &[]),
    ];
    let server = server(&realms, json!([])).await;
    let nothing = json!({"code_channels": []});
    let elsewhere = json!({"code_channels": [], "reason": "A code step doesn't send to the voter's channel"});
    let expected =
        [json!({"code_channels": ["WHATSAPP", "EMAIL"]}), nothing.clone(), elsewhere.clone(), elsewhere, nothing];
    for ((realm, ..), expected) in realms.iter().zip(expected) {
        assert_eq!(ask(&server, realm, None).await, expected, "{realm}");
    }
    // Before a page of another address shows a token, its browser asks whether it may.
    let address = server.at("/realms/open/messaging-channels");
    let answer = Answer::of(server.http.request(reqwest::Method::OPTIONS, address)).await;
    assert_eq!(answer.status, 204);
    let allowed = ["origin", "methods", "headers"].map(|name| &answer.headers[&format!("access-control-allow-{name}")]);
    assert_eq!(allowed, ["*", "GET, OPTIONS", "Authorization, Accept"]);
}

#[tokio::test]
async fn whoever_shows_a_token_sees_the_channels_of_their_elections() {
    let viber = OFFER.replace(r#"["NOTICE"]"#, r#"["OTP"]"#);
    let voter = |name: &str, election: &str| json!({"username": name, "enabled": true, "attributes": {"authorized-election-ids": [election]}});
    let voters = json!([voter("ada", "election-a"), voter("bea", "election-b"), voter("cleo", "election-c")]);
    let server = server(&[("open", Some(&viber), &[Some("CHOSEN")])], voters).await;
    // Nobody sends to Viber here, which pages that do not know who asks cannot tell.
    assert_eq!(ask(&server, "open", None).await, json!({"code_channels": ["WHATSAPP", "VIBER", "EMAIL"]}));
    for (name, expected) in [
        ("ada", json!({"code_channels": ["WHATSAPP"]})),
        ("bea", json!({"code_channels": [], "reason": "Channel not offered for codes"})),
        ("cleo", json!({"code_channels": ["WHATSAPP", "EMAIL"]})),
    ] {
        let token = server.login("open", "portal", name).await.access_token.unwrap();
        assert_eq!(ask(&server, "open", Some(&token)).await, expected, "{name}");
    }
    // A token that does not count is as good as none.
    assert_eq!(ask(&server, "open", Some("nonsense")).await, ask(&server, "open", None).await);
}
