// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The accounts with which the platform runs trustees by itself log in without pages, and nobody else gets in there.

use crate::support::{Site, all, person};
use serde_json::{Value, json};

const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const FLOW: &str = "Sequent Trustee Runner Password Grant";

fn realm(name: &str) -> String {
    format!("tenant-{name}")
}

/// A trustee of the platform.
fn trustee(name: &str) -> Value {
    let attributes = json!({"trustee": [name], "tenant-id": [TENANT]});
    person(name, json!({"attributes": attributes, "groups": ["/trustee"]}))
}

/// The client of the runner.
fn runner() -> Value {
    json!({
        "clientId": "sequent-trustee-runner", "enabled": true, "publicClient": false, "bearerOnly": false,
        "protocol": "openid-connect", "clientAuthenticatorType": "client-secret", "secret": "secret",
        "standardFlowEnabled": false, "implicitFlowEnabled": false, "directAccessGrantsEnabled": true,
        "serviceAccountsEnabled": false, "fullScopeAllowed": false,
        "authenticationFlowBindingOverrides": {"direct_grant": "runner-flow"},
    })
}

/// A realm in which everybody has to choose a second factor. Only the flow of the runner does not ask for one.
async fn site(changes: Value) -> Site {
    let step = |at: usize, name: &str| json!({"requirement": "REQUIRED", "priority": at, "authenticator": name, "authenticatorFlow": false});
    let flow = |id: &str, alias: &str| {
        json!({
            "id": id, "alias": alias, "providerId": "basic-flow", "topLevel": true, "builtIn": false,
            "authenticationExecutions": [step(0, "direct-grant-validate-username"), step(1, "sequent-trustee-runner-password")],
        })
    };
    let action = |alias: &str, is_default: bool| json!({"alias": alias, "name": alias, "providerId": alias, "enabled": true, "defaultAction": is_default});
    let usual = json!({
        "realm": realm(TENANT),
        "authenticationFlows": [flow("runner-flow", FLOW), flow("other-flow", "Another Password Grant")],
        "requiredActions": [action("mfa-method-selector", false), action("email-otp-ra", false), action("UPDATE_PASSWORD", false)],
        "groups": [{"name": "trustee"}, {"name": "other", "subGroups": [{"name": "trustee"}]}],
        "users": [trustee("trustee1")],
        "clients": [runner()],
    });
    Site::new(all([usual, changes])).await
}

/// Asks for tokens: the status and the error.
async fn ask(site: &Site, realm: &str, client: &str, user: &str, password: &str) -> (u16, Value) {
    let fields = [
        ("grant_type", "password"),
        ("client_id", client),
        ("client_secret", "secret"),
        ("username", user),
        ("password", password),
    ];
    let (status, body) = site.form(&format!("/realms/{realm}/protocol/openid-connect/token"), &fields).await;
    let is_in = body["access_token"].is_string();
    assert_eq!(is_in, status == 200, "{body}");
    (status, if is_in { json!("in") } else { json!([body["error"], body["error_description"]]) })
}

fn refused() -> (u16, Value) {
    (400, json!(["invalid_grant", "Invalid user credentials"]))
}

async fn grant(changes: Value, user: &str) -> (u16, Value) {
    let site = site(changes).await;
    ask(&site, &realm(TENANT), "sequent-trustee-runner", user, "pw").await
}

#[tokio::test]
async fn a_trustee_gets_in_with_the_password_alone() {
    let site = site(json!({"users": (1..=7).map(|at| trustee(&format!("trustee{at}"))).collect::<Vec<_>>()})).await;
    let ask =
        async |user: &str, password: &str| ask(&site, &realm(TENANT), "sequent-trustee-runner", user, password).await;
    for at in 1..=6 {
        assert_eq!(ask(&format!("trustee{at}"), "pw").await, (200, json!("in")), "trustee{at}");
    }
    // Whatever is wrong, the answer is the same.
    for (user, password) in [("trustee1", "PW"), ("trustee1", ""), ("trustee7", "pw"), ("nobody", "pw")] {
        assert_eq!(ask(user, password).await, refused(), "{user} {password}");
    }
}

#[tokio::test]
async fn guessing_the_password_of_a_trustee_comes_to_an_end() {
    let lock = json!({"bruteForceProtected": true, "failureFactor": 2, "quickLoginCheckMilliSeconds": 0});
    let site = site(lock).await;
    let ask = async |password: &str| ask(&site, &realm(TENANT), "sequent-trustee-runner", "trustee1", password).await;
    for password in ["a", "b", "pw", "pw"] {
        assert_eq!(ask(password).await, refused(), "{password}");
    }
    site.clock.advance(3600);
    assert_eq!(ask("pw").await, (200, json!("in")));
}

#[tokio::test]
async fn an_account_that_is_not_made_for_it_is_refused() {
    let with = |more: Value| json!({"users": [all([trustee("trustee1"), more])]});
    let attributes = |trustee: Value, tenant: Value| json!({"attributes": {"trustee": trustee, "tenant-id": tenant}});
    for (what, changes) in [
        ("switched off", with(json!({"enabled": false}))),
        ("in no group", with(json!({"groups": []}))),
        ("in a group below another", with(json!({"groups": ["/other/trustee"]}))),
        ("somebody else's trustee", with(attributes(json!(["trustee2"]), json!([TENANT])))),
        ("two trustees", with(attributes(json!(["trustee1", "trustee2"]), json!([TENANT])))),
        ("another tenant", with(attributes(json!(["trustee1"]), json!(["another"])))),
        ("no tenant", with(attributes(json!(["trustee1"]), json!([])))),
    ] {
        assert_eq!(grant(changes, "trustee1").await, refused(), "{what}");
    }
    let human = json!({"users": [trustee("human-trustee")]});
    assert_eq!(grant(human, "human-trustee").await, refused());
}

#[tokio::test]
async fn a_client_that_can_do_more_is_refused() {
    let with = |more: Value| json!({"clients": [all([runner(), more])]});
    for (what, changes) in [
        ("logins with pages", with(json!({"standardFlowEnabled": true}))),
        ("implicit logins", with(json!({"implicitFlowEnabled": true}))),
        ("no secret", with(json!({"publicClient": true}))),
        ("an account of its own", with(json!({"serviceAccountsEnabled": true}))),
        ("all roles", with(json!({"fullScopeAllowed": true}))),
        (
            "the flow has another name",
            with(json!({"authenticationFlowBindingOverrides": {"direct_grant": "other-flow"}})),
        ),
    ] {
        assert_eq!(grant(changes, "trustee1").await, refused(), "{what}");
    }
    let another = site(with(json!({"clientId": "api-key-client"}))).await;
    assert_eq!(ask(&another, &realm(TENANT), "api-key-client", "trustee1", "pw").await, refused());
    // Nor does the realm of another tenant have such accounts.
    let elsewhere = site(json!({"realm": realm("elsewhere")})).await;
    let answer = ask(&elsewhere, &realm("elsewhere"), "sequent-trustee-runner", "trustee1", "pw").await;
    assert_eq!(answer, refused());
}

#[tokio::test]
async fn only_the_choice_of_a_second_factor_is_left_out() {
    // What else an account has to do is not done without pages.
    let busy = |action: &str| json!({"users": [all([trustee("trustee1"), json!({"requiredActions": [action]})])]});
    let stock = json!({
        "clients": [all([runner(), json!({"authenticationFlowBindingOverrides": {}})])],
    });
    for (what, changes) in [
        ("a new password", busy("UPDATE_PASSWORD")),
        ("the choice, for this account", busy("mfa-method-selector")),
        ("the usual flow of the realm", stock),
    ] {
        let answer = grant(changes, "trustee1").await;
        assert_eq!(answer, (400, json!(["invalid_grant", "Account is not fully set up"])), "{what}");
    }
}
