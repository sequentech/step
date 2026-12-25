// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the attributes and texts of a realm change on the pages for logging in.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing, clippy::large_futures)]

use ik_testkit::TestServer;
use ironkeep::{
    ik_login::{self, Protocols},
    ik_oidc,
};
use serde_json::{Value, json};

const APP: &str = "http://app.test/cb";
/// The password of the only user.
const PIN: &str = "0234567890123456";

struct Shown {
    headers: http::HeaderMap,
    page: Value,
    cookies: Vec<String>,
}

/// The realm `r` with these attributes. It has English, Spanish and Catalan.
async fn site(attributes: Value) -> TestServer {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| ironkeep::install(vec![sequent_theme::EXTENSION]));
    let logins = ik_login::router(Protocols::new(&[ik_oidc::protocol()]));
    let server = TestServer::new(ik_oidc::router().merge(logins)).await;
    let realm = json!({
        "realm": "r", "enabled": true, "sslRequired": "none", "registrationAllowed": true, "attributes": attributes,
        "internationalizationEnabled": true, "supportedLocales": ["en", "es", "ca"], "defaultLocale": "en",
        "loginTheme": "sequent.voting-portal",
        "clients": [{"clientId": "app", "publicClient": true, "redirectUris": [APP]}],
        "users": [{
            "username": "ada", "enabled": true, "email": "ada@x.test", "firstName": "Ada", "lastName": "Test",
            "credentials": [{"type": "password", "value": PIN}],
        }],
    });
    server.create(realm).await;
    server
}

/// Opens a page as our interface does (then `page` describes it), or as a browser without scripts.
async fn open(server: &TestServer, path: &str, query: &str, headers: &[(&str, &str)]) -> Shown {
    let common = format!("client_id=app&response_type=code&scope=openid&redirect_uri={APP}{query}");
    let mut address = server.at(&format!("/realms/r/protocol/openid-connect/{path}?{common}"));
    let mut cookies = Vec::new();
    loop {
        let mut request = server.http.get(&address).header("cookie", cookies.join("; "));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let answer = request.send().await.unwrap();
        let headers = answer.headers().clone();
        let new = headers.get_all("set-cookie").iter().map(|cookie| cookie.to_str().unwrap());
        cookies.extend(new.map(|cookie| cookie.split(';').next().unwrap().to_owned()));
        match headers.get("location") {
            Some(next) => next.to_str().unwrap().clone_into(&mut address),
            None => {
                let page = serde_json::from_str(&answer.text().await.unwrap()).unwrap_or_default();
                return Shown { headers, page, cookies };
            }
        }
    }
}

const JSON: (&str, &str) = ("accept", "application/ironkeep+json");

/// Answers the page. Gives the next one, or nothing if the login is done.
async fn answer(server: &TestServer, shown: &Shown, fields: &[(&str, &str)]) -> Option<Value> {
    let request = server.http.post(shown.page["form"]["action"].as_str().unwrap()).form(fields);
    let request = request.header(JSON.0, JSON.1).header("cookie", shown.cookies.join("; "));
    let page: Value = serde_json::from_str(&request.send().await.unwrap().text().await.unwrap()).unwrap_or_default();
    page["form"].is_object().then_some(page)
}

fn elements(shown: &Shown) -> Vec<&str> {
    let elements = shown.page["elements"].as_array().unwrap();
    elements.iter().map(|element| element["element"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn a_realm_chooses_what_stands_on_all_pages() {
    let server = site(json!({"voter-accessibility-settings-policy": "enabled"})).await;
    let shown = open(&server, "auth", "", &[JSON]).await;
    assert_eq!(elements(&shown), ["sequent-accessibility", "sequent-language"]);
    assert!(shown.page["elements"][0]["src"].as_str().unwrap().ends_with("/ext/theme/web/accessibility.js"));
    assert_eq!(shown.page["elements"][0]["data"]["texts"]["button"], "Accessibility");
    assert_eq!(shown.page["footer"][0]["spans"][0]["text"], "Powered by Sequent Tech Inc");

    let server = site(json!({"voter-accessibility-settings-policy": "disabled"})).await;
    assert_eq!(elements(&open(&server, "auth", "", &[JSON]).await), ["sequent-language"]);
}

#[tokio::test]
async fn nobody_can_record_the_screen_of_a_registration() {
    let server = site(json!({})).await;
    let policy = async |path| open(&server, path, "", &[]).await.headers.get("permissions-policy").cloned();
    assert_eq!(policy("registrations").await.unwrap(), "display-capture=()");
    assert_eq!(policy("auth").await, None);
}

#[tokio::test]
async fn a_name_that_the_application_gives_can_be_locked() {
    let server = site(json!({"loginHintUsernamePolicy": "READ_ONLY"})).await;
    let locked = async |server: &TestServer, query: &str| {
        let shown = open(server, "auth", query, &[JSON]).await;
        let field = shown.page["form"]["fields"][0].clone();
        assert_eq!(field["name"], "username");
        field["readonly"] == true
    };
    assert!(locked(&server, "&login_hint=ada").await);
    assert!(!locked(&server, "").await, "somebody has to type it");
    assert!(!locked(&site(json!({})).await, "&login_hint=ada").await);
}

#[tokio::test]
async fn a_realm_can_decide_about_the_language() {
    let language = async |server: &TestServer, query: &str, cookie: &str| {
        let headers = [JSON, ("accept-language", "en"), ("cookie", cookie)];
        let shown = open(server, "auth", query, &headers).await;
        shown.page["realm"]["locale"].as_str().unwrap().to_owned()
    };
    let forced = json!({"language_detection_policy": "force-default", "forced_language_code": "es"});
    let server = site(forced).await;
    assert_eq!(language(&server, "", "").await, "es");
    assert_eq!(language(&server, "&ui_locales=en", "").await, "es", "whatever the application says");
    assert_eq!(language(&server, "", "USER_LANGUAGE=cat").await, "ca", "chosen in a portal");
    assert_eq!(language(&server, "", "USER_LANGUAGE=xx").await, "es");
    let data = &open(&server, "auth", "", &[JSON]).await.page["elements"][0]["data"];
    assert_eq!(data, &json!({"cookie": "USER_LANGUAGE", "language": "es"}));
    let told = async |server: &TestServer, cookie: &str| {
        let shown = open(server, "auth", "", &[JSON, ("cookie", cookie)]).await;
        shown.page["elements"][0]["data"]["language"].clone()
    };
    assert_eq!(told(&server, "USER_LANGUAGE=cat").await, "ca");
    assert_eq!(told(&server, "USER_LANGUAGE=fr").await, Value::Null, "the realm has no French, the portals may");
    let server = site(json!({"language_detection_policy": "force-default", "forced_language_code": "fr"})).await;
    assert_eq!(language(&server, "", "").await, "en");
    assert_eq!(told(&server, "").await, "fr", "the portals go on with what the realm wants");

    let server = site(json!({"forced_language_code": "es"})).await;
    assert_eq!(language(&server, "", "USER_LANGUAGE=cat").await, "en", "the browser decides");
}

#[tokio::test]
async fn a_realm_can_ask_for_a_pin() {
    let attributes = json!({"credential-input-policy": "structured", "credential-input-placeholder": "#"});
    let (server, usual) = (site(attributes).await, site(json!({})).await);
    let field = |page: &Value, name: &str| {
        let fields = page["form"]["fields"].as_array().unwrap();
        fields.iter().find(|field| field["name"] == name).unwrap().clone()
    };
    let shown = open(&server, "auth", "", &[JSON]).await;
    let password = field(&shown.page, "password");
    assert_eq!(password["label"], "PIN");
    assert_eq!(password["help"], "Enter the PIN from your Voter Information Letter.");
    assert_eq!(password["placeholder"], "####-####-####-####");
    let password = field(&open(&usual, "auth", "", &[JSON]).await.page, "password");
    assert_eq!((&password["label"], &password["placeholder"]), (&json!("Password"), &Value::Null));

    let enter = async |server: &TestServer, pin: &str| {
        let shown = open(server, "auth", "", &[JSON]).await;
        answer(server, &shown, &[("username", "ada"), ("password", pin)]).await
    };
    for pin in [PIN, "0234-5678-9012-3456", "0234 5678 9012 3456"] {
        assert_eq!(enter(&server, pin).await, None, "{pin}");
    }
    let page = enter(&server, "0234-5678-9012-3457").await.unwrap();
    assert_eq!(field(&page, "username")["error"], "Incorrect username or PIN.");
    let page = enter(&usual, "0234-5678-9012-3456").await.unwrap();
    assert_eq!(field(&page, "username")["error"], "The username or the password is wrong.");
}
