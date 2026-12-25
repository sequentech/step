// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The step of the login.

use crate::support::{PHONE, Site, all, codes, enrollment, other_than, person, with_code, with_flow};
use serde_json::json;

#[tokio::test]
async fn a_code_lets_people_in_once() {
    let settings = json!({"messageCourierAttribute": "EMAIL", "autoCreateCredentialAttribute": "true"});
    let site = Site::new(all([with_code(&settings), json!({"users": [person("ada", json!({}))]})])).await;
    let (mut browser, page) = site.with_password("ada").await;
    assert_eq!((page.kind(), page.names()), ("code", vec!["code", "resend"]), "{page:?}");
    // The page counts, and the button has its name at the end.
    let buttons = page.page["form"]["buttons"].as_array().unwrap();
    let resend = buttons.iter().find(|button| button["name"] == "resend").unwrap();
    let seconds = resend["wait"]["seconds"].as_u64().unwrap();
    assert!((1..=60).contains(&seconds) && resend["label"] == "messageOtp.auth.resend.button", "{resend}");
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

const NUMBER: &str = "+34600000002";

/// Somebody new who has given an address and a number. The first code goes to the address, the second one to both.
async fn site_with_two_codes() -> Site {
    let second = json!({"messageCourierAttribute": "BOTH", "max-code-attempts": "2"});
    Site::new(enrollment(&[json!({"messageCourierAttribute": "EMAIL"}), second])).await
}

#[tokio::test]
async fn each_step_of_an_enrollment_sends_its_own_code() {
    let site = site_with_two_codes().await;
    let mut browser = site.browser();
    let form = browser.start().await;
    let first = browser.answer(&form, &[("email", "flo@x.test"), (PHONE, NUMBER)]).await;
    let code = codes("flo@x.test", 1).await.remove(0);
    codes(NUMBER, 0).await;
    let second = browser.answer(&first, &[("code", &code)]).await;
    assert!(second.kind() == "code" && second.error().is_empty(), "{second:?}");
    let own = codes(NUMBER, 1).await.remove(0);
    assert_eq!(codes("flo@x.test", 2).await[1], own);
    if own != code {
        // Each step only knows its own.
        for (page, code) in [(&second, &code), (&first, &own)] {
            let refused = browser.answer(page, &[("code", code)]).await;
            assert!(refused.kind() == "code" && !refused.error().is_empty(), "{refused:?}");
        }
    }
    let done = browser.answer(&second, &[("code", &own)]).await;
    assert_eq!(done.kind(), "test-ending", "{done:?}");
}

#[tokio::test]
async fn going_back_and_forth_gives_neither_more_messages_nor_more_tries() {
    let site = site_with_two_codes().await;
    let mut browser = site.browser();
    let form = browser.start().await;
    let contacts = [("email", "flo@x.test"), (PHONE, NUMBER)];
    let first = browser.answer(&form, &contacts).await;
    let code = codes("flo@x.test", 1).await.remove(0);
    let second = browser.answer(&first, &[("code", &code)]).await;
    let own = codes(NUMBER, 1).await.remove(0);
    // Links to earlier pages still work, but not the code that was right, and nothing leaves before its time.
    for _ in 0..3 {
        browser.answer(&form, &[("email", "flo@x.test"), (PHONE, "+34600000009")]).await;
        browser.answer(&form, &contacts).await;
        for (page, answer) in [(&first, ("code", code.as_str())), (&first, ("resend", "true"))] {
            let page = browser.answer(page, &[answer]).await;
            assert_eq!(page.kind(), "code", "{page:?}");
        }
        browser.answer(&second, &[("resend", "true")]).await;
        browser.answer(&second, &[("back", "true")]).await;
    }
    codes("flo@x.test", 2).await;
    codes(NUMBER, 1).await;
    codes("+34600000009", 0).await;
    let page = browser.answer(&second, &[("code", other_than(&own))]).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    // After a minute the first step sends another code. The second one goes on where it was.
    site.clock.advance(61);
    browser.answer(&first, &[("resend", "true")]).await;
    let code = codes("flo@x.test", 3).await.remove(2);
    let page = browser.answer(&first, &[("code", &code)]).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    codes(NUMBER, 1).await;
    let page = browser.answer(&page, &[("code", other_than(&own))]).await;
    assert_eq!(page.kind(), "error", "{page:?}");
    let late = browser.answer(&second, &[("code", &own)]).await;
    assert_eq!(late.kind(), "error", "{late:?}");
    codes("flo@x.test", 3).await;
}

/// What a code has proven goes to the steps behind it. Only the channel that somebody has chosen is one to keep.
#[tokio::test]
async fn a_step_that_says_itself_where_codes_go_records_no_channel() {
    let site = Site::new(enrollment(&[json!({"messageCourierAttribute": "EMAIL"})])).await;
    let mut browser = site.browser();
    let form = browser.start().await;
    let page = browser.answer(&form, &[("email", "gus@x.test")]).await;
    let code = codes("gus@x.test", 1).await.remove(0);
    let done = browser.answer(&page, &[("code", &code)]).await;
    assert_eq!(done.page["text"], r#"["true",null,null]"#, "{done:?}");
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

/// Where a neutral step is not the only way on, or only for some, a name that nobody has goes the way of the others.
#[tokio::test]
async fn an_optional_neutral_step_does_not_tell_which_names_there_are() {
    let settings = json!({"messageCourierAttribute": "EMAIL", "autoCreateCredentialAttribute": "true"});
    let named = all([settings.clone(), json!({"code-page-disclosure": "NAMED"})]);
    let users = json!({"users": [person("hal", json!({})), person("ida", json!({"enabled": false}))]});
    let choice = ("REQUIRED", CHOICE);
    let condition =
        ("CONDITIONAL", [("REQUIRED", "conditional-user-configured"), ("REQUIRED", "message-otp-authenticator")]);
    for (need, steps) in [choice, condition] {
        for (settings, is_neutral) in [(&settings, true), (&named, false)] {
            let flow = with_flow("auth-username-form", need, &steps, settings);
            let site = Site::new(all([flow, users.clone()])).await;
            let mut kinds = Vec::new();
            for name in ["hal", "nobody"] {
                let mut browser = site.browser();
                let page = browser.start().await;
                let page = browser.answer(&page, &[("username", name)]).await;
                let parts = |page: &serde_json::Value| json!([page["kind"], page["title"], page["text"]]);
                let mut seen = vec![json!(page.names()), parts(&page.page)];
                if page.kind() == "code" {
                    seen.push(parts(&browser.answer(&page, &[("code", "")]).await.page));
                }
                kinds.push(seen);
            }
            assert_eq!(kinds[0] == kinds[1], is_neutral, "{need} {kinds:?}");
            assert_eq!(kinds[0][1][0], "code");
        }
    }
}

const CHOICE: [(&str, &str); 2] = [("ALTERNATIVE", "message-otp-authenticator"), ("ALTERNATIVE", "auth-otp-form")];

/// Accounts from a census have a contact, and nobody has set up a second factor for them.
#[tokio::test]
async fn whoever_has_only_a_contact_gets_a_code_after_the_password() {
    let settings = json!({"messageCourierAttribute": "EMAIL", "code-page-disclosure": "NAMED"});
    let app = json!({"credentials": [
        {"type": "password", "value": "pw"},
        {"type": "otp", "secretData": r#"{"value":"12345678901234567890"}"#,
         "credentialData": r#"{"subType":"totp","digits":6,"counter":0,"period":30,"algorithm":"HmacSHA1"}"#},
    ]});
    let users = json!({"users": [person("joy", json!({})), person("kim", app)]});
    let flow = with_flow("auth-username-password-form", "REQUIRED", &CHOICE, &settings);
    let site = Site::new(all([flow, users.clone()])).await;
    let (mut browser, page) = site.with_password("joy").await;
    let code = codes("joy@x.test", 1).await.remove(0);
    assert!(browser.answer(&page, &[("code", &code)]).await.is_in());
    assert_eq!(site.credentials("joy").await, ["password", "message-otp"]);
    // Whoever has an app is asked for that, as before.
    let (_, page) = site.with_password("kim").await;
    assert!(!page.is_in() && !page.names().contains(&"resend"), "{page:?}");
    codes("kim@x.test", 0).await;
    // Without the password nothing is sent to them.
    let site = Site::new(all([with_flow("auth-username-form", "REQUIRED", &CHOICE, &settings), users])).await;
    let mut browser = site.browser();
    let page = browser.start().await;
    let page = browser.answer(&page, &[("username", "joy")]).await;
    assert!(!page.is_in() && !page.names().contains(&"resend"), "{page:?}");
    codes("joy@x.test", 1).await;
}
