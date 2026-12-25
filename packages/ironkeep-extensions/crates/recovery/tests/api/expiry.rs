// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Passwords that end.

use crate::support::{Site, person};
use serde_json::{Value, json};

const STEP: &str = "expiry-username-password-form";

async fn site(settings: Value) -> Site {
    let until = |end: &str| json!({"attributes": {"sequent.read-only.expirationDate": [end]}});
    let mut people = vec![person("ada", json!({})), person("bea", until("1000")), person("cat", until("9999999999"))];
    people.push(person("dan", json!({"attributes": {"card": ["A-1"]}})));
    people.extend(["eve", "fay"].map(|name| person(name, json!({"attributes": {"card": ["b-2"]}}))));
    Site::with_step("browserFlow", json!(["R", STEP, settings]), &people).await
}

#[tokio::test]
async fn an_ended_password_is_a_wrong_one() {
    let site = site(json!({})).await;
    for name in ["ada", " ADA ", "cat"] {
        let mut browser = site.browser();
        let page = browser.start().await;
        assert!(browser.answer(&page, &[("username", name), ("password", "pw")]).await.is_in(), "{name}");
    }
    let mut looks = Vec::new();
    for (name, password) in [("bea", "pw"), ("bea", "wrong"), ("nobody", "pw")] {
        let mut browser = site.browser();
        let page = browser.start().await;
        let answer = browser.answer(&page, &[("username", name), ("password", password)]).await;
        let mut look = answer.look();
        for field in look["form"]["fields"].as_array_mut().unwrap() {
            field["value"] = Value::Null;
        }
        looks.push((answer.status, look));
    }
    assert!(looks.windows(2).all(|pair| pair[0] == pair[1]), "{looks:#?}");
    // Both failures count, so that the lock does not tell them apart.
    assert_eq!(site.failures("bea").await, 2);
}

/// Google's documentation names the folders: <https://developers.google.com/recaptcha/docs/faq>.
#[tokio::test]
async fn only_the_page_that_asks_recaptcha_may_load_it() {
    let site = site(json!({"recaptchaEnabled": "true", "recaptchaSiteKey": "a&b", "siteSecret": "secret"})).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    let policy = browser.policy(&page).await;
    for part in [
        "; script-src 'self' https://www.google.com/recaptcha/ https://www.gstatic.com/recaptcha/;",
        "; connect-src 'self' https://www.google.com/recaptcha/;",
    ] {
        assert!(policy.contains(part), "{part} {policy}");
    }
    assert!(page.fields().contains(&"g-recaptcha-response"), "{page:?}");
    let widget = &page.page["widget"];
    assert_eq!(widget["element"], "sequent-recaptcha", "{widget}");
    assert_eq!(widget["data"]["script"], "https://www.google.com/recaptcha/api.js?render=a%26b&hl=en", "{widget}");
    assert!(!page.page.to_string().contains("secret"), "{page:?}");
    // Nobody gets in without an answer.
    let answer = browser.answer(&page, &[("username", "ada"), ("password", "pw")]).await;
    assert!(!answer.is_in() && answer.fields().contains(&"password"), "{answer:?}");

    let site = self::site(json!({})).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    assert!(page.page["widget"].is_null() && !browser.policy(&page).await.contains("google"), "{page:?}");
}

#[tokio::test]
async fn names_can_be_attributes() {
    let site = site(json!({"usernameAttributes": "username##card"})).await;
    for (name, wanted) in [("a-1", false), ("dan", true), ("b-2", false)] {
        let mut browser = site.browser();
        let page = browser.start().await;
        let is_in = browser.answer(&page, &[("username", name), ("password", "pw")]).await.is_in();
        // Names are in lower case, and the card is not. Two people have the other one.
        assert_eq!(is_in, wanted, "{name}");
    }
}

#[tokio::test]
async fn a_name_alone_tells_nobody_whether_it_exists() {
    let site = site(json!({"disablePassword": "true"})).await;
    let page = site.browser().start().await;
    assert_eq!(page.fields()[0], "username");
    assert!(!page.fields().contains(&"password"));
}

#[tokio::test]
async fn whoever_is_known_is_asked_for_their_own_password_only() {
    let cat = json!({"credentials": [{"type": "password", "value": "cats"}]});
    let bea = json!({"attributes": {"sequent.read-only.expirationDate": ["1000"]}});
    let people = [person("ada", json!({})), person("bea", bea), person("cat", cat)];
    let steps = json!(["R", ["R", "auth-username-form"], ["R", STEP, {}]]);
    let site = Site::with_step("browserFlow", steps, &people).await;
    let mut looks = Vec::new();
    for (name, other, password, wanted) in [
        ("ada", "ada", "pw", true),
        ("ada", "cat", "pw", true),
        ("ada", "cat", "cats", false),
        ("bea", "ada", "pw", false),
        ("nobody", "ada", "pw", false),
    ] {
        let mut browser = site.browser();
        let page = browser.start().await;
        let page = browser.answer(&page, &[("username", name)]).await;
        assert_eq!((page.kind(), page.fields()), ("password", vec!["password"]), "{name}");
        // Nobody changes who it is by sending a name that the page does not ask for.
        let answer = browser.answer(&page, &[("username", other), ("password", password)]).await;
        assert_eq!(answer.is_in(), wanted, "{name} {other} {password}");
        if !wanted {
            let mut look = answer.look();
            look["user"] = Value::Null;
            looks.push((answer.status, look));
        }
    }
    assert!(looks.windows(2).all(|pair| pair[0] == pair[1]), "{looks:#?}");
    // The page of the first step asks for nothing more if this one needs no password.
    let steps = json!(["R", ["R", "auth-username-form"], ["R", STEP, {"disablePassword": "true"}], ["R", "auth-password-form"]]);
    let site = Site::with_step("browserFlow", steps, &people).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    let page = browser.answer(&page, &[("username", "ada")]).await;
    assert_eq!(page.fields(), ["password"]);
    assert!(browser.answer(&page, &[("password", "pw")]).await.is_in());
}
