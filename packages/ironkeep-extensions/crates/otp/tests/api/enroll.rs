// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The step in an enrollment: there is no user yet, and the contacts are in the notes of the form.

use crate::support::{FORM_STEP, PHONE, Site, all, codes, number_of_form, person};
use serde_json::{Value, json};

const MESSAGE_NUMBER: &str = "sequent.read-only.message-number";
const NEW: &str = "+34600000010";

/// A form that notes these contacts, their code, and whatever comes after an enrollment.
fn enrollment(notes: &Value, settings: Value) -> Value {
    let step = |at: usize, name: &str, config: &str| {
        json!({
            "requirement": "REQUIRED", "priority": at, "authenticator": name, "authenticatorFlow": false,
            "authenticatorConfig": config,
        })
    };
    let settings = all([json!({"deferredUserAttribute": "true"}), settings]);
    json!({
        "authenticationFlows": [{
            "alias": "mine", "providerId": "basic-flow", "topLevel": true, "builtIn": false,
            "authenticationExecutions": [
                step(0, FORM_STEP, "form"), step(1, "message-otp-authenticator", "codes"), step(2, FORM_STEP, "end"),
                {"requirement": "REQUIRED", "priority": 3, "authenticator": "auth-username-form", "authenticatorFlow": false},
            ],
        }],
        "authenticatorConfig": [
            {"alias": "form", "config": {"notes": notes.to_string()}}, {"alias": "codes", "config": settings},
            {"alias": "end", "config": {}},
        ],
        "browserFlow": "mine",
    })
}

/// Types the code that `to` has got. The error of the page, if the enrollment does not go on.
async fn enroll(notes: Value, settings: Value, others: Value, to: &str) -> Option<String> {
    let site = Site::new(all([enrollment(&notes, settings), json!({"users": others})])).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    assert_eq!(page.kind(), "code", "{page:?}");
    let code = codes(to, 1).await.remove(0);
    let page = browser.answer(&page, &[("code", &code)]).await;
    if page.kind() == "username" { None } else { Some(page.error().to_owned()) }
}

fn is_in_use(error: Option<String>) -> bool {
    error.is_some_and(|error| error.starts_with("resetAppOtp.auth.error.maxReceiverReuse"))
}

fn sms() -> Value {
    json!({"messageCourierAttribute": "SMS"})
}

#[tokio::test]
async fn a_number_counts_wherever_an_account_has_it() {
    let others = json!([person("ada", json!({"attributes": {MESSAGE_NUMBER: [NEW]}}))]);
    assert!(is_in_use(enroll(json!({PHONE: NEW}), sms(), others, NEW).await));
}

#[tokio::test]
async fn a_number_is_the_same_in_another_spelling() {
    let others = json!([person("ada", json!({"attributes": {PHONE: [NEW]}}))]);
    assert!(is_in_use(enroll(json!({PHONE: "+34 (600) 00-00.10"}), sms(), others, NEW).await));
}

#[tokio::test]
async fn an_account_gets_its_number_in_one_spelling() {
    assert_eq!(enroll(json!({PHONE: " +34 600 000 010"}), sms(), json!([]), NEW).await, None);
    assert_eq!(number_of_form().as_deref(), Some(NEW));
}

#[tokio::test]
async fn a_code_that_goes_two_ways_does_not_tell_whose_the_other_contact_is() {
    let others = json!([person("ada", json!({"attributes": {PHONE: [NEW]}}))]);
    let notes = json!({"email": "new@x.test", PHONE: NEW});
    let both = json!({"messageCourierAttribute": "BOTH"});
    assert_eq!(enroll(notes, both, others, "new@x.test").await, None);
}

#[tokio::test]
async fn whoever_enrolls_gets_the_code_where_they_chose() {
    let notes = json!({
        "email": "new@x.test", PHONE: NEW, "sequent.otp-channel": "SMS", "sequent.offered-otp-channels": "EMAIL,SMS",
    });
    assert_eq!(enroll(notes, json!({"messageCourierAttribute": "chosen"}), json!([]), NEW).await, None);
}
