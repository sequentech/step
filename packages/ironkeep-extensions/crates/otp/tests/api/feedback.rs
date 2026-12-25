// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the service that sends codes by SMS hears about them.

use crate::support::{PHONE, Site, all, other_than, person, with_code};
use axum::{
    Form, Json, Router,
    http::{StatusCode, Uri},
    routing::post,
};
use ik_testkit::Log;
use sequent_messaging::{
    Messaging,
    sender::Policy,
    sms::{Sms, Twilio},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::Semaphore, time::timeout};

const NUMBER: &str = "+34600000020";
const CODES: &str = "/v2/Services/VA1/Verifications";

/// Stands for Twilio. The codes are called `VE1`, `VE2` and so on.
#[derive(Clone)]
struct Service {
    codes: Arc<Mutex<Vec<String>>>,
    /// The paths and states that it was told.
    heard: Arc<Mutex<Vec<(String, String)>>>,
    /// It answers to those only as often as this allows, and then with an error.
    answers: Arc<Semaphore>,
}

impl Service {
    async fn start() -> (Self, String) {
        let service = Self { codes: Arc::default(), heard: Arc::default(), answers: Arc::new(Semaphore::const_new(0)) };
        let own = service.clone();
        let answer = move |uri: Uri, Form(form): Form<BTreeMap<String, String>>| {
            let own = own.clone();
            async move { own.answer(uri.path(), &form).await }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, Router::new().fallback(post(answer))).await });
        (service, base)
    }

    async fn answer(&self, path: &str, form: &BTreeMap<String, String>) -> (StatusCode, Json<Value>) {
        if path == CODES {
            assert_eq!(form["To"], NUMBER);
            let mut codes = self.codes.lock().unwrap();
            codes.push(form["CustomCode"].clone());
            return (StatusCode::CREATED, Json(json!({"sid": format!("VE{}", codes.len())})));
        }
        self.heard.lock().unwrap().push((path.to_owned(), form["Status"].clone()));
        self.answers.acquire().await.unwrap().forget();
        (StatusCode::NOT_FOUND, Json(json!({"message": NUMBER})))
    }

    /// The code that it was asked to send as the one with this place.
    async fn code(&self, place: usize) -> String {
        until(|| self.codes.lock().unwrap().get(place).cloned()).await
    }

    /// What it has heard, once there is so much.
    async fn heard(&self, count: usize) -> Vec<(String, String)> {
        let heard = || Some(self.heard.lock().unwrap().clone()).filter(|heard| heard.len() >= count);
        until(heard).await
    }
}

async fn until<T>(find: impl Fn() -> Option<T>) -> T {
    for _ in 0..200 {
        if let Some(found) = find() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("nothing has come")
}

fn told(code: usize, state: &str) -> (String, String) {
    (format!("{CODES}/VE{code}"), state.to_owned())
}

async fn site(disclosure: &str) -> (Site, Service) {
    let (service, base) = Service::start().await;
    let twilio = Twilio::new(base, "AC1".to_owned(), "VA1".to_owned(), "s3cret".into());
    assert!(Messaging { harvest: None, policy: Policy::default(), sms: Sms::Twilio(twilio) }.install());
    let codes = with_code(&json!({"messageCourierAttribute": "SMS", "code-page-disclosure": disclosure}));
    let users = json!({"users": [person("oda", json!({"attributes": {PHONE: [NUMBER]}}))]});
    (Site::with_senders(all([codes, users])).await, service)
}

/// It does not answer until the end, and nobody waits for it.
const SOON: Duration = Duration::from_secs(5);

#[tokio::test]
async fn it_hears_that_a_code_was_right_while_the_login_goes_on() {
    let (site, service) = site("NAMED").await;
    let (mut browser, page) = site.with_password("oda").await;
    let code = service.code(0).await;
    let done = timeout(SOON, browser.answer(&page, &[("code", &code)])).await.unwrap();
    assert!(done.is_in(), "{done:?}");
    assert_eq!(service.heard(1).await, [told(1, "approved")]);
    service.answers.add_permits(1);
}

#[tokio::test]
async fn it_hears_that_a_code_was_wrong_and_its_errors_stop_nobody() {
    let log = Log::start();
    // This page is there before the message.
    let (site, service) = site("NEUTRAL").await;
    let (mut browser, page) = site.with_password("oda").await;
    service.code(0).await;
    site.flush_background().await;
    site.clock.advance(61);
    let page = browser.answer(&page, &[("resend", "true")]).await;
    let code = service.code(1).await;
    site.flush_background().await;
    let wrong = other_than(&code);
    let page = timeout(SOON, browser.answer(&page, &[("code", wrong)])).await.unwrap();
    assert!(!page.error().is_empty(), "{page:?}");
    // It is about the last code, and not about the first.
    assert_eq!(service.heard(1).await, [told(2, "canceled")]);
    let done = timeout(SOON, browser.answer(&page, &[("code", &code)])).await.unwrap();
    assert!(done.is_in(), "{done:?}");
    assert_eq!(service.heard(2).await, [told(2, "canceled"), told(2, "approved")]);

    service.answers.add_permits(2);
    site.flush_background().await;
    let log = log.text();
    assert_eq!(log.matches("the provider of SMS has not heard about a code").count(), 2, "{log}");
    for secret in [NUMBER, "600000020", &code, wrong] {
        assert!(!log.contains(secret), "{secret}: {log}");
    }
}
