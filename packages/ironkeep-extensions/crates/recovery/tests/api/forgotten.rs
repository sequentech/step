// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Forgotten passwords.

use crate::support::{Browser, Shown, Site, person};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const PACE: u64 = 700;

/// The flow has a step that asks who it is, and one that sends something.
async fn site(sender: &str) -> Site {
    let mut gone = person("gone", json!({}));
    gone["enabled"] = json!(false);
    let mut lost = person("lost", json!({}));
    lost.as_object_mut().unwrap().remove("email");
    let settings = json!({"neutral-response-ms": PACE.to_string()});
    let steps = json!({"authenticationFlows": [{
        "alias": "forgotten", "providerId": "basic-flow", "topLevel": true, "builtIn": false,
        "authenticationExecutions": [
            {"authenticator": "forgot-password-choose-user", "requirement": "REQUIRED", "priority": 1},
            {"authenticator": sender, "requirement": "REQUIRED", "priority": 2, "authenticatorConfig": "pace"},
        ],
    }], "authenticatorConfig": [{"alias": "pace", "config": settings}], "resetCredentialsFlow": "forgotten"});
    Site::new(&[person("ada", json!({})), gone, lost], steps).await
}

async fn ask(browser: &mut Browser<'_>, name: &str, address: &str) -> Shown {
    let login = browser.start().await;
    let page = browser.go(login.link("forgot-password")).await;
    assert_eq!(page.fields(), ["username", "email"]);
    browser.answer(&page, &[("username", name), ("email", address)]).await
}

#[tokio::test]
async fn nobody_learns_who_exists() {
    let site = site("forgot-password-send-new-password").await;
    let mut looks: Vec<(u16, Value)> = Vec::new();
    let everybody = [("ada", "ada@x.test"), ("ada", "bea@x.test"), ("nobody", "ada@x.test"), ("gone", "gone@x.test")];
    for (name, address) in everybody.into_iter().chain([("lost", "lost@x.test"), ("ada@x.test", "ada@x.test")]) {
        let begun = Instant::now();
        let page = ask(&mut site.browser(), name, address).await;
        assert!(begun.elapsed() >= Duration::from_millis(PACE), "{name}");
        assert_eq!((page.status, page.kind()), (200, "username-password"), "{name}: {page:?}");
        assert_eq!(page.fields(), ["username", "password"]);
        assert!(!page.message().is_empty(), "{page:?}");
        let mut look = page.look();
        look["form"]["fields"][0]["value"] = Value::Null;
        looks.push((page.status, look));
    }
    assert!(looks.windows(2).all(|pair| pair[0] == pair[1]), "{looks:#?}");
    let events = site.events().await;
    let errors = ["user_not_found", "user_not_found", "user_disabled", "user_not_found", "user_not_found"];
    let mut wanted = vec!["SEND_RESET_PASSWORD_ERROR email_send_failed".to_owned()];
    wanted.extend(errors.map(|error| format!("RESET_PASSWORD_ERROR {error}")));
    assert_eq!(events, wanted);
    // What was not sent is not set.
    assert!(site.is_password("ada", "pw").await);
}

#[tokio::test]
async fn what_is_missing_is_asked_for_again() {
    let site = site("reset-credential-notification").await;
    for (name, address, wanted) in [("", "ada@x.test", "username_missing"), ("ada", " ", "invalid_user_credentials")] {
        let page = ask(&mut site.browser(), name, address).await;
        assert_eq!(page.status, 400);
        assert!(!page.error().is_empty());
        assert_eq!(site.events().await, [format!("RESET_PASSWORD_ERROR {wanted}")]);
    }
}

#[tokio::test]
async fn whoever_loads_the_page_again_or_asks_again() {
    let site = site("forgot-password-send-new-password").await;
    let mut browser = site.browser();
    let page = ask(&mut browser, "ada", "ada@x.test").await;
    assert_eq!(site.events().await.len(), 1);
    let start = browser.go(&page.address).await;
    assert_eq!(start.fields(), ["username", "email"]);
    let again = browser.go(page.page["resumeHref"].as_str().unwrap()).await;
    assert_eq!(again.fields(), page.fields());
    let events = site.events().await;
    assert!(!events.iter().any(|event| event.starts_with("SEND")), "loading pages sends nothing: {events:?}");
    // Another message for the same login.
    let page = browser.go(again.link("forgot-password")).await;
    browser.answer(&page, &[("username", "ada"), ("email", "ada@x.test")]).await;
    assert_eq!(site.events().await.len(), 1);
}
