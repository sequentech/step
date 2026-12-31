// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The step of the login.

use crate::support::{PHONE, Shown, Site, all, codes, enrollment, flow, other_than, person, with_code, with_flow};
use serde_json::{Value, json};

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

/// Which code it is, for programs and for people.
fn progress(page: &Shown) -> (Value, Vec<&str>) {
    let words = page.page["text"].as_str().unwrap_or_default().split('\n').collect();
    (page.page["data"]["progress"].clone(), words)
}

#[tokio::test]
async fn steps_with_the_same_settings_have_codes_of_their_own_and_say_which_one_it_is() {
    let settings =
        json!({"messageCourierAttribute": "EMAIL", "max-code-attempts": "2", "code-progress-policy": "SHOW"});
    let site = Site::new(enrollment(&[settings.clone(), settings])).await;
    let mut browser = site.browser();
    let form = browser.start().await;
    let first = browser.answer(&form, &[("email", "ivy@x.test")]).await;
    let code = codes("ivy@x.test", 1).await.remove(0);
    let wrong = browser.answer(&first, &[("code", other_than(&code))]).await;
    assert!(!wrong.error().is_empty(), "{wrong:?}");
    for page in [&first, &wrong] {
        let (data, words) = progress(page);
        assert_eq!((data, &words[..2]), (json!({"step": 1, "of": 2}), &["Code 1 of 2", "One of 2"][..]), "{page:?}");
    }
    let second = browser.answer(&wrong, &[("code", &code)]).await;
    assert!(second.kind() == "code" && second.error().is_empty(), "{second:?}");
    let (data, words) = progress(&second);
    assert_eq!((data, &words[..2]), (json!({"step": 2, "of": 2}), &["Code 2 of 2", "The last"][..]), "{second:?}");
    // The wrong code of the first step does not count here.
    let own = codes("ivy@x.test", 2).await.remove(1);
    let page = browser.answer(&second, &[("code", other_than(&own))]).await;
    assert_eq!(page.kind(), "code", "{page:?}");
    let done = browser.answer(&page, &[("code", &own)]).await;
    assert_eq!(done.kind(), "test-ending", "{done:?}");
}

#[tokio::test]
async fn a_page_counts_codes_only_where_it_may_name_the_contact() {
    let settings =
        |more: Value| all([json!({"messageCourierAttribute": "EMAIL", "autoCreateCredentialAttribute": "true"}), more]);
    let (show, named) = ("code-progress-policy", "code-page-disclosure");
    for (count, more, is_shown) in [
        (2, json!({show: "SHOW", named: "NAMED"}), true),
        (2, json!({show: "SHOW", named: "NEUTRAL"}), false),
        (2, json!({show: "SHOW"}), false),
        (2, json!({show: "NONE", named: "NAMED"}), false),
        (2, json!({named: "NAMED"}), false),
        (1, json!({show: "SHOW", named: "NAMED"}), false),
    ] {
        let settings = settings(more);
        let mut steps = vec![("auth-username-password-form", &Value::Null)];
        steps.extend(vec![("message-otp-authenticator", &settings); count]);
        let site = Site::new(all([flow(&steps), json!({"users": [person("jan", json!({}))]})])).await;
        let (_, page) = site.with_password("jan").await;
        let (data, words) = progress(&page);
        assert_eq!((page.kind(), data.is_object()), ("code", is_shown), "{settings} {page:?}");
        assert_eq!(words[0] == "Code 1 of 2", is_shown, "{settings} {page:?}");
        assert!(is_shown || !page.page["text"].as_str().unwrap().contains("ne of "), "{settings} {page:?}");
    }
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

/// Whoever has gone back and corrected the contact, or the name, gets a code there as soon as another one may leave. Until
/// then the page does not speak of a message that nobody has sent.
#[tokio::test]
async fn whoever_comes_after_a_correction_gets_a_code_of_their_own() {
    let settings = json!({"messageCourierAttribute": "EMAIL", "code-page-disclosure": "NAMED"});
    let login = crate::support::flow(&[("auth-username-form", &json!(null)), ("message-otp-authenticator", &settings)]);
    let users = json!({"users": [person("rob", json!({})), person("sue", json!({}))]});
    for (realm, field, [old, new]) in [
        (enrollment(std::slice::from_ref(&settings)), "email", ["tom@x.test", "uma@x.test"]),
        (all([login, users]), "username", ["rob", "sue"]),
    ] {
        let site = Site::new(realm).await;
        let mut browser = site.browser();
        let form = browser.start().await;
        let contact = |who: &str| format!("{}@x.test", who.trim_end_matches("@x.test"));
        let is_sent = |page: &serde_json::Value| match page["text"].as_str().unwrap() {
            "messageOtp.auth.noCode" => false,
            text => text.starts_with("messageOtp.auth.address") || panic!("{text}"),
        };
        for (seconds, who, sent, counts) in [
            (0, old, true, [1, 0]),
            (0, new, false, [1, 0]),
            (0, old, true, [1, 0]),
            // Going back alone sends nothing.
            (61, old, true, [1, 0]),
            (0, new, true, [1, 1]),
            (0, old, false, [1, 1]),
        ] {
            site.clock.advance(seconds);
            let page = browser.answer(&form, &[(field, who)]).await;
            assert_eq!((page.kind(), is_sent(&page.page)), ("code", sent), "{who} {page:?}");
            for (who, count) in [old, new].into_iter().zip(counts) {
                codes(&contact(who), count).await;
            }
        }
        let page = browser.answer(&form, &[(field, new)]).await;
        let code = codes(&contact(new), 1).await.remove(0);
        let done = browser.answer(&page, &[("code", &code)]).await;
        assert!(done.is_in() || done.kind() == "test-ending", "{done:?}");
    }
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

/// The same where a contact alone is not enough: a step that nobody has to pass asks for a code all the same, but it sends
/// one only to those who have set that up.
#[tokio::test]
async fn an_optional_neutral_step_does_not_tell_who_has_set_up_codes() {
    let settings = json!({"messageCourierAttribute": "EMAIL"});
    let with = |credentials: serde_json::Value| json!({"credentials": credentials});
    let ready = with(json!([{"type": "message-otp", "secretData": "{}", "credentialData": r#"{"setup":true}"#}]));
    let users = json!({"users": [
        person("vic", json!({})), person("wes", with(json!([]))), person("xia", json!({"email": null})),
        person("yan", json!({"enabled": false})), person("zoe", ready),
    ]});
    let flow = with_flow("auth-username-form", "REQUIRED", &CHOICE, &settings);
    let site = Site::new(all([flow, users])).await;
    let mut seen = Vec::new();
    for name in ["nobody", "vic", "wes", "xia", "yan", "zoe"] {
        let mut browser = site.browser();
        let page = browser.start().await;
        let page = browser.answer(&page, &[("username", name)]).await;
        let wrong = browser.answer(&page, &[("code", "")]).await;
        let error = wrong.error().split_once(" code_id: ").map(|(error, _)| error.to_owned());
        site.clock.advance(61);
        let again = browser.answer(&page, &[("resend", "true")]).await;
        let parts = [&page, &wrong, &again].map(|shown| {
            let page = &shown.page;
            json!([page["kind"], page["title"], page["text"], page["data"]["digits"], shown.names()])
        });
        seen.push((parts, error));
    }
    assert!(seen.iter().all(|other| *other == seen[0]), "{seen:?}");
    assert_eq!(seen[0].0[0][0], "code");
    codes("zoe@x.test", 2).await;
    for name in ["vic", "wes", "yan"] {
        codes(&format!("{name}@x.test"), 0).await;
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
    // The flow has no step for this one.
    let passkey = json!({"credentials": [
        {"type": "password", "value": "pw"},
        {"type": "webauthn-passwordless", "secretData": "{}", "credentialData": "{}"},
    ]});
    let users = json!({"users": [person("joy", json!({})), person("kim", app), person("lou", passkey)]});
    let flow = with_flow("auth-username-password-form", "REQUIRED", &CHOICE, &settings);
    let site = Site::new(all([flow, users.clone()])).await;
    for (name, credentials) in
        [("joy", &["password", "message-otp"][..]), ("lou", &["password", "webauthn-passwordless", "message-otp"])]
    {
        let (mut browser, page) = site.with_password(name).await;
        let code = codes(&format!("{name}@x.test"), 1).await.remove(0);
        assert!(browser.answer(&page, &[("code", &code)]).await.is_in());
        assert_eq!(site.credentials(name).await, credentials);
    }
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
