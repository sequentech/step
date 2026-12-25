// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The step of the login.

use crate::support::{PHONE, Site, all, codes, other_than, person, with_code};
use serde_json::json;

#[tokio::test]
async fn a_code_lets_people_in_once() {
    let settings = json!({"messageCourierAttribute": "EMAIL", "autoCreateCredentialAttribute": "true"});
    let site = Site::new(all([with_code(&settings), json!({"users": [person("ada", json!({}))]})])).await;
    let (mut browser, page) = site.with_password("ada").await;
    assert_eq!((page.kind(), page.names()), ("code", vec!["code", "resend"]), "{page:?}");
    let code = codes("ada@x.test", 1).await.remove(0);
    // Asking again at once sends nothing, nor does loading the page.
    let page = browser.answer(&page, &[("resend", "true")]).await;
    codes("ada@x.test", 1).await;
    // Another login of the same user has a code of its own.
    let (mut other, theirs) = site.with_password("ada").await;
    let second = codes("ada@x.test", 2).await.remove(1);
    if second != code {
        let refused = other.answer(&theirs, &[("code", &code)]).await;
        assert!(!refused.is_in() && !refused.error().is_empty(), "{refused:?}");
    }
    let page = browser.answer(&page, &[("code", other_than(&code))]).await;
    assert!(!page.error().is_empty(), "{page:?}");
    let done = browser.answer(&page, &[("code", &code)]).await;
    assert!(done.is_in(), "{done:?}");
    let again = browser.answer(&page, &[("code", &code)]).await;
    assert!(!again.is_in(), "{again:?}");
    assert_eq!(site.credentials("ada").await, ["password", "message-otp"]);
}

#[tokio::test]
async fn after_too_many_tries_the_right_code_does_not_help() {
    let settings = json!({"messageCourierAttribute": "SMS", "max-code-attempts": "2"});
    let user = person("bea", json!({"attributes": {PHONE: ["+34600000001"]}}));
    let site = Site::new(all([with_code(&settings), json!({"users": [user]})])).await;
    let (mut browser, page) = site.with_password("bea").await;
    let code = codes("+34600000001", 1).await.remove(0);
    let first = browser.answer(&page, &[("code", other_than(&code))]).await;
    assert_eq!(first.kind(), "code");
    let second = browser.answer(&first, &[("code", other_than(&code))]).await;
    assert_eq!(second.kind(), "error", "{second:?}");
    for answer in [("code", code.as_str()), ("resend", "true")] {
        let late = browser.answer(&first, &[answer]).await;
        assert_eq!(late.kind(), "error", "{late:?}");
    }
    codes("+34600000001", 1).await;
}

#[tokio::test]
async fn a_neutral_page_does_not_tell_who_has_no_contact() {
    let users = json!({"users": [
        person("cleo", json!({})), person("dan", json!({"email": null})), person("eve", json!({"email": "lost@x.test"})),
    ]});
    let site = Site::new(all([with_code(&json!({"messageCourierAttribute": "EMAIL"})), users])).await;
    let mut pages = Vec::new();
    for name in ["cleo", "dan", "eve"] {
        let (mut browser, page) = site.with_password(name).await;
        let wrong = browser.answer(&page, &[("code", "")]).await;
        let parts = |page: &serde_json::Value| {
            json!([page["kind"], page["title"], page["text"], page["data"]["digits"], page["form"]["buttons"][0]])
        };
        let (error, _) = wrong.error().split_once(" code_id: ").unwrap();
        pages.push((parts(&page.page), page.names().join(" "), parts(&wrong.page), error.to_owned()));
    }
    assert_eq!(pages[0], pages[1]);
    assert_eq!(pages[0], pages[2]);
}
