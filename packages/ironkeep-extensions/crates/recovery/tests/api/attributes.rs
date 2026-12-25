// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Logins by attributes instead of a name.

use crate::support::{Site, person};
use serde_json::{Value, json};

const TWINS: &str = "1980-02-03";

fn born(name: &str, day: &str, password: &str) -> Value {
    let credentials = json!([{"type": "password", "value": password}]);
    person(name, json!({"attributes": {"born": [day]}, "credentials": credentials}))
}

fn people() -> Vec<Value> {
    let mut gone = born("gone", "1990-01-01", "pw");
    gone["enabled"] = json!(false);
    vec![born("ada", TWINS, "first"), born("bea", TWINS, "second"), born("cat", TWINS, "second"), gone]
}

async fn form(settings: Value) -> Site {
    let mut own = json!({"matchAttributes": "born"});
    own.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    Site::with_step("browserFlow", json!(["R", "multi-attribute-password-form", own]), &people()).await
}

#[tokio::test]
async fn a_password_finds_the_one_of_several() {
    let site = form(json!({})).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    assert_eq!(page.fields()[..2], ["born", "password"]);
    assert!(browser.answer(&page, &[("born", TWINS), ("password", "first")]).await.is_in());
    assert_eq!(site.events().await[0], "LOGIN");
}

#[tokio::test]
async fn whoever_fails_learns_nothing() {
    let site = form(json!({"tupleMaxFailures": "100"})).await;
    let mut looks = Vec::new();
    // Wrong, of two people, of nobody, of somebody disabled, nothing.
    for (day, password) in
        [(TWINS, "wrong"), (TWINS, "second"), ("1900-01-01", "first"), ("1990-01-01", "pw"), ("", ""), ("\0", "x")]
    {
        let mut browser = site.browser();
        let page = browser.start().await;
        let answer = browser.answer(&page, &[("born", day), ("password", password)]).await;
        assert!(!answer.message().is_empty(), "{day:?}: {answer:?}");
        let mut look = answer.look();
        look["form"]["fields"][0]["value"] = Value::Null;
        looks.push((answer.status, look));
    }
    assert!(looks.windows(2).all(|pair| pair[0] == pair[1]), "{looks:#?}");
    assert!(site.events().await.iter().all(|event| event.starts_with("LOGIN_ERROR ")));
}

#[tokio::test]
async fn failures_lock_people_and_values() {
    let site = form(json!({"tupleMaxFailures": "2", "sharedCandidateFailurePolicy": "TUPLE_ONLY"})).await;
    let mut browser = site.browser();
    let mut page = browser.start().await;
    for _ in 0..2 {
        page = browser.answer(&page, &[("born", TWINS), ("password", "wrong")]).await;
    }
    // The right one comes too late.
    page = browser.answer(&page, &[("born", TWINS), ("password", "first")]).await;
    assert!(!page.is_in());
    assert_eq!(site.failures("ada").await, 0);

    let site = form(json!({})).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    browser.answer(&page, &[("born", TWINS), ("password", "wrong")]).await;
    assert_eq!((site.failures("ada").await, site.failures("bea").await), (1, 1));
}

#[tokio::test]
async fn settings_that_nobody_can_read_let_nobody_in() {
    let site = form(json!({"maxCandidates": "many"})).await;
    let page = site.browser().start().await;
    assert_eq!((page.status, page.kind()), (500, "error"));
}

#[tokio::test]
async fn programs_log_people_in_by_attributes() {
    let settings = json!({
        "field": "day##pin", "max_digits": "8##6", "kind": "identifier##secret", "maps_to": "born##password",
        "date_format": "MMDDYYYY",
    });
    let step = json!(["R", "multi-attribute-password-direct", settings]);
    let site = Site::with_step("directGrantFlow", step, &people()).await;
    let grant = async |born: &str, password: &str| {
        let fields = [("grant_type", "password"), ("client_id", "app"), ("born", born), ("password", password)];
        site.form("/realms/r/protocol/openid-connect/token", &fields).await
    };
    let (status, answer) = grant("02031980", "first").await;
    assert_eq!(status, 200, "{answer}");
    assert!(answer["access_token"].is_string());
    let wrong = grant("02031980", "wrong").await;
    assert_eq!((wrong.0, &wrong.1["error"]), (401, &json!("invalid_grant")));
    for (born, password) in
        [("02031980", "second"), ("01011900", "first"), ("01011990", "pw"), ("", ""), ("99999999", "x")]
    {
        assert_eq!(grant(born, password).await, wrong, "{born}");
    }
}
