// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Codes that leave the server as they do in production.

use crate::support::{Site, all, code_in, person, with_code};
use ik_testkit::TestMail;
use serde_json::{Value, json};

/// Ada has chosen mails, Bea an app that nobody sends to here, and Cleo has chosen nothing.
async fn site(mails: &TestMail, settings: Value) -> Site {
    let chosen = |channel: &str| json!({"attributes": {"sequent.read-only.message-channel": [channel]}});
    let users = json!({
        "users": [person("ada", chosen("EMAIL")), person("bea", chosen("WHATSAPP")), person("cleo", json!({}))],
        "smtpServer": mails.settings(),
    });
    let usual = json!({"autoCreateCredentialAttribute": "true", "code-page-disclosure": "NAMED"});
    Site::with_senders(all([with_code(&all([usual, settings])), users])).await
}

#[tokio::test]
async fn whoever_has_chosen_mails_gets_the_code_there() {
    let mut mails = TestMail::start().await;
    let site = site(&mails, json!({"messageCourierAttribute": "CHOSEN"})).await;
    let (mut browser, page) = site.with_password("ada").await;
    let mail = mails.next().await;
    assert_eq!(mail.to, "ada@x.test");
    let text = page.page["text"].as_str().unwrap();
    assert!(page.kind() == "code" && text.contains("@x.test") && !text.contains("ada@"), "{page:?}");
    let done = browser.answer(&page, &[("code", code_in(&mail.text))]).await;
    assert!(done.is_in(), "{done:?}");
    // The platform reads from the events what was sent, and to whom only as far as it may be seen.
    let events = site.events_with("msgBody").await;
    let (body, code) = (events[0]["msgBody"].as_str().unwrap(), code_in(&mail.text));
    assert!(events.len() == 1 && events[0]["type"] == "communications", "{events:?}");
    assert!(body.contains("EMAIL") && !body.contains("ada@x.test") && !body.contains(code), "{body}");
}

#[tokio::test]
async fn a_link_arrives_as_one() {
    let mut mails = TestMail::start().await;
    let site = site(&mails, json!({"messageCourierAttribute": "EMAIL", "one-time-link": "true"})).await;
    let (mut browser, _) = site.with_password("cleo").await;
    let mail = mails.next().await;
    let done = browser.open(mail.link()).await;
    assert!(done.is_in(), "{done:?}\n{}", mail.text);
}

#[tokio::test]
async fn a_page_with_names_says_that_nothing_was_sent() {
    let mails = TestMail::start().await;
    let site = site(&mails, json!({"messageCourierAttribute": "EMAIL"})).await;
    mails.refuse("550 no");
    let (mut browser, page) = site.with_password("cleo").await;
    let text = page.page["text"].as_str().unwrap();
    assert!(page.kind() == "code" && !text.contains("@x.test"), "{page:?}");
    let wrong = browser.answer(&page, &[("code", "123456")]).await;
    assert!(!wrong.is_in(), "{wrong:?}");
}

#[tokio::test]
async fn nobody_gets_a_code_on_another_channel_than_theirs() {
    let mut mails = TestMail::start().await;
    let site = site(&mails, json!({"messageCourierAttribute": "EMAIL"})).await;
    let (_, page) = site.with_password("bea").await;
    assert!(!page.is_in(), "{page:?}");
    assert!(mails.take().is_none());
}
