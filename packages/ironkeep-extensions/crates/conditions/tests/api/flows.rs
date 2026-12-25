// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Conditions, steps that change accounts, and the security question.

use crate::support::{Site, deny_if, password};
use serde_json::{Value, json};

/// Whether ada is refused if this condition holds.
async fn holds(condition: &str, settings: Value, user: Value, client: &str) -> bool {
    let site = Site::new(&json!([password(), deny_if(condition, settings)]), user, json!({})).await;
    let shown = site.log_in(client).await;
    assert_ne!(shown.is_in(), shown.kind() == "error", "{shown:?}");
    !shown.is_in()
}

#[tokio::test]
async fn clients_decide() {
    for (settings, client, expected) in [
        (json!({"conditional-client": "kiosk, other"}), "kiosk", true),
        (json!({"conditional-client": "kiosk, other"}), "app", false),
        (json!({"conditional-client": "kiosk", "negate": "true"}), "kiosk", false),
        (json!({"conditional-client": "kiosk", "negate": "true"}), "app", true),
    ] {
        assert_eq!(holds("conditional-client", settings.clone(), json!({}), client).await, expected, "{settings}");
    }
}

#[tokio::test]
async fn attributes_decide() {
    let phone = json!({"attributes": {"phone": ["+34600123456"], "blank": [" "]}});
    for (settings, expected) in [
        (json!({"userAttribute": "phone"}), true),
        (json!({"userAttribute": "phone", "negate": "true"}), false),
        (json!({"userAttribute": "blank"}), false),
        (json!({"userAttribute": "none"}), false),
        (json!({"userAttribute": "none", "negate": "true"}), true),
        (json!({"userAttribute": "email"}), true),
    ] {
        assert_eq!(
            holds("conditional-user-attr", settings.clone(), phone.clone(), "app").await,
            expected,
            "{settings}"
        );
    }
}

#[tokio::test]
async fn proven_addresses_decide() {
    for (verified, negate, expected) in
        [(true, "false", true), (true, "true", false), (false, "false", false), (false, "true", true)]
    {
        let (settings, user) = (json!({"negate": negate}), json!({"emailVerified": verified}));
        assert_eq!(holds("conditional-email-verified", settings, user, "app").await, expected, "{verified} {negate}");
    }
    // Whoever gives it settings and says nothing about turning it around does not want that. Without any it is not set up.
    for (settings, verified, expected) in [
        (json!({}), true, true),
        (json!({}), false, false),
        (json!({"negate": ""}), true, true),
        (json!({"negate": "maybe"}), true, true),
        (Value::Null, true, true),
    ] {
        let user = json!({"emailVerified": verified});
        assert_eq!(holds("conditional-email-verified", settings.clone(), user, "app").await, expected, "{settings}");
    }
    let bare = json!(["C", ["R", "conditional-email-verified"], ["R", "deny-access-authenticator"]]);
    let site = Site::new(&json!([password(), bare]), json!({"emailVerified": true}), json!({})).await;
    assert!(site.log_in("app").await.is_in());
}

#[tokio::test]
async fn an_attribute_without_a_value_is_there_afterwards() {
    let add = json!(["R", "add-user-attribute", {"userAttribute": "seen"}]);
    let seen = deny_if("conditional-user-attr", json!({"userAttribute": "seen"}));
    let site = Site::new(&json!([password(), add, seen]), json!({}), json!({})).await;
    assert_eq!(site.log_in("app").await.kind(), "error");
    assert_eq!(json!(site.ada().await.attributes.0), json!({"seen": ["seen"]}));
}

#[tokio::test]
async fn a_note_that_is_missing_never_decides() {
    for negate in ["false", "true"] {
        let settings =
            json!({"conditional-auth-note-key": "nothing", "conditional-auth-note-value": "x", "negate": negate});
        assert!(!holds("conditional-auth-note", settings, json!({}), "app").await);
    }
}

#[tokio::test]
async fn attributes_come_and_go() {
    let rows = json!([
        password(),
        ["R", "add-user-attribute", {"userAttribute": "seen", "userAttributeValue": "yes"}],
        ["R", "remove-user-attribute", {"userAttribute": "old"}],
    ]);
    let site =
        Site::new(&rows, json!({"attributes": {"old": ["1"], "seen": ["a", "b"], "kept": ["2"]}}), json!({})).await;
    assert!(site.log_in("app").await.is_in());
    let ada = site.ada().await;
    assert_eq!(json!(ada.attributes.0), json!({"seen": ["yes"], "kept": ["2"]}));
}

#[tokio::test]
async fn passkeys_have_to_be_registered() {
    let rows = json!([password(), ["R", "require-passkey-registration"]]);
    for (enabled, kind) in [(true, "configure-passkey"), (false, "error")] {
        let action = json!([{
            "alias": "webauthn-register-passwordless", "name": "Passkey", "enabled": enabled,
            "providerId": "webauthn-register-passwordless",
        }]);
        let site = Site::new(&rows, json!({}), json!({"requiredActions": action})).await;
        let shown = site.log_in("app").await;
        assert_eq!(shown.kind(), kind, "{shown:?}");
        let is_noted = site.ada().await.required_actions.contains(&"webauthn-register-passwordless".to_owned());
        assert_eq!(is_noted, enabled);
        if !enabled {
            assert_eq!(shown.status, 400);
            assert_eq!(site.events().await[0].0, "LOGIN_ERROR invalid_user_credentials");
        }
    }
}

#[tokio::test]
async fn logins_can_lead_to_the_registration() {
    let site = Site::new(&json!([["R", "redirect-to-register"]]), json!({}), json!({})).await;
    let shown = site.browser().start("app").await;
    assert_eq!(shown.kind(), "register", "{shown:?}");
}

fn phone() -> Value {
    json!({"attributes": {"phone": ["+34600123456"]}})
}

#[tokio::test]
async fn the_question_is_a_step() {
    let question = json!(["R", "security-question-authenticator", {"user-attribute": "phone"}]);
    let limits = json!({"bruteForceProtected": true, "failureFactor": 30, "quickLoginCheckMilliSeconds": 0});
    let site = Site::new(&json!([password(), question]), phone(), limits).await;
    let mut browser = site.browser();
    let mut shown = browser.start("app").await;
    shown = browser.answer(&shown, &[("username", "ada"), ("password", "pw")]).await;
    for wrong in ["", "3457", "+34600123456"] {
        assert_eq!((shown.kind(), &shown.page["form"]["fields"][0]["name"]), ("code", &json!("security-answer")));
        shown = browser.answer(&shown, &[("security-answer", wrong)]).await;
        assert!(!shown.error().is_empty(), "{wrong}");
    }
    site.settle_failures(&site.ada().await.id).await.unwrap();
    let (realm, conn) = (site.realm().await, site.store.get().await.unwrap());
    // Whoever guesses is locked out some time.
    assert!(site.failures(&conn, &realm, &site.ada().await.id).await.unwrap().last_ip.is_some());
    shown = browser.answer(&shown, &[("security-answer", "3456")]).await;
    assert!(shown.is_in(), "{shown:?}");
}

#[tokio::test]
async fn nobody_without_the_attribute_knows_the_answer() {
    let question = json!(["R", "security-question-authenticator", {"user-attribute": "phone"}]);
    let site = Site::new(&json!([password(), question]), json!({}), json!({})).await;
    let mut browser = site.browser();
    let mut shown = browser.start("app").await;
    shown = browser.answer(&shown, &[("username", "ada"), ("password", "pw")]).await;
    for answer in ["", "null", "0000"] {
        shown = browser.answer(&shown, &[("security-answer", answer)]).await;
        assert!(!shown.error().is_empty(), "{shown:?}");
    }
}

#[tokio::test]
async fn the_question_is_an_action_for_those_with_only_a_password() {
    let action = json!({"requiredActions": [{
        "alias": "security-question-ra", "name": "Security Question", "enabled": true,
        "providerId": "security-question-ra",
    }]});
    // The settings are those of the step, wherever it is.
    let question = json!(["D", "security-question-authenticator", {"user-attribute": "phone", "num-last-chars": "2"}]);
    let site = Site::new(&json!([password(), question]), phone(), action.clone()).await;
    let mut browser = site.browser();
    let mut shown = browser.start("app").await;
    shown = browser.answer(&shown, &[("username", "ada"), ("password", "pw")]).await;
    shown = browser.answer(&shown, &[("security-answer", "3456")]).await;
    assert_eq!((shown.kind(), shown.error().is_empty()), ("code", false), "{shown:?}");
    assert!(browser.answer(&shown, &[("security-answer", "56")]).await.is_in());

    // Whoever has answered in the flow is not asked by the action again.
    let in_flow = json!(["R", "security-question-authenticator", {"user-attribute": "phone", "num-last-chars": "2"}]);
    let site = Site::new(&json!([password(), in_flow]), phone(), action.clone()).await;
    let mut browser = site.browser();
    let mut shown = browser.start("app").await;
    shown = browser.answer(&shown, &[("username", "ada"), ("password", "pw")]).await;
    assert!(browser.answer(&shown, &[("security-answer", "56")]).await.is_in());

    let secret = json!({"value": "0123456789abcdefghij"}).to_string();
    let data = json!({"subType": "totp", "digits": 6, "counter": 0, "period": 30, "algorithm": "HmacSHA1"}).to_string();
    let user = json!({"credentials": [
        {"type": "password", "value": "pw"}, {"type": "otp", "secretData": secret, "credentialData": data},
    ]});
    let site = Site::new(&json!([password(), question]), user, action).await;
    assert!(site.log_in("app").await.is_in());
}
