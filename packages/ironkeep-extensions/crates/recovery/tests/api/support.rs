// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A realm in which people log in with browsers and programs.

use ik_testkit::TestServer;
use ironkeep::{
    ik_core::Realm,
    ik_crypto::Secret,
    ik_login::{self, Protocols},
    ik_oidc,
    ik_store::UserRow,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, ops::Deref, sync::Arc};

/// Where the application is.
const APP: &str = "http://app.test/cb";

/// The realm `r`, unless a test wants another name for it.
pub struct Site(TestServer, String);

impl Deref for Site {
    type Target = TestServer;

    fn deref(&self) -> &TestServer {
        &self.0
    }
}

/// A flow. Each row says what is needed, what it is, and its settings: `["R", "auth-cookie"]`,
/// `["C", ["R", "conditional-client", {..}], ["R", "deny-access-authenticator"]]`.
fn flow(rows: &Value) -> Value {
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
    json!({"authenticationFlows": flows, "authenticatorConfig": configs})
}

/// Somebody whose password is `pw`, with what is special about them.
pub fn person(name: &str, more: Value) -> Value {
    let mut person = json!({
        "username": name, "enabled": true, "email": format!("{name}@x.test"), "firstName": name, "lastName": "Test",
        "credentials": [{"type": "password", "value": "pw"}],
    });
    join(&mut person, more);
    person
}

impl Site {
    /// With one step in the flow of this kind, such as `browserFlow`.
    pub async fn with_step(kind: &str, step: Value, people: &[Value]) -> Self {
        Self::with_step_and(kind, step, people, json!({})).await
    }

    /// The same, with more settings of the realm.
    pub async fn with_step_and(kind: &str, step: Value, people: &[Value], more: Value) -> Self {
        let mut flows = flow(&json!([step]));
        flows[kind] = json!("mine");
        join(&mut flows, more);
        Self::new(people, flows).await
    }

    pub async fn new(people: &[Value], more: Value) -> Self {
        // Whichever test comes first does it for all.
        static ONCE: std::sync::Once = std::sync::Once::new();
        let ours = [sequent_recovery::EXTENSION, sequent_enrollment::form::EXTENSION, sequent_theme::EXTENSION];
        ONCE.call_once(|| ironkeep::install(ours.into()));
        let logins = ik_login::router(Protocols::new(&[ik_oidc::protocol()]));
        let server = TestServer::new(ik_oidc::router().merge(logins)).await;
        let client = json!({
            "clientId": "app", "publicClient": true, "directAccessGrantsEnabled": true, "redirectUris": [APP],
        });
        let mut all = json!({
            "realm": "r", "enabled": true, "sslRequired": "none", "eventsEnabled": true, "resetPasswordAllowed": true,
            "bruteForceProtected": true, "failureFactor": 3, "quickLoginCheckMilliSeconds": 0, "users": people, "clients": [client],
        });
        join(&mut all, more);
        let name = all["realm"].as_str().unwrap().to_owned();
        server.create(all).await;
        Self(server, name)
    }

    pub async fn realm(&self) -> Arc<Realm> {
        self.load(&self.1).await
    }

    pub async fn user(&self, name: &str) -> UserRow {
        let (realm, conn) = (self.realm().await, self.store.get().await.unwrap());
        self.find_user(&conn, &realm, name).await.unwrap().unwrap()
    }

    /// Whether this is the password of somebody, without counting a failure.
    pub async fn is_password(&self, name: &str, password: &str) -> bool {
        let (realm, user) = (self.realm().await, self.user(name).await);
        self.compare_password_uncounted(&realm, &user, &Secret::new(password)).await.unwrap()
    }

    /// How many failures count for somebody.
    pub async fn failures(&self, name: &str) -> i64 {
        let user = self.user(name).await;
        // They count after the answer.
        self.settle_failures(&user.id).await.unwrap();
        self.database
            .number(&format!(
                "select coalesce(sum(failures), 0)::int8 from login_failures where user_id = '{}'",
                user.id
            ))
            .await
    }

    /// What was written down since the last time: the type, or the error and its type.
    pub async fn events(&self) -> Vec<String> {
        self.flush_events().await;
        let (realm, conn) = (self.realm().await, self.store.get().await.unwrap());
        let (filter, page) = (Default::default(), ironkeep::ik_store::Page::ALL);
        let events = conn.events(&realm.id, &filter, page).await.unwrap();
        conn.delete_events(&realm.id, None).await.unwrap();
        // The newest one comes first.
        let name = |event: ironkeep::ik_store::EventRow| match event.error {
            Some(error) => format!("{} {error}", event.kind),
            None => event.kind,
        };
        events.into_iter().rev().map(name).collect()
    }

    pub fn browser(&self) -> Browser<'_> {
        Browser { site: self, cookies: BTreeMap::new() }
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

    /// The page without what belongs to one login only.
    pub fn look(&self) -> Value {
        let mut page = self.page.clone();
        page["resumeHref"] = Value::Null;
        if let Some(form) = page["form"].as_object_mut() {
            form.remove("action");
        }
        for link in page["links"].as_array_mut().into_iter().flatten() {
            link["href"] = Value::Null;
        }
        page
    }

    /// The names of the fields.
    pub fn fields(&self) -> Vec<&str> {
        self.page["form"]["fields"].as_array().unwrap().iter().map(|field| field["name"].as_str().unwrap()).collect()
    }

    /// The address of a link by what it is for.
    pub fn link(&self, rel: &str) -> &str {
        let link = self.page["links"].as_array().unwrap().iter().find(|link| link["rel"] == rel);
        link.unwrap_or_else(|| panic!("no link {rel} on {}", self.page))["href"].as_str().unwrap()
    }

    /// The first message.
    pub fn message(&self) -> &str {
        self.page["messages"][0]["text"].as_str().unwrap_or_default()
    }

    /// The first thing that is wrong with a field.
    pub fn error(&self) -> &str {
        let fields = self.page["form"]["fields"].as_array();
        fields.into_iter().flatten().find_map(|field| field["error"].as_str()).unwrap_or_default()
    }
}

impl Browser<'_> {
    pub async fn start(&mut self) -> Shown {
        self.open("auth").await
    }

    /// Begins at another address of the protocol, such as `registrations`.
    pub async fn open(&mut self, what: &str) -> Shown {
        let query = format!("client_id=app&response_type=code&scope=openid&redirect_uri={APP}");
        let address = self.site.at(&format!("/realms/{}/protocol/openid-connect/{what}?{query}", self.site.1));
        self.go(&address).await
    }

    pub async fn go(&mut self, address: &str) -> Shown {
        self.follow(self.site.http.get(address), address).await
    }

    pub async fn answer(&mut self, shown: &Shown, fields: &[(&str, &str)]) -> Shown {
        let address = shown.page["form"]["action"].as_str().unwrap_or_else(|| panic!("no form: {shown:?}"));
        self.follow(self.site.http.post(address).form(fields), address).await
    }

    /// What a page may load, when a browser asks for the document.
    pub async fn policy(&self, shown: &Shown) -> String {
        let cookies: Vec<_> = self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect();
        let request =
            self.site.http.get(&shown.address).header("accept", "text/html").header("cookie", cookies.join("; "));
        let answer = request.send().await.unwrap();
        answer.headers()["content-security-policy"].to_str().unwrap().to_owned()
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
