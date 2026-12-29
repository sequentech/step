// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The test voter credential issuer over real mutual TLS on the loopback: the
//! protocol windmill's `HsmCredentialSigner` speaks, real Ed25519 signatures
//! checked with OpenSSL, and the refusals. The certificates come from
//! `scripts/e2e/credential_issuer/make-certs.sh`, as on the stack.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use base64::Engine as _;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use serde_json::{json, Value as Json};

use super::{Server, KEY_ID, PURPOSE};

const HOST: &str = "voter-credential-issuer";
const CALLERS: &str = "harvest windmill intruder";

fn make_certs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/e2e/credential_issuer/make-certs.sh")
}

/// The certificates come from the OVCS stack's make-certs.sh and the openssl command; a
/// release 10.1 checkout has no test credential issuer.
fn have_openssl() -> bool {
    if !make_certs().is_file() {
        eprintln!("skipped: needs scripts/e2e/credential_issuer/make-certs.sh");
        return false;
    }
    let found = Command::new("openssl")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !found {
        eprintln!("skipped: needs the openssl command");
    }
    found
}

/// Runs make-certs.sh into `root/{issuer,clients,public}`.
fn certificates(root: &Path) {
    let status = Command::new("sh")
        .arg(make_certs())
        .env("ISSUER_DIR", root.join("issuer"))
        .env("CLIENTS_DIR", root.join("clients"))
        .env("PUBLIC_DIR", root.join("public"))
        .env("CALLERS", CALLERS)
        .env("ISSUER_HOST", HOST)
        .output()
        .expect("make-certs.sh runs");
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
}

struct Fixture {
    directory: tempfile::TempDir,
    address: SocketAddr,
}

impl Fixture {
    fn start() -> Self {
        let directory = tempfile::tempdir().unwrap();
        certificates(directory.path());
        let server = Server::bind(
            "127.0.0.1:0",
            &directory.path().join("issuer"),
            ["harvest".to_string(), "windmill".to_string()],
        )
        .unwrap();
        let address = server.local_addr().unwrap();
        std::thread::spawn(move || server.serve());
        Self { directory, address }
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn post(&self, path: &str, body: &Json) -> std::io::Result<(u16, Json)> {
        self.post_as(path, body, "windmill", &self.dir("clients"))
    }

    fn post_as(
        &self,
        path: &str,
        body: &Json,
        caller: &str,
        clients: &Path,
    ) -> std::io::Result<(u16, Json)> {
        let config = client_config(&self.dir("clients").join("ca.pem"), Some((clients, caller)));
        exchange(self.address, config, path, &body.to_string())
    }
}

fn client_config(ca: &Path, identity: Option<(&Path, &str)>) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(ca).unwrap() {
        roots.add(cert.unwrap()).unwrap();
    }
    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots);
    Arc::new(match identity {
        Some((directory, name)) => {
            let chain = CertificateDer::pem_file_iter(directory.join(format!("{name}.pem")))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let key = PrivateKeyDer::from_pem_file(directory.join(format!("{name}.key"))).unwrap();
            builder.with_client_auth_cert(chain, key).unwrap()
        }
        None => builder.with_no_client_auth(),
    })
}

/// One HTTP POST over TLS: the status and the JSON answer, or the connection's error.
fn exchange(
    address: SocketAddr,
    config: Arc<rustls::ClientConfig>,
    path: &str,
    body: &str,
) -> std::io::Result<(u16, Json)> {
    let name = ServerName::try_from(HOST.to_string()).unwrap();
    let client = rustls::ClientConnection::new(config, name).map_err(std::io::Error::other)?;
    let mut tls = rustls::StreamOwned::new(client, TcpStream::connect(address)?);
    write!(
        tls,
        "POST {path} HTTP/1.1\r\nHost: {HOST}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    tls.flush()?;
    let mut response = Vec::new();
    match tls.read_to_end(&mut response) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof && !response.is_empty() => {
        }
        Err(error) => return Err(error),
    }
    let text = String::from_utf8_lossy(&response);
    let (head, rest) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| std::io::Error::other("closed without an answer"))?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap();
    let answer = if rest.is_empty() {
        Json::Null
    } else {
        serde_json::from_str(rest).unwrap()
    };
    Ok((status, answer))
}

fn verify(public_hex: &str, message: &[u8], signature: &[u8]) -> bool {
    let directory = tempfile::tempdir().unwrap();
    let mut der = hex::decode("302a300506032b6570032100").unwrap();
    der.extend(hex::decode(public_hex).unwrap());
    let key = directory.path().join("key.der");
    std::fs::write(&key, der).unwrap();
    let signed = directory.path().join("signature");
    std::fs::write(&signed, signature).unwrap();
    let unsigned = directory.path().join("message");
    std::fs::write(&unsigned, message).unwrap();
    Command::new("openssl")
        .args(["pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey"])
        .arg(&key)
        .args(["-rawin", "-in"])
        .arg(&unsigned)
        .arg("-sigfile")
        .arg(&signed)
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn describe_returns_the_provisioned_active_key() {
    if !have_openssl() {
        return;
    }
    let fixture = Fixture::start();
    let (status, record) = fixture
        .post("/v1/keys/describe", &json!({"key_id": KEY_ID}))
        .unwrap();
    assert_eq!(status, 200);
    let versions = record["versions"].as_array().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(
        (&versions[0]["version"], &versions[0]["state"]),
        (&json!(1), &json!("active"))
    );
    let public = versions[0]["public_key"].as_str().unwrap();
    assert_eq!(
        public,
        std::fs::read_to_string(fixture.dir("public/public-key.hex")).unwrap()
    );
    let b64 = std::fs::read_to_string(fixture.dir("public/public-key.b64")).unwrap();
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .unwrap(),
        hex::decode(public).unwrap()
    );
}

#[test]
fn create_of_the_provisioned_key_is_refused_and_describe_still_answers() {
    if !have_openssl() {
        return;
    }
    let fixture = Fixture::start();
    let clients = fixture.dir("clients");
    let (status, _) = fixture
        .post_as(
            "/v1/keys/create",
            &json!({"key_id": KEY_ID, "algorithm": "ed25519"}),
            "harvest",
            &clients,
        )
        .unwrap();
    assert_eq!(status, 409);
    let (status, _) = fixture
        .post_as(
            "/v1/keys/describe",
            &json!({"key_id": KEY_ID}),
            "harvest",
            &clients,
        )
        .unwrap();
    assert_eq!(status, 200);
}

#[test]
fn sign_makes_a_real_ed25519_signature_over_the_message() {
    if !have_openssl() {
        return;
    }
    let fixture = Fixture::start();
    let described = fixture
        .post("/v1/keys/describe", &json!({"key_id": KEY_ID}))
        .unwrap()
        .1;
    let public = described["versions"][0]["public_key"]
        .as_str()
        .unwrap()
        .to_string();
    let message = b"statement bytes \x00\x01\xff";
    let encoded = base64::engine::general_purpose::STANDARD.encode(message);
    let (status, signed) = fixture
        .post(
            "/v1/sign",
            &json!({"key_id": KEY_ID, "purpose": PURPOSE, "key_version": 1, "message": encoded}),
        )
        .unwrap();
    assert_eq!(status, 200);
    assert_eq!(signed["key_version"], json!(1));
    let signature = base64::engine::general_purpose::STANDARD
        .decode(signed["signature"].as_str().unwrap())
        .unwrap();
    assert_eq!(signature.len(), 64);
    assert!(verify(&public, message, &signature));
    let mut altered = message.to_vec();
    altered.push(b'x');
    assert!(!verify(&public, &altered, &signature));
}

#[test]
fn requests_outside_the_issuer_key_purpose_and_version_are_refused() {
    if !have_openssl() {
        return;
    }
    let fixture = Fixture::start();
    let message = base64::engine::general_purpose::STANDARD.encode(b"m");
    for (body, expected) in [
        (
            json!({"key_id": "other", "purpose": PURPOSE, "key_version": 1, "message": message}),
            403,
        ),
        (
            json!({"key_id": KEY_ID, "purpose": "other", "key_version": 1, "message": message}),
            403,
        ),
        (
            json!({"key_id": KEY_ID, "purpose": PURPOSE, "key_version": 2, "message": message}),
            409,
        ),
        (
            json!({"key_id": KEY_ID, "purpose": PURPOSE, "key_version": 1, "message": "not base64!"}),
            400,
        ),
        (
            json!({"key_id": KEY_ID, "purpose": PURPOSE, "message": message}),
            400,
        ),
    ] {
        assert_eq!(
            fixture.post("/v1/sign", &body).unwrap().0,
            expected,
            "{body}"
        );
    }
    assert_eq!(
        fixture
            .post("/v1/keys/describe", &json!({"key_id": "other"}))
            .unwrap()
            .0,
        404
    );
    assert_eq!(fixture.post("/v1/unknown", &json!({})).unwrap().0, 404);
}

#[test]
fn a_caller_outside_the_list_or_the_ca_is_refused() {
    if !have_openssl() {
        return;
    }
    let fixture = Fixture::start();
    // A second CA and caller the issuer must not trust.
    let stranger = tempfile::tempdir().unwrap();
    certificates(stranger.path());
    let describe = json!({"key_id": KEY_ID});
    assert!(fixture
        .post_as(
            "/v1/keys/describe",
            &describe,
            "windmill",
            &stranger.path().join("clients")
        )
        .is_err());
    // A client certificate of the right CA whose name is not a listed caller.
    let clients = fixture.dir("clients");
    assert_eq!(
        fixture
            .post_as("/v1/keys/describe", &describe, "intruder", &clients)
            .unwrap()
            .0,
        403
    );
    // The issuer's server certificate is no client certificate.
    assert!(fixture
        .post_as(
            "/v1/keys/describe",
            &describe,
            "issuer",
            &fixture.dir("issuer")
        )
        .is_err());
}

#[test]
fn a_client_without_a_certificate_is_refused() {
    if !have_openssl() {
        return;
    }
    let fixture = Fixture::start();
    let config = client_config(&fixture.dir("clients/ca.pem"), None);
    assert!(exchange(fixture.address, config, "/v1/keys/describe", "{}").is_err());
}

#[test]
fn the_certificate_set_is_made_once_and_holds_no_ca_key() {
    if !have_openssl() {
        return;
    }
    let fixture = Fixture::start();
    let before = std::fs::read_to_string(fixture.dir("public/public-key.hex")).unwrap();
    certificates(fixture.directory.path());
    assert_eq!(
        std::fs::read_to_string(fixture.dir("public/public-key.hex")).unwrap(),
        before
    );
    let names = |name: &str| -> std::collections::BTreeSet<String> {
        std::fs::read_dir(fixture.dir(name))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    };
    for name in ["issuer", "clients", "public"] {
        assert!(!names(name).contains("ca.key"), "{name}");
    }
    assert_eq!(
        names("public"),
        ["ca.pem", "public-key.b64", "public-key.hex"]
            .map(String::from)
            .into()
    );
    assert!(!names("clients").contains("ed25519.key"));
}

#[test]
fn the_ready_probe_answers_only_its_path() {
    let address = super::serve_ready("127.0.0.1:0").unwrap();
    let get = |path: &str| {
        let mut stream = TcpStream::connect(address).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        text.split_whitespace().nth(1).unwrap().to_string()
    };
    assert_eq!(get("/ready"), "200");
    assert_eq!(get("/other"), "404");
}

#[test]
fn the_handler_answers_without_a_key_and_creates_one() {
    let directory = tempfile::tempdir().unwrap();
    let issuer = super::Issuer::new(directory.path(), ["windmill".to_string()]).unwrap();
    let describe = json!({"key_id": KEY_ID});
    assert_eq!(
        issuer
            .handle(Some("windmill"), "/v1/keys/describe", &describe)
            .0,
        404
    );
    assert_eq!(
        issuer.handle(None, "/v1/keys/describe", &describe),
        (403, json!({"error": "caller not allowed"}))
    );
    assert_eq!(
        issuer.handle(Some("windmill"), "/v1/sign", &Json::Null).0,
        400
    );
    let create = json!({"key_id": KEY_ID, "algorithm": "rsa"});
    assert_eq!(
        issuer
            .handle(Some("windmill"), "/v1/keys/create", &create)
            .0,
        400
    );
    let create = json!({"key_id": KEY_ID, "algorithm": "ed25519"});
    let (status, record) = issuer.handle(Some("windmill"), "/v1/keys/create", &create);
    assert_eq!(status, 200);
    assert_eq!(
        record["versions"][0]["public_key"].as_str().map(str::len),
        Some(64)
    );
    assert_eq!(
        issuer
            .handle(Some("windmill"), "/v1/keys/create", &create)
            .0,
        409
    );
    // The key it wrote is read back by a new issuer.
    let again = super::Issuer::new(directory.path(), ["windmill".to_string()]).unwrap();
    assert_eq!(
        again.public_key().as_deref(),
        record["versions"][0]["public_key"].as_str()
    );
}
