// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A signing service on loopback for the signing tests. It speaks HTTPS and
//! requires mutual TLS, as the real one does, so `HttpMemberKeyService`
//! runs its own client against it: rustls, the pinned CA with no built-in
//! roots, the platform's client certificate and the JSON of the member-key
//! routes. Its member keys are P-256 keys in memory, and its signatures are
//! real ECDSA signatures that the release checks against each member's
//! certificate. It is no PKCS#11 token: the opt-in test built with the
//! `signing-service-integration-tests` feature checks one. The double reads
//! no `SIGNING_HSM_*` setting, so a test that uses it never contacts a real
//! signer.
//! A test that includes it (`#[path = "support/signing_service.rs"] mod
//! signing_service;`) includes `member_keys` too.

#![allow(dead_code)]

use super::member_keys::{p256, point_of, raw_signature};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use openssl::asn1::Asn1Time;
use openssl::bn::BigNum;
use openssl::ec::EcKey;
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::x509::extension::{
    BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectAlternativeName,
};
use openssl::x509::{X509NameBuilder, X509};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windmill::services::signing::member_keys::{HsmServiceSettings, HttpMemberKeyService};

/// Each double's settings have their own variable names, so no test reads
/// another's, nor the `SIGNING_HSM_*` of a real service.
static DOUBLES: AtomicUsize = AtomicUsize::new(0);
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// What the double was asked, and the keys it handed out.
#[derive(Default)]
struct State {
    /// Each key's wrapped form and private key, by its public point.
    keys: Mutex<HashMap<Vec<u8>, (Vec<u8>, EcKey<Private>)>>,
    created: Mutex<Vec<String>>,
    /// Each signature: the member, its purpose and its request.
    signed: Mutex<Vec<(String, String, Option<String>)>>,
}

pub struct SigningServiceDouble {
    /// The settings of the platform's client: the double's URL, its CA and
    /// a client certificate it trusts.
    pub settings: HsmServiceSettings,
    id: usize,
    url: String,
    ca_path: PathBuf,
    dir: tempfile::TempDir,
    state: Arc<State>,
}

impl SigningServiceDouble {
    /// Starts the double on a loopback port, with a CA of its own that
    /// issued its server certificate and the platform's client certificate.
    pub fn start() -> Self {
        let id = DOUBLES.fetch_add(1, Ordering::SeqCst);
        let dir = tempfile::tempdir().unwrap();
        let ca_key = ec_key();
        let ca = certificate("Signing service double CA", &ca_key, None, Role::Ca);
        let issuer = Some((&ca, &ca_key));
        let server_key = ec_key();
        let server = certificate("127.0.0.1", &server_key, issuer, Role::Server);
        let client_key = ec_key();
        let client = certificate("platform", &client_key, issuer, Role::Client);

        let ca_path = write(dir.path(), "ca.pem", &ca.to_pem().unwrap());
        let cert_path = write(dir.path(), "platform.pem", &client.to_pem().unwrap());
        let key_path = write(
            dir.path(),
            "platform.key",
            &client_key.private_key_to_pem_pkcs8().unwrap(),
        );

        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut roots = RootCertStore::empty();
        let ca_der = CertificateDer::from(ca.to_der().unwrap());
        roots.add(ca_der).unwrap();
        let roots = Arc::new(roots);
        let verifier = WebPkiClientVerifier::builder_with_provider(roots, provider.clone())
            .build()
            .unwrap();
        let server_key = PrivatePkcs8KeyDer::from(server_key.private_key_to_pkcs8().unwrap());
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_client_cert_verifier(verifier)
            .with_single_cert(
                vec![CertificateDer::from(server.to_der().unwrap())],
                PrivateKeyDer::Pkcs8(server_key),
            )
            .unwrap();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let config = Arc::new(config);

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("https://127.0.0.1:{port}");
        let state = Arc::new(State::default());
        let served = state.clone();
        std::thread::spawn(move || {
            for tcp in listener.incoming().flatten() {
                // A refused handshake ends that connection, not the double.
                let _ = serve(config.clone(), tcp, &served);
            }
        });

        let settings = export(id, "PLATFORM", &url, &ca_path, &cert_path, &key_path);
        SigningServiceDouble {
            settings,
            id,
            url,
            ca_path,
            dir,
            state,
        }
    }

    /// The platform's client of the double, made from its settings as the
    /// platform makes the real one's.
    pub fn client(&self) -> HttpMemberKeyService {
        HttpMemberKeyService::from_settings(&self.settings)
            .unwrap()
            .expect("the double's URL is set")
    }

    /// The settings of a client that trusts the double but whose own
    /// certificate comes from another CA.
    pub fn stranger_settings(&self) -> HsmServiceSettings {
        let other_key = ec_key();
        let other = certificate("Another CA", &other_key, None, Role::Ca);
        let key = ec_key();
        let issuer = Some((&other, &other_key));
        let cert = certificate("stranger", &key, issuer, Role::Client);
        let cert_path = write(self.dir.path(), "stranger.pem", &cert.to_pem().unwrap());
        let key_path = write(
            self.dir.path(),
            "stranger.key",
            &key.private_key_to_pem_pkcs8().unwrap(),
        );
        export(
            self.id,
            "STRANGER",
            &self.url,
            &self.ca_path,
            &cert_path,
            &key_path,
        )
    }

    /// The members whose keys it made, in order.
    pub fn created(&self) -> Vec<String> {
        self.state.created.lock().unwrap().clone()
    }

    /// Each signature it made: the member, its purpose and its request.
    pub fn signed(&self) -> Vec<(String, String, Option<String>)> {
        self.state.signed.lock().unwrap().clone()
    }
}

enum Role {
    Ca,
    Server,
    Client,
}

fn ec_key() -> PKey<Private> {
    let key = EcKey::generate(&p256()).unwrap();
    PKey::from_ec_key(key).unwrap()
}

fn certificate(
    name: &str,
    key: &PKey<Private>,
    issuer: Option<(&X509, &PKey<Private>)>,
    role: Role,
) -> X509 {
    static SERIAL: AtomicUsize = AtomicUsize::new(1);
    let mut subject = X509NameBuilder::new().unwrap();
    subject.append_entry_by_text("CN", name).unwrap();
    let subject = subject.build();
    let serial = SERIAL.fetch_add(1, Ordering::SeqCst) as u32;
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = elapsed.as_secs() as i64;

    let mut builder = X509::builder().unwrap();
    builder.set_version(2).unwrap();
    let serial = BigNum::from_u32(serial).unwrap();
    let serial = serial.to_asn1_integer().unwrap();
    builder.set_serial_number(&serial).unwrap();
    builder.set_subject_name(&subject).unwrap();
    match issuer {
        Some((issuer, _)) => builder.set_issuer_name(issuer.subject_name()).unwrap(),
        None => builder.set_issuer_name(&subject).unwrap(),
    }
    builder.set_pubkey(key).unwrap();
    let not_before = Asn1Time::from_unix(now - 3600).unwrap();
    builder.set_not_before(&not_before).unwrap();
    let not_after = Asn1Time::days_from_now(1).unwrap();
    builder.set_not_after(&not_after).unwrap();
    match role {
        Role::Ca => {
            let constraints = BasicConstraints::new().critical().ca().build();
            builder.append_extension(constraints.unwrap()).unwrap();
            let usage = KeyUsage::new().critical().key_cert_sign().build();
            builder.append_extension(usage.unwrap()).unwrap();
        }
        Role::Server | Role::Client => {
            let constraints = BasicConstraints::new().critical().build().unwrap();
            builder.append_extension(constraints).unwrap();
            let usage = KeyUsage::new()
                .critical()
                .digital_signature()
                .build()
                .unwrap();
            builder.append_extension(usage).unwrap();
            let mut purpose = ExtendedKeyUsage::new();
            match role {
                Role::Server => purpose.server_auth(),
                _ => purpose.client_auth(),
            };
            let purpose = purpose.build().unwrap();
            builder.append_extension(purpose).unwrap();
        }
    }
    if let (Role::Server, Some((issuer, _))) = (&role, issuer) {
        let names = SubjectAlternativeName::new()
            .ip("127.0.0.1")
            .build(&builder.x509v3_context(Some(issuer), None))
            .unwrap();
        builder.append_extension(names).unwrap();
    }
    let signer = issuer.map_or(key, |(_, issuer_key)| issuer_key);
    builder.sign(signer, MessageDigest::sha256()).unwrap();
    builder.build()
}

fn write(dir: &Path, name: &str, contents: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, contents).unwrap();
    path
}

/// Settings under variable names of their own, set to the given files.
fn export(
    id: usize,
    tag: &str,
    url: &str,
    ca: &Path,
    cert: &Path,
    key: &Path,
) -> HsmServiceSettings {
    let name = |what: &str| -> &'static str {
        let name = format!("SIGNING_SERVICE_DOUBLE_{id}_{tag}_{what}");
        Box::leak(name.into_boxed_str())
    };
    let settings = HsmServiceSettings {
        url: name("URL"),
        ca: name("CA"),
        client_cert: name("CLIENT_CERT"),
        client_key: name("CLIENT_KEY"),
    };
    std::env::set_var(settings.url, url);
    std::env::set_var(settings.ca, ca);
    std::env::set_var(settings.client_cert, cert);
    std::env::set_var(settings.client_key, key);
    settings
}

/// One request on one connection: the TLS handshake, which requires a
/// client certificate the double's CA issued, then an HTTP/1.1 POST.
fn serve(config: Arc<ServerConfig>, tcp: TcpStream, state: &State) -> io::Result<()> {
    tcp.set_read_timeout(Some(IO_TIMEOUT))?;
    tcp.set_write_timeout(Some(IO_TIMEOUT))?;
    let connection = ServerConnection::new(config).map_err(io::Error::other)?;
    let mut tls = StreamOwned::new(connection, tcp);
    let (path, body) = {
        let mut reader = BufReader::new(&mut tls);
        let mut request_line = String::new();
        reader.read_line(&mut request_line)?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_owned();
        let path = parts.next().unwrap_or_default().to_owned();
        let mut length = 0;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header)? == 0 || header == "\r\n" {
                break;
            }
            if let Some((name, value)) = header.split_once(':') {
                if name.trim().eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().map_err(io::Error::other)?;
                }
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body)?;
        let route = (method == "POST").then_some(path).unwrap_or_default();
        (route, body)
    };
    let (status, answer) = answer(state, &path, &body);
    let answer = answer.to_string();
    let reason = if status == 200 { "OK" } else { "Refused" };
    write!(
        tls,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
        answer.len()
    )?;
    tls.flush()?;
    tls.conn.send_close_notify();
    while tls.conn.wants_write() {
        tls.conn.write_tls(&mut tls.sock)?;
    }
    Ok(())
}

/// The member-key routes, as the signing service answers them.
fn answer(state: &State, path: &str, body: &[u8]) -> (u16, Value) {
    let Ok(body) = serde_json::from_slice::<Value>(body) else {
        return (400, json!({"error": "the body is not JSON"}));
    };
    let text = |field: &str| body[field].as_str().map(str::to_owned);
    let bytes = |field: &str| body[field].as_str().and_then(|v| BASE64.decode(v).ok());
    match path {
        "/v1/member-keys/create" => {
            let Some(member) = text("member") else {
                return (400, json!({"error": "no member"}));
            };
            let key = EcKey::generate(&p256()).unwrap();
            let point = point_of(&key);
            let wrapped = format!("wrapped for {member}").into_bytes();
            state
                .keys
                .lock()
                .unwrap()
                .insert(point.clone(), (wrapped.clone(), key));
            state.created.lock().unwrap().push(member);
            let created = json!({
                "public_key": BASE64.encode(&point),
                "wrapped": BASE64.encode(&wrapped),
            });
            (200, created)
        }
        "/v1/member-keys/sign" => {
            let (Some(member), Some(purpose), Some(point), Some(wrapped), Some(message)) = (
                text("member"),
                text("purpose"),
                bytes("public_key"),
                bytes("wrapped"),
                bytes("message"),
            ) else {
                return (400, json!({"error": "a field is missing"}));
            };
            let signature = {
                let keys = state.keys.lock().unwrap();
                let Some((held, key)) = keys.get(&point) else {
                    return (404, json!({"error": "no such key"}));
                };
                if *held != wrapped {
                    return (403, json!({"error": "the wrapped key is not this key's"}));
                }
                raw_signature(key, &message)
            };
            state
                .signed
                .lock()
                .unwrap()
                .push((member, purpose, text("request_id")));
            (200, json!({"signature": BASE64.encode(signature)}))
        }
        _ => (404, json!({"error": "no such route"})),
    }
}
