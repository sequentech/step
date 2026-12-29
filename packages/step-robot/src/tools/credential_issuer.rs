// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot credential-issuer`: a test-only voter credential issuer for the
//! configuration battery's stack (`.devcontainer/docker-compose-robot-credential-issuer.yml`).
//!
//! It answers the three requests windmill's `HsmCredentialSigner` makes
//! (`packages/windmill/src/services/voter_credentials.rs`) over mutual TLS:
//!
//! ```text
//! POST /v1/keys/describe {key_id}                         -> the key record
//! POST /v1/keys/create   {key_id, algorithm}              -> the key record
//! POST /v1/sign          {key_id, purpose, message, key_version}
//!                                                         -> {key_version, signature}
//! ```
//!
//! The only key is `voter-credential/issuer`, the Ed25519 key that
//! `scripts/e2e/credential_issuer/make-certs.sh` made for this run
//! (`ISSUER_DIR/ed25519.key`); signatures are RFC 8032 Ed25519 over the decoded
//! message. Callers must present a certificate from the run's CA
//! (`ISSUER_DIR/ca.pem`) whose one common name is listed in `CALLERS`.
//!
//! It is not an HSM: the key is an ordinary file in the run's volume, nothing
//! enforces non-exportability, and no vendor behaviour is modelled.
//!
//! Environment: `ISSUER_DIR` (`ca.pem`, `issuer.pem`, `issuer.key`,
//! `ed25519.key`), `CALLERS` (names separated by spaces), `ISSUER_LISTEN`
//! (default `0.0.0.0:8443`) and `ISSUER_READY_LISTEN` (default
//! `127.0.0.1:8081`, plain HTTP `GET /ready` for the healthcheck). It was
//! `scripts/e2e/credential_issuer/issuer.py`; requests, answers and log lines
//! are unchanged.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use serde_json::{json, Value as Json};

use crate::libraries::py::dumps;

/// The one key this issuer holds.
pub const KEY_ID: &str = "voter-credential/issuer";
/// The one purpose it signs for.
pub const PURPOSE: &str = "voter-credential";
const ALGORITHM: &str = "ed25519";
const VERSION: i64 = 1;
const MAX_BODY: usize = 64 * 1024;
const SERVER: &str = "step-e2e-test-voter-credential-issuer";
const ENDPOINTS: [&str; 3] = ["/v1/keys/describe", "/v1/keys/create", "/v1/sign"];
/// A connection that sends nothing for this long is dropped; other clients never wait on it.
const IDLE: Duration = Duration::from_secs(300);

fn log(line: &str) {
    eprintln!("voter-credential-issuer: {line}");
}

/// The issuer's key and the callers it serves.
pub struct Issuer {
    key_file: PathBuf,
    callers: BTreeSet<String>,
    key: Mutex<Option<Ed25519KeyPair>>,
}

fn load_key(path: &Path) -> Result<Ed25519KeyPair> {
    let der = PrivateKeyDer::from_pem_file(path)
        .map_err(|error| anyhow!("reading {}: {error}", path.display()))?;
    Ed25519KeyPair::from_pkcs8_maybe_unchecked(der.secret_der())
        .map_err(|_| anyhow!("the issuer key is not an Ed25519 key"))
}

fn pem(label: &str, der: &[u8]) -> String {
    let text = base64::engine::general_purpose::STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in text.as_bytes().chunks(64) {
        out.push_str(&String::from_utf8_lossy(line));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn error(status: u16, text: &str) -> (u16, Json) {
    (status, json!({ "error": text }))
}

/// Python's `isinstance(value, int)`: JSON integers and booleans.
fn integer(value: &Json) -> Option<i128> {
    match value {
        Json::Bool(flag) => Some(i128::from(*flag)),
        Json::Number(number) => number
            .as_i64()
            .map(i128::from)
            .or_else(|| number.as_u64().map(i128::from)),
        _ => None,
    }
}

impl Issuer {
    /// The issuer of `issuer_dir`, with its key if `ed25519.key` exists.
    ///
    /// # Errors
    /// When the key file exists but holds no Ed25519 key.
    pub fn new(issuer_dir: &Path, callers: impl IntoIterator<Item = String>) -> Result<Self> {
        let key_file = issuer_dir.join("ed25519.key");
        let key = if key_file.exists() {
            Some(load_key(&key_file)?)
        } else {
            None
        };
        Ok(Self {
            key_file,
            callers: callers.into_iter().collect(),
            key: Mutex::new(key),
        })
    }

    fn public_hex(key: &Ed25519KeyPair) -> String {
        hex::encode(key.public_key().as_ref())
    }

    fn record(key: &Ed25519KeyPair) -> Json {
        json!({"key_id": KEY_ID, "algorithm": ALGORITHM,
               "versions": [{"version": VERSION, "state": "active", "public_key": Self::public_hex(key)}]})
    }

    /// The public key in hex, if the key exists.
    pub fn public_key(&self) -> Option<String> {
        self.key
            .lock()
            .ok()
            .and_then(|key| key.as_ref().map(Self::public_hex))
    }

    /// `(status, answer)` for one request from `caller`.
    pub fn handle(&self, caller: Option<&str>, path: &str, body: &Json) -> (u16, Json) {
        let caller_name = caller.unwrap_or("None");
        if !caller.is_some_and(|name| self.callers.contains(name)) {
            return error(403, "caller not allowed");
        }
        if !ENDPOINTS.contains(&path) {
            return error(404, "no such endpoint");
        }
        let Some(fields) = body.as_object() else {
            return error(400, "the body is not a JSON object");
        };
        if fields.get("key_id").and_then(Json::as_str) != Some(KEY_ID) {
            return if path == "/v1/keys/describe" {
                error(404, "no such key")
            } else {
                error(403, "key not allowed")
            };
        }
        let Ok(mut key) = self.key.lock() else {
            return error(500, "the issuer's key lock is poisoned");
        };
        if path == "/v1/keys/describe" {
            let Some(pair) = key.as_ref() else {
                return error(404, "no such key");
            };
            log(&format!(
                "described {KEY_ID} version {VERSION} (ed25519 {}) for {caller_name}",
                Self::public_hex(pair)
            ));
            return (200, Self::record(pair));
        }
        if path == "/v1/keys/create" {
            if fields.get("algorithm").and_then(Json::as_str) != Some(ALGORITHM) {
                return error(400, "only ed25519");
            }
            if key.is_some() {
                return error(409, "the key exists");
            }
            let made = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
                .map_err(|_| anyhow!("generating an Ed25519 key"))
                .and_then(|pkcs8| {
                    std::fs::write(&self.key_file, pem("PRIVATE KEY", pkcs8.as_ref()))?;
                    load_key(&self.key_file)
                });
            let pair = match made {
                Ok(pair) => pair,
                Err(failure) => {
                    log(&format!("could not create {KEY_ID}: {failure:#}"));
                    return error(500, "the key could not be made");
                }
            };
            log(&format!(
                "created {KEY_ID} version {VERSION} (ed25519 {}) for {caller_name}",
                Self::public_hex(&pair)
            ));
            let record = Self::record(&pair);
            *key = Some(pair);
            return (200, record);
        }
        if fields.get("purpose").and_then(Json::as_str) != Some(PURPOSE) {
            return error(403, "purpose not allowed");
        }
        let version = fields.get("key_version").and_then(integer);
        let message = fields.get("message").and_then(Json::as_str);
        let (Some(version), Some(message)) = (version, message) else {
            return error(400, "key_version and message are required");
        };
        let Some(pair) = key.as_ref() else {
            return error(404, "no such key");
        };
        if version != i128::from(VERSION) {
            return error(409, "no such key version");
        }
        // Python's base64.b64decode(validate=True): the standard alphabet with its padding.
        let engine = base64::engine::GeneralPurpose::new(
            &base64::alphabet::STANDARD,
            base64::engine::GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
        );
        let Ok(message) = engine.decode(message) else {
            return error(400, "message is not base64");
        };
        let signature = pair.sign(&message);
        log(&format!(
            "signed a {}-byte {PURPOSE} statement with {KEY_ID} version {VERSION} for {caller_name}",
            message.len()
        ));
        (
            200,
            json!({"key_version": VERSION,
                   "signature": base64::engine::general_purpose::STANDARD.encode(signature.as_ref())}),
        )
    }
}

fn certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>> {
    let found = CertificateDer::pem_file_iter(path)
        .map_err(|error| anyhow!("reading {}: {error}", path.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| anyhow!("reading {}: {error}", path.display()))?;
    if found.is_empty() {
        bail!("{} holds no certificate", path.display());
    }
    Ok(found)
}

/// TLS 1.2 or 1.3, the issuer's certificate, and client certificates of the run's CA only.
fn tls_config(issuer_dir: &Path) -> Result<ServerConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = RootCertStore::empty();
    for ca in certificates(&issuer_dir.join("ca.pem"))? {
        roots.add(ca).context("the CA certificate")?;
    }
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .context("the client certificate verifier")?;
    let key_path = issuer_dir.join("issuer.key");
    let key = PrivateKeyDer::from_pem_file(&key_path)
        .map_err(|error| anyhow!("reading {}: {error}", key_path.display()))?;
    ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
        .context("TLS versions")?
        .with_client_cert_verifier(verifier)
        .with_single_cert(certificates(&issuer_dir.join("issuer.pem"))?, key)
        .context("the issuer's certificate and key")
}

/// The one common name of a client certificate, as the caller's name.
fn caller(certificate: &CertificateDer<'_>) -> Option<String> {
    let (_, parsed) = x509_parser::parse_x509_certificate(certificate.as_ref()).ok()?;
    let names: Vec<_> = parsed.subject().iter_common_name().collect();
    match names.as_slice() {
        [name] => name.as_str().ok().map(str::to_string),
        _ => None,
    }
}

/// Python's `HTTPStatus` phrases for the statuses the issuer answers with.
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Request Entity Too Large",
        501 => "Not Implemented",
        _ => "Internal Server Error",
    }
}

fn respond(
    out: &mut impl Write,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let date = chrono::Utc::now().format("%a, %d %b %Y %H:%M:%S GMT");
    let mut head = format!(
        "HTTP/1.0 {status} {}\r\nServer: {SERVER}\r\nDate: {date}\r\n",
        reason(status)
    );
    if !content_type.is_empty() {
        head.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    out.write_all(head.as_bytes())?;
    out.write_all(body)?;
    out.flush()
}

/// A request's method, target and headers.
type Head = (String, String, Vec<(String, String)>);

/// One HTTP/1.0 request: method, target and headers (lower-case names); `None` on a bad request.
fn request_head(reader: &mut impl BufRead) -> Option<Head> {
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next()?.to_string(), parts.next()?.to_string());
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).ok()? == 0 {
            break;
        }
        let header = header.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':')?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    Some((method, target, headers))
}

/// The JSON answer to one request.
fn answer(out: &mut impl Write, status: u16, body: &Json) -> std::io::Result<()> {
    respond(out, status, "application/json", dumps(body).as_bytes())
}

/// Python's exception class names for a refused handshake, in the log line.
fn tls_failure(error: &std::io::Error) -> &'static str {
    if let Some(tls) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
    {
        return match tls {
            rustls::Error::InvalidCertificate(_) => "SSLCertVerificationError",
            _ => "SSLError",
        };
    }
    match error.kind() {
        std::io::ErrorKind::UnexpectedEof => "SSLEOFError",
        std::io::ErrorKind::ConnectionReset => "ConnectionResetError",
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => "TimeoutError",
        _ => "OSError",
    }
}

fn connection(stream: TcpStream, issuer: &Issuer, config: Arc<ServerConfig>) {
    let _ = stream.set_read_timeout(Some(IDLE));
    let Ok(server) = ServerConnection::new(config) else {
        return;
    };
    let mut tls = StreamOwned::new(server, stream);
    while tls.conn.is_handshaking() {
        if let Err(error) = tls.conn.complete_io(&mut tls.sock) {
            log(&format!(
                "refused a TLS connection: {}",
                tls_failure(&error)
            ));
            return;
        }
    }
    let name = tls
        .conn
        .peer_certificates()
        .and_then(|chain| chain.first())
        .and_then(caller);
    let mut reader = BufReader::new(&mut tls);
    let Some((method, path, headers)) = request_head(&mut reader) else {
        return;
    };
    let length = headers
        .iter()
        .find(|(header, _)| header == "content-length")
        .map_or(Ok(0), |(_, value)| {
            if value.is_empty() {
                Ok(0)
            } else {
                value.parse::<usize>()
            }
        });
    let Ok(length) = length else {
        return;
    };
    let mut body = vec![
        0;
        if method == "POST" && length <= MAX_BODY {
            length
        } else {
            0
        }
    ];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    drop(reader);
    let result = match method.as_str() {
        "POST" if length > MAX_BODY => answer(&mut tls, 413, &json!({"error": "too large"})),
        "POST" => {
            let parsed = if body.is_empty() {
                Ok(Json::Null)
            } else {
                serde_json::from_slice::<Json>(&body)
            };
            match parsed {
                Err(_) => answer(&mut tls, 400, &json!({"error": "the body is not JSON"})),
                Ok(parsed) => {
                    let (status, reply) = issuer.handle(name.as_deref(), &path, &parsed);
                    if status >= 400 {
                        log(&format!(
                            "refused {path} from {}: {status} {}",
                            name.as_deref().unwrap_or("None"),
                            reply["error"].as_str().unwrap_or_default()
                        ));
                    }
                    answer(&mut tls, status, &reply)
                }
            }
        }
        "GET" => answer(&mut tls, 404, &json!({"error": "no such endpoint"})),
        _ => respond(&mut tls, 501, "text/plain", b"Unsupported method"),
    };
    if result.is_ok() {
        tls.conn.send_close_notify();
        let _ = tls.flush();
        drain(&mut tls.sock);
    }
}

/// Reads and drops what the client still sends (an unread oversized body), so closing the
/// socket does not reset the connection before the client has read the answer.
fn drain(socket: &mut TcpStream) {
    let _ = socket.shutdown(std::net::Shutdown::Write);
    let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buffer = [0; 16 * 1024];
    let mut left = 4 * MAX_BODY;
    while left > 0 {
        match socket.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => left = left.saturating_sub(read),
        }
    }
}

/// The plain-HTTP readiness probe: `GET /ready` answers 200.
fn ready_connection(stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(IDLE));
    let Ok(mut out) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    let Some((method, path, _)) = request_head(&mut reader) else {
        return;
    };
    let status = match (method.as_str(), path.as_str()) {
        ("GET", "/ready") => 200,
        ("GET", _) => 404,
        _ => 501,
    };
    let _ = respond(&mut out, status, "", b"");
}

/// The issuer's mutual-TLS listener, bound but not yet serving.
pub struct Server {
    listener: TcpListener,
    issuer: Arc<Issuer>,
    config: Arc<ServerConfig>,
}

impl Server {
    /// Binds `address` with the files of `issuer_dir`.
    ///
    /// # Errors
    /// When the files cannot be read or the address cannot be bound.
    pub fn bind(
        address: &str,
        issuer_dir: &Path,
        callers: impl IntoIterator<Item = String>,
    ) -> Result<Self> {
        let config = Arc::new(tls_config(issuer_dir)?);
        let issuer = Arc::new(Issuer::new(issuer_dir, callers)?);
        let listener =
            TcpListener::bind(address).with_context(|| format!("listening on {address}"))?;
        Ok(Self {
            listener,
            issuer,
            config,
        })
    }

    /// The bound address.
    ///
    /// # Errors
    /// When the socket has none.
    pub fn local_addr(&self) -> Result<SocketAddr> {
        Ok(self.listener.local_addr()?)
    }

    /// The issuer this server answers for.
    pub fn issuer(&self) -> &Issuer {
        &self.issuer
    }

    /// Serves forever, one thread per connection, so a slow handshake holds up no other client.
    pub fn serve(self) {
        for stream in self.listener.incoming().flatten() {
            let issuer = self.issuer.clone();
            let config = self.config.clone();
            std::thread::spawn(move || connection(stream, &issuer, config));
        }
    }
}

/// Serves the readiness probe on `address` from a background thread.
///
/// # Errors
/// When the address cannot be bound.
pub fn serve_ready(address: &str) -> Result<SocketAddr> {
    let listener = TcpListener::bind(address).with_context(|| format!("listening on {address}"))?;
    let bound = listener.local_addr()?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || ready_connection(stream));
        }
    });
    Ok(bound)
}

fn variable(name: &str) -> Result<String> {
    std::env::var(name).map_err(|_| anyhow!("{name} is not set"))
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|name| name.trim().to_string())
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "localhost".to_string())
}

/// `step-robot credential-issuer`: serves until the container stops.
///
/// # Errors
/// When the environment, the files or the addresses are unusable.
pub fn run(args: &[String]) -> Result<u8> {
    if let Some(extra) = args.first() {
        if extra == "-h" || extra == "--help" {
            println!("step-robot credential-issuer: the battery's test voter credential issuer.\nEnvironment: ISSUER_DIR, CALLERS, ISSUER_LISTEN (default 0.0.0.0:8443), ISSUER_READY_LISTEN (default 127.0.0.1:8081).");
            return Ok(0);
        }
        bail!("takes no arguments, only its environment (got {extra})");
    }
    let issuer_dir = PathBuf::from(variable("ISSUER_DIR")?);
    let callers: Vec<String> = variable("CALLERS")?
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let listen = std::env::var("ISSUER_LISTEN").unwrap_or_else(|_| "0.0.0.0:8443".to_string());
    let server = Server::bind(&listen, &issuer_dir, callers)?;
    let ready =
        std::env::var("ISSUER_READY_LISTEN").unwrap_or_else(|_| "127.0.0.1:8081".to_string());
    serve_ready(&ready)?;
    let key = server.issuer().public_key().map_or_else(
        || "not made yet".to_string(),
        |hex| format!("ed25519 {hex}"),
    );
    let callers: Vec<&str> = server.issuer().callers.iter().map(String::as_str).collect();
    log(&format!(
        "ready on {}: {KEY_ID} version {VERSION} {key}; callers {}",
        hostname(),
        callers.join(" ")
    ));
    server.serve();
    Ok(0)
}

#[cfg(test)]
#[path = "credential_issuer_tests.rs"]
mod tests;
