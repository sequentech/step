// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Required actions in which people confirm the contacts that they have, and the change of the channel by its first id.

use crate::support::{PHONE, Site, all, codes, other_than, person, with_actions};
use ik_testkit::TestMail;
use serde_json::json;

#[tokio::test]
async fn a_code_to_the_own_contacts_sets_up_codes_as_the_second_factor() {
    const ACTION: &str = "message-otp-ra";
    let more = json!({"requiredActions": [ACTION], "attributes": {PHONE: ["+34600000010"]}});
    let site = Site::new(all([with_actions(&[ACTION]), json!({"users": [person("kay", more)]})])).await;
    let (mut browser, page) = site.with_password("kay").await;
    assert_eq!(page.names(), ["code", "resend"], "{page:?}");
    let first = codes("kay@x.test", 1).await;
    assert_eq!(codes("+34600000010", 1).await, first, "the same one for both");

    // Another one is sent after a minute, and counts instead.
    let page = browser.answer(&page, &[("resend", "true")]).await;
    codes("kay@x.test", 1).await;
    site.clock.advance(61);
    let mut page = browser.answer(&page, &[("resend", "true")]).await;
    let code = codes("kay@x.test", 2).await.remove(1);
    for wrong in [first[0].as_str(), other_than(&code)] {
        // Codes are drawn by lot.
        if wrong != code {
            page = browser.answer(&page, &[("code", wrong)]).await;
            assert!(!page.error().is_empty(), "{page:?}");
        }
    }
    assert_eq!(site.credentials("kay").await, ["password"]);
    assert_eq!(site.user("kay").await.required_actions, [ACTION]);
    let done = browser.answer(&page, &[("code", &code)]).await;
    assert!(done.is_in(), "{done:?}");
    assert_eq!(site.credentials("kay").await, ["password", "message-otp"]);
    assert!(site.user("kay").await.required_actions.is_empty());
}

#[tokio::test]
async fn whoever_has_not_confirmed_the_address_does_it_with_a_code() {
    let actions = with_actions(&["verify-email-otp-ra"]);
    // Nobody has to be told to do it.
    let lea = person("lea", json!({"emailVerified": false, "attributes": {PHONE: ["+34600000011"]}}));
    let site = Site::new(all([actions, json!({"users": [lea, person("mia", json!({}))]})])).await;
    let (mut browser, page) = site.with_password("lea").await;
    assert_eq!(page.names(), ["code", "resend"], "{page:?}");
    let code = codes("lea@x.test", 1).await.remove(0);
    codes("+34600000011", 0).await;
    let page = browser.answer(&page, &[("code", other_than(&code))]).await;
    assert!(!page.error().is_empty() && !site.user("lea").await.email_verified, "{page:?}");
    let done = browser.answer(&page, &[("code", &code)]).await;
    assert!(done.is_in() && site.user("lea").await.email_verified, "{done:?}");
    // This is about the address, and no second factor.
    assert_eq!(site.credentials("lea").await, ["password"]);
    for name in ["lea", "mia"] {
        let (_, page) = site.with_password(name).await;
        assert!(page.is_in(), "{name}: {page:?}");
    }
}

/// Realms have it with this id, and with settings of its own.
#[tokio::test]
async fn the_channel_changes_under_the_first_id_as_well() {
    const ACTION: &str = "messaging-app-otp-ra";
    let mut mails = TestMail::start().await;
    let offer = json!({"version": 1, "channels": [{"channel": "EMAIL", "purposes": ["OTP", "NOTICE"]}]});
    let mut actions = with_actions(&[ACTION]);
    actions["requiredActions"][0]["config"] = json!({"length": "8"});
    let realm = json!({
        "attributes": {"sequent.messaging": offer.to_string()}, "smtpServer": mails.settings(),
        "users": [person("noa", json!({"requiredActions": [ACTION]}))],
    });
    let site = Site::with_senders(all([actions, realm])).await;
    let (mut browser, page) = site.with_password("noa").await;
    let entered = [("channel", "EMAIL"), ("contact", "new@x.test"), ("sequent.message-consent", "1:EMAIL")];
    let page = browser.answer(&page, &entered).await;
    assert_eq!(page.names()[..2], ["code", "resend"], "{page:?}");
    let mail = mails.next().await;
    assert_eq!((mail.to.as_str(), site.user("noa").await.email.as_deref()), ("new@x.test", Some("noa@x.test")));
    let mut words = mail.text.split(|c: char| !c.is_ascii_digit());
    let code = words.find(|word| word.len() == 8).unwrap_or_else(|| panic!("no code: {}", mail.text));
    let done = browser.answer(&page, &[("code", code)]).await;
    assert!(done.is_in(), "{done:?}");
    let user = site.user("noa").await;
    assert_eq!((user.email.as_deref(), user.email_verified), (Some("new@x.test"), true));
    assert_eq!(user.attributes.0["sequent.read-only.message-channel"], ["EMAIL"]);
    assert!(user.required_actions.is_empty());
}
