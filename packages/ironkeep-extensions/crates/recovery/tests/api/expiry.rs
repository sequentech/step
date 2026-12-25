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
