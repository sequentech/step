// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Codes that people get in a chat of Messenger.

use crate::support::{FORM_STEP, Shown, Site, all, flow, other_than, person, with_code};
use axum::{Json, Router, http::StatusCode, routing::post};
use sequent_common::service::{Account, ServiceTokens};
use sequent_messaging::{
    Channel, Messaging,
    harvest::Harvest,
    sender::Policy,
    sms::{Outbox, Sms},
};
use serde_json::{Value, json};
use std::sync::Mutex;

const REALM: &str = "tenant-90505c8a-23a9-4cdf-a26b-4e19f6a097d5-event-33f18502-a67c-4853-8333-a58630663559";
const ID: &str = "sequent.read-only.messenger-id";
const PAGE: &str = "sequent.read-only.messenger-page";

/// The part of the platform that opens chats. Each test has a process of its own, and so one of these.
struct Chats {
    /// What the last link was asked for with.
    wishes: Vec<Value>,
    state: &'static str,
    /// The account that has opened the link, and the page at which it has this id.
    account: (&'static str, &'static str),
}

static CHATS: Mutex<Chats> = Mutex::new(Chats { wishes: Vec::new(), state: "PENDING", account: ("", "") });

fn set(state: &'static str, account: (&'static str, &'static str)) {
    let mut chats = CHATS.lock().unwrap();
    (chats.state, chats.account) = (state, account);
}

fn wishes() -> Vec<Value> {
    CHATS.lock().unwrap().wishes.clone()
}

/// The code of the last link.
fn code() -> String {
    wishes().last().unwrap()["code"].as_str().unwrap().to_owned()
}

async fn open(Json(wish): Json<Value>) -> Json<Value> {
    let mut chats = CHATS.lock().unwrap();
    chats.wishes.push(wish);
    let reference = format!("chat {}", chats.wishes.len());
    Json(json!({"reference": reference, "link": format!("https://m.me/office?ref={}", chats.wishes.len())}))
}

/// What became of a link, for the login that it belongs to and for nobody else.
fn status(link: &Value, state: &str) -> Result<Json<Value>, StatusCode> {
    let chats = CHATS.lock().unwrap();
    let wish = chats.wishes.last().unwrap();
    let is_same = link["reference"] == format!("chat {}", chats.wishes.len())
        && ["auth_session", "challenge"].iter().all(|name| link[name] == wish[name] && link[name].is_string());
    let (id, page) = chats.account;
    let answer = json!({"state": state, "page_scoped_id": id, "page_id": page});
    if is_same { Ok(Json(answer)) } else { Err(StatusCode::NOT_FOUND) }
}

/// The realm of an event with the page `new`, and with these accounts of Messenger: a name, an id and a page.
async fn site(accounts: &[(&str, &str, &str)], more: Value) -> Site {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = || CHATS.lock().unwrap().state;
    let confirmed = || if CHATS.lock().unwrap().account.0.is_empty() { "PENDING" } else { "CONFIRMED" };
    let router = Router::new()
        .route(
            "/realms/{realm}/protocol/openid-connect/token",
            post(|| async { Json(json!({"access_token": "t", "expires_in": 300})) }),
        )
        .route("/messages/link", post(open))
        .route("/messages/link/status", post(move |Json(link): Json<Value>| async move { status(&link, state()) }))
        .route(
            "/messages/link/confirm",
            post(move |Json(link): Json<Value>| async move { status(&link, confirmed()) }),
        );
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let account = Account { base: base.clone(), client_id: "service".to_owned(), secret: "secret".into() };
    let harvest = Harvest::new(&base, Channel::APPS.to_vec(), ServiceTokens::new(Some(account)), None);
    let sms = Sms::Kept(Outbox::default());
    assert!(Messaging { harvest, policy: Policy::HarvestWhenConfigured, sms }.install());

    let offer = json!({"version": 1, "channels": [
        {"channel": "EMAIL", "purposes": ["OTP"]},
        {"channel": "MESSENGER", "purposes": ["OTP"], "messenger_page": {"page_id": "new", "name": "The office"}},
    ]});
    let user = |(name, id, page): &(&str, &str, &str)| {
        let attributes = json!({"sequent.read-only.message-channel": ["MESSENGER"], ID: [id], PAGE: [page]});
        person(name, json!({"attributes": attributes}))
    };
    let users: Vec<_> = accounts.iter().map(user).collect();
    let realm = json!({"realm": REALM, "attributes": {"sequent.messaging": offer.to_string()}, "users": users});
    Site::with_senders(all([realm, more])).await
}

fn settings() -> Value {
    json!({
        "messageCourierAttribute": "CHOSEN", "autoCreateCredentialAttribute": "true", "code-page-disclosure": "NAMED",
        "resendCoudActivationTimer": "0",
    })
}

fn link(page: &Shown) -> Option<&str> {
    let links = page.page["links"].as_array()?;
    links.iter().find(|link| link["rel"] == "messenger")?["href"].as_str()
}

fn has(page: &Shown, text: &str) -> bool {
    page.page["text"].as_str().unwrap().split('\n').any(|line| line == format!("messageOtp.messenger.{text}"))
}

#[tokio::test]
async fn a_code_counts_only_for_the_own_account() {
    let site = site(&[("ada", "7001", "new")], with_code(&settings())).await;
    let (mut browser, page) = site.with_password("ada").await;
    assert_eq!((page.kind(), link(&page)), ("code", Some("https://m.me/office?ref=1")), "{page:?}");
    assert_eq!(page.names(), ["code", "resend", "messengerStatus"], "{page:?}");
    assert!(has(&page, "pending") && !page.page.to_string().contains("7001"), "{page:?}");
    let wish = &wishes()[0];
    assert_eq!((&wish["expected_recipient"], &wish["expected_page"]), (&json!("7001"), &json!("new")), "{wish}");
    // Somebody opens the chat with another account. Asking how far it got is no try.
    set("CODE_SENT", ("7002", "new"));
    let page = browser.answer(&page, &[("messengerStatus", "true")]).await;
    assert!(has(&page, "codeSent") && page.error().is_empty(), "{page:?}");
    assert_eq!(wishes().len(), 1);
    let page = browser.answer(&page, &[("code", &code())]).await;
    assert!(page.error().starts_with("messageOtp.messenger.notConfirmed"), "{page:?}");
    // This code is used up, and the next one comes with a link of its own.
    let page = browser.answer(&page, &[("resend", "true")]).await;
    assert_eq!(link(&page), Some("https://m.me/office?ref=2"), "{page:?}");
    set("CODE_SENT", ("7001", "new"));
    let page = browser.answer(&page, &[("code", other_than(&code()))]).await;
    assert!(!page.error().is_empty(), "{page:?}");
    let done = browser.answer(&page, &[("code", &code())]).await;
    assert!(done.is_in(), "{done:?}");
}

#[tokio::test]
async fn a_link_that_is_over_is_not_shown() {
    let site = site(&[("ada", "7001", "new")], with_code(&settings())).await;
    let (mut browser, page) = site.with_password("ada").await;
    set("EXPIRED", ("", ""));
    let page = browser.answer(&page, &[("messengerStatus", "true")]).await;
    assert!(has(&page, "expired") && link(&page).is_none(), "{page:?}");
    assert_eq!(page.names(), ["code", "resend"], "{page:?}");
}

#[tokio::test]
async fn whoever_has_said_the_password_connects_to_the_new_page_of_the_event() {
    let site = site(&[("ada", "7001", "old"), ("bob", "8002", "new")], with_code(&settings())).await;
    let (mut browser, page) = site.with_password("ada").await;
    assert!(has(&page, "reconnect"), "{page:?}");
    assert_eq!(wishes()[0].get("expected_recipient"), None);
    set("CODE_SENT", ("8002", "new"));
    let page = browser.answer(&page, &[("code", &code())]).await;
    assert!(page.error().starts_with("resetAppOtp.auth.error.maxReceiverReuse"), "{page:?}");
    assert_eq!(site.user("ada").await.attributes.0[ID], ["7001"]);
    let page = browser.answer(&page, &[("resend", "true")]).await;
    set("CODE_SENT", ("8001", "new"));
    let done = browser.answer(&page, &[("code", &code())]).await;
    assert!(done.is_in(), "{done:?}");
    let attributes = site.user("ada").await.attributes.0;
    assert_eq!([&attributes[ID], &attributes[PAGE]], [&["8001"], &["new"]]);
}

#[tokio::test]
async fn nobody_connects_to_a_new_page_without_the_password() {
    let steps = flow(&[("auth-username-form", &Value::Null), ("message-otp-authenticator", &settings())]);
    let site = site(&[("ada", "7001", "old")], steps).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    let page = browser.answer(&page, &[("username", "ada")]).await;
    assert!(has(&page, "reconnectNeedsPassword") && link(&page).is_none(), "{page:?}");
    assert!(wishes().is_empty());
}

#[tokio::test]
async fn an_enrollment_keeps_the_account_that_got_the_code() {
    let notes = json!({"sequent.otp-channel": "MESSENGER", "sequent.offered-otp-channels": "MESSENGER"});
    let notes = json!({"notes": notes.to_string()});
    let code_step = all([settings(), json!({"deferredUserAttribute": "true", "max-receiver-reuse": "1"})]);
    let names =
        json!({"names": "sequent.verified-channel,sequent.verified-messenger-id,sequent.verified-messenger-page"});
    let steps = flow(&[(FORM_STEP, &notes), ("message-otp-authenticator", &code_step), ("test-ending", &names)]);
    let site = site(&[("bob", "8002", "new")], steps).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    assert_eq!(link(&page), Some("https://m.me/office?ref=1"), "{page:?}");
    // Nobody has opened the chat, so nobody can have the code from there.
    let page = browser.answer(&page, &[("code", &code())]).await;
    assert!(page.error().starts_with("messageOtp.messenger.notConfirmed"), "{page:?}");
    let page = browser.answer(&page, &[("resend", "true")]).await;
    set("CODE_SENT", ("8002", "new"));
    let page = browser.answer(&page, &[("code", &code())]).await;
    assert!(page.error().starts_with("resetAppOtp.auth.error.maxReceiverReuse"), "{page:?}");
    let page = browser.answer(&page, &[("resend", "true")]).await;
    set("CODE_SENT", ("8003", "new"));
    let done = browser.answer(&page, &[("code", &code())]).await;
    assert_eq!(done.page["text"], json!(["MESSENGER", "8003", "new"]).to_string(), "{done:?}");
}
