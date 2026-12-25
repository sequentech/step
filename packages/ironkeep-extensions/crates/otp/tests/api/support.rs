// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A realm whose messages the tests can read.

use futures_util::future::BoxFuture;
use ik_testkit::TestServer;
use ironkeep::{
    Extension,
    ik_core::{self, Error, Realm},
    ik_login::{self, Kind, Move, Protocols, Turn, extend::Step},
    ik_oidc,
    ik_store::{EventFilter, Page, UserRow},
    ik_web::{Params, Web},
};
use sequent_common::names::note;
use sequent_messaging::{Post, codes::Refusal};
use sequent_otp::{
    send::{Message, NotSent, Sender, Sent, Target, install_sender},
    settings::STEP,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ops::Deref,
    sync::{Mutex, Once},
};

/// Where the application is.
const APP: &str = "http://app.test/cb";
/// The attribute with the number of a telephone.
pub const PHONE: &str = "sequent.read-only.mobile-number";

/// Keeps what is sent: the contact and the code. Nothing gets to an address that begins with `lost`.
struct Outbox(Mutex<Vec<(String, String)>>);

static OUTBOX: Outbox = Outbox(Mutex::new(Vec::new()));

impl Sender for Outbox {
    fn chosen(&self, _: Post<'_>, _: &UserRow) -> Result<Target, Refusal> {
        Err(Refusal::NoContact)
    }

    fn send<'a>(&'a self, _: &'a Web, _: &'a Realm, message: &'a Message) -> BoxFuture<'a, Result<Vec<Sent>, NotSent>> {
        Box::pin(async {
            if message.target.to.starts_with("lost") {
                return Err(NotSent("lost".to_owned()));
            }
            let code = message.proof.secret.expose().to_owned();
            self.0.lock().unwrap().push((message.target.to.clone(), code));
            Ok(Vec::new())
        })
    }
}

/// The codes that a contact has got, once there are so many. Neutral pages send after the answer.
pub async fn codes(contact: &str, count: usize) -> Vec<String> {
    for _ in 0..100 {
        let codes: Vec<_> = {
            let sent = OUTBOX.0.lock().unwrap();
            sent.iter().filter(|(to, _)| to == contact).map(|(_, code)| code.clone()).collect()
        };
        if codes.len() >= count {
            assert_eq!(codes.len(), count, "messages to {contact}");
            return codes;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("{contact} has not got {count} messages");
}

/// The code in a mail.
pub fn code_in(text: &str) -> &str {
    let mut words = text.split(|c: char| !c.is_ascii_digit());
    words.find(|word| word.len() == 6).unwrap_or_else(|| panic!("no code: {text}"))
}

/// A code that is not this one.
pub fn other_than(code: &str) -> &'static str {
    if code == "000000" { "111111" } else { "000000" }
}

/// Stands for the form of an enrollment, and for the end of it: writes the notes that its setting says, and keeps the number
/// that is there then.
struct Form;

/// The step [`Form`].
pub const FORM_STEP: &str = "test-form";
static NUMBER: Mutex<Option<String>> = Mutex::new(None);

const FORM: Extension = Extension {
    name: "test-form",
    login: ik_login::extend::Extension { steps: &[&Form], ..ik_login::extend::Extension::NONE },
    ..Extension::NONE
};

impl Step for Form {
    fn id(&self) -> &'static str {
        FORM_STEP
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move, Error>> {
        Box::pin(async {
            let notes: BTreeMap<String, String> = serde_json::from_str(turn.setting("notes").unwrap_or("{}")).unwrap();
            for (name, value) in notes {
                turn.set_note(&name, value);
            }
            *NUMBER.lock().unwrap() = turn.note(PHONE);
            Ok(Move::Pass)
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, _: &'a Params) -> BoxFuture<'a, Result<Move, Error>> {
        self.start(turn)
    }
}

/// The number that the last [`Form`] has seen.
pub fn number_of_form() -> Option<String> {
    NUMBER.lock().unwrap().clone()
}

/// A realm: `r`, if the changes give it no other name.
pub struct Site {
    server: TestServer,
    realm: String,
}

impl Deref for Site {
    type Target = TestServer;

    fn deref(&self) -> &TestServer {
        &self.server
    }
}

/// Somebody with the password `pw`.
pub fn person(name: &str, more: Value) -> Value {
    let usual = json!({
        "username": name, "enabled": true, "email": format!("{name}@x.test"), "emailVerified": true,
        "firstName": name, "lastName": "Test", "credentials": [{"type": "password", "value": "pw"}],
    });
    all([usual, more])
}

/// Joins the parts of a realm. What comes later counts.
pub fn all<const N: usize>(parts: [Value; N]) -> Value {
    Value::Object(parts.into_iter().flat_map(|part| part.as_object().unwrap().clone()).collect())
}

/// A flow with these steps, one after the other, and what they are set to.
pub fn flow(steps: &[(&str, &Value)]) -> Value {
    let named = || steps.iter().zip(0..).map(|((step, settings), at)| (*step, *settings, at, format!("step {at}")));
    let rows = named().map(|(step, settings, at, name)| {
        let row = json!({"requirement": "REQUIRED", "priority": at, "authenticator": step, "authenticatorFlow": false});
        if settings.is_null() { row } else { all([row, json!({"authenticatorConfig": name})]) }
    });
    let configs = named().filter(|(_, settings, ..)| !settings.is_null());
    let configs = configs.map(|(_, settings, _, name)| json!({"alias": name, "config": settings}));
    json!({
        "authenticationFlows": [{
            "alias": "mine", "providerId": "basic-flow", "topLevel": true, "builtIn": false,
            "authenticationExecutions": rows.collect::<Vec<_>>(),
        }],
        "authenticatorConfig": configs.collect::<Vec<_>>(),
        "browserFlow": "mine",
    })
}

/// The same, where a flow of its own follows the first step. It has these steps, each with its requirement.
pub fn with_flow(first: &str, need: &str, steps: &[(&str, &str)], settings: &Value) -> Value {
    let row = |at: usize, need: &str, step: &str| json!({"requirement": need, "priority": at, "authenticator": step, "authenticatorFlow": false});
    let below = steps.iter().zip(0..).map(|((need, step), at)| {
        let config = if *step == STEP { json!({"authenticatorConfig": "codes"}) } else { json!({}) };
        all([row(at, need, step), config])
    });
    let inner = json!({"requirement": need, "priority": 1, "flowAlias": "inner", "authenticatorFlow": true});
    let flow = |alias: &str, is_top: bool, rows: Vec<Value>| {
        json!({
            "alias": alias, "providerId": "basic-flow", "topLevel": is_top, "builtIn": false,
            "authenticationExecutions": rows,
        })
    };
    json!({
        "authenticationFlows": [
            flow("mine", true, vec![row(0, "REQUIRED", first), inner]), flow("inner", false, below.collect()),
        ],
        "authenticatorConfig": [{"alias": "codes", "config": settings}],
        "browserFlow": "mine",
    })
}

/// The password and then a code, with these settings.
pub fn with_code(settings: &Value) -> Value {
    flow(&[("auth-username-password-form", &Value::Null), (STEP, settings)])
}

/// Notes contacts, as the form for enrollments does.
struct Contacts;

impl Step for Contacts {
    fn id(&self) -> &'static str {
        "test-contacts"
    }

    fn start<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, ik_core::Result<Move>> {
        Box::pin(async {
            Ok(ik_login::Page::new(Kind::Own("test-contacts"), "Who?").form(Vec::new(), Vec::new()).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, ik_core::Result<Move>> {
        Box::pin(async {
            for name in ["email", PHONE] {
                turn.set_note(name, form.get(name).unwrap_or_default());
            }
            Ok(Move::Pass)
        })
    }
}

/// Shows what an enrollment knows when all steps before are done.
struct Ending;

impl Step for Ending {
    fn id(&self) -> &'static str {
        "test-ending"
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, ik_core::Result<Move>> {
        Box::pin(async {
            let usual = ["Email verified", note::VERIFIED_CHANNEL, note::VERIFIED_DESTINATION].join(",");
            let names = turn.setting("names").unwrap_or(&usual);
            let known: Vec<_> = names.split(',').map(|name| turn.note::<String>(name)).collect();
            let page = ik_login::Page::new(Kind::Own("test-ending"), "Done").text(json!(known).to_string());
            Ok(page.form(Vec::new(), Vec::new()).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, _: &'a Params) -> BoxFuture<'a, ik_core::Result<Move>> {
        self.start(turn)
    }
}

const STEPS: Extension = Extension {
    name: "test",
    login: ik_login::extend::Extension { steps: &[&Contacts, &Ending], ..ik_login::extend::Extension::NONE },
    ..Extension::NONE
};

/// The contacts of somebody new, a code for each of these settings, and what is known then.
pub fn enrollment(settings: &[Value]) -> Value {
    let settings: Vec<_> =
        settings.iter().map(|own| all([json!({"deferredUserAttribute": "true"}), own.clone()])).collect();
    let codes = settings.iter().map(|own| (STEP, own));
    let steps = std::iter::once(("test-contacts", &Value::Null)).chain(codes).chain([("test-ending", &Value::Null)]);
    flow(&steps.collect::<Vec<_>>())
}

/// Actions that the realm knows, with whether everybody has to do them.
pub fn with_actions(list: &[&str]) -> Value {
    let action = |alias: &&str| json!({"alias": alias, "name": alias, "providerId": alias, "enabled": true, "defaultAction": false, "priority": 5});
    json!({"requiredActions": list.iter().map(action).collect::<Vec<_>>()})
}

impl Site {
    /// With changes of the realm.
    pub async fn new(changes: Value) -> Self {
        install_sender(&OUTBOX);
        Self::with_senders(changes).await
    }

    /// The same, where messages leave as they do on a server.
    pub async fn with_senders(changes: Value) -> Self {
        // Whichever test comes first does it for all.
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            ironkeep::install(vec![
                sequent_messaging::EXTENSION,
                sequent_links::EXTENSION,
                sequent_otp::EXTENSION,
                FORM,
                STEPS,
            ]);
        });
        let server =
            TestServer::new(ik_oidc::router().merge(ik_login::router(Protocols::new(&[ik_oidc::protocol()])))).await;
        // Only what somebody has to find something in. All others are the names of the texts.
        let texts = json!({"en": {
            "messageOtp.auth.sentTo": "To your {0}, {1}",
            "messageOtp.auth.codeProgress": "Code {0} of {1}",
            "messageOtp.auth.codeNext": "One of {0}",
            "messageOtp.auth.codeLast": "The last",
            "messageOtp.sendCode.email.subject": "Code",
            "messageOtp.sendCode.email.textBody": "{1} counts for {2} minutes",
            "messageOtp.sendCode.sms.text": "{1} counts for {2} minutes",
            "messageOtp.sendLink.email.subject": "Link",
            "messageOtp.sendLink.email.textBody": "{1} counts for {2} minutes",
        }});
        let realm = json!({
            "realm": "r", "enabled": true, "sslRequired": "none", "eventsEnabled": true, "localizationTexts": texts,
            "clients": [{"clientId": "app", "publicClient": true, "redirectUris": [APP]}],
        });
        let realm = all([realm, changes]);
        let name = realm["realm"].as_str().unwrap().to_owned();
        server.create(realm).await;
        Self { server, realm: name }
    }

    pub async fn user(&self, name: &str) -> UserRow {
        let (realm, conn) = (self.load(&self.realm).await, self.store.get().await.unwrap());
        self.find_user(&conn, &realm, name).await.unwrap().unwrap()
    }

    /// The types of the credentials that somebody has.
    pub async fn credentials(&self, name: &str) -> Vec<String> {
        let user = self.user(name).await;
        let rows = self.store.get().await.unwrap().credentials(&user.id).await.unwrap();
        rows.into_iter().map(|row| row.kind).collect()
    }

    /// The details of the events so far that have a detail with this name.
    pub async fn events_with(&self, name: &str) -> Vec<Value> {
        self.flush_events().await;
        let (realm, conn) = (self.load(&self.realm).await, self.store.get().await.unwrap());
        let events = conn.events(&realm.id, &EventFilter::default(), Page::ALL).await.unwrap();
        let details = events.into_iter().filter_map(|event| Some(json!(event.details?.0)));
        details.filter(|details| !details[name].is_null()).collect()
    }

    pub fn browser(&self) -> Browser<'_> {
        Browser { site: self, cookies: BTreeMap::new() }
    }

    /// Logs in with the password, and gives the page after it.
    pub async fn with_password(&self, name: &str) -> (Browser<'_>, Shown) {
        let mut browser = self.browser();
        let page = browser.start().await;
        let page = browser.answer(&page, &[("username", name), ("password", "pw")]).await;
        (browser, page)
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

    /// The names of the fields and buttons.
    pub fn names(&self) -> Vec<&str> {
        let of = |part: &str| self.page["form"][part].as_array().into_iter().flatten();
        of("fields").chain(of("buttons")).filter_map(|item| item["name"].as_str()).collect()
    }

    /// What is wrong with the first field.
    pub fn error(&self) -> &str {
        self.page["form"]["fields"][0]["error"].as_str().unwrap_or_default()
    }
}

impl Browser<'_> {
    pub async fn start(&mut self) -> Shown {
        let query = format!("client_id=app&response_type=code&scope=openid&state=s&redirect_uri={APP}");
        let address = self.site.at(&format!("/realms/{}/protocol/openid-connect/auth?{query}", self.site.realm));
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
            request = request.header("accept", "application/ironkeep+json").header("cookie", cookies.join("; "));
            let answer = request.send().await.unwrap();
            let headers = answer.headers().clone();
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
                Some(address) => return Shown { address, page },
                None => return Shown { address, page },
            }
        }
        panic!("too many redirects, the last one to {address}");
    }
}
