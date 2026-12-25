// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Logins with certificates that a proxy tells in a header.

use crate::support::{Browser, Site, password};
use ik_testkit::set_options;
use ironkeep::ik_crypto::{SigAlg, SigningKey, cert};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DistinguishedName, DnType, DnValue, IsCa, KeyPair,
    string::BmpString,
};
use serde_json::{Value, json};

/// A certificate that nobody vouches for.
fn certificate(name: &str) -> String {
    let key = SigningKey::generate(SigAlg::ES256, 0).unwrap();
    told(&cert::pem(&cert::self_signed(&key, name, 0, 4_000_000_000).unwrap()))
}

/// The form in which proxies send it.
fn told(pem: &str) -> String {
    pem.replace('+', "%2B").replace('\n', "%0A").replace(' ', "%20")
}

/// Who issues certificates.
struct Authority(CertifiedIssuer<'static, KeyPair>);

impl Authority {
    fn new(name: &str) -> Self {
        let mut params = of(name, None);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        Self(CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap())
    }

    fn pem(&self) -> String {
        cert::pem(self.0.der())
    }

    fn issue(&self, params: CertificateParams) -> String {
        told(&cert::pem(params.signed_by(&KeyPair::generate().unwrap(), &self.0).unwrap().der()))
    }
}

/// Somebody with this name, and the number of an identity document.
fn of(name: &str, number: Option<&str>) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    if let Some(number) = number {
        params.distinguished_name.push(DnType::CustomDnType(vec![2, 5, 4, 5]), number);
    }
    params
}

/// The same, with the name in the encoding of older authorities.
fn in_two_bytes(name: &str) -> CertificateParams {
    let mut params = of(name, None);
    let name = BmpString::try_from(name).unwrap();
    params.distinguished_name.push(DnType::CommonName, DnValue::BmpString(name));
    params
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

#[tokio::test]
async fn whom_an_authority_of_the_server_vouches_for_gets_in() {
    let (ours, other) = (Authority::new("Some CA"), Authority::new("Some CA"));
    let by_name = ("Username or Email", "(?:CN=)([^,]*)");
    let by_number = ("Custom Attribute Mapper", "SERIALNUMBER=(?:IDCES-)?([^,]*)");
    for (certificate, (mapper, pattern), is_in) in [
        (ours.issue(of("ada", None)), by_name, true),
        (ours.issue(of("Ada Lovelace", Some("IDCES-1234"))), by_number, true),
        (ours.issue(of("Ada Lovelace", Some("IDCES-9999"))), by_number, false),
        (ours.issue(in_two_bytes("ada")), by_name, true),
        (ours.issue(of("eve", None)), by_name, false),
        // Everybody can give an authority any name.
        (other.issue(of("ada", None)), by_name, false),
        (certificate("ada"), by_name, false),
    ] {
        let resolution = json!({
            "x509-cert-auth.revalidate-certificate-enabled": "true",
            "x509-cert-auth.mapper-selection": mapper,
            "x509-cert-auth.mapper-selection.user-attribute-name": "document",
            "x509-cert-auth.mapping-source-selection": "Match SubjectDN using regular expression",
            "x509-cert-auth.regular-expression": pattern,
            "x509-cert-auth.confirmation-page-disallowed": "true",
            "cert-header-trust-policy": "REQUIRE_PROXY_SECRET", "cert-proxy-secret": "s3cret",
        });
        let rows = json!([["A", "x509-user-resolution", resolution]]);
        let site = Site::new(&rows, json!({"attributes": {"document": ["1234"]}}), json!({})).await;
        site.trust.bring("test", ours.pem().as_bytes()).unwrap();
        let headers = [("ssl-client-cert", certificate.as_str()), ("x-client-cert-proxy-secret", "s3cret")];
        let shown = with(&site, &headers).start("app").await;
        assert_eq!(shown.is_in(), is_in, "{pattern} {shown:?}");
    }
}

/// A flow with two factors is about one person.
#[tokio::test]
async fn the_certificate_is_of_whoever_the_steps_before_know() {
    let ours = Authority::new("Some CA");
    let certificate = ours.issue(of("ada", None));
    let headers = [("ssl-client-cert", certificate.as_str()), ("x-client-cert-proxy-secret", "s3cret")];
    let person = |name: &str| {
        json!({
            "username": name, "enabled": true, "email": format!("{name}@x.test"), "firstName": name, "lastName": "Test",
            "credentials": [{"type": "password", "value": "pw"}],
        })
    };
    let people = json!({"users": [person("ada"), person("bob")]});
    for has_page in [false, true] {
        let resolution = json!({
            "x509-cert-auth.mapper-selection": "Username or Email",
            "x509-cert-auth.regular-expression": "(?:CN=)([^,]*)",
            "x509-cert-auth.confirmation-page-disallowed": (!has_page).to_string(),
            "cert-header-trust-policy": "REQUIRE_PROXY_SECRET", "cert-proxy-secret": "s3cret",
        });
        let resolution = json!(["R", "x509-user-resolution", resolution]);
        let site = Site::new(&json!([password(), resolution]), json!({}), people.clone()).await;
        site.trust.bring("test", ours.pem().as_bytes()).unwrap();
        for (name, is_same) in [("ada", true), ("bob", false)] {
            let mut browser = with(&site, &headers);
            let page = browser.start("app").await;
            let mut shown = browser.answer(&page, &[("username", name), ("password", "pw")]).await;
            if has_page {
                let shows_name = shown.kind() == "info" && shown.page["messages"][0]["text"] == "ada";
                assert_eq!(shows_name, is_same, "{name} {shown:?}");
            }
            if is_same && has_page {
                shown = browser.answer(&shown, &[("login", "true")]).await;
            }
            assert_eq!(shown.is_in(), is_same, "{name} {shown:?}");
            let events = site.events().await;
            let tells_it = events.iter().any(|(kind, _)| kind == "LOGIN_ERROR different_user_authenticated");
            assert_eq!(tells_it, !is_same, "{name} {events:?}");
        }
        // A name that nobody has is asked for a password like any other, and a certificate does not stand in for it.
        let rows = json!([["R", "auth-username-form"], resolution]);
        let site = Site::new(&rows, json!({}), json!({})).await;
        site.trust.bring("test", ours.pem().as_bytes()).unwrap();
        let mut browser = with(&site, &headers);
        let page = browser.start("app").await;
        assert!(!browser.answer(&page, &[("username", "nobody")]).await.is_in());
    }
}

/// The server is configured for a proxy that tells certificates, so its header counts without a secret.
#[tokio::test]
async fn settings_say_what_names_people_and_what_has_to_be_right() {
    set_options(&[
        ("spi-x509cert-lookup-provider", "nginx"),
        ("spi-x509cert-lookup-nginx-ssl-client-cert", "client-cert"),
    ]);
    let (ours, other) = (Authority::new("Some CA"), Authority::new("Some CA"));
    let mut params = of("Ada", None);
    params.serial_number = Some(vec![0xf1, 0xa2].into());
    params.subject_alt_names = vec![rcgen::SanType::Rfc822Name("ada@x.test".try_into().unwrap())];
    // CertificatePolicies with the policy 1.2.3.4.
    let policies = vec![0x30, 0x07, 0x30, 0x05, 0x06, 0x03, 0x2a, 0x03, 0x04];
    params.custom_extensions = vec![rcgen::CustomExtension::from_oid_content(&[2, 5, 29, 32], policies)];
    let (ada, of_others) = (ours.issue(params.clone()), other.issue(params));
    let number_and_issuer = json!({
        "x509-cert-auth.mapping-source-selection": "Certificate Serial Number and IssuerDN",
        "x509-cert-auth.mapper-selection": "Custom Attribute Mapper",
        "x509-cert-auth.mapper-selection.user-attribute-name": "number##issuer",
        "x509-cert-auth.canonical-dn-enabled": "true", "x509-cert-auth.serialnumber-hex-enabled": "true",
    });
    let one_attribute = json!({"x509-cert-auth.mapper-selection.user-attribute-name": "number"});
    let usual_form = json!({"x509-cert-auth.canonical-dn-enabled": "false"});
    let email = json!({
        "x509-cert-auth.mapping-source-selection": "Subject's Alternative Name E-mail",
        "x509-cert-auth.mapper-selection": "Username or Email",
    });
    let setting = |name: &str, value: &str| json!({format!("x509-cert-auth.{name}"): value});
    for (certificate, settings, is_in) in [
        (&ada, vec![&number_and_issuer], true),
        (&of_others, vec![&number_and_issuer], false),
        (&ada, vec![&number_and_issuer, &one_attribute], false),
        (&ada, vec![&number_and_issuer, &usual_form], false),
        (&ada, vec![&email], true),
        (&ada, vec![&email, &setting("certificate-policy", "1.2.3.4")], true),
        (&ada, vec![&email, &setting("certificate-policy", "1.2.3.5")], false),
        // Nobody finds that out here, so nobody gets in.
        (&ada, vec![&email, &setting("crl-checking-enabled", "true")], false),
        (&ada, vec![&email, &setting("ocsp-checking-enabled", "true")], false),
        (&ada, vec![&email, &setting("crldp-checking-enabled", "false")], true),
    ] {
        let mut config = json!({"x509-cert-auth.confirmation-page-disallowed": "true"});
        for more in &settings {
            config.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        }
        let rows = json!([["A", "x509-user-resolution", config]]);
        let attributes = json!({"number": ["00f1a2"], "issuer": ["cn=some ca"]});
        let site = Site::new(&rows, json!({"attributes": attributes}), json!({})).await;
        site.trust.bring("test", ours.pem().as_bytes()).unwrap();
        let shown = with(&site, &[("client-cert", certificate)]).start("app").await;
        assert_eq!(shown.is_in(), is_in, "{settings:?} {shown:?}");
        // The usual header is not the one of this proxy.
        assert!(!with(&site, &[("ssl-client-cert", certificate)]).start("app").await.is_in());
    }
}
