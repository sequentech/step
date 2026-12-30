// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The certificates a tenant's settings add to the ones a notification's
//! endpoint is trusted with, and the endpoints a deployment allows, against a
//! TLS endpoint with a self-signed certificate.

use super::notify::{endpoint_client, http_client, send};
use super::receivers::{Receivers, RECEIVERS_ENV};
use super::settings::Settings;
use crate::services::vault::ENV_LOCK;
use openssl::asn1::Asn1Time;
use openssl::bn::BigNum;
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::ssl::{SslAcceptor, SslMethod};
use openssl::x509::extension::{BasicConstraints, ExtendedKeyUsage, SubjectAlternativeName};
use openssl::x509::{X509Name, X509};
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// A self-signed certificate for this host, as PEM, with its key.
fn self_signed() -> (String, X509, PKey<Private>) {
    let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
    let mut name = X509Name::builder().unwrap();
    name.append_entry_by_text("CN", "127.0.0.1").unwrap();
    let name = name.build();
    let mut builder = X509::builder().unwrap();
    builder.set_version(2).unwrap();
    let serial = BigNum::from_u32(1).unwrap().to_asn1_integer().unwrap();
    builder.set_serial_number(&serial).unwrap();
    builder.set_subject_name(&name).unwrap();
    builder.set_issuer_name(&name).unwrap();
    builder.set_pubkey(&key).unwrap();
    builder
        .set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    builder
        .set_not_after(&Asn1Time::days_from_now(1).unwrap())
        .unwrap();
    builder
        .append_extension(BasicConstraints::new().critical().ca().build().unwrap())
        .unwrap();
    let usage = ExtendedKeyUsage::new().server_auth().build().unwrap();
    builder.append_extension(usage).unwrap();
    let san = SubjectAlternativeName::new()
        .ip("127.0.0.1")
        .dns("localhost")
        .build(&builder.x509v3_context(None, None))
        .unwrap();
    builder.append_extension(san).unwrap();
    builder.sign(&key, MessageDigest::sha256()).unwrap();
    let certificate = builder.build();
    let pem = String::from_utf8(certificate.to_pem().unwrap()).unwrap();
    (pem, certificate, key)
}

/// A TLS endpoint that answers `202` to every request it can read, and
/// counts the connections it accepted.
fn tls_endpoint(certificate: &X509, key: &PKey<Private>) -> (String, Arc<AtomicUsize>) {
    let mut acceptor = SslAcceptor::mozilla_intermediate(SslMethod::tls()).unwrap();
    acceptor.set_private_key(key).unwrap();
    acceptor.set_certificate(certificate).unwrap();
    let acceptor = acceptor.build();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}/notifications", listener.local_addr().unwrap());
    let accepted = Arc::new(AtomicUsize::new(0));
    let connections = accepted.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            // A client that does not trust the certificate ends the handshake.
            let Ok(mut stream) = acceptor.accept(stream.unwrap()) else {
                continue;
            };
            connections.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                let mut data = Vec::new();
                let mut chunk = [0u8; 4096];
                while let Ok(read) = stream.read(&mut chunk) {
                    if read == 0 {
                        break;
                    }
                    data.extend_from_slice(&chunk[..read]);
                    if !data.ends_with(b"a.b.c") {
                        continue;
                    }
                    data.clear();
                    let body = r#"{"code":"accepted"}"#;
                    let response = format!(
                        "HTTP/1.1 202 Accepted\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    if stream.write_all(response.as_bytes()).is_err() {
                        break;
                    }
                }
            });
        }
    });
    (url, accepted)
}

fn settings(endpoint: &str, trusted_certificates: Option<&str>) -> Settings {
    let mut webhook = json!({"endpoint": endpoint, "issuer": "i", "audience": "a"});
    if let Some(pem) = trusted_certificates {
        webhook["trusted_certificates"] = json!(pem);
    }
    Settings::parse(&json!({ "webhook": webhook })).unwrap()
}

#[tokio::test]
async fn an_endpoint_with_a_self_signed_certificate_is_reached_only_when_it_is_trusted() {
    let _env_lock = ENV_LOCK.lock().await;
    std::env::set_var(RECEIVERS_ENV, Receivers::Any.to_string());
    let (pem, certificate, key) = self_signed();
    let (url, connections) = tls_endpoint(&certificate, &key);
    let shared = http_client().unwrap();

    let untrusted = settings(&url, None);
    let http = endpoint_client(&shared, &untrusted.webhook).unwrap();
    let error = send(&http, &url, "a.b.c".to_string()).await.unwrap_err();
    assert!(!format!("{error:#}").contains("127.0.0.1"));

    // The requests of a tenant share a connection.
    for _ in 0..3 {
        let trusted = settings(&url, Some(&pem));
        let http = endpoint_client(&shared, &trusted.webhook).unwrap();
        let response = send(&http, &url, "a.b.c".to_string()).await.unwrap();
        assert_eq!(response.status, 202);
    }
    assert_eq!(connections.load(Ordering::SeqCst), 1);

    // Another certificate does not make the endpoint's own trusted.
    let (other, _, _) = self_signed();
    let wrong = settings(&url, Some(&other));
    let http = endpoint_client(&shared, &wrong.webhook).unwrap();
    assert!(send(&http, &url, "a.b.c".to_string()).await.is_err());
}

#[tokio::test]
async fn an_endpoint_in_the_platforms_network_is_reached_only_when_the_deployment_allows_it() {
    let _env_lock = ENV_LOCK.lock().await;
    let (pem, certificate, key) = self_signed();
    let (url, connections) = tls_endpoint(&certificate, &key);
    let by_name = url.replace("127.0.0.1", "localhost");
    let with_certificate = json!({"webhook": {
        "endpoint": by_name, "issuer": "i", "audience": "a", "trusted_certificates": pem,
    }});
    let without = json!({"webhook": {"endpoint": by_name, "issuer": "i", "audience": "a"}});

    std::env::remove_var(RECEIVERS_ENV);
    for endpoint in [url.as_str(), "http://receiver.invalid/"] {
        let refused = json!({"webhook": {"endpoint": endpoint, "issuer": "i", "audience": "a"}});
        let read = Settings::parse(&refused).unwrap();
        let error = read.check_endpoint().unwrap_err();
        assert!(error.to_string().ends_with("webhook.endpoint"), "{error}");
        assert!(!format!("{error:#}").contains(endpoint), "{error:#}");
    }
    // The name is allowed until its address is known.
    for settings in [&with_certificate, &without] {
        let settings = Settings::parse(settings).unwrap();
        assert!(settings.check_endpoint().is_ok());
        let webhook = settings.webhook;
        let http = endpoint_client(&http_client().unwrap(), &webhook).unwrap();
        let error = send(&http, &by_name, "a.b.c".to_string())
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("no public address"),
            "{error:#}"
        );
    }
    assert_eq!(connections.load(Ordering::SeqCst), 0);
}

#[test]
fn trusted_certificates_must_be_pem_certificates() {
    let (pem, _, key) = self_signed();
    let with = |value: &str| {
        Settings::parse(&json!({"webhook": {
            "endpoint": "https://receiver.invalid/v1", "issuer": "i", "audience": "a",
            "trusted_certificates": value,
        }}))
    };
    assert!(with(&pem).is_ok());
    assert!(with(&format!("{pem}{pem}")).is_ok());
    for refused in [
        String::new(),
        "not a certificate".to_string(),
        String::from_utf8(key.public_key_to_pem().unwrap()).unwrap(),
        pem.replace("MII", "!!!"),
    ] {
        let error = format!("{:#}", with(&refused).unwrap_err());
        assert!(error.contains("trusted_certificates"), "{error}");
    }
}
