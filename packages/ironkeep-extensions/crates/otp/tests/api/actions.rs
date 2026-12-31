// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The required actions.

use crate::support::{PHONE, Site, all, codes, other_than, person, with_actions};
use serde_json::json;

#[tokio::test]
async fn a_new_address_counts_once_its_code_came_back() {
    let user = person("fay", json!({"requiredActions": ["email-otp-ra"], "emailVerified": false}));
    let site = Site::new(all([with_actions(&["email-otp-ra"]), json!({"users": [user]})])).await;
    let (mut browser, page) = site.with_password("fay").await;
    assert_eq!(page.names(), ["contact"], "{page:?}");
    let page = browser.answer(&page, &[("contact", "not an address")]).await;
    assert!(!page.error().is_empty());
    let page = browser.answer(&page, &[("contact", "New@x.test")]).await;
    let code = codes("new@x.test", 1).await.remove(0);
    let page = browser.answer(&page, &[("code", other_than(&code))]).await;
    assert_eq!(site.user("fay").await.email.as_deref(), Some("fay@x.test"));
    let done = browser.answer(&page, &[("code", &code)]).await;
    assert!(done.is_in(), "{done:?}");
    let user = site.user("fay").await;
    assert_eq!((user.email.as_deref(), user.email_verified), (Some("new@x.test"), true));
    assert!(user.required_actions.is_empty());
    assert_eq!(site.credentials("fay").await, ["password", "message-otp"]);
}

#[tokio::test]
async fn whoever_has_no_second_factor_chooses_one() {
    let actions = with_actions(&["mfa-method-selector", "mobile-otp-ra"]);
    let site = Site::new(all([actions, json!({"users": [person("gil", json!({}))]})])).await;
    let (mut browser, page) = site.with_password("gil").await;
    // Whatever is typed: only what the realm offers can be chosen.
    let page = browser.answer(&page, &[("requiredActionName", "email-otp-ra")]).await;
    assert_eq!(page.names(), ["requiredActionName"; 1], "{page:?}");
    let page = browser.answer(&page, &[("requiredActionName", "mobile-otp-ra")]).await;
    assert_eq!(page.names(), ["contact"], "{page:?}");
    let page = browser.answer(&page, &[("contact", "+34600000002")]).await;
    let code = codes("+34600000002", 1).await.remove(0);
    let done = browser.answer(&page, &[("code", &code)]).await;
    assert!(done.is_in(), "{done:?}");
    assert_eq!(site.user("gil").await.attributes.0[PHONE], ["+34600000002"]);
    // Now there is one.
    let (_, page) = site.with_password("gil").await;
    assert!(page.is_in(), "{page:?}");
}
