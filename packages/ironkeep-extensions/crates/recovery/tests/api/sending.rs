// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What arrives after somebody has forgotten a password, and what it is good for.

use crate::support::{Browser, Shown, Site, person};
use ik_testkit::TestMail;
use sequent_messaging::{
    Messaging,
    sms::{Outbox, Sms},
};
use serde_json::{Value, json};

const NEW: &str = "correct horse battery staple";
/// The attribute with the end of a password.
const END: &str = "sequent.read-only.expirationDate";

/// A flow for forgotten passwords that sends something, with a mail server and an outbox for SMS. `browser` is the flow of
/// the login if it is not the usual one.
async fn site(sender: &str, browser: &[Value]) -> (Site, TestMail, Outbox) {
    let outbox = Outbox::default();
    assert!(Messaging { sms: Sms::Kept(outbox.clone()), ..Messaging::default() }.install());
    let mails = TestMail::start().await;
    let row = |name: &str, at: i64| json!({"authenticator": name, "requirement": "REQUIRED", "priority": at});
    let mut configs = vec![json!({"alias": "pace", "config": {"neutral-response-ms": "50"}})];
    let mut sending = row(sender, 2);
    sending["authenticatorConfig"] = json!("pace");
    let mut login = Vec::new();
    for (at, step) in browser.iter().enumerate() {
        let mut row = row(step[0].as_str().unwrap(), at as i64);
        if let Some(config) = step.get(1) {
            row["authenticatorConfig"] = json!("login");
            configs.push(json!({"alias": "login", "config": config}));
        }
        login.push(row);
    }
    let flow = |alias: &str, rows: Value| {
        json!({
            "alias": alias, "providerId": "basic-flow", "topLevel": true, "builtIn": false,
            "authenticationExecutions": rows,
        })
    };
    let forgotten = json!([row("forgot-password-choose-user", 1), sending, row("reset-password", 3)]);
    let mut flows = vec![flow("forgotten", forgotten)];
    let mut more = json!({
        "resetCredentialsFlow": "forgotten", "smtpServer": mails.settings(), "displayName": "Acme",
        "localizationTexts": {"en": {
            "newPassword.email.subject": "Password for {0}",
            "newPassword.email.htmlBody": "<p>It is <b>{1}</b></p>",
            "newPassword.email.textBody": "It is {1}",
            "newPassword.message.text": "{0}: {1}",
            "forgotPassword.sms.text": "{0} minutes: {1}",
        }},
    });
    // The enrollment form in which people log in. It has a name of its own for the attribute.
    let mut fields = flow(
        "fields",
        json!([{
            "authenticator": "deferred-registration-user-creation", "requirement": "REQUIRED", "priority": 0,
            "authenticatorConfig": "fields",
        }]),
    );
    (fields["providerId"], fields["topLevel"]) = (json!("form-flow"), json!(false));
    configs.push(json!({"alias": "fields", "config": {
        "form-mode": "LOGIN", "search-attributes": "firstName,lastName", "password-expiration-user-attribute": "over",
    }}));
    flows.push(fields);
    flows.push(flow(
        "form",
        json!([{
            "authenticator": "registration-page-form", "requirement": "REQUIRED", "priority": 0,
            "authenticatorFlow": true, "flowAlias": "fields",
        }]),
    ));
    (more["registrationFlow"], more["registrationAllowed"]) = (json!("form"), json!(true));
    if !login.is_empty() {
        flows.push(flow("mine", json!(login)));
        more["browserFlow"] = json!("mine");
    }
    more["authenticationFlows"] = json!(flows);
    more["authenticatorConfig"] = json!(configs);
    let bea = json!({"attributes": {
        "sequent.read-only.message-channel": ["SMS"], "sequent.read-only.mobile-number": ["+34600111222"],
    }});
    let mut gone = person("gone", json!({}));
    gone["enabled"] = json!(false);
    let ada = person("ada", json!({"emailVerified": true}));
    // Their passwords are over.
    let cat = person("cat", json!({"attributes": {END: ["1000"]}}));
    let dan = person("dan", json!({"attributes": {"over": ["1000"]}}));
    (Site::new(&[ada, person("bea", bea), cat, dan, gone], more).await, mails, outbox)
}

async fn ask(browser: &mut Browser<'_>, name: &str) -> Shown {
    let login = browser.start().await;
    let page = browser.go(login.link("forgot-password")).await;
    browser.answer(&page, &[("username", name), ("email", &format!("{name}@x.test"))]).await
}

/// Sets another password on the page that asks for it.
async fn change(browser: &mut Browser<'_>, page: &Shown) -> Shown {
    assert_eq!(page.fields()[..2], ["password-new", "password-confirm"], "{page:?}");
    browser.answer(page, &[("password-new", NEW), ("password-confirm", NEW)]).await
}

#[tokio::test]
async fn a_temporary_password_has_to_be_changed() {
    let (site, mut mails, _) = site("forgot-password-send-new-password", &[]).await;
    let mut browser = site.browser();
    let page = ask(&mut browser, "ada").await;
    let mail = mails.next().await;
    assert_eq!((&*mail.to, &*mail.subject), ("ada@x.test", "Password for Acme"));
    let password = mail.text.trim().strip_prefix("It is ").unwrap();
    // The first one is for the log of messages.
    assert_eq!(site.events().await, ["SEND_RESET_PASSWORD", "UPDATE_PASSWORD", "SEND_RESET_PASSWORD"]);
    assert!(!site.is_password("ada", "pw").await);
    let until: i64 = site.user("ada").await.attributes.0[END][0].parse().unwrap();
    assert!((7100..=7200).contains(&(until - site.clock.now())), "{until}");
    assert!(site.user("ada").await.email_verified);

    let page = browser.answer(&page, &[("username", "ada"), ("password", password)]).await;
    assert!(change(&mut browser, &page).await.is_in());
    assert!(!site.is_password("ada", password).await);
    assert!(site.is_password("ada", NEW).await);
}

async fn log_in(site: &Site, name: &str, password: &str) -> Shown {
    let mut browser = site.browser();
    let page = browser.start().await;
    browser.answer(&page, &[("username", name), ("password", password)]).await
}

#[tokio::test]
async fn only_the_temporary_password_ends() {
    let steps = [json!(["expiry-username-password-form", {}])];
    let (site, mut mails, _) = site("forgot-password-send-new-password", &steps).await;
    let mut temporary = String::new();
    // Each has an end, however soon it comes after the one before.
    for _ in 0..2 {
        ask(&mut site.browser(), "ada").await;
        temporary = mails.next().await.text.trim().strip_prefix("It is ").unwrap().to_owned();
        assert!(site.user("ada").await.attributes.0.contains_key(END));
    }
    let mut browser = site.browser();
    let page = browser.start().await;
    let page = browser.answer(&page, &[("username", "ada"), ("password", &temporary)]).await;
    assert!(change(&mut browser, &page).await.is_in());
    assert!(!site.user("ada").await.attributes.0.contains_key(END));
    site.clock.advance(7201);
    assert!(log_in(&site, "ada", NEW).await.is_in());

    // One that nobody has changed is over then.
    ask(&mut site.browser(), "ada").await;
    temporary = mails.next().await.text.trim().strip_prefix("It is ").unwrap().to_owned();
    site.clock.advance(7201);
    let page = log_in(&site, "ada", &temporary).await;
    assert_eq!((page.is_in(), page.kind()), (false, "username-password"), "{page:?}");
}

#[tokio::test]
async fn a_password_that_takes_the_place_of_an_ended_one_has_no_end() {
    let steps = [json!(["expiry-username-password-form", {}])];
    let (site, mut mails, _) = site("reset-credential-notification", &steps).await;
    assert!(!log_in(&site, "cat", "pw").await.is_in());
    ask(&mut site.browser(), "cat").await;
    follow(&site, mails.next().await.link(), "cat").await;
    assert!(log_in(&site, "cat", NEW).await.is_in());

    let fill_in = async |password: &str| {
        let mut browser = site.browser();
        let page = browser.open("registrations").await;
        let name = [("username", "dan"), ("firstName", "dan"), ("lastName", "Test"), ("email", "dan@x.test")];
        browser.answer(&page, &[&name[..], &[("password", password)]].concat()).await
    };
    site.events().await;
    let page = fill_in("pw").await;
    assert_eq!((page.is_in(), page.kind()), (false, "register"), "{page:?}");
    assert_eq!(site.events().await, ["REGISTER_ERROR expired_code"]);
    ask(&mut site.browser(), "dan").await;
    follow(&site, mails.next().await.link(), "dan").await;
    let page = fill_in(NEW).await;
    assert!(page.is_in(), "{page:?}");
}

/// The answer is the same for everybody, and so are the addresses in it.
#[tokio::test]
async fn nobody_learns_who_gets_a_link() {
    let (site, mut mails, _) = site("reset-credential-notification", &[]).await;
    let mut pages = Vec::new();
    // Nobody gets more than five.
    for name in ["ada", "nobody", "gone", "bea", "ada", "ada", "ada", "ada", "ada"] {
        let page = ask(&mut site.browser(), name).await;
        let mut look = page.look();
        look["form"]["fields"][0]["value"] = Value::Null;
        pages.push((page.status, page.key(), look));
    }
    assert!(pages.windows(2).all(|pair| pair[0] == pair[1]), "{pages:#?}");
    for _ in 0..5 {
        assert_eq!(mails.next().await.to, "ada@x.test");
    }
    assert!(mails.take().is_none());
}

#[tokio::test]
async fn the_name_and_the_temporary_password_can_be_two_pages() {
    let steps = [json!(["expiry-username-password-form", {"disablePassword": "true"}]), json!(["auth-password-form"])];
    let (site, mut mails, _) = site("forgot-password-send-new-password", &steps).await;
    let mut browser = site.browser();
    let page = ask(&mut browser, "ada").await;
    let password = mails.next().await.text.trim().strip_prefix("It is ").unwrap().to_owned();
    assert_eq!((page.fields(), page.message().is_empty()), (vec!["username"], false));
    let page = browser.answer(&page, &[("username", "ada")]).await;
    assert!(page.fields().contains(&"password"), "{page:?}");
    let page = browser.answer(&page, &[("password", &password)]).await;
    assert!(change(&mut browser, &page).await.is_in());
}

#[tokio::test]
async fn what_does_not_arrive_changes_nothing() {
    let (site, mut mails, _) = site("forgot-password-send-new-password", &[]).await;
    mails.refuse("550 no");
    let page = ask(&mut site.browser(), "ada").await;
    assert_eq!((page.status, page.kind()), (200, "username-password"));
    assert!(mails.take().is_none());
    assert_eq!(site.events().await, ["SEND_RESET_PASSWORD_ERROR email_send_failed"]);
    assert!(site.is_password("ada", "pw").await);
}

#[tokio::test]
async fn whoever_has_a_number_gets_an_sms_and_no_mail() {
    let (site, mut mails, outbox) = site("forgot-password-send-new-password", &[]).await;
    ask(&mut site.browser(), "bea").await;
    let sent = outbox.lock().unwrap().clone();
    let [(number, text)] = sent.as_slice() else { panic!("{sent:?}") };
    assert_eq!(number, "+34600111222");
    assert!(site.is_password("bea", text.strip_prefix("Acme: ").unwrap()).await);
    assert!(mails.take().is_none());
}

/// Opens the link in this browser, and once more after it was used.
async fn follow(site: &Site, link: &str, name: &str) {
    let mut browser = site.browser();
    let page = browser.go(link).await;
    change(&mut browser, &page).await;
    assert!(site.is_password(name, NEW).await);
    let again = site.browser().go(link).await;
    assert_ne!(again.page["form"]["fields"][0]["name"], "password-new", "{again:?}");
}

#[tokio::test]
async fn a_link_works_once() {
    let (site, mut mails, outbox) = site("reset-credential-notification", &[]).await;
    let mut browser = site.browser();
    let page = ask(&mut browser, "ada").await;
    assert_eq!((page.status, page.kind()), (200, "username-password"));
    let mail = mails.next().await;
    assert_eq!(mail.to, "ada@x.test");
    assert!(site.is_password("ada", "pw").await);
    follow(&site, mail.link(), "ada").await;

    ask(&mut site.browser(), "bea").await;
    let sent = outbox.lock().unwrap().clone();
    let [(number, text)] = sent.as_slice() else { panic!("{sent:?}") };
    assert_eq!(number, "+34600111222");
    follow(&site, text.split_once(": ").unwrap().1, "bea").await;
    assert!(mails.take().is_none());
}
