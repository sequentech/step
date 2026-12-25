// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What tokens say to Hasura, and what the server tells about them later.

use crate::support::Site;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::header::AUTHORIZATION;
use serde_json::{Value, json};

const HASURA: &str = "https://hasura.io/jwt/claims";

/// A mapper as realm files have it, for one of the claims of Hasura.
fn mapper(kind: &str, claim: &str, attribute: &str, more: Value) -> Value {
    let mut config = json!({
        "user.attribute": attribute, "claim.name": format!(r"https://hasura\.io/jwt/claims.{claim}"),
        "jsonType.label": "String", "id.token.claim": "true", "access.token.claim": "true", "lightweight.claim": "false",
        "userinfo.token.claim": "true", "introspection.token.claim": "true",
    });
    config.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    json!({"name": claim, "protocol": "openid-connect", "protocolMapper": kind, "config": config})
}

/// An application that asks for passwords itself, and a service that only looks at tokens.
fn clients(mappers: &[Value]) -> Value {
    let config = json!({"included.client.audience": "service", "access.token.claim": "true"});
    let audience = json!({
        "name": "a", "protocol": "openid-connect", "protocolMapper": "oidc-audience-mapper", "config": config,
    });
    let mappers: Vec<_> = mappers.iter().chain([&audience]).collect();
    json!([
        {
            "clientId": "app", "publicClient": true, "redirectUris": ["http://app.test/cb"],
            "directAccessGrantsEnabled": true, "protocolMappers": mappers,
        },
        {"clientId": "service", "secret": "s"},
    ])
}

/// The answer of the token endpoint.
async fn tokens(site: &Site, fields: &[(&str, &str)]) -> Value {
    let fields: Vec<_> = [("client_id", "app"), ("scope", "openid")].iter().chain(fields).collect();
    let request = site.http.post(site.at("/realms/r/protocol/openid-connect/token")).form(&fields);
    request.send().await.unwrap().json().await.unwrap()
}

/// What each place says to Hasura: the tokens of the answer, the information about the user, and introspection.
async fn told(site: &Site, tokens: &Value) -> Vec<Value> {
    let access = tokens["access_token"].as_str().unwrap_or_else(|| panic!("no token: {tokens}"));
    let part = |token: &str| -> Value {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(token.split('.').nth(1).unwrap()).unwrap()).unwrap()
    };
    let user = site.http.get(site.at("/realms/r/protocol/openid-connect/userinfo"));
    let user: Value =
        user.header(AUTHORIZATION, format!("Bearer {access}")).send().await.unwrap().json().await.unwrap();
    let about = site.http.post(site.at("/realms/r/protocol/openid-connect/token/introspect"));
    let about = about.form(&[("client_id", "service"), ("client_secret", "s"), ("token", access)]);
    let about: Value = about.send().await.unwrap().json().await.unwrap();
    let all = [part(access), part(tokens["id_token"].as_str().unwrap()), user, about];
    all.iter().map(|claims| claims[HASURA].clone()).collect()
}

/// The answer to ada and her password, after one refresh.
async fn log_in(site: &Site) -> [Value; 2] {
    let first = tokens(site, &[("grant_type", "password"), ("username", "ada"), ("password", "pw")]).await;
    let refresh = first["refresh_token"].as_str().unwrap_or_else(|| panic!("no token: {first}"));
    let second = tokens(site, &[("grant_type", "refresh_token"), ("refresh_token", refresh)]).await;
    [first, second]
}

#[tokio::test]
async fn lists_are_texts_for_hasura() {
    let labels = "hasura-multivalued-oidc-usermodel-attribute-mapper";
    let mappers = [
        mapper(labels, "x-hasura-permission-labels", "permission_labels", json!({})),
        // Those who have none still get the claim, or Hasura would refuse all that they ask.
        mapper(labels, "x-hasura-nothing", "nothing", json!({})),
        mapper(labels, "x-hasura-group", "region", json!({"userinfo.token.claim": "false"})),
    ];
    let user = json!({"attributes": {"permission_labels": ["north", "south pole"]}, "groups": ["/staff"]});
    let realm = json!({
        "clients": clients(&mappers), "groups": [{"name": "staff", "attributes": {"region": ["north"]}}],
    });
    let site = Site::new(&json!([crate::support::password()]), user, realm).await;
    let all = json!({
        "x-hasura-permission-labels": r#"{"north", "south pole"}"#, "x-hasura-nothing": "{}", "x-hasura-group": r#"{"north"}"#,
    });
    let mut less = all.clone();
    less.as_object_mut().unwrap().remove("x-hasura-group");
    for tokens in log_in(&site).await {
        assert_eq!(told(&site, &tokens).await, [all.clone(), all.clone(), less.clone(), all.clone()]);
    }
}
