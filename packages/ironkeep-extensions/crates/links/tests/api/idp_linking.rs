// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::support::{Shown, Site, all, flow, person};
use serde_json::{Value, json};

/// Users of whom an administrator has noted what the provider will say.
async fn site(settings: Option<Value>) -> Site {
    site_with(settings, false).await
}

/// With or without the page on which people can change what the provider says about them.
async fn site_with(settings: Option<Value>, has_review: bool) -> Site {
    let step = match settings {
        Some(settings) => json!(["A", "idp-linking-authenticator", settings]),
        None => json!(["A", "idp-linking-authenticator"]),
    };
    let known = |name: &str, values: &[&str]| person(name, json!({"attributes": {"linked_idp_identities": values}}));
    let users = [
        known("ada", &["ada@corp.test", "far-ada", "M-17"]),
        known("bea", &["both@corp.test"]),
        known("bob", &["both@corp.test"]),
    ];
    let mut flows = flow(&json!([["R", "auth-username-password-form"]]));
    let need = if has_review { "REQUIRED" } else { "ALTERNATIVE" };
    let mut executions = vec![json!({
        "requirement": need, "priority": 1, "authenticator": step[1], "authenticatorFlow": false,
        "authenticatorConfig": step.get(2).map(|_| "linking"),
    })];
    if has_review {
        executions.push(json!({
            "requirement": "REQUIRED", "priority": 0, "authenticator": "idp-review-profile", "authenticatorFlow": false,
            "authenticatorConfig": "review",
        }));
        let review = json!({"alias": "review", "config": {"update.profile.on.first.login": "on"}});
        flows["authenticatorConfig"].as_array_mut().unwrap().push(review);
    }
    let first = json!({
        "alias": "first", "providerId": "basic-flow", "topLevel": true, "builtIn": false,
        "authenticationExecutions": executions,
    });
    flows["authenticationFlows"].as_array_mut().unwrap().push(first);
    if let Some(settings) = step.get(2) {
        flows["authenticatorConfig"].as_array_mut().unwrap().push(json!({"alias": "linking", "config": settings}));
    }
    let provider = json!({
        "alias": "far", "providerId": "oidc", "enabled": true, "firstBrokerLoginFlowAlias": "first",
        "config": {
            "clientId": "here", "clientSecret": "s", "authorizationUrl": "https://far.test/auth",
            "tokenUrl": "https://far.test/token",
        },
    });
    let profile = json!({"unmanagedAttributePolicy": "ENABLED", "attributes": [
        {"name": "username"}, {"name": "email"}, {"name": "firstName"}, {"name": "lastName"},
        {"name": "member_id", "permissions": {"view": ["admin", "user"], "edit": ["admin", "user"]}},
    ]});
    let profile = json!({"components": {"org.keycloak.userprofile.UserProfileProvider": [{
        "providerId": "declarative-user-profile", "config": {"kc.user.profile.config": [profile.to_string()]},
    }]}});
    Site::new(all([json!({"users": users, "identityProviders": [provider]}), profile, flows])).await
}

async fn arrive(site: &Site, query: &str) -> Shown {
    site.browser().arrive(query).await
}

#[tokio::test]
async fn an_attribute_says_whose_account_it_is() {
    let site = site(Some(json!({"idp-claim": "email", "user-attribute": "linked_idp_identities"}))).await;
    let shown = arrive(&site, "id=one&email=ada@corp.test").await;
    assert!(shown.is_in(), "{shown:?}");
    assert_eq!(site.accounts("ada").await, ["one"]);

    // What the administrator has written counts, also after somebody has got another account there.
    let shown = arrive(&site, "id=two&email=ada@corp.test").await;
    assert!(shown.is_in(), "{shown:?}");
    assert_eq!(site.accounts("ada").await, ["two"]);
}

#[tokio::test]
async fn nobody_is_taken_for_somebody_else() {
    let site = site(Some(json!({"idp-claim": "email"}))).await;
    for query in [
        "id=1&email=eve@corp.test",
        "id=1&email=ADA@corp.test",
        "id=1&email=both@corp.test",
        // Everybody could type it there.
        "id=1&email=ada@corp.test&unproven=yes",
        "id=1",
    ] {
        let shown = arrive(&site, query).await;
        assert_eq!((shown.status, shown.kind()), (400, "error"), "{query}: {shown:?}");
    }
    for name in ["ada", "bea", "bob"] {
        assert_eq!(site.accounts(name).await, [""; 0], "{name}");
    }
}

#[tokio::test]
async fn other_claims_can_say_it() {
    let site = site(Some(json!({"idp-claim": "sub"}))).await;
    let shown = arrive(&site, "id=far-ada").await;
    assert!(shown.is_in(), "{shown:?}");
    assert_eq!(site.accounts("ada").await, ["far-ada"]);
}

#[tokio::test]
async fn without_settings_nothing_is_linked() {
    let site = site(None).await;
    let shown = arrive(&site, "id=1&email=ada@corp.test").await;
    assert!(!shown.is_in(), "{shown:?}");
}

#[tokio::test]
async fn what_people_type_says_nothing_about_who_they_are() {
    let form = |name: &'static str, value: &'static str| {
        let usual = [("username", "eve"), ("email", "eve@corp.test"), ("firstName", "Eve"), ("lastName", "Test")];
        let mut form: Vec<_> = usual.into_iter().filter(|(field, _)| *field != name).collect();
        form.push((name, value));
        form
    };
    for (claim, told, typed) in [
        ("member_id", "id=eve&member_id=M-99", ("member_id", "M-17")),
        ("member_id", "id=eve", ("member_id", "M-17")),
        ("firstname", "id=eve&firstName=Eve", ("firstName", "M-17")),
        ("last_name", "id=eve", ("lastName", "far-ada")),
        ("email", "id=eve&email=eve@corp.test", ("email", "ada@corp.test")),
    ] {
        let site = site_with(Some(json!({"idp-claim": claim})), true).await;
        let mut browser = site.browser();
        let page = browser.arrive(told).await;
        assert_eq!(page.kind(), "update-profile", "{page:?}");
        let shown = browser.answer(&page, &form(typed.0, typed.1)).await;
        assert!(!shown.is_in() && shown.kind() == "error", "{claim}: {shown:?}");
        assert_eq!(site.accounts("ada").await, [""; 0], "{claim}");
    }

    // What the provider has told counts all the same, whatever people make of it here.
    let site = site_with(Some(json!({"idp-claim": "member_id"})), true).await;
    for (id, member) in [("one", "M-17"), ("two", "M-18")] {
        let mut browser = site.browser();
        let page = browser.arrive(&format!("id={id}&member_id=M-17")).await;
        let shown = browser.answer(&page, &form("member_id", member)).await;
        assert!(shown.is_in(), "{shown:?}");
        assert_eq!(site.accounts("ada").await, [id]);
    }
}
