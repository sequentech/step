// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The step with links instead of codes.

use crate::support::{Site, all, codes, person, with_code};
use serde_json::{Value, json};

/// Ada, who can ask for another link at once.
async fn site(more: Value) -> Site {
    let usual = json!({
        "one-time-link": "true", "messageCourierAttribute": "EMAIL", "autoCreateCredentialAttribute": "true",
        "resendCoudActivationTimer": "0",
    });
    let users = json!({"users": [person("ada", json!({})), person("dan", json!({"email": null}))]});
    Site::new(all([with_code(&all([usual, more])), users])).await
}

#[tokio::test]
async fn a_link_lets_people_in_once() {
    let site = site(json!({})).await;
    let (mut browser, page) = site.with_password("ada").await;
    assert_eq!((page.kind(), page.names()), ("info", vec!["resend"]), "{page:?}");
    let link = codes("ada@x.test", 1).await.remove(0);
    assert!(link.starts_with(&site.url), "{link}");
    let done = browser.open(&link).await;
    assert!(done.is_in(), "{done:?}");
    for mut browser in [browser, site.browser()] {
        let again = browser.open(&link).await;
        assert!(!again.is_in(), "{again:?}");
    }
    assert_eq!(site.credentials("ada").await, ["password", "message-otp"]);
}

#[tokio::test]
async fn only_the_link_of_the_last_message_counts_and_no_code_does() {
    let site = site(json!({"test-mode": "true", "test-mode-code": "123456"})).await;
    let (mut browser, mut page) = site.with_password("ada").await;
    let first = codes("ada@x.test", 1).await.remove(0);
    for code in ["", "123456", first.as_str()] {
        page = browser.answer(&page, &[("code", code)]).await;
        assert!(!page.is_in() && page.page["messages"][0]["level"] == "error", "{page:?}");
    }
    let page = browser.answer(&page, &[("resend", "true")]).await;
    assert_eq!(page.kind(), "info");
    let second = codes("ada@x.test", 2).await.remove(1);
    assert_ne!(first, second);
    let stale = site.browser().open(&first).await;
    assert!(!stale.is_in(), "{stale:?}");
    let done = browser.open(&second).await;
    assert!(done.is_in(), "{done:?}");
}

#[tokio::test]
async fn whoever_waits_gets_in_nowhere_without_the_link() {
    let site = site(json!({})).await;
    let (mut waiting, page) = site.with_password("ada").await;
    let link = codes("ada@x.test", 1).await.remove(0);
    let reader = site.browser().open(&link).await;
    // The page that waits, in another browser, is still only one that waits.
    let waiting = waiting.answer(&page, &[("code", "")]).await;
    assert!(!waiting.is_in(), "{reader:?} {waiting:?}");
}

#[tokio::test]
async fn a_neutral_page_does_not_tell_who_gets_no_link() {
    let site = site(json!({})).await;
    let mut pages = Vec::new();
    for name in ["ada", "dan"] {
        let (_, page) = site.with_password(name).await;
        let of = |part: &str| page.page[part].clone();
        pages.push(json!([of("kind"), of("title"), of("text"), of("messages"), of("form")["buttons"].clone()]));
    }
    assert_eq!(pages[0], pages[1]);
}
