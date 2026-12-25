// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A realm in which people log in with browsers.

use ik_testkit::TestServer;
use ironkeep::{
    ik_core::Realm,
    ik_login::{self, Protocols},
    ik_oidc,
    ik_store::UserRow,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, ops::Deref, sync::Arc};

/// Where the application is.
const APP: &str = "http://app.test/cb";

/// A realm, `r` if nobody says something else, with the user `ada`, whose password is `pw`.
pub struct Site {
    server: TestServer,
    name: String,
}

impl Deref for Site {
    type Target = TestServer;

    fn deref(&self) -> &TestServer {
        &self.server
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

/// The step that asks for the name and the password.
pub fn password() -> Value {
    json!(["R", "auth-username-password-form"])
}

/// Refuses the login if the condition holds.
pub fn deny_if(condition: &str, settings: Value) -> Value {
    json!(["C", ["R", condition, settings], ["R", "deny-access-authenticator"]])
}

impl Site {
    /// `user` is what is special about ada, `realm` about the realm.
    pub async fn new(rows: &Value, user: Value, realm: Value) -> Self {
        // Whichever test comes first does it for all.
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            ironkeep::install(vec![
                sequent_messaging::EXTENSION,
                sequent_otp::EXTENSION,
                sequent_links::EXTENSION,
                sequent_conditions::EXTENSION,
            ]);
        });
        let modules = sequent_conditions::EXTENSION.routes.map(|routes| routes()).unwrap_or_default();
        let logins = ik_login::router(Protocols::new(&[ik_oidc::protocol()]));
        let server = TestServer::new(ik_oidc::router().merge(logins).merge(modules)).await;
        let mut ada = json!({
            "username": "ada", "enabled": true, "email": "ada@x.test", "firstName": "Ada", "lastName": "Test",
            "credentials": [{"type": "password", "value": "pw"}],
        });
        join(&mut ada, user);
        let client = |name: &str| json!({"clientId": name, "publicClient": true, "redirectUris": [APP]});
        let mut all = json!({
            "realm": "r", "enabled": true, "sslRequired": "none", "eventsEnabled": true, "registrationAllowed": true,
            "users": [ada], "clients": [client("app"), client("kiosk")],
        });
        join(&mut all, flow(rows));
        join(&mut all, realm);
        let name = all["realm"].as_str().unwrap().to_owned();
        server.create(all).await;
        Self { server, name }
    }

    pub async fn realm(&self) -> Arc<Realm> {
        self.load(&self.name).await
    }

    pub async fn ada(&self) -> UserRow {
        let (realm, conn) = (self.realm().await, self.store.get().await.unwrap());
        self.find_user(&conn, &realm, "ada").await.unwrap().unwrap()
    }

    /// What was written down since the last time: the type, or the error and its type, and the details.
    pub async fn events(&self) -> Vec<(String, Value)> {
        self.flush_events().await;
        let (realm, conn) = (self.realm().await, self.store.get().await.unwrap());
        let (filter, page) = (Default::default(), ironkeep::ik_store::Page::ALL);
        let events = conn.events(&realm.id, &filter, page).await.unwrap();
        conn.delete_events(&realm.id, None).await.unwrap();
        // The newest one comes first.
        let events = events.into_iter().rev().map(|event| {
            let name = event.error.map_or(event.kind.clone(), |error| format!("{} {error}", event.kind));
            (name, json!(event.details.as_ref().map(|details| &details.0)))
        });
        events.collect()
    }

    pub fn browser(&self) -> Browser<'_> {
        Browser { site: self, cookies: BTreeMap::new(), headers: Vec::new() }
    }

    /// Logs ada in with her password at this application, and gives what comes after that.
    pub async fn log_in(&self, client: &str) -> Shown {
        let mut browser = self.browser();
        let page = browser.start(client).await;
        browser.answer(&page, &[("username", "ada"), ("password", "pw")]).await
    }
}

fn join(all: &mut Value, more: Value) {
    let Value::Object(more) = more else { panic!("not an object") };
    all.as_object_mut().unwrap().extend(more);
}

/// Asks for pages as our interface does, and gets their descriptions.
pub struct Browser<'a> {
    site: &'a Site,
    cookies: BTreeMap<String, String>,
    pub headers: Vec<(&'static str, String)>,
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

    /// Whether the browser is back at the application, with a code.
    pub fn is_in(&self) -> bool {
        self.address.starts_with(APP) && self.address.contains("code=")
    }

    /// The first thing that is wrong with a field.
    pub fn error(&self) -> &str {
        let fields = self.page["form"]["fields"].as_array();
        fields.into_iter().flatten().find_map(|field| field["error"].as_str()).unwrap_or_default()
    }
}

impl Browser<'_> {
    pub async fn start(&mut self, client: &str) -> Shown {
        self.start_in(&self.site.name, client).await
    }

    /// The same in a realm with another name.
    pub async fn start_in(&mut self, realm: &str, client: &str) -> Shown {
        let query = format!("client_id={client}&response_type=code&scope=openid&redirect_uri={APP}");
        let address = self.site.at(&format!("/realms/{realm}/protocol/openid-connect/auth?{query}"));
        self.follow(self.site.http.get(&address), &address).await
    }

    /// Opens an address, such as that of a link.
    pub async fn open(&mut self, address: &str) -> Shown {
        self.follow(self.site.http.get(address), address).await
    }

    pub async fn answer(&mut self, shown: &Shown, fields: &[(&str, &str)]) -> Shown {
        let address = shown.page["form"]["action"].as_str().unwrap_or_else(|| panic!("no form: {shown:?}"));
        self.follow(self.site.http.post(address).form(fields), address).await
    }

    async fn follow(&mut self, mut request: reqwest::RequestBuilder, address: &str) -> Shown {
        let mut address = address.to_owned();
        for _ in 0..8 {
            let cookies: Vec<_> = self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect();
            for (name, value) in &self.headers {
                request = request.header(*name, value);
            }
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
