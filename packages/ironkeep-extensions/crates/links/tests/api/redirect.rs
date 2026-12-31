// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::support::Site;
use serde_json::{Value, json};

const PATH: &str = "/realms/r/redirect-provider/redirect";

async fn with_client() -> Site {
    let client = json!({"clientId": "vp-sso", "protocol": "saml", "redirectUris": ["https://vote.test/*"]});
    Site::new(json!({"clients": [client]})).await
}

#[tokio::test]
async fn a_login_of_a_provider_ends_where_it_was_meant_to() {
    let site = with_client().await;
    let address = "https://vote.test/tenant/1/event/2/login?a=b";
    // The answer of the provider comes along and is large.
    let answer = "x".repeat(200_000);
    let form = [("SAMLResponse", answer.as_str()), ("RelayState", address)];
    let answer = site.http.post(site.at(PATH)).form(&form).send().await.unwrap();
    assert_eq!(answer.status(), 302);
    assert_eq!(answer.headers()["location"], address);
}

#[tokio::test]
async fn it_goes_nowhere_else() {
    let site = with_client().await;
    let refused = json!({"error": "RelayState has an invalid redirect uri or vp-sso saml client is not set."});
    for form in [&[][..], &[("RelayState", "")], &[("RelayState", "https://evil.test/")]] {
        assert_eq!(site.form(PATH, form).await, (400, refused.clone()), "{form:?}");
    }
    assert_eq!(site.form("/realms/none/redirect-provider/redirect", &[]).await.0, 404);
    assert_eq!(site.http.get(site.at(PATH)).send().await.unwrap().status(), 405);
}

#[tokio::test]
async fn a_realm_without_the_client_says_so() {
    let site = Site::new(json!({})).await;
    let (status, body): (u16, Value) = site.form(PATH, &[("RelayState", "https://vote.test/")]).await;
    assert_eq!((status, body), (500, json!({"error": "Service configuration error."})));
}
