// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Somebody of the staff asks for a link for a voter, and the voter opens it.

use super::support::{Shown, Site, password};
use axum::{Json, Router, extract::State, routing::post};
use http::{HeaderMap, StatusCode};
use ik_testkit::TestMail;
use ironkeep::ik_core::{profile::By, user::NewUser};
use sequent_conditions::Platform;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const EVENT: &str = "33f18502-a67c-4853-8333-a58630663559";
const REALM: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559";
const OTHER: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-44444444-0000-4000-8000-000000000004";
const INITIATION: &str = "11111111-0000-4000-8000-000000000001";
const PROOF: &str = "22222222-0000-4000-8000-000000000002";
const HOME: &str = "http://app.test/cb";
const VALIDATED: &str = "sequent.read-only.id-card-number-validated";

/// What the platform answers, and what it was asked.
struct Judge {
    status: StatusCode,
    asked: Vec<Value>,
}

type Shared = Arc<Mutex<Judge>>;

async fn judge(State(judge): State<Shared>, headers: HeaderMap, Json(question): Json<Value>) -> StatusCode {
    let mut judge = judge.lock().unwrap();
    judge.asked.push(question);
    // It would look at the token too. That one comes from the realm of the tenant.
    let token = headers["authorization"].to_str().unwrap();
    if token.starts_with("Bearer ey") { judge.status } else { StatusCode::UNAUTHORIZED }
}

struct Scene {
    site: Site,
    judge: Shared,
    mail: TestMail,
}

/// Somebody with these roles over the realm that they are in.
fn staff(name: &str, roles: &[&str]) -> Value {
    json!({"username": name, "enabled": true, "clientRoles": {"realm-management": roles}})
}

impl Scene {
    async fn new() -> Self {
        Self::with(json!({}), json!({}), None).await
    }

    /// With other settings of the links, changes of the realm, and an address for voters.
    async fn with(settings: Value, changes: Value, public: Option<&'static str>) -> Self {
        let judge = Arc::new(Mutex::new(Judge { status: StatusCode::NO_CONTENT, asked: Vec::new() }));
        let router = Router::new().route("/manual-verification-authority", post(self::judge)).with_state(judge.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        let mail = TestMail::start().await;
        let ada = json!({
            "username": "ada", "enabled": true, "email": "ada@x.test", "firstName": "Ada", "lastName": "Test",
            "requiredActions": ["VERIFY_EMAIL"], "credentials": [{"type": "password", "value": "pw"}],
        });
        let robot = json!({"username": "service-account-robot", "serviceAccountClientId": "robot", "enabled": true});
        let program = |name: &str| json!({"clientId": name, "secret": "secret", "serviceAccountsEnabled": true});
        let app = |name: &str| json!({"clientId": name, "publicClient": true, "redirectUris": [HOME]});
        let mut realm = json!({
            "realm": REALM, "smtpServer": mail.settings(),
            "clients": [app("app"), app("voting-portal"), program("robot")],
            "users": [ada, robot, staff("clerk", &["manage-users"]), staff("viewer", &["view-users"]),
                staff("chief", &["realm-admin"])],
        });
        realm.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        let rows = json!([password(), ["D", "manual-verification-config", settings]]);
        let site = Site::new(&rows, json!({}), realm).await;
        for name in [format!("tenant-{TENANT}"), OTHER.to_owned()] {
            let users = [staff("clerk", &["manage-users", "realm-admin"])];
            let realm = json!({"realm": name, "enabled": true, "sslRequired": "none", "clients": [program("platform")],
                "users": users});
            site.create(realm).await;
        }
        let url = site.url.clone();
        let platform = Platform::from_environment(move |name| match name {
            "HARVEST_DOMAIN" => Some(address.clone()),
            "KEYCLOAK_URL" => Some(url.clone()),
            "KEYCLOAK_CLIENT_ID" => Some("platform".into()),
            "KEYCLOAK_CLIENT_SECRET" => Some("secret".into()),
            "MANUAL_VERIFICATION_KEYCLOAK_PUBLIC_URL" => public.map(Into::into),
            _ => None,
        });
        assert!(platform.install(), "each test needs a process of its own");
        Self { site, judge, mail }
    }

    async fn token(&self, realm: &str, user: &str) -> String {
        self.site.login(realm, "admin-cli", user).await.access_token.unwrap()
    }

    /// Somebody of the first realm with one role over another realm.
    async fn master(&self, realm: &str, role: &str) -> String {
        let (master, conn) = (self.site.load("master").await, self.site.store.get().await.unwrap());
        let client = self.site.client(&master, &format!("{realm}-realm")).await.unwrap().unwrap();
        let role = conn.role_by_name(&master.id, Some(&client.id), role).await.unwrap().unwrap();
        let name = format!("{}-{}", role.name, realm);
        let user = NewUser { roles: vec![role.id], ..NewUser::new(&name, self.site.clock.millis()) };
        self.site.create_user(&master, By::Admin, None, user).await.unwrap();
        self.token("master", &name).await
    }

    async fn id(&self, realm: &str, user: &str) -> String {
        let (realm, conn) = (self.site.load(realm).await, self.site.store.get().await.unwrap());
        self.site.find_user(&conn, &realm, user).await.unwrap().unwrap().id
    }

    /// Asks for a link, with the headers of a verification.
    async fn ask(&self, token: Option<&str>, query: &[(&str, &str)]) -> (u16, Value) {
        self.ask_with(token, query, &[(INITIATION_HEADER, INITIATION), (PROOF_HEADER, PROOF)]).await
    }

    async fn ask_with(&self, token: Option<&str>, query: &[(&str, &str)], headers: &[(&str, &str)]) -> (u16, Value) {
        let query = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(query).finish();
        let address = self.site.at(&format!("/realms/{REALM}/manual-verification/generate-link?{query}"));
        let mut request = self.site.http.get(address);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let answer = request.send().await.unwrap();
        assert_eq!(answer.headers()["cache-control"], "no-store");
        (answer.status().as_u16(), answer.json().await.unwrap())
    }

    /// A link for ada, from the clerk of the realm.
    async fn link(&self) -> String {
        let (clerk, ada) = (self.token(REALM, "clerk").await, self.id(REALM, "ada").await);
        let (status, answer) = self.ask(Some(&clerk), &[("userId", &ada), ("redirectUri", HOME)]).await;
        assert_eq!(status, 200, "{answer}");
        self.judge.lock().unwrap().asked.clear();
        answer["link"].as_str().unwrap().to_owned()
    }

    fn asked(&self) -> Vec<Value> {
        std::mem::take(&mut self.judge.lock().unwrap().asked)
    }

    fn answer(&self, status: StatusCode) {
        self.judge.lock().unwrap().status = status;
    }

    /// Whether ada is as she was before anybody verified her.
    async fn is_untouched(&self) -> bool {
        let ada = self.site.ada().await;
        !ada.email_verified && ada.required_actions == ["VERIFY_EMAIL"] && !ada.attributes.0.contains_key(VALIDATED)
    }
}

const INITIATION_HEADER: &str = "X-Sequent-Verification-Initiation";
const PROOF_HEADER: &str = "X-Sequent-Verification-Proof";

fn question(voter: &str, phase: &str) -> Value {
    json!({"tenant_id": TENANT, "election_event_id": EVENT, "voter_id": voter, "phase": phase,
        "initiation_id": INITIATION, "proof": PROOF})
}

/// The link was refused: nobody is anywhere, and no form asks for anything.
#[track_caller]
fn assert_refused(shown: &Shown) {
    assert!(shown.status >= 400 && shown.kind() == "error" && !shown.is_in(), "{shown:?}");
}

#[tokio::test]
async fn anybody_may_ask_whether_the_endpoint_is_there() {
    let scene = Scene::new().await;
    let pong = scene.site.get(&format!("/realms/{REALM}/manual-verification/ping")).await;
    assert_eq!(pong, (200, json!({"answer": "pong"})));
}

#[tokio::test]
async fn only_who_manages_the_users_of_the_realm_gets_a_link() {
    let scene = Scene::new().await;
    let ada = scene.id(REALM, "ada").await;
    let tenant = format!("tenant-{TENANT}");
    let others = scene.site.login(REALM, "admin-cli", "clerk").await;
    let callers = [
        (None, 401),
        (Some("nonsense".to_owned()), 401),
        // Tokens of the clerk that are not for this.
        (others.refresh_token, 401),
        (others.id_token, 401),
        (Some(scene.token(REALM, "ada").await), 403),
        (Some(scene.token(REALM, "viewer").await), 403),
        // They may do everything, but in realms of their own.
        (Some(scene.token(&tenant, "clerk").await), 403),
        (Some(scene.token(OTHER, "clerk").await), 403),
        (Some(scene.master(OTHER, "manage-users").await), 403),
        (Some(scene.master(REALM, "view-users").await), 403),
        (Some(scene.master(REALM, "manage-users").await), 200),
        (Some(scene.token(REALM, "clerk").await), 200),
        (Some(scene.token(REALM, "chief").await), 200),
        (Some(scene.token("master", "admin").await), 200),
    ];
    for (at, (token, expected)) in callers.into_iter().enumerate() {
        let (status, answer) = scene.ask(token.as_deref(), &[("userId", &ada), ("redirectUri", HOME)]).await;
        assert_eq!(status, expected, "caller {at}: {answer}");
        let asked = scene.asked();
        let allowed = [question(&ada, "issue")];
        assert_eq!(asked, if expected == 200 { &allowed[..] } else { &[] }, "caller {at}");
        assert_eq!(answer["link"].is_string(), expected == 200, "caller {at}: {answer}");
    }
}

#[tokio::test]
async fn links_are_for_voters_and_for_addresses_of_their_application() {
    let scene = Scene::new().await;
    let (clerk, chief) = (scene.token(REALM, "clerk").await, scene.token(REALM, "chief").await);
    let ids =
        [scene.id(REALM, "ada").await, scene.id(REALM, "chief").await, scene.id(REALM, "service-account-robot").await];
    let [ada, boss, robot] = ids.each_ref().map(String::as_str);
    let stranger = scene.id(OTHER, "clerk").await;
    let table: [(&str, &[(&str, &str)], u16); 11] = [
        (&clerk, &[("userId", ada)], 200),
        (&clerk, &[("userId", ada), ("redirectUri", "https://elsewhere.test/")], 400),
        (&clerk, &[("userId", ada), ("redirectUri", "javascript:alert(1)")], 400),
        (&clerk, &[("userId", ada), ("redirectUri", "")], 200),
        // The address counts first, so it tells nothing about who exists.
        (&clerk, &[("userId", "nobody"), ("redirectUri", "https://elsewhere.test/")], 400),
        (&clerk, &[("userId", "nobody")], 404),
        (&clerk, &[], 404),
        (&clerk, &[("userId", &stranger)], 404),
        (&clerk, &[("userId", robot)], 404),
        // Whoever has the link is the user, and this one can do more than the clerk.
        (&clerk, &[("userId", boss)], 403),
        (&chief, &[("userId", boss)], 200),
    ];
    for (token, query, expected) in table {
        let (status, answer) = scene.ask(Some(token), query).await;
        assert_eq!(status, expected, "{query:?}: {answer}");
        assert_eq!(scene.asked().len(), usize::from(expected == 200), "{query:?}");
    }
}

#[tokio::test]
async fn the_platform_has_to_agree_with_a_link() {
    let scene = Scene::new().await;
    let (clerk, ada) = (scene.token(REALM, "clerk").await, scene.id(REALM, "ada").await);
    let query = [("userId", ada.as_str())];
    for status in [200, 302, 401, 403, 409, 500] {
        scene.answer(StatusCode::from_u16(status).unwrap());
        assert_eq!(scene.ask(Some(&clerk), &query).await.0, 403, "{status}");
    }
    scene.answer(StatusCode::NO_CONTENT);
    scene.asked();
    let table: [(&[(&str, &str)], u16); 5] = [
        (&[(INITIATION_HEADER, INITIATION)], 403),
        (&[(PROOF_HEADER, PROOF)], 403),
        (&[(INITIATION_HEADER, INITIATION), (PROOF_HEADER, "invalid")], 403),
        (&[(INITIATION_HEADER, ""), (PROOF_HEADER, "")], 403),
        (&[], 200),
    ];
    for (headers, expected) in table {
        assert_eq!(scene.ask_with(Some(&clerk), &query, headers).await.0, expected, "{headers:?}");
        let mut unbound = question(&ada, "issue");
        (unbound["initiation_id"], unbound["proof"]) = (Value::Null, Value::Null);
        let expected: &[Value] = if expected == 200 { &[unbound] } else { &[] };
        assert_eq!(scene.asked(), expected, "{headers:?}");
    }
}

#[tokio::test]
async fn a_verified_voter_chooses_a_password_and_is_in() {
    let settings = json!({"auto-2fa": "true", "messageCourierAttribute": "EMAIL"});
    let mut scene = Scene::with(settings, json!({}), None).await;
    let link = scene.link().await;
    scene.site.events().await;

    let mut browser = scene.site.browser();
    let page = browser.open(&link).await;
    assert_eq!((page.status, page.kind()), (200, "info"), "{page:?}");
    // A program that only looks at the link changes nothing.
    assert!(scene.asked().is_empty() && scene.is_untouched().await);

    let page = browser.answer(&page, &[]).await;
    assert!(page.page["form"]["fields"].to_string().contains("password-new"), "{page:?}");
    let ada = scene.site.ada().await;
    assert_eq!(scene.asked(), [question(&ada.id, "redeem")]);
    assert_eq!((ada.email_verified, &ada.attributes.0[VALIDATED]), (true, &vec!["VERIFIED".to_owned()]));
    assert_eq!(ada.required_actions, ["UPDATE_PASSWORD"]);
    let mail = scene.mail.next().await;
    assert!(mail.to.contains("ada@x.test"), "{mail:?}");

    // Somebody else has the link too, in the meantime or later.
    assert_refused(&scene.site.browser().open(&link).await);

    let page = browser.answer(&page, &[("password-new", "chosen"), ("password-confirm", "chosen")]).await;
    assert!(page.is_in(), "{page:?}");
    assert_refused(&scene.site.browser().open(&link).await);
    assert!(scene.asked().is_empty());
    let ada = scene.site.ada().await;
    assert!(ada.required_actions.is_empty(), "{:?}", ada.required_actions);
    let conn = scene.site.store.get().await.unwrap();
    let mut kinds: Vec<_> = conn.credentials(&ada.id).await.unwrap().into_iter().map(|row| row.kind).collect();
    drop(conn);
    kinds.sort();
    assert_eq!(kinds, ["message-otp", "password"]);
    let events: Vec<_> = scene.site.events().await.into_iter().map(|(name, _)| name).collect();
    for expected in ["RESET_PASSWORD", "UPDATE_PASSWORD", "LOGIN"] {
        assert!(events.iter().any(|name| name == expected), "{expected}: {events:?}");
    }

    let mut browser = scene.site.browser();
    for (given, is_right) in [("pw", false), ("chosen", true)] {
        let page = browser.start("voting-portal").await;
        let page = browser.answer(&page, &[("username", "ada"), ("password", given)]).await;
        assert_eq!(page.is_in(), is_right, "{given}: {page:?}");
    }
}

#[tokio::test]
async fn a_refused_link_changes_nothing_and_can_be_opened_again() {
    let scene = Scene::new().await;
    let link = scene.link().await;
    for status in [403, 500] {
        scene.answer(StatusCode::from_u16(status).unwrap());
        let mut browser = scene.site.browser();
        let page = browser.open(&link).await;
        let page = browser.answer(&page, &[]).await;
        assert_refused(&page);
        assert_eq!(scene.asked().len(), 1);
        assert!(scene.is_untouched().await);
        // Nor does that browser have a login that can go on.
        let page = browser.start("voting-portal").await;
        assert!(!page.is_in() && page.page["form"]["fields"].to_string().contains("username"), "{page:?}");
    }
    scene.answer(StatusCode::NO_CONTENT);
    let mut browser = scene.site.browser();
    let page = browser.open(&link).await;
    browser.answer(&page, &[]).await;
    assert!(scene.site.ada().await.email_verified);
}

#[tokio::test]
async fn links_end_when_their_time_is_up() {
    let scene = Scene::with(json!({}), json!({"actionTokenGeneratedByAdminLifespan": 60}), None).await;
    let link = scene.link().await;
    scene.site.clock.advance(59);
    assert_eq!(scene.site.browser().open(&link).await.kind(), "info");
    scene.site.clock.advance(2);
    assert_refused(&scene.site.browser().open(&link).await);
    assert!(scene.asked().is_empty() && scene.is_untouched().await);
}

#[tokio::test]
async fn links_do_nothing_where_nobody_can_choose_a_password() {
    let off = json!({"alias": "UPDATE_PASSWORD", "name": "Update Password", "providerId": "UPDATE_PASSWORD",
        "enabled": false, "defaultAction": false, "priority": 10});
    let scene = Scene::with(json!({}), json!({"requiredActions": [off]}), None).await;
    let link = scene.link().await;
    let mut browser = scene.site.browser();
    let page = browser.open(&link).await;
    assert_refused(&browser.answer(&page, &[]).await);
    assert!(scene.asked().is_empty() && scene.is_untouched().await);
}

#[tokio::test]
async fn links_begin_with_the_address_for_voters() {
    let scene = Scene::with(json!({}), json!({}), Some("https://id.example/auth/")).await;
    let link = scene.link().await;
    let start = format!("https://id.example/auth/realms/{REALM}/login-actions/action-token?key=");
    assert!(link.starts_with(&start), "{link}");
}

#[tokio::test]
async fn there_are_no_links_with_an_address_that_nobody_can_read() {
    let scene = Scene::with(json!({}), json!({}), Some("https://user:hidden@id.example/")).await;
    let (clerk, ada) = (scene.token(REALM, "clerk").await, scene.id(REALM, "ada").await);
    for user in [ada.as_str(), "nobody"] {
        let (status, answer) = scene.ask(Some(&clerk), &[("userId", user)]).await;
        assert!(status == 500 && !answer.to_string().contains("hidden"), "{answer}");
    }
    assert!(scene.asked().is_empty());
}

#[tokio::test]
async fn a_login_that_needs_the_settings_as_a_step_ends_there() {
    let rows = json!([password(), ["R", "manual-verification-config"]]);
    let site = Site::new(&rows, json!({}), json!({})).await;
    assert!(!site.log_in("app").await.is_in());
}
