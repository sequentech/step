// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Logins with certificates that a proxy tells in a header.

use crate::support::{Browser, Site};
use ironkeep::ik_crypto::{SigAlg, SigningKey, cert};
use serde_json::{Value, json};

/// A certificate in the form in which proxies send it.
fn certificate(name: &str) -> String {
    let key = SigningKey::generate(SigAlg::ES256, 0).unwrap();
    let pem = cert::pem(&cert::self_signed(&key, name, 0, 4_000_000_000).unwrap());
    pem.replace('+', "%2B").replace('\n', "%0A").replace(' ', "%20")
}

/// The way of the flows for certificates: who issued it decides about the check, and what was wrong about the page.
async fn site(classifier: Value) -> Site {
    let deny = |note: &str, value: &str, text: &str| {
        let is = json!({"conditional-auth-note-key": note, "conditional-auth-note-value": value});
        json!(["C", ["R", "conditional-auth-note", is], ["R", "deny-access-authenticator", {"denyErrorMessage": text}]])
    };
    let is_known = json!({"conditional-auth-note-key": "cert-type", "conditional-auth-note-value": "ada"});
    let is_unknown = json!({
        "conditional-auth-note-key": "cert-type", "conditional-auth-note-value": "(ada)|(eve)",
        "value-is-regex": "true", "negate": "true",
    });
    let resolution = json!({
        "x509-cert-auth.revalidate-certificate-enabled": "true",
        "x509-cert-auth.mapper-selection": "Username or Email",
        "x509-cert-auth.mapping-source-selection": "Match SubjectDN using regular expression",
        "x509-cert-auth.regular-expression": "(?:CN=)([^,]*)",
        "x509-cert-auth.confirmation-page-disallowed": "true",
        "cert-header-trust-policy": "REQUIRE_PROXY_SECRET", "cert-proxy-secret": "s3cret",
    });
    let rows = json!([
        ["A",
            ["R", "x509-cert-classifier", classifier],
            ["C", ["R", "conditional-auth-note", is_known], ["R", "x509-user-resolution", resolution]],
            ["C", ["R", "conditional-auth-note", is_unknown],
                ["R", "deny-access-authenticator", {"denyErrorMessage": "unknown authority"}]],
        ],
        ["A",
            deny("deny-type", "cert-not-provided", "no certificate"),
            deny("deny-type", "user-not-found", "no user"),
            deny("deny-type", "access-denied", "no access"),
        ],
    ]);
    Site::new(&rows, json!({}), json!({})).await
}

fn with<'a>(site: &'a Site, headers: &[(&'static str, &str)]) -> Browser<'a> {
    let mut browser = site.browser();
    browser.headers = headers.iter().map(|&(name, value)| (name, value.to_owned())).collect();
    browser
}

#[tokio::test]
async fn headers_count_only_from_the_proxy() {
    let strict = json!({"cert-header-trust-policy": "REQUIRE_PROXY_SECRET", "cert-proxy-secret": "s3cret"});
    let (secret, ada, other) = ("x-client-cert-proxy-secret", certificate("ada"), certificate("Third CA"));
    // This server is not configured for a proxy that tells certificates, so without the secret nobody can.
    let lax = json!({"cert-header-name": "ssl-client-cert"});
    let own = json!({
        "cert-header-name": "client-cert", "cert-header-trust-policy": "REQUIRE_PROXY_SECRET", "cert-proxy-secret": "s3cret",
    });
    let unset = json!({"cert-header-trust-policy": "REQUIRE_PROXY_SECRET"});
    for (classifier, headers, text, issuer) in [
        (&strict, vec![("ssl-client-cert", ada.as_str())], "no certificate", "none"),
        (&strict, vec![("ssl-client-cert", &ada), (secret, "wrong")], "no certificate", "none"),
        (&strict, vec![(secret, "s3cret")], "no certificate", "none"),
        (&strict, vec![("ssl-client-cert", "nonsense"), (secret, "s3cret")], "no certificate", "none"),
        (&unset, vec![("ssl-client-cert", &ada), (secret, "")], "no certificate", "none"),
        (&lax, vec![("ssl-client-cert", &ada)], "no certificate", "none"),
        (&strict, vec![("ssl-client-cert", &other), (secret, "s3cret")], "unknown authority", "Third CA"),
        (&own, vec![("client-cert", &other), (secret, "s3cret")], "unknown authority", "Third CA"),
        // Whoever makes a certificate can write any name into it. No authority of the realm vouches for this one.
        (&strict, vec![("ssl-client-cert", &ada), (secret, "s3cret")], "no access", "ada"),
    ] {
        let site = site(classifier.clone()).await;
        let shown = with(&site, &headers).start("app").await;
        assert_eq!(
            (shown.kind(), shown.page["messages"][0]["text"].as_str()),
            ("error", Some(text)),
            "{classifier} {shown:?}"
        );
        let events = site.events().await;
        let (_, details) = events.last().unwrap();
        assert_eq!(details["ca_cert_issuer_cn"], issuer, "{events:?}");
    }
}
