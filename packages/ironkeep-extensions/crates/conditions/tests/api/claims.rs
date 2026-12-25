// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What tokens say to Hasura, and what the server tells about them later.

use crate::support::Site;
use axum::{Form, Json, Router, routing::post};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{
    StatusCode,
    header::{AUTHORIZATION, HeaderMap},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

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
async fn tokens(site: &Site, realm: &str, fields: &[(&str, &str)]) -> Value {
    let fields: Vec<_> = [("client_id", "app"), ("scope", "openid")].iter().chain(fields).collect();
    let request = site.http.post(site.at(&format!("/realms/{realm}/protocol/openid-connect/token"))).form(&fields);
    request.send().await.unwrap().json().await.unwrap()
}

/// The content of a token.
fn part(token: &str) -> Value {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(token.split('.').nth(1).unwrap()).unwrap()).unwrap()
}

/// What each place says to Hasura: the tokens of the answer, the information about the user, and introspection.
async fn told(site: &Site, realm: &str, tokens: &Value) -> Vec<Value> {
    let access = tokens["access_token"].as_str().unwrap_or_else(|| panic!("no token: {tokens}"));
    let user = site.http.get(site.at(&format!("/realms/{realm}/protocol/openid-connect/userinfo")));
    let user: Value =
        user.header(AUTHORIZATION, format!("Bearer {access}")).send().await.unwrap().json().await.unwrap();
    let about = site.http.post(site.at(&format!("/realms/{realm}/protocol/openid-connect/token/introspect")));
    let about = about.form(&[("client_id", "service"), ("client_secret", "s"), ("token", access)]);
    let about: Value = about.send().await.unwrap().json().await.unwrap();
    let all = [part(access), part(tokens["id_token"].as_str().unwrap()), user, about];
    all.iter().map(|claims| claims[HASURA].clone()).collect()
}

/// The answer to somebody and their password, and the one to a refresh after that.
async fn log_in(site: &Site, realm: &str, name: &str) -> [Value; 2] {
    let first = tokens(site, realm, &[("grant_type", "password"), ("username", name), ("password", "pw")]).await;
    let refresh = first["refresh_token"].as_str().unwrap_or_else(|| panic!("no token: {first}"));
    let second = tokens(site, realm, &[("grant_type", "refresh_token"), ("refresh_token", refresh)]).await;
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
    for tokens in log_in(&site, "r", "ada").await {
        assert_eq!(told(&site, "r", &tokens).await, [all.clone(), all.clone(), less.clone(), all.clone()]);
    }
}

/// The realm of an election event, as our files have it.
const REALM: &str = "tenant-acme-event-150017";
/// Where the stand-in for the rest of the platform is, for the process that asks it.
const HERE: &str = "STAND_IN_PORT";

/// What the stand-in for Hasura does.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Content,
    /// It knows nothing about areas.
    WithoutAreas,
    /// It needs ten seconds for the areas.
    Slow,
    Broken,
    /// It never answers.
    Stuck,
}

/// Gives out tokens for the service account and answers the two questions, with the names of the questions that came.
struct Platform {
    mood: Arc<Mutex<Mood>>,
    questions: Arc<Mutex<Vec<String>>>,
}

impl Platform {
    async fn start() -> Self {
        let (mood, questions) = (Arc::new(Mutex::new(Mood::Content)), Arc::new(Mutex::new(Vec::new())));
        let token = |Form(form): Form<BTreeMap<String, String>>| async move {
            assert_eq!((form["client_id"].as_str(), form["client_secret"].as_str()), ("service-account", "s3cret"));
            Json(json!({"access_token": "for-hasura", "expires_in": 3600}))
        };
        let (moods, asked) = (Arc::clone(&mood), Arc::clone(&questions));
        let graphql = move |headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer for-hasura");
            assert_eq!(body["variables"], json!({"event": "150017", "tenant": "acme"}));
            let query = body["query"].as_str().unwrap();
            let is_about_areas = query.contains("sequent_backend_area_contest(");
            asked.lock().unwrap().push(if is_about_areas { "areas" } else { "elections" }.to_owned());
            let mood = *moods.lock().unwrap();
            if mood == Mood::Slow && is_about_areas {
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            }
            match (mood, is_about_areas) {
                (Mood::Stuck, _) => std::future::pending().await,
                (Mood::Broken, _) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({}))),
                (Mood::WithoutAreas, true) => (StatusCode::OK, Json(json!({"errors": [{"message": "no such field"}]}))),
                (_, false) => {
                    let rows = [("e-1", json!("first")), ("e-2", json!("second")), ("e-3", json!(null))]
                        .map(|(id, name)| json!({"id": id, "external_id": name}));
                    (StatusCode::OK, Json(json!({"data": {"sequent_backend_election": rows}})))
                }
                (_, true) => {
                    let rows = [("north", "e-1"), ("north", "e-3"), ("north", "e-3"), ("south", "e-2")]
                        .map(|(area, id)| json!({"area_id": area, "contest": {"election_id": id}}));
                    (StatusCode::OK, Json(json!({"data": {"sequent_backend_area_contest": rows}})))
                }
            }
        };
        let routes = Router::new()
            .route("/realms/tenant-acme/protocol/openid-connect/token", post(token))
            .route("/v1/graphql", post(graphql));
        let place = format!("127.0.0.1:{}", std::env::var(HERE).unwrap());
        let listener = tokio::net::TcpListener::bind(place).await.unwrap();
        tokio::spawn(async move { axum::serve(listener, routes).await });
        Self { mood, questions }
    }

    fn becomes(&self, mood: Mood) {
        *self.mood.lock().unwrap() = mood;
    }

    /// The questions since the last time.
    fn questions(&self) -> Vec<String> {
        let mut questions = std::mem::take(&mut *self.questions.lock().unwrap());
        questions.sort();
        questions
    }
}

/// The addresses of the platform are in the environment, which a process has to have from its beginning: the test itself is
/// in another one.
#[test]
fn voters_get_their_elections() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let test = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "claims::voters_get_their_elections_from_the_platform", "--ignored", "--nocapture"])
        .env(HERE, port.to_string())
        .env("HASURA_ENDPOINT", format!("{base}/v1/graphql"))
        .env("KEYCLOAK_URL", &base)
        .env("KEYCLOAK_CLIENT_ID", "service-account")
        .env("KEYCLOAK_CLIENT_SECRET", "s3cret")
        .output()
        .unwrap();
    let text = [test.stdout, test.stderr].map(|text| String::from_utf8_lossy(&text).into_owned()).concat();
    assert!(test.status.success() && text.contains("1 passed"), "{text}");
}

#[tokio::test]
#[ignore = "voters_get_their_elections starts it"]
async fn voters_get_their_elections_from_the_platform() {
    let platform = Platform::start().await;
    let kind = "authorized-elections-oidc-usermodel-attribute-mapper";
    let mapper = |claim: &str, is_list: &str| {
        let more = json!({"multivalued": "true", "aggregate.attrs": "false", "use.array.attrs": is_list});
        mapper(kind, claim, "authorized-election-ids", more)
    };
    let mappers = [mapper("x-hasura-authorized-election-ids", "false"), mapper("authorized-election-ids", "true")];
    let voter = |name: &str, attributes: Value| {
        json!({
            "username": name, "enabled": true, "email": format!("{name}@x.test"), "firstName": name, "lastName": "Test",
            "attributes": attributes, "credentials": [{"type": "password", "value": "pw"}],
        })
    };
    let site = json!({
        "realm": REALM, "clients": clients(&mappers), "users": [
            voter("ada", json!({"area-id": ["north"]})),
            voter("bob", json!({})),
            voter("cleo", json!({"area-id": ["north"], "authorized-election-ids": ["", "second", "unknown"]})),
            voter("dan", json!({"authorized-election-ids": ["unknown"]})),
            voter("eve", json!({"area-id": ["west"], "authorized-election-ids": [" "]})),
        ],
    });
    let site = Site::new(&json!([crate::support::password()]), json!({}), site).await;

    // Without elections, the text is still there and the list is not.
    let nothing = json!({"x-hasura-authorized-election-ids": "{}", "x-hasura-election-event-id": "150017"});
    let elections = |ids: &[&str]| {
        let text = format!("{{{}}}", ids.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(", "));
        json!({
            "x-hasura-authorized-election-ids": text, "authorized-election-ids": ids, "x-hasura-election-event-id": "150017",
        })
    };
    // Those without a name come first, as their name is the id.
    let all = elections(&["e-3", "e-1", "e-2"]);
    for (name, expected) in [
        ("bob", all.clone()),
        ("ada", elections(&["e-1", "e-3", "e-3"])),
        ("cleo", elections(&["e-2"])),
        ("dan", nothing),
        ("eve", all.clone()),
    ] {
        for tokens in log_in(&site, REALM, name).await {
            assert_eq!(told(&site, REALM, &tokens).await, vec![expected.clone(); 4], "{name}");
        }
    }
    assert_eq!(platform.questions(), ["areas", "elections"], "one of each is enough for five minutes");

    let mut browser = site.browser();
    let page = browser.start_in(REALM, "app").await;
    let back = browser.answer(&page, &[("username", "ada"), ("password", "pw")]).await;
    let code = back.address.split(['?', '&']).find_map(|part| part.strip_prefix("code=")).unwrap();
    let fields = [("grant_type", "authorization_code"), ("code", code), ("redirect_uri", "http://app.test/cb")];
    let tokens = tokens(&site, REALM, &fields).await;
    assert_eq!(told(&site, REALM, &tokens).await, vec![elections(&["e-1", "e-3", "e-3"]); 4]);
    assert_eq!(platform.questions(), [""; 0]);

    // Shortly before the end somebody asks again, and nobody waits for it.
    platform.becomes(Mood::Broken);
    site.clock.advance(4 * 60 + 30);
    assert_eq!(first(&site, "bob").await, all);
    while platform.questions() != ["elections"] {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // Nobody knows the elections any more. People can log in, but not vote.
    site.clock.advance(31);
    assert_eq!(first(&site, "bob").await, Value::Null);
    assert_eq!(first(&site, "ada").await, Value::Null);
    platform.questions();
    platform.becomes(Mood::WithoutAreas);
    assert_eq!(first(&site, "ada").await, all, "all elections, if nobody knows those of the area");
    assert_eq!(platform.questions(), ["areas", "elections"]);
    platform.becomes(Mood::Content);
    assert_eq!(first(&site, "ada").await, elections(&["e-1", "e-3", "e-3"]));
    assert_eq!(platform.questions(), ["areas"], "a failure does not count for the next one");

    // Many at the same time ask only once.
    site.clock.advance(5 * 60);
    let many = futures_util::future::join_all((0..20).map(|_| first(&site, "ada"))).await;
    assert_eq!(many, vec![elections(&["e-1", "e-3", "e-3"]); 20]);
    assert_eq!(platform.questions(), ["areas", "elections"]);

    // Nobody waits for areas longer than for elections, but the answer is there for whoever comes next.
    platform.becomes(Mood::Slow);
    site.clock.advance(10 * 60);
    let before = std::time::Instant::now();
    first(&site, "ada").await;
    assert!(before.elapsed().as_millis() < 9700, "{:?}", before.elapsed());
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert_eq!(platform.questions(), ["areas", "elections"]);
    assert_eq!(first(&site, "ada").await, elections(&["e-1", "e-3", "e-3"]));
    assert_eq!(platform.questions(), [""; 0]);

    // Nobody waits forever.
    platform.becomes(Mood::Stuck);
    site.clock.advance(5 * 60);
    let before = std::time::Instant::now();
    assert_eq!(first(&site, "ada").await, Value::Null);
    assert!(before.elapsed().as_secs() < 10, "{:?}", before.elapsed());
}

/// What a new access token of somebody says to Hasura.
async fn first(site: &Site, name: &str) -> Value {
    let fields = [("grant_type", "password"), ("username", name), ("password", "pw")];
    let tokens = tokens(site, REALM, &fields).await;
    part(tokens["access_token"].as_str().unwrap_or_else(|| panic!("no token: {tokens}")))[HASURA].clone()
}
