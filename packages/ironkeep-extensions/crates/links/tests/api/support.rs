// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A realm in which people log in with browsers, and a provider where some of them have an account.

use axum::{
    Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::get,
};
use http::{StatusCode, header::LOCATION};
use ik_testkit::TestServer;
use ironkeep::{
    ik_core::{Realm, identity::Identity},
    ik_login::{self, Protocols, ProviderLogin},
    ik_model::Map,
    ik_oidc,
    ik_store::UserRow,
    ik_web::{InRealm, Query, Web},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, ops::Deref, sync::Arc};

/// Where the application is.
const APP: &str = "http://app.test/cb";

/// The realm `r` with the user `ada`, whose password is `pw`.
pub struct Site(TestServer);

impl Deref for Site {
    type Target = TestServer;

    fn deref(&self) -> &TestServer {
        &self.0
    }
}

/// A flow for browsers. Each row says what is needed, what it is, and its settings: `["R", "auth-cookie"]`,
/// `["C", ["R", "conditional-client", {..}], ["R", "deny-access-authenticator"]]`.
pub fn flow(rows: &Value) -> Value {
    fn add(alias: &str, rows: &[Value], flows: &mut Vec<Value>, configs: &mut Vec<Value>) {
        let mut executions = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            let requirement = match row[0].as_str().unwrap() {
                "R" => "REQUIRED",
                "A" => "ALTERNATIVE",
                "C" => "CONDITIONAL",
                _ => "DISABLED",
            };
            let mut execution = json!({"requirement": requirement, "priority": at, "userSetupAllowed": false});
            let below = format!("{alias}-{at}");
            if let Some(name) = row[1].as_str() {
                execution["authenticator"] = json!(name);
                execution["authenticatorFlow"] = json!(false);
                if let Some(config) = row.get(2) {
                    execution["authenticatorConfig"] = json!(below);
                    configs.push(json!({"alias": below, "config": config}));
                }
            } else {
                execution["authenticatorFlow"] = json!(true);
                execution["flowAlias"] = json!(below);
                add(&below, &row.as_array().unwrap()[1..], flows, configs);
            }
            executions.push(execution);
        }
        flows.push(json!({
            "alias": alias, "providerId": "basic-flow", "topLevel": alias == "mine", "builtIn": false,
            "authenticationExecutions": executions,
        }));
    }
    let (mut flows, mut configs) = (Vec::new(), Vec::new());
    add("mine", rows.as_array().unwrap(), &mut flows, &mut configs);
    json!({"authenticationFlows": flows, "authenticatorConfig": configs, "browserFlow": "mine"})
}

/// Joins the parts of a realm. What comes later counts.
pub fn all<const N: usize>(parts: [Value; N]) -> Value {
    Value::Object(parts.into_iter().flat_map(|part| part.as_object().unwrap().clone()).collect())
}

/// Somebody with the password `pw`.
pub fn person(name: &str, more: Value) -> Value {
    let usual = json!({
        "username": name, "enabled": true, "email": format!("{name}@x.test"), "firstName": name, "lastName": "Test",
        "credentials": [{"type": "password", "value": "pw"}],
    });
    all([usual, more])
}

fn protocols() -> Protocols {
    Protocols::new(&[ik_oidc::protocol()])
}

/// Goes to the provider `far`, which is made up: see [`come_back`].
async fn leave(State(web): State<Web>, InRealm { realm, call }: InRealm, Query(params): Query) -> Response {
    let key = params.get(ik_login::KEY).unwrap_or_default();
    match ik_login::depart(&web, &call, &realm, &protocols(), key, "far").await {
        Ok(mut turn) => {
            let address = format!("http://far.test/login?state={}", turn.keep().await.unwrap());
            (StatusCode::FOUND, [(LOCATION, address)]).into_response()
        }
        Err(page) => *page,
    }
}

/// Where that provider sends browsers back to. The address says whom it knows, by an `id`. All other parameters are fields
/// of the profile. It knows whose the address is, unless it says `unproven`.
async fn come_back(State(web): State<Web>, InRealm { realm, call }: InRealm, Query(params): Query) -> Response {
    let key = params.get("state").unwrap_or_default();
    let turn = match ik_login::arrive(&web, &call, &realm, &protocols(), key).await {
        Ok(turn) => turn,
        Err(page) => return *page,
    };
    let name = params.get("id").unwrap_or_default().to_owned();
    let provider =
        ProviderLogin { alias: "far".to_owned(), username: name.clone(), session: None, notes: Map::default() };
    let known = web.store.get().await.unwrap().identity(&realm.id, "far", &name).await.unwrap();
    if let Some(known) = known {
        let user = web.store.get().await.unwrap().user(&realm.id, &known.user).await.unwrap().unwrap();
        return turn.confirmed(user, provider).await;
    }
    let fields = params.iter().filter(|(name, _)| !["state", "id", "unproven"].contains(name));
    let identity = Identity {
        provider: "far".to_owned(),
        subject: name.clone(),
        username: name,
        fields: fields.map(|(name, value)| (name.to_owned(), vec![value.to_owned()])).collect(),
        owns_email: params.get("unproven").is_none(),
        ..Identity::default()
    };
    turn.introduced(identity, provider).await
}

impl Site {
    /// With changes of the realm.
    pub async fn new(changes: Value) -> Self {
        // Whichever test comes first does it for all.
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| ironkeep::install(vec![sequent_theme::EXTENSION, sequent_links::EXTENSION]));
        let far = Router::new()
            .route("/realms/{realm}/broker/far/login", get(leave))
            .route("/realms/{realm}/broker/far/endpoint", get(come_back));
        let ours = sequent_links::EXTENSION.routes.unwrap()();
        let router = far.merge(ours).merge(ik_oidc::router()).merge(ik_login::router(protocols()));
        let server = TestServer::new(router).await;
        let realm = json!({
            "realm": "r", "enabled": true, "sslRequired": "none", "eventsEnabled": true,
            "users": [person("ada", json!({}))],
            "clients": [{"clientId": "app", "publicClient": true, "redirectUris": [APP]}],
        });
        server.create(all([realm, changes])).await;
        Self(server)
    }

    pub async fn realm(&self) -> Arc<Realm> {
        self.load("r").await
    }

    pub async fn user(&self, name: &str) -> UserRow {
        let (realm, conn) = (self.realm().await, self.store.get().await.unwrap());
        self.find_user(&conn, &realm, name).await.unwrap().unwrap()
    }

    /// The ids of the accounts at the provider that somebody can log in with.
    pub async fn accounts(&self, name: &str) -> Vec<String> {
        let user = self.user(name).await;
        let links = self.store.get().await.unwrap().identities(&[user.id]).await.unwrap();
        links.into_iter().map(|link| link.subject).collect()
    }

    pub fn browser(&self) -> Browser<'_> {
        Browser { site: self, cookies: BTreeMap::new() }
    }
}

/// Asks for pages as our interface does, and gets their descriptions.
pub struct Browser<'a> {
    site: &'a Site,
    cookies: BTreeMap<String, String>,
}

/// What a browser ends up with.
#[derive(Debug)]
pub struct Shown {
    pub status: u16,
    /// The last one, with those of others.
    pub address: String,
    pub page: Value,
}

impl Shown {
    pub fn kind(&self) -> &str {
        self.page["kind"].as_str().unwrap_or_default()
    }

    /// The first message of the page.
    pub fn message(&self) -> &str {
        self.page["messages"][0]["text"].as_str().unwrap_or_default()
    }

    /// What everybody can see of the key in the address of the page: its length and what comes after it.
    pub fn key(&self) -> (usize, Option<String>) {
        let url = reqwest::Url::parse(self.page["resumeHref"].as_str().unwrap()).unwrap();
        let (_, key) = url.query_pairs().find(|(name, _)| name == ik_login::KEY).unwrap();
        let (name, number) = key.split_once('.').map_or((&*key, None), |(name, number)| (name, Some(number)));
        (name.len(), number.map(str::to_owned))
    }

    /// Whether the browser is back at the application, with a code.
    pub fn is_in(&self) -> bool {
        self.address.starts_with(APP) && self.address.contains("code=")
    }
}

impl Browser<'_> {
    pub async fn start(&mut self) -> Shown {
        let query = format!("client_id=app&response_type=code&scope=openid&state=s&redirect_uri={APP}");
        let address = self.site.at(&format!("/realms/r/protocol/openid-connect/auth?{query}"));
        self.follow(self.site.http.get(&address), &address).await
    }

    pub async fn get(&mut self, address: &str) -> Shown {
        self.follow(self.site.http.get(address), address).await
    }

    /// Begins a login, goes to the provider and comes back as the account that `query` describes.
    pub async fn arrive(&mut self, query: &str) -> Shown {
        let page = self.start().await;
        let provider = page.page["providers"][0]["href"].as_str().unwrap_or_else(|| panic!("no provider: {page:?}"));
        let away = self.get(provider).await;
        let (_, state) = away.address.split_once("state=").unwrap_or_else(|| panic!("not away: {away:?}"));
        let address = self.site.at(&format!("/realms/r/broker/far/endpoint?state={state}&{query}"));
        self.get(&address).await
    }

    /// Answers a page with a form.
    pub async fn answer(&mut self, shown: &Shown, fields: &[(&str, &str)]) -> Shown {
        let address = shown.page["form"]["action"].as_str().unwrap_or_else(|| panic!("no form: {shown:?}"));
        self.follow(self.site.http.post(address).form(fields), address).await
    }

    async fn follow(&mut self, mut request: reqwest::RequestBuilder, address: &str) -> Shown {
        let mut address = address.to_owned();
        for _ in 0..8 {
            let cookies: Vec<_> = self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect();
            request = request.header("accept", "application/ironkeep+json").header("cookie", cookies.join("; "));
            let answer = request.send().await.unwrap();
            let (status, headers) = (answer.status().as_u16(), answer.headers().clone());
            for cookie in headers.get_all("set-cookie") {
                let (name, value) = cookie.to_str().unwrap().split(';').next().unwrap().split_once('=').unwrap();
                self.cookies.insert(name.to_owned(), value.to_owned());
            }
            let page: Value = serde_json::from_str(&answer.text().await.unwrap()).unwrap_or_default();
            let next = headers.get("location").map(|next| next.to_str().unwrap().to_owned());
            let next = next.or_else(|| page["href"].as_str().filter(|_| page["kind"] == "redirect").map(str::to_owned));
            match next {
                Some(next) if next.starts_with(&self.site.url) => {
                    request = self.site.http.get(&next);
                    address = next;
                }
                Some(address) => return Shown { status, address, page },
                None => return Shown { status, address, page },
            }
        }
        panic!("too many redirects, the last one to {address}");
    }
}
