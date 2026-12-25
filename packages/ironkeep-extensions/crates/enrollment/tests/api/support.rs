// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The realm of an election event with voters in its census, and a stand-in for the platform that decides about them.

use axum::{
    Json, Router,
    extract::Path,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use futures_util::future::BoxFuture;
use ik_testkit::{TestMail, TestServer};
use ironkeep::{
    ik_core::Realm,
    ik_login::{self, Protocols},
    ik_oidc,
    ik_store::{Page, UserFilter, UserRow},
    ik_web::Web,
};
use sequent_common::service::Account;
use sequent_enrollment::census::install_platform;
use sequent_messaging::{Post, codes::Refusal};
use sequent_otp::send::{Message, NotSent, Sender, Sent, Target, install_sender};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Deref,
    sync::{Arc, LazyLock, Mutex, Once},
};
use tokio::sync::Barrier;

/// Where the application is.
const APP: &str = "http://app.test/cb";
const TENANT: &str = "11111111-2222-4333-8444-555555555555";
const EVENT: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
/// The attribute that says that a voter is enrolled.
pub const VALIDATED: &str = "sequent.read-only.id-card-number-validated";
pub const PHONE: &str = "sequent.read-only.mobile-number";
/// How somebody wants to register: `email`, a number, or both.
pub const WAYS: &str = "emailAndOrMobile";
/// Fits the policy of the realm.
pub const PASSWORD: &str = "Correct-horse-7";

/// What the platform is asked, and what it says. Each test has one of its own, by the name of the applicant.
#[derive(Default)]
struct Office {
    decisions: HashMap<String, (u16, Value)>,
    /// The status for rejections because of an address.
    late: HashMap<String, u16>,
    /// Applications that get their answers at the same moment.
    together: HashMap<String, Arc<Barrier>>,
    asked: Vec<Value>,
}

static OFFICE: LazyLock<Mutex<Office>> = LazyLock::new(Mutex::default);

/// Keeps the codes: the contact and the code.
struct Outbox(Mutex<Vec<(String, String)>>);

static OUTBOX: Outbox = Outbox(Mutex::new(Vec::new()));

impl Sender for Outbox {
    fn chosen(&self, _: Post<'_>, _: &UserRow) -> Result<Target, Refusal> {
        Err(Refusal::NoContact)
    }

    fn send<'a>(&'a self, _: &'a Web, _: &'a Realm, message: &'a Message) -> BoxFuture<'a, Result<Vec<Sent>, NotSent>> {
        Box::pin(async {
            let sent = (message.target.to.clone(), message.proof.secret.expose().to_owned());
            self.0.lock().unwrap().push(sent);
            Ok(Vec::new())
        })
    }
}

/// The codes that went to a contact.
pub fn codes(contact: &str) -> Vec<String> {
    let sent = OUTBOX.0.lock().unwrap();
    sent.iter().filter(|(to, _)| to == contact).map(|(_, code)| code.clone()).collect()
}

fn token(tenant: &str) -> String {
    format!("token-of-{tenant}")
}

async fn verify(headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let who = body["applicant_data"]["lastName"].as_str().unwrap_or_default().to_owned();
    let others = OFFICE.lock().unwrap().together.get(&who).cloned();
    if let Some(others) = others {
        others.wait().await;
    }
    let mut office = OFFICE.lock().unwrap();
    let is_known = headers.get("authorization").is_some_and(|given| *given == format!("Bearer {}", token(TENANT)));
    if !is_known {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    office.asked.push(body);
    let (status, answer) = office.decisions.get(&who).cloned().unwrap_or((500, json!({"message": "no decision"})));
    (StatusCode::from_u16(status).unwrap(), Json(answer)).into_response()
}

async fn reject(Json(body): Json<Value>) -> StatusCode {
    let mut office = OFFICE.lock().unwrap();
    let status = office.late.get(body["application_id"].as_str().unwrap()).copied().unwrap_or(500);
    office.asked.push(body);
    StatusCode::from_u16(status).unwrap()
}

/// Starts the stand-in for the service with the applications, and for the server with its account. It outlives the
/// runtime of the test that comes first.
fn open_office() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let tokens = |Path(realm): Path<String>| async move {
        let tenant = realm.strip_prefix("tenant-").unwrap().to_owned();
        Json(json!({"access_token": token(&tenant), "expires_in": 300}))
    };
    let router = Router::new()
        .route("/realms/{realm}/protocol/openid-connect/token", post(tokens))
        .route("/verify-application", post(verify))
        .route("/reject-application-email-in-use", post(reject));
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, router).await.unwrap();
        });
    });
    let account =
        Account { base: format!("http://{address}"), client_id: "service".to_owned(), secret: "secret".into() };
    assert!(install_platform(address, account));
}

/// What the platform says about the applicant with this last name. `more` is what differs from a rejection.
pub fn decide(last_name: &str, more: Value) {
    let mut answer = json!({
        "user_id": null, "application_id": "3f0c1c52-0000-4000-8000-000000000001", "application_status": "REJECTED",
        "application_type": "AUTOMATIC", "mismatches": null, "fields_match": null, "attributes_unset": null,
        "rejection_reason": null, "rejection_message": null,
    });
    join(&mut answer, more);
    OFFICE.lock().unwrap().decisions.insert(last_name.to_owned(), (200, answer));
}

/// The platform answers to the applicants with this last name only when so many of them have asked.
pub fn decide_together(last_name: &str, count: usize) {
    OFFICE.lock().unwrap().together.insert(last_name.to_owned(), Arc::new(Barrier::new(count)));
}

/// The status with which the platform answers to a rejection of this application.
pub fn when_address_is_taken(application: &str, status: u16) {
    OFFICE.lock().unwrap().late.insert(application.to_owned(), status);
}

/// What the platform was asked about the applicant with this last name.
pub fn asked(last_name: &str) -> Vec<Value> {
    let office = OFFICE.lock().unwrap();
    office.asked.iter().filter(|body| body["applicant_data"]["lastName"] == last_name).cloned().collect()
}

/// The rejections of an application because of an address.
pub fn asked_to_reject(application: &str) -> usize {
    let office = OFFICE.lock().unwrap();
    office.asked.iter().filter(|body| body["session_id"].is_string() && body["application_id"] == application).count()
}

fn join(all: &mut Value, more: Value) {
    let Value::Object(more) = more else { panic!("not an object") };
    all.as_object_mut().unwrap().extend(more);
}

/// The realm of the election event.
pub struct Site {
    server: TestServer,
    pub realm: String,
    pub mail: TestMail,
}

impl Deref for Site {
    type Target = TestServer;

    fn deref(&self) -> &TestServer {
        &self.server
    }
}

/// Somebody in the census: nobody has enrolled them yet, so there is neither an address nor a password.
pub fn listed(username: &str, last_name: &str) -> Value {
    json!({
        "username": username, "enabled": true, "firstName": "Eve", "lastName": last_name,
        "attributes": {"dateOfBirth": ["1980-02-03"], "embassy": ["Synthetic Post"]},
    })
}

/// Settings of the steps that differ from the usual ones, and what else is in the realm.
#[derive(Default)]
pub struct Steps {
    pub form: Value,
    pub code: Value,
    pub lookup: Value,
    /// Parts of the form in front of ours, and behind it.
    pub before: &'static [&'static str],
    pub after: &'static [&'static str],
    /// Attributes of the realm.
    pub realm: Value,
    /// The required actions of the realm.
    pub actions: Value,
    /// What the profile says about attributes, by their names. It gets those that it does not have.
    pub profile: Value,
    /// After the form, voters who are enrolled already see that, and nothing else.
    pub knows_enrolled: bool,
    /// Nobody enrolls: after the form there is only the code.
    pub is_login: bool,
}

fn with(mut usual: Value, more: Value) -> Value {
    if !more.is_null() {
        join(&mut usual, more);
    }
    usual
}

impl Site {
    pub async fn new(voters: Value, steps: Steps) -> Self {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            ironkeep::install(vec![
                sequent_messaging::EXTENSION,
                sequent_otp::EXTENSION,
                sequent_conditions::EXTENSION,
                sequent_enrollment::EXTENSION,
                sequent_enrollment::form::EXTENSION,
                sequent_theme::EXTENSION,
            ]);
            install_sender(&OUTBOX);
            open_office();
        });
        let logins = ik_login::router(Protocols::new(&[ik_oidc::protocol()]));
        let (server, mail) = (TestServer::new(ik_oidc::router().merge(logins)).await, TestMail::start().await);
        let realm = format!("tenant-{TENANT}-event-{EVENT}");
        let attribute = |name: &str| {
            json!({
                "name": name, "displayName": name, "multivalued": false,
                "permissions": {"view": ["admin", "user"], "edit": ["admin", "user"]},
            })
        };
        let mut hidden = attribute("username");
        join(&mut hidden, json!({"annotations": {"hidden": "true"}}));
        let mut address = attribute("email");
        join(&mut address, json!({"validations": {"email": {}}, "required": {"roles": ["user"]}}));
        let mut status = attribute(VALIDATED);
        join(&mut status, json!({"permissions": {"view": ["admin"], "edit": ["admin"]}}));
        let mut ways = attribute(WAYS);
        join(
            &mut ways,
            json!({
                "multivalued": true, "validations": {"options": {"options": [PHONE, "email"]}},
                "annotations": {"inputType": "multiselect-checkboxes", "default": ["email"]},
            }),
        );
        let mut attributes = vec![
            hidden,
            address,
            attribute("firstName"),
            attribute("lastName"),
            attribute("dateOfBirth"),
            attribute("embassy"),
            attribute(PHONE),
            status,
            ways,
        ];
        for (name, more) in steps.profile.as_object().into_iter().flatten() {
            let place = attributes.iter().position(|known| known["name"] == *name).unwrap_or_else(|| {
                attributes.push(attribute(name));
                attributes.len() - 1
            });
            join(&mut attributes[place], more.clone());
        }
        let profile = json!({ "attributes": attributes });
        let form = with(json!({"user-status": VALIDATED}), steps.form);
        let code = with(
            json!({"messageCourierAttribute": "EMAIL", "deferredUserAttribute": "true", "ttl": "300", "length": "6"}),
            steps.code,
        );
        let lookup = with(
            json!({
                "search-attributes": "firstName,lastName,dateOfBirth", "unset-attributes": VALIDATED,
                "update-attributes": "email,embassy", "auto-login": "false", "auto-2fa": "true",
                "messageCourierAttribute": "EMAIL", "no-matching-voter-policy": "REJECT",
            }),
            steps.lookup,
        );
        let step = |at: usize, name: &str| json!({"requirement": "REQUIRED", "priority": at, "authenticator": name, "authenticatorFlow": false, "authenticatorConfig": name});
        let below = json!({"requirement": "REQUIRED", "priority": 0, "authenticator": "registration-page-form", "authenticatorFlow": true, "flowAlias": "fields"});
        let flow = |alias: &str, kind: &str, is_top: bool, steps: Vec<Value>| {
            json!({
                "alias": alias, "providerId": kind, "topLevel": is_top, "builtIn": false,
                "authenticationExecutions": steps,
            })
        };
        let config = |alias: &str, config: Value| json!({"alias": alias, "config": config});
        let parts = steps.before.iter().chain(&["deferred-registration-user-creation"]).chain(steps.after);
        let parts = parts.enumerate().map(|(at, name)| match *name {
            name @ "deferred-registration-user-creation" => step(at, name),
            name => {
                json!({"requirement": "REQUIRED", "priority": at, "authenticator": name, "authenticatorFlow": false})
            }
        });
        let mut all = vec![below];
        if steps.knows_enrolled {
            all.push(json!({"requirement": "CONDITIONAL", "priority": 1, "authenticatorFlow": true, "flowAlias": "enrolled"}));
        }
        all.push(step(2, "message-otp-authenticator"));
        if !steps.is_login {
            all.push(step(3, "lookup-and-update-user"));
        }
        let finish = json!({"requirement": "REQUIRED", "priority": 1, "authenticator": "show-finish-and-restart-flow", "authenticatorFlow": false});
        let enrolled = json!({"conditional-auth-note-key": VALIDATED, "conditional-auth-note-value": "VERIFIED"});
        server
            .create(json!({
                "realm": realm, "displayName": "Synthetic Election", "attributes": steps.realm, "enabled": true, "sslRequired": "none",
                "eventsEnabled": true, "registrationAllowed": true, "duplicateEmailsAllowed": false,
                "passwordPolicy": "length(8) and digits(1)", "smtpServer": mail.settings(), "users": voters,
                "clients": [
                    {"clientId": "app", "publicClient": true, "redirectUris": [APP]},
                    {"clientId": "voting-portal", "publicClient": true, "rootUrl": "https://vote.example.org"},
                ],
                "authenticationFlows": [
                    flow("enroll", "basic-flow", true, all),
                    flow("fields", "form-flow", false, parts.collect()),
                    flow("enrolled", "basic-flow", false, vec![step(0, "conditional-auth-note"), finish]),
                ],
                "authenticatorConfig": [
                    config("deferred-registration-user-creation", form),
                    config("message-otp-authenticator", code),
                    config("lookup-and-update-user", lookup),
                    config("conditional-auth-note", enrolled),
                ],
                "registrationFlow": "enroll", "requiredActions": steps.actions,
                "components": {"org.keycloak.userprofile.UserProfileProvider": [{
                    "providerId": "declarative-user-profile",
                    "config": {"kc.user.profile.config": [profile.to_string()]},
                }]},
            }))
            .await;
        Self { server, realm, mail }
    }

    pub async fn user(&self, name: &str) -> UserRow {
        let (realm, conn) = (self.load(&self.realm).await, self.store.get().await.unwrap());
        self.find_user(&conn, &realm, name).await.unwrap().unwrap()
    }

    /// The names of all accounts.
    pub async fn accounts(&self) -> Vec<String> {
        let (realm, conn) = (self.load(&self.realm).await, self.store.get().await.unwrap());
        let users = conn.users(&realm.id, &UserFilter::default(), Page::ALL).await.unwrap();
        users.into_iter().map(|user| user.username).collect()
    }

    /// The types of the credentials that somebody has.
    pub async fn credentials(&self, name: &str) -> Vec<String> {
        let user = self.user(name).await;
        let rows = self.store.get().await.unwrap().credentials(&user.id).await.unwrap();
        let mut kinds: Vec<_> = rows.into_iter().map(|row| row.kind).collect();
        kinds.sort();
        kinds
    }

    /// What was written down since the last time: the type, or the type and the error, and the details.
    pub async fn events(&self) -> Vec<(String, Value)> {
        self.flush_events().await;
        let (realm, conn) = (self.load(&self.realm).await, self.store.get().await.unwrap());
        let events = conn.events(&realm.id, &Default::default(), Page::ALL).await.unwrap();
        conn.delete_events(&realm.id, None).await.unwrap();
        // The newest one comes first.
        let events = events.into_iter().rev().map(|event| {
            let name = event.error.map_or(event.kind.clone(), |error| format!("{} {error}", event.kind));
            (name, json!(event.details.as_ref().map(|details| &details.0)))
        });
        events.collect()
    }

    pub fn browser(&self) -> Browser<'_> {
        Browser { site: self, cookies: BTreeMap::new() }
    }

    /// Fills in the form and types the code. Gives the page after it.
    pub async fn enroll(&self, fields: &[(&str, &str)]) -> (Browser<'_>, Shown) {
        let mut browser = self.browser();
        let page = browser.open("registrations").await;
        let page = browser.answer(&page, fields).await;
        assert_eq!(page.kind(), "code", "{page:?}");
        let address = fields.iter().find(|(name, _)| *name == "email").unwrap().1;
        let page = browser.answer(&page, &[("code", codes(address).last().unwrap())]).await;
        (browser, page)
    }
}

/// What somebody types. The address and the last name belong to one test only.
pub fn typed<'a>(last_name: &'a str, email: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![
        ("firstName", "Eve"),
        ("lastName", last_name),
        ("dateOfBirth", "1980-02-03"),
        ("embassy", "Synthetic Post"),
        ("email", email),
        ("password", PASSWORD),
        ("password-confirm", PASSWORD),
    ]
}

/// Asks for pages as our interface does, and gets their descriptions.
pub struct Browser<'a> {
    site: &'a Site,
    cookies: BTreeMap<String, String>,
}

/// What a browser ends up with.
#[derive(Debug)]
pub struct Shown {
    /// The last one, with those of others.
    pub address: String,
    pub status: u16,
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

    pub fn names(&self) -> Vec<&str> {
        let fields = self.page["form"]["fields"].as_array().into_iter().flatten();
        fields.filter_map(|item| item["name"].as_str()).collect()
    }

    /// One field of the form. Nothing, if there is none with this name.
    pub fn field(&self, name: &str) -> &Value {
        let fields = self.page["form"]["fields"].as_array().into_iter().flatten();
        fields.into_iter().find(|item| item["name"] == name).unwrap_or(&Value::Null)
    }

    /// The remarks about the fields.
    pub fn errors(&self) -> Vec<&str> {
        let fields = self.page["form"]["fields"].as_array().into_iter().flatten();
        fields.filter_map(|item| item["error"].as_str()).collect()
    }

    /// The page without what is new each time, to compare it with another one.
    pub fn text(&self) -> String {
        let mut page = self.page.clone();
        page["form"]["action"] = Value::Null;
        page.to_string()
    }
}

impl Browser<'_> {
    /// Begins a login (`auth`), or an enrollment (`registrations`).
    pub async fn open(&mut self, what: &str) -> Shown {
        self.open_with(what, "").await
    }

    /// The same with more parameters: `&name=value`.
    pub async fn open_with(&mut self, what: &str, more: &str) -> Shown {
        let query = format!("client_id=app&response_type=code&scope=openid&state=s&redirect_uri={APP}{more}");
        let address = self.site.at(&format!("/realms/{}/protocol/openid-connect/{what}?{query}", self.site.realm));
        self.follow(self.site.http.get(&address), &address).await
    }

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
                Some(address) => return Shown { address, status, page },
                None => return Shown { address, status, page },
            }
        }
        panic!("too many redirects, the last one to {address}");
    }
}
