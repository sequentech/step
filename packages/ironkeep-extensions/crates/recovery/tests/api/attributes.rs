// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Logins by attributes instead of a name.

use crate::support::{Site, person};
use futures_util::future::join_all;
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
    form_in(settings, json!({})).await
}

async fn form_in(settings: Value, realm: Value) -> Site {
    let mut own = json!({"matchAttributes": "born"});
    own.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    let step = json!(["R", "multi-attribute-password-form", own]);
    Site::with_step_and("browserFlow", step, &people(), realm).await
}

/// Many browsers answer at the same time. Says how many got in.
async fn all_at_once(site: &Site, day: &str, passwords: &[&str]) -> usize {
    let mut asked = Vec::new();
    for password in passwords {
        let mut browser = site.browser();
        let page = browser.start().await;
        asked.push((browser, page, *password));
    }
    let answers = asked.into_iter().map(async |(mut browser, page, password)| {
        browser.answer(&page, &[("born", day), ("password", password)]).await.is_in()
    });
    join_all(answers).await.into_iter().filter(|is_in| *is_in).count()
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

/// The digits of a letter, with hyphens or spaces between the groups or without.
#[tokio::test]
async fn a_pin_is_typed_as_the_letter_shows_it() {
    let is_in = async |policy: &str, stored: &str, typed: &str| {
        let step = json!(["R", "multi-attribute-password-form", {"matchAttributes": "born"}]);
        let realm = json!({"attributes": {"credential-input-policy": policy}});
        let site = Site::with_step_and("browserFlow", step, &[born("ada", TWINS, stored)], realm).await;
        let mut browser = site.browser();
        let page = browser.start().await;
        let (label, is_pin) = (&page.page["form"]["fields"][1]["label"], policy != "standard");
        assert_eq!(label, if is_pin { "PIN" } else { "Password" });
        browser.answer(&page, &[("born", TWINS), ("password", typed)]).await.is_in()
    };
    let digits = "0234567890123456";
    assert!(is_in("structured", digits, "0234-5678-9012-3456").await);
    assert!(is_in("pattern", digits, " 0234 5678 9012 3456 ").await);
    assert!(is_in("structured", digits, digits).await);
    assert!(!is_in("structured", digits, "0234-5678-9012-3457").await);
    assert!(!is_in("standard", digits, "0234-5678-9012-3456").await);
    assert!(is_in("standard", "0234-5678", "0234-5678").await, "a password may have hyphens");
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
async fn many_requests_at_once_get_no_more_tries() {
    let site = form_in(json!({"tupleMaxFailures": "3"}), json!({"failureFactor": 1000})).await;
    assert_eq!(all_at_once(&site, TWINS, &["wrong"; 12]).await, 0);
    for name in ["ada", "bea", "cat"] {
        // Each comparison is a failure of everybody in question, so these are all that there were.
        assert_eq!(site.failures(name).await, 3, "{name}");
    }
    assert_eq!(all_at_once(&site, TWINS, &["first"; 3]).await, 0);

    // The failures of one person are theirs.
    let alone = "1999-09-09";
    let people = [born("dan", alone, "right")];
    let step = json!(["R", "multi-attribute-password-form", {"matchAttributes": "born", "tupleMaxFailures": "1"}]);
    let site = Site::with_step_and("browserFlow", step, &people, json!({"failureFactor": 4})).await;
    assert_eq!(all_at_once(&site, alone, &["wrong"; 12]).await, 0);
    assert_eq!(site.failures("dan").await, 4);
    assert_eq!(all_at_once(&site, alone, &["right"]).await, 0);
}

/// If a realm does not count the failures of its people, those of the values are the only limit, also for one person.
#[tokio::test]
async fn one_person_has_no_more_tries_in_a_realm_that_counts_no_failures() {
    let (born_on, off) = ("1999-09-09", json!({"bruteForceProtected": false}));
    let people = [born("dan", born_on, "right")];
    let step = json!(["R", "multi-attribute-password-form", {"matchAttributes": "born", "tupleMaxFailures": "3"}]);
    let site = Site::with_step_and("browserFlow", step, &people, off).await;
    // They have used up the tries, so not even the right one helps now.
    assert_eq!(all_at_once(&site, born_on, &["wrong"; 12]).await, 0);
    assert_eq!(all_at_once(&site, born_on, &["right"; 3]).await, 0);
}

/// The secret of the example of the platform. Its key is a variable of the program, so the test runs itself with it.
#[tokio::test]
async fn a_sealed_secret_gets_no_more_tries_either() {
    let example: Value = serde_json::from_str(include_str!("../../src/testdata/voter-secret-v1.json")).unwrap();
    if std::env::var("MASTER_SECRET").is_err() {
        let mut same = std::process::Command::new(std::env::current_exe().unwrap());
        same.args(["--exact", "attributes::a_sealed_secret_gets_no_more_tries_either", "--nocapture"]);
        let done = same.env("MASTER_SECRET", example["master"].as_str().unwrap()).output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        return;
    }
    let (day, code, right) = ("2001-01-01", "login-code", example["plaintext"].as_str().unwrap());
    let attribute = |name: &str, more: Value| {
        let mut attribute = json!({"name": name, "permissions": {"view": ["admin"], "edit": ["admin"]}});
        attribute.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        attribute
    };
    let secret = json!({"annotations": {"sequent.secret": "true"}});
    let names = ["username", "email", "firstName", "lastName", "born"].map(|name| attribute(name, json!({})));
    let names = [&names[..], &[attribute(code, secret)]].concat();
    let profile = json!({"attributes": names});
    let realm = json!({
        "realm": "tenant-tenant-event-event", "failureFactor": 3,
        "components": {"org.keycloak.userprofile.UserProfileProvider": [{
            "providerId": "declarative-user-profile", "config": {"kc.user.profile.config": [profile.to_string()]},
        }]},
    });
    let mut eve = person("eve", json!({"attributes": {"born": [day], code: [example["envelope"]]}}));
    eve["id"] = example["user"].clone();
    let own = json!({
        "matchAttributes": "born", "credentialPolicy": "SECRET_ATTRIBUTE", "credentialSecretAttribute": code,
        "tupleMaxFailures": "1",
    });
    let step = json!(["R", "multi-attribute-password-form", own]);
    let site = Site::with_step_and("browserFlow", step, &[eve], realm).await;
    assert_eq!(all_at_once(&site, day, &[right]).await, 1);
    assert_eq!(all_at_once(&site, day, &["wrong"; 12]).await, 0);
    site.settle_failures(&site.user("eve").await.id).await.unwrap();
    assert_eq!(site.failures("eve").await, 3);
    assert_eq!(all_at_once(&site, day, &[right]).await, 0);
}

#[tokio::test]
async fn a_right_password_gives_the_try_back() {
    let site = form_in(json!({"tupleMaxFailures": "2"}), json!({"failureFactor": 1000})).await;
    for passwords in [["first"], ["first"], ["wrong"], ["first"], ["first"], ["wrong"]] {
        let is_right = passwords == ["first"];
        assert_eq!(all_at_once(&site, TWINS, &passwords).await, usize::from(is_right), "{passwords:?}");
    }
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
    assert_eq!((wrong.0, &wrong.1["error"]), (400, &json!("invalid_grant")));
    for (born, password) in
        [("02031980", "second"), ("01011900", "first"), ("01011990", "pw"), ("", ""), ("99999999", "x")]
    {
        assert_eq!(grant(born, password).await, wrong, "{born}");
    }
}
