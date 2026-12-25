// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::support::{Browser, Shown, Site, all, flow, person};
use ik_testkit::TestMail;
use ironkeep::{
    ik_core::{Urls, profile::By},
    ik_login::extend::NewLink,
    ik_store::UserRow,
};
use sequent_links::bridge::{Claims, ONCE, REUSABLE};
use serde_json::{Value, json};

const HOME: &str = "http://app.test/cb";
/// Seconds that a mailed link counts.
const DAY: i64 = 24 * 60 * 60;

/// The client `app`, which has to prove that a code is for it.
fn strict() -> Value {
    let proof = json!({"pkce.code.challenge.method": "S256"});
    json!({"clients": [
        {"clientId": "app", "publicClient": true, "redirectUris": [HOME], "attributes": proof},
    ]})
}

/// A site whose logins consist of the step, and its mails.
async fn site(settings: Value, users: Value) -> (Site, TestMail) {
    let mail = TestMail::start().await;
    let realm = json!({
        "smtpServer": mail.settings(), "users": users, "rememberMe": true, "displayName": "Shop",
    });
    let site = Site::new(all([realm, flow(&json!([["R", "smart-link", settings]]))])).await;
    (site, mail)
}

async fn ask(browser: &mut Browser<'_>, name: &str) -> Shown {
    let page = browser.start().await;
    assert_eq!(page.kind(), "username", "{page:?}");
    browser.answer(&page, &[("username", name)]).await
}

impl Site {
    async fn link(&self, kind: &str, user: &str, claims: Claims) -> String {
        let (realm, user) = (self.realm().await, self.user(user).await);
        let claims = claims.into_map().unwrap();
        let link = NewLink { kind, claims, user: Some(&user), client: "app", seconds: 60 };
        link.address(self, &realm, &Urls::single(&self.url)).unwrap()
    }
}

#[tokio::test]
async fn a_link_logs_in_once() {
    for (realm, is_strict) in [(json!({}), false), (strict(), true)] {
        let site = Site::new(realm).await;
        let link = site.link(ONCE, "ada", Claims { mark_email_verified: true, ..Claims::default() }).await;
        let (mut one, mut other) = (site.browser(), site.browser());
        // At the same time, as if somebody else had got hold of it.
        let (first, second) = tokio::join!(one.get(&link), other.get(&link));
        // The session is there for the next request, but only in one of them.
        if !is_strict {
            let sessions = (one.start().await.is_in(), other.start().await.is_in());
            assert_eq!(sessions, (first.is_in(), second.is_in()));
        }
        let (inside, outside) = if first.is_in() { (first, second) } else { (second, first) };
        assert!(inside.is_in() && inside.address.starts_with(HOME), "{inside:?}");
        assert!(!outside.is_in() && outside.kind() == "error", "{outside:?}");
        assert!(site.user("ada").await.email_verified);
        assert!(!site.browser().get(&link).await.is_in());
    }
}

#[tokio::test]
async fn a_reusable_link_logs_in_until_its_time_is_up() {
    let site = Site::new(json!({})).await;
    let link = site.link(REUSABLE, "ada", Claims::default()).await;
    for _ in 0..2 {
        assert!(site.browser().get(&link).await.is_in());
    }
    assert!(!site.user("ada").await.email_verified, "nobody has said so");
    site.clock.advance(61);
    assert!(!site.browser().get(&link).await.is_in());
}

#[tokio::test]
async fn a_link_leads_only_to_its_application() {
    let site = Site::new(json!({})).await;
    for (address, is_good) in [(HOME, true), ("http://elsewhere.test/", false), ("http://app.test/cb/../x", false)] {
        let claims = Claims { redirect_uri: Some(address.to_owned()), ..Claims::default() };
        let shown = site.browser().get(&site.link(ONCE, "ada", claims).await).await;
        assert_eq!(shown.is_in(), is_good, "{shown:?}");
        assert!(is_good || shown.kind() == "error", "{shown:?}");
    }
}

#[tokio::test]
async fn a_mailed_link_goes_on_with_the_login_that_waits() {
    let (site, mut mail) = site(json!({}), json!([person("ada", json!({}))])).await;
    let mut browser = site.browser();
    let page = ask(&mut browser, "ada").await;
    assert_eq!(page.kind(), "info", "{page:?}");
    let message = mail.next().await;
    assert_eq!(message.to, "ada@x.test");

    let shown = browser.get(message.link()).await;
    assert!(shown.is_in() && shown.address.contains("state=s"), "{shown:?}");
    assert!(site.user("ada").await.email_verified);
    site.flush_mails().await;
    assert!(mail.take().is_none(), "one mail is enough");
}

#[tokio::test]
async fn elsewhere_a_mailed_link_asks_first() {
    for (settings, times) in [(json!({}), 3), (json!({"smart-allow-token-reuse": "false"}), 1)] {
        let (site, mut mail) = site(settings, json!([person("ada", json!({}))])).await;
        ask(&mut site.browser(), "ada@x.test").await;
        let message = mail.next().await;
        for time in 0..3 {
            let mut browser = site.browser();
            let page = browser.get(message.link()).await;
            assert!(!page.is_in(), "whoever only looks at the link has not used it: {page:?}");
            let is_in = page.page["form"].is_object() && browser.answer(&page, &[]).await.is_in();
            assert_eq!(is_in, time < times, "{time}: {page:?}");
        }
        site.clock.advance(DAY + 1);
        let page = site.browser().get(message.link()).await;
        assert_eq!(page.kind(), "error", "{page:?}");
    }
}

#[tokio::test]
async fn a_new_address_takes_the_power_of_the_links_to_the_old_one() {
    let (site, mut mail) = site(json!({}), json!([person("ada", json!({}))])).await;
    let mut browser = site.browser();
    ask(&mut browser, "ada").await;
    let message = mail.next().await;
    let (realm, user) = (site.realm().await, site.user("ada").await);
    let change = |user: &mut UserRow| {
        user.email = Some("new@x.test".to_owned());
        Ok(())
    };
    site.update_user(&realm, By::Mapper, &user.id, change).await.unwrap();
    assert!(!browser.get(message.link()).await.is_in());
}

#[tokio::test]
async fn nobody_learns_who_exists() {
    let users = json!([
        person("ada", json!({})),
        person("off", json!({"enabled": false})),
        person("bare", json!({"email": null})),
        // Whoever gets their messages by SMS gets no link by mail.
        person(
            "phone",
            json!({"attributes": {
                "sequent.read-only.message-channel": ["SMS"], "sequent.read-only.mobile-number": ["+15550100"],
            }})
        ),
    ]);
    let (site, mut mail) = site(json!({}), users.clone()).await;
    let good = ask(&mut site.browser(), "ada").await;
    mail.next().await;
    for name in ["off", "bare", "phone", "nobody", "nobody@x.test"] {
        let page = ask(&mut site.browser(), name).await;
        assert_eq!(page.message(), good.message(), "{name}");
        assert_eq!(page.page["title"], good.page["title"], "{name}");
        assert_eq!(page.status, good.status, "{name}");
        // The addresses do not tell either.
        assert_eq!(page.key(), good.key(), "{name}");
    }
    site.flush_mails().await;
    assert!(mail.take().is_none());

    // The same if an earlier step has asked who it is, and if somebody loads the page again.
    let steps = flow(&json!([["R", "auth-username-form"], ["R", "smart-link"]]));
    let site = Site::new(all([json!({"smtpServer": mail.settings(), "users": users}), steps])).await;
    let mut keys = Vec::new();
    for name in ["ada", "phone", "nobody"] {
        let mut browser = site.browser();
        let page = ask(&mut browser, name).await;
        assert_eq!(page.kind(), "info", "{name}: {page:?}");
        site.clock.advance(5);
        let again = browser.get(page.page["resumeHref"].as_str().unwrap()).await;
        keys.push((page.key(), again.key()));
    }
    assert!(keys.windows(2).all(|pair| pair[0] == pair[1]), "{keys:?}");
    mail.next().await;
    site.flush_mails().await;
    assert!(mail.take().is_none(), "one mail is enough");
}

#[tokio::test]
async fn strangers_get_an_account_only_if_the_step_says_so() {
    let settings = json!({"smart-create-nonexistent-user": "true", "smart-update-password-action": "true"});
    let (site, mut mail) = site(settings, json!([])).await;
    ask(&mut site.browser(), "not an address").await;
    let mut browser = site.browser();
    ask(&mut browser, "new@x.test").await;
    let message = mail.next().await;
    assert_eq!(message.to, "new@x.test");
    let new = site.user("new@x.test").await;
    assert_eq!(new.required_actions, ["UPDATE_PASSWORD"]);
    let age = site.clock.millis() - new.created_at.unwrap();
    assert!((0..60_000).contains(&age), "{age}");
    let page = browser.get(message.link()).await;
    assert_eq!(page.kind(), "update-password", "{page:?}");
}
