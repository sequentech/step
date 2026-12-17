// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The smallest PostgreSQL client the benchmarks need: one connection, simple
//! queries, text results. It speaks the frontend/backend protocol version 3
//! without TLS and signs in with trust, a cleartext password or SCRAM-SHA-256,
//! the methods of the stacks' Postgres images.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::num::NonZeroU32;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;

/// Protocol version 3.0.
const PROTOCOL: i32 = 196_608;
/// The SASL mechanism the client offers.
const SCRAM: &str = "SCRAM-SHA-256";
/// How long a connection or a read may take.
const TIMEOUT: Duration = Duration::from_secs(60);

/// Where to connect: parsed from `postgres://user:password@host:port/database`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub database: String,
}

impl Target {
    /// Parses a connection URL.
    ///
    /// # Errors
    /// When it is not a `postgres://` URL with a user, a host and a database.
    pub fn parse(text: &str) -> Result<Self> {
        let url = url::Url::parse(text).context("not a URL")?;
        if !matches!(url.scheme(), "postgres" | "postgresql") {
            bail!("not a postgres:// URL");
        }
        let decode = |part: &str| {
            percent_decode(part).ok_or_else(|| anyhow!("invalid percent-encoding in the URL"))
        };
        let database = decode(url.path().trim_start_matches('/'))?;
        let target = Self {
            host: url.host_str().unwrap_or_default().to_string(),
            port: url.port().unwrap_or(5432),
            user: decode(url.username())?,
            password: decode(url.password().unwrap_or_default())?,
            database,
        };
        if target.host.is_empty() || target.user.is_empty() || target.database.is_empty() {
            bail!("the URL needs a user, a host and a database");
        }
        Ok(target)
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// An open connection.
pub struct Connection {
    stream: TcpStream,
}

/// A backend message: its type and body.
struct Message {
    kind: u8,
    body: Vec<u8>,
}

impl Connection {
    /// Connects and signs in.
    ///
    /// # Errors
    /// When the server cannot be reached or refuses the sign-in.
    pub fn open(target: &Target) -> Result<Self> {
        let address =
            std::net::ToSocketAddrs::to_socket_addrs(&(target.host.as_str(), target.port))
                .with_context(|| format!("cannot resolve {}", target.host))?
                .next()
                .ok_or_else(|| anyhow!("{} has no address", target.host))?;
        let stream = TcpStream::connect_timeout(&address, TIMEOUT)
            .with_context(|| format!("cannot reach {}:{}", target.host, target.port))?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        let mut connection = Self { stream };
        let mut startup = PROTOCOL.to_be_bytes().to_vec();
        for (name, value) in [("user", &target.user), ("database", &target.database)] {
            startup.extend_from_slice(name.as_bytes());
            startup.push(0);
            startup.extend_from_slice(value.as_bytes());
            startup.push(0);
        }
        startup.push(0);
        connection.send(None, &startup)?;
        connection.authenticate(&target.password)?;
        Ok(connection)
    }

    fn send(&mut self, kind: Option<u8>, body: &[u8]) -> Result<()> {
        let mut frame = Vec::with_capacity(body.len() + 5);
        frame.extend(kind);
        let length = i32::try_from(body.len() + 4).context("message too long")?;
        frame.extend_from_slice(&length.to_be_bytes());
        frame.extend_from_slice(body);
        self.stream.write_all(&frame)?;
        Ok(())
    }

    fn receive(&mut self) -> Result<Message> {
        let mut header = [0u8; 5];
        self.stream.read_exact(&mut header)?;
        let mut body = vec![0u8; body_length(&header)?];
        self.stream.read_exact(&mut body)?;
        let message = Message {
            kind: header[0],
            body,
        };
        if message.kind == b'E' {
            bail!("PostgreSQL: {}", error_text(&message.body));
        }
        Ok(message)
    }

    fn authenticate(&mut self, password: &str) -> Result<()> {
        let mut scram: Option<Scram> = None;
        loop {
            let message = self.receive()?;
            match message.kind {
                b'R' => {
                    let code = read_i32(&message.body, 0)?;
                    let data = &message.body[4..];
                    match code {
                        0 => {}
                        3 => {
                            let mut body = password.as_bytes().to_vec();
                            body.push(0);
                            self.send(Some(b'p'), &body)?;
                        }
                        10 => {
                            let offered = data
                                .split(|byte| *byte == 0)
                                .any(|name| name == SCRAM.as_bytes());
                            if !offered {
                                bail!("the server offers no {SCRAM}");
                            }
                            let state = Scram::new(&nonce());
                            let first = state.client_first();
                            let mut body = SCRAM.as_bytes().to_vec();
                            body.push(0);
                            body.extend_from_slice(&i32::try_from(first.len())?.to_be_bytes());
                            body.extend_from_slice(first.as_bytes());
                            self.send(Some(b'p'), &body)?;
                            scram = Some(state);
                        }
                        11 => {
                            let state = scram
                                .as_mut()
                                .ok_or_else(|| anyhow!("SASL continued before it started"))?;
                            let server_first = std::str::from_utf8(data)?;
                            let last = state.client_final(server_first, password)?;
                            self.send(Some(b'p'), last.as_bytes())?;
                        }
                        12 => {
                            let state = scram
                                .as_ref()
                                .ok_or_else(|| anyhow!("SASL ended before it started"))?;
                            state.verify(std::str::from_utf8(data)?)?;
                        }
                        other => bail!("unsupported PostgreSQL authentication method {other}"),
                    }
                }
                b'Z' => return Ok(()),
                _ => {}
            }
        }
    }

    /// Runs one simple query; its rows, each column as text (`None` for NULL).
    ///
    /// # Errors
    /// When the server refuses the query.
    pub fn query(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
        let mut body = sql.as_bytes().to_vec();
        body.push(0);
        self.send(Some(b'Q'), &body)?;
        let mut rows = Vec::new();
        let mut failure: Option<anyhow::Error> = None;
        loop {
            match self.receive() {
                Ok(message) => match message.kind {
                    b'D' => rows.push(data_row(&message.body)?),
                    b'Z' => break,
                    _ => {}
                },
                // The server still ends the exchange with ReadyForQuery.
                Err(error) if failure.is_none() && error.to_string().starts_with("PostgreSQL:") => {
                    failure = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(rows),
        }
    }

    /// The single integer the query answers.
    ///
    /// # Errors
    /// When the query fails or answers anything else.
    pub fn integer(&mut self, sql: &str) -> Result<i64> {
        let rows = self.query(sql)?;
        let value = rows
            .first()
            .and_then(|row| row.first())
            .cloned()
            .flatten()
            .ok_or_else(|| anyhow!("{sql} answered no value"))?;
        value
            .parse()
            .with_context(|| format!("{sql} answered {value}"))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.send(Some(b'X'), &[]);
    }
}

fn read_i32(body: &[u8], at: usize) -> Result<i32> {
    let bytes: [u8; 4] = body
        .get(at..at + 4)
        .and_then(|slice| slice.try_into().ok())
        .ok_or_else(|| anyhow!("truncated message"))?;
    Ok(i32::from_be_bytes(bytes))
}

/// The longest message body read: the sizes the benchmarks query are a few
/// rows of numbers, so a longer one is a corrupt or hostile length.
const MAX_BODY: usize = 64 * 1024 * 1024;

/// The body length a message header (kind, then a big-endian length that
/// counts itself) announces.
fn body_length(header: &[u8; 5]) -> Result<usize> {
    let length = i32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    let body = length
        .checked_sub(4)
        .and_then(|body| usize::try_from(body).ok())
        .ok_or_else(|| anyhow!("invalid message length {length}"))?;
    if body > MAX_BODY {
        bail!("message length {length} is beyond {MAX_BODY} bytes");
    }
    Ok(body)
}

fn data_row(body: &[u8]) -> Result<Vec<Option<String>>> {
    let count = u16::from_be_bytes([
        *body.first().ok_or_else(|| anyhow!("truncated row"))?,
        *body.get(1).ok_or_else(|| anyhow!("truncated row"))?,
    ]);
    let mut at = 2;
    let mut columns = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let length = read_i32(body, at)?;
        at += 4;
        if length < 0 {
            columns.push(None);
            continue;
        }
        let end = at
            .checked_add(usize::try_from(length)?)
            .ok_or_else(|| anyhow!("truncated column"))?;
        let text = body
            .get(at..end)
            .ok_or_else(|| anyhow!("truncated column"))?;
        columns.push(Some(String::from_utf8_lossy(text).into_owned()));
        at = end;
    }
    Ok(columns)
}

/// The message field of an ErrorResponse.
fn error_text(body: &[u8]) -> String {
    body.split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .find(|field| field[0] == b'M')
        .map(|field| String::from_utf8_lossy(&field[1..]).into_owned())
        .unwrap_or_else(|| "unknown error".to_string())
}

fn nonce() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 18];
    rand::thread_rng().fill_bytes(&mut bytes);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// One SCRAM-SHA-256 exchange (RFC 5802, RFC 7677) without channel binding.
struct Scram {
    client_first_bare: String,
    client_nonce: String,
    server_signature: Option<Vec<u8>>,
}

fn hmac(key: &[u8], message: &[u8]) -> Vec<u8> {
    ring::hmac::sign(&ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key), message)
        .as_ref()
        .to_vec()
}

impl Scram {
    /// PostgreSQL takes the user from the startup message, so the SCRAM user is empty.
    fn new(client_nonce: &str) -> Self {
        Self::for_user("", client_nonce)
    }

    fn for_user(user: &str, client_nonce: &str) -> Self {
        Self {
            client_first_bare: format!("n={user},r={client_nonce}"),
            client_nonce: client_nonce.to_string(),
            server_signature: None,
        }
    }

    fn client_first(&self) -> String {
        format!("n,,{}", self.client_first_bare)
    }

    fn client_final(&mut self, server_first: &str, password: &str) -> Result<String> {
        let field = |name: &str| {
            server_first
                .split(',')
                .find_map(|part| part.strip_prefix(name))
                .ok_or_else(|| anyhow!("SCRAM server message without {name}"))
        };
        let nonce = field("r=")?;
        if !nonce.starts_with(&self.client_nonce) {
            bail!("SCRAM server nonce does not extend the client's");
        }
        let salt = base64::engine::general_purpose::STANDARD.decode(field("s=")?)?;
        let iterations: u32 = field("i=")?.parse()?;
        let iterations =
            NonZeroU32::new(iterations).ok_or_else(|| anyhow!("SCRAM with zero iterations"))?;
        let mut salted = [0u8; 32];
        ring::pbkdf2::derive(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            iterations,
            &salt,
            password.as_bytes(),
            &mut salted,
        );
        let client_key = hmac(&salted, b"Client Key");
        let stored_key = ring::digest::digest(&ring::digest::SHA256, &client_key);
        let without_proof = format!("c=biws,r={nonce}");
        let auth_message = format!("{},{server_first},{without_proof}", self.client_first_bare);
        let signature = hmac(stored_key.as_ref(), auth_message.as_bytes());
        let proof: Vec<u8> = client_key
            .iter()
            .zip(&signature)
            .map(|(key, sign)| key ^ sign)
            .collect();
        let server_key = hmac(&salted, b"Server Key");
        self.server_signature = Some(hmac(&server_key, auth_message.as_bytes()));
        Ok(format!(
            "{without_proof},p={}",
            base64::engine::general_purpose::STANDARD.encode(proof)
        ))
    }

    fn verify(&self, server_final: &str) -> Result<()> {
        let expected = self
            .server_signature
            .as_ref()
            .ok_or_else(|| anyhow!("SCRAM ended before the proof"))?;
        let given = server_final
            .strip_prefix("v=")
            .ok_or_else(|| anyhow!("SCRAM server refused: {server_final}"))?;
        if base64::engine::general_purpose::STANDARD.decode(given)? != *expected {
            bail!("SCRAM server signature does not match");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review round 4: `length - 4` overflowed for a length below
    /// `i32::MIN + 4`, and any length allocated its body.
    #[test]
    fn a_message_length_is_checked_before_it_is_used() {
        let header = |length: i32| {
            let bytes = length.to_be_bytes();
            [b'D', bytes[0], bytes[1], bytes[2], bytes[3]]
        };
        assert_eq!(body_length(&header(4)).unwrap(), 0);
        assert_eq!(body_length(&header(14)).unwrap(), 10);
        for bad in [i32::MIN, -1, 0, 3, i32::MAX] {
            assert!(body_length(&header(bad)).is_err(), "{bad}");
        }
        let row = [0u8, 1, 0x7f, 0xff, 0xff, 0xff, b'x'];
        assert!(data_row(&row).is_err());
    }

    #[test]
    fn scram_sha_256_matches_rfc_7677() {
        let mut scram = Scram::for_user("user", "rOprNGfwEbeRWgbNEkqO");
        assert_eq!(scram.client_first(), "n,,n=user,r=rOprNGfwEbeRWgbNEkqO");
        let server_first =
            "r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096";
        assert_eq!(
            scram.client_final(server_first, "pencil").unwrap(),
            "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,\
             p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
        );
        scram
            .verify("v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
            .unwrap();
        assert!(scram.verify("v=AAAA").is_err());
        assert!(scram.verify("e=invalid-proof").is_err());
    }

    #[test]
    fn a_server_nonce_must_extend_the_clients() {
        let mut scram = Scram::new("abc");
        assert!(scram.client_final("r=xyz,s=AAAA,i=1", "secret").is_err());
    }

    #[test]
    fn connection_urls_name_user_password_host_port_and_database() {
        assert_eq!(
            Target::parse("postgres://electoral_log:p%40ss@postgres:5433/electoral_log").unwrap(),
            Target {
                host: "postgres".into(),
                port: 5433,
                user: "electoral_log".into(),
                password: "p@ss".into(),
                database: "electoral_log".into(),
            }
        );
        assert_eq!(
            Target::parse("postgresql://postgres@postgres-b4v6/b4")
                .unwrap()
                .port,
            5432
        );
        assert!(Target::parse("mysql://user@host/db").is_err());
        assert!(Target::parse("postgres://host/db").is_err());
        assert!(Target::parse("postgres://user@host").is_err());
    }

    #[test]
    fn rows_read_text_and_null_columns() {
        let mut body = 2u16.to_be_bytes().to_vec();
        body.extend_from_slice(&2i32.to_be_bytes());
        body.extend_from_slice(b"42");
        body.extend_from_slice(&(-1i32).to_be_bytes());
        assert_eq!(data_row(&body).unwrap(), [Some("42".to_string()), None]);
        assert!(data_row(&body[..5]).is_err());
        assert_eq!(
            error_text(b"SERROR\0C42P01\0Mrelation \"x\" does not exist\0\0"),
            "relation \"x\" does not exist"
        );
    }
}
