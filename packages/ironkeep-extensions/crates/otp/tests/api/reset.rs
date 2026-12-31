// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Second factors that are taken away in the flow for a forgotten password.

use crate::support::{Browser, Shown, Site, all, flow, person};
use ik_testkit::TestMail;
use serde_json::{Value, json};

const WHO: &str = "reset-credentials-choose-user";
const MAIL: &str = "reset-credential-email";
const CODES: &str = "reset-message-otp";
const APPS: &str = "reset-otp-sequent";

/// A realm with these steps for a forgotten password. Ada has everything twice, Bea only a password.
async fn site(mails: &TestMail, steps: &[&str]) -> Site {
    let app = json!({
        "type": "otp", "secretData": r#"{"value":"12345678901234567890"}"#,
        "credentialData": r#"{"subType":"totp","digits":6,"counter":0,"period":30,"algorithm":"HmacSHA1"}"#,
    });
    let codes =
        json!({"type": "message-otp", "secretData": r#"{"nothing":"nothing"}"#, "credentialData": r#"{"setup":true}"#});
    let ada = json!({"credentials": [{"type": "password", "value": "pw"}, app, codes, app, codes]});
    let flow = flow(&steps.iter().map(|step| (*step, &Value::Null)).collect::<Vec<_>>());
    let realm = json!({
        "authenticationFlows": flow["authenticationFlows"], "resetCredentialsFlow": "mine",
        "resetPasswordAllowed": true, "smtpServer": mails.settings(),
        "users": [person("ada", ada), person("bea", json!({}))],
    });
    Site::with_senders(all([realm])).await
}

/// Says whose password it is that somebody has forgotten.
async fn forgot(browser: &mut Browser<'_>, name: &str) -> Shown {
    let page = browser.start().await;
    let mut links = page.page["links"].as_array().unwrap().iter();
    let link = links.find(|link| link["rel"] == "forgot-password").unwrap()["href"].as_str().unwrap();
    let page = browser.open(link).await;
    browser.answer(&page, &[("username", name)]).await
}

#[tokio::test]
async fn whoever_opens_the_mail_loses_the_factors_of_the_step_and_no_others() {
    for (steps, left) in [
        (&[WHO, MAIL, CODES][..], &["password", "otp", "otp"][..]),
        (&[WHO, MAIL, APPS], &["password", "message-otp", "message-otp"]),
        (&[WHO, MAIL, CODES, APPS], &["password"]),
    ] {
        let mut mails = TestMail::start().await;
        let site = site(&mails, steps).await;
        for (name, left) in [("ada", left), ("bea", &["password"])] {
            let before = site.credentials(name).await;
            let mut browser = site.browser();
            forgot(&mut browser, name).await;
            assert_eq!(site.credentials(name).await, before, "{name} has not opened the mail yet");
            // Whoever has nothing to lose goes on as well.
            let done = browser.open(mails.next().await.link()).await;
            assert!(done.is_in(), "{name}, {steps:?}: {done:?}");
            assert_eq!(site.credentials(name).await, left, "{name}, {steps:?}");
            assert!(site.user(name).await.required_actions.is_empty());
        }
    }
}

#[tokio::test]
async fn a_name_alone_takes_nothing_away() {
    // Each has its turn before the mail, when nobody has proven anything.
    for step in [CODES, APPS] {
        let mails = TestMail::start().await;
        let site = site(&mails, &[WHO, step, MAIL]).await;
        let before = site.credentials("ada").await;
        let page = forgot(&mut site.browser(), "ada").await;
        assert!(!page.is_in(), "{step}: {page:?}");
        assert_eq!((site.credentials("ada").await, before.len()), (before, 5), "{step}");
    }
}
