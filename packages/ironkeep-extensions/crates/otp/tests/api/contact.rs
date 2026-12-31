// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The change of the channel for codes and notices.

use crate::support::{Browser, Shown, Site, all, code_in, other_than, person, with_actions, with_code};
use ik_testkit::TestMail;
use sequent_messaging::{
    Messaging,
    sender::Policy,
    sms::{Outbox, Sms},
};
use serde_json::{Value, json};

const CHANGE: &str = "message-channel-ra";

/// Hal, who has to change his channel, and Ida, who has none of this to do.
async fn site(mails: &TestMail, more: Value) -> Site {
    let offer = json!({"version": 1, "channels": [
        {"channel": "EMAIL", "purposes": ["OTP", "NOTICE"]}, {"channel": "SMS", "purposes": ["OTP"]},
        {"channel": "WHATSAPP", "purposes": ["OTP"]},
    ]});
    let realm = json!({
        "attributes": {"sequent.messaging": offer.to_string()},
        "smtpServer": mails.settings(),
        "users": [person("hal", json!({"requiredActions": [CHANGE]})), person("ida", json!({}))],
    });
    Site::with_senders(all([with_actions(&[CHANGE]), realm, more])).await
}

/// Goes on to a new address, with the consent that the page asks for.
async fn enter(browser: &mut Browser<'_>, page: &Shown, address: &str) -> Shown {
    let page = browser.answer(page, &[("channel", "EMAIL")]).await;
    assert_eq!(page.names(), ["channel", "contact", "sequent.message-consent", "changeValue"], "{page:?}");
    let consent = [("sequent.message-consent", "1:EMAIL")];
    browser.answer(&page, &[&[("channel", "EMAIL"), ("contact", address)][..], &consent].concat()).await
}

#[tokio::test]
async fn a_new_address_counts_once_its_code_came_back_and_the_old_one_hears_of_it() {
    let mut mails = TestMail::start().await;
    let site = site(&mails, json!({})).await;
    let (mut browser, page) = site.with_password("hal").await;
    let options: Vec<_> = page.page["form"]["fields"][0]["options"].as_array().unwrap().iter().collect();
    // Nobody sends to WhatsApp here.
    assert_eq!(options.iter().map(|option| option["value"].as_str().unwrap()).collect::<Vec<_>>(), ["SMS", "EMAIL"]);
    let page = enter(&mut browser, &page, "New@x.test").await;
    assert_eq!(page.names()[..2], ["code", "resend"], "{page:?}");
    assert!(!page.page.to_string().contains("new@x.test"), "{page:?}");
    let mail = mails.next().await;
    assert_eq!(mail.to, "new@x.test");
    let code = code_in(&mail.text);
    let page = browser.answer(&page, &[("code", other_than(code))]).await;
    assert_eq!(site.user("hal").await.email.as_deref(), Some("hal@x.test"));
    let done = browser.answer(&page, &[("code", code)]).await;
    assert!(done.is_in(), "{done:?}");
    let user = site.user("hal").await;
    assert_eq!((user.email.as_deref(), user.email_verified), (Some("new@x.test"), true));
    assert_eq!(user.attributes.0["sequent.read-only.message-channel"], ["EMAIL"]);
    // From now on codes are something that Hal has set up.
    assert_eq!(site.credentials("hal").await, ["password", "message-otp"]);
    assert_eq!(mails.next().await.to, "hal@x.test");
}

#[tokio::test]
async fn nothing_is_sent_without_consent_or_to_what_is_no_contact() {
    let mut mails = TestMail::start().await;
    let site = site(&mails, json!({})).await;
    let (mut browser, mut page) = site.with_password("hal").await;
    let agreed = ("sequent.message-consent", "1:EMAIL");
    for answer in [
        &[("channel", "WHATSAPP"), ("contact", "+34600000003"), ("sequent.message-consent", "1:WHATSAPP")][..],
        &[("channel", "EMAIL"), ("contact", "new@x.test")],
        &[("channel", "EMAIL"), ("contact", "new@x.test"), ("sequent.message-consent", "1:SMS")],
        &[("channel", "EMAIL"), ("contact", "new"), agreed],
        &[("channel", "SMS"), ("contact", "600000003"), ("sequent.message-consent", "1:SMS")],
    ] {
        page = browser.answer(&page, answer).await;
        assert!(!page.names().contains(&"code") && page.page.to_string().contains("\"error\":"), "{page:?}");
    }
    assert!(mails.take().is_none());
}

#[tokio::test]
async fn the_address_of_somebody_else_stays_theirs() {
    let mut mails = TestMail::start().await;
    let site = site(&mails, json!({})).await;
    let (mut browser, page) = site.with_password("hal").await;
    let page = enter(&mut browser, &page, "ida@x.test").await;
    // Only who reads the mails of the address learns that somebody has it.
    assert!(page.names().contains(&"code") && page.error().is_empty(), "{page:?}");
    let mail = mails.next().await;
    let page = browser.answer(&page, &[("code", code_in(&mail.text))]).await;
    assert!(!page.is_in() && !page.error().is_empty(), "{page:?}");
    assert_eq!(site.user("hal").await.email.as_deref(), Some("hal@x.test"));
}

#[tokio::test]
async fn a_number_counts_once_its_code_came_back_and_leaves_the_address_alone() {
    let (mut mails, texts) = (TestMail::start().await, Outbox::default());
    assert!(Messaging { harvest: None, policy: Policy::default(), sms: Sms::Kept(texts.clone()) }.install());
    let site = site(&mails, json!({})).await;
    let (mut browser, page) = site.with_password("hal").await;
    let page = browser.answer(&page, &[("channel", "SMS")]).await;
    let entered = [("channel", "SMS"), ("contact", "+34600000003"), ("sequent.message-consent", "1:SMS")];
    let page = browser.answer(&page, &entered).await;
    let (number, text) = texts.lock().unwrap()[0].clone();
    assert_eq!(number, "+34600000003");
    let done = browser.answer(&page, &[("code", code_in(&text))]).await;
    assert!(done.is_in(), "{done:?}");
    let user = site.user("hal").await;
    assert_eq!(user.attributes.0["sequent.read-only.message-channel"], ["SMS"]);
    assert_eq!(user.attributes.0["sequent.read-only.message-number"], ["+34600000003"]);
    assert_eq!((user.email.as_deref(), user.email_verified), (Some("hal@x.test"), true));
    assert_eq!(mails.next().await.to, "hal@x.test");
}

#[tokio::test]
async fn guessing_the_code_of_somebody_elses_contact_comes_to_an_end() {
    let mut mails = TestMail::start().await;
    let site = site(&mails, json!({})).await;
    let (mut browser, page) = site.with_password("hal").await;
    let mut page = enter(&mut browser, &page, "new@x.test").await;
    let mail = mails.next().await;
    let code = code_in(&mail.text);
    // Five is what counts without a setting. Another address gives nobody more of them, and no other message at once.
    for _ in 0..4 {
        page = browser.answer(&page, &[("code", other_than(code))]).await;
        assert_eq!(page.kind(), "code", "{page:?}");
    }
    page = browser.answer(&page, &[("changeValue", "true")]).await;
    page = enter(&mut browser, &page, "third@x.test").await;
    assert!(!page.names().contains(&"code") && mails.take().is_none(), "{page:?}");
    let again = browser.answer(&page, &[("code", code)]).await;
    assert!(!again.is_in(), "{again:?}");
    assert_eq!(site.user("hal").await.email.as_deref(), Some("hal@x.test"));
}

#[tokio::test]
async fn after_too_many_tries_the_right_code_changes_nothing() {
    let mut mails = TestMail::start().await;
    let site = site(&mails, json!({})).await;
    let (mut browser, page) = site.with_password("hal").await;
    let mut page = enter(&mut browser, &page, "new@x.test").await;
    let mail = mails.next().await;
    let code = code_in(&mail.text);
    for _ in 0..4 {
        page = browser.answer(&page, &[("code", other_than(code))]).await;
    }
    let over = browser.answer(&page, &[("code", other_than(code))]).await;
    assert_eq!(over.kind(), "error", "{over:?}");
    for answer in [("code", code), ("resend", "true"), ("changeValue", "true")] {
        let late = browser.answer(&page, &[answer]).await;
        assert!(!late.is_in() && !late.names().contains(&"contact"), "{late:?}");
    }
    assert_eq!(site.user("hal").await.email.as_deref(), Some("hal@x.test"));
    assert!(mails.take().is_none());
}

#[tokio::test]
async fn nobody_changes_it_where_codes_go_elsewhere() {
    let mails = TestMail::start().await;
    // This step sends to addresses, whatever channel somebody has.
    let step = with_code(&json!({"messageCourierAttribute": "EMAIL"}));
    let site = site(
        &mails,
        json!({"authenticationFlows": step["authenticationFlows"], "authenticatorConfig": step["authenticatorConfig"]}),
    )
    .await;
    let (_, page) = site.with_password("hal").await;
    assert!(!page.names().contains(&"channel"), "{page:?}");
}
