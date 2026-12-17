// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot scan-artifacts`: refuse to publish a results directory that
//! holds credentials or tokens. Ported from
//! `scripts/e2e/robot/battery/coverage/scan_artifacts.py`.
//!
//! Scans every file under the directories it is given (CI uploads Robot
//! outputs, screenshots, coverage reports, service lists, bootstrap timings,
//! evidence exports): the bytes of each, whatever its name, for the stack's
//! configured secret values, token shapes, auditable-ballot openings and PEM
//! private keys, and every file name for auditable-ballot downloads and the
//! bulletin boards' key material. Zip (also .xlsx), tar and gzip data, nested
//! up to three deep, is read member by member; a database is read as the text
//! it stores and a PDF also through its Flate streams (what an image shows and
//! text a PDF draws through font encodings are not read: see `text_of`).
//! The scan fails closed: a directory, file, archive or member it cannot read,
//! a member over 64 MiB and an archive nested deeper are findings too. Exit 1
//! names each file and finding, never the secret itself.
//! --redact-diagnostics first reduces services.txt and down.log to their
//! Compose status lines.
//!
//! A configured value of at least eight characters is refused anywhere, unless
//! it is also a Compose service name (TRUSTEE1_PASSWORD is "trustee1"): such
//! values, and shorter ones such as the admin test password, are ordinary words
//! in reports and are refused where credentials go: after a password, secret or
//! token key or flag, in a Keycloak credential, in URL user information (also
//! percent-encoded) or curl's -u, and in an Authorization header, also inside
//! escaped JSON. A longer public field name or Rust path containing the
//! development database name is distinguished from a bare credential of the
//! same name.

mod html;
pub mod positions;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result};
use base64::Engine as _;
use indexmap::IndexMap;
use regex::Regex;

use positions::{Class, Elem, Pattern};

#[allow(clippy::expect_used)]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

static SECRET_NAME: LazyLock<Regex> = LazyLock::new(|| {
    regex("(PASSWORD|SECRET|TOKEN|ACCESS_KEY|API_KEY|PRIVATE_KEY|SALT|DATABASE_URL)")
});
/// Token shapes and key material refused in any text, in the order they are reported.
static PATTERNS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    vec![
        (
            "JSON web token",
            regex(r"eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+"),
        ),
        (
            "bearer authorization",
            regex(r"Bearer\s+[A-Za-z0-9._~+/-]{20,}"),
        ),
        (
            "token response",
            regex(r#""(access_token|refresh_token|id_token)"\s*:\s*""#),
        ),
        (
            "Hasura admin secret header",
            regex(r#"(?i)x-hasura-admin-secret\s*["':=]"#),
        ),
        (
            "session cookie",
            regex(r"(KEYCLOAK_SESSION|KEYCLOAK_IDENTITY|AUTH_SESSION_ID)=[^;\s]{8,}"),
        ),
        // Native trustees and signing keys on OVCS are PEM files; no report may carry one.
        (
            "private key",
            regex(r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----"),
        ),
    ]
});
// A downloaded auditable ballot (sequent-core AuditableBallot) opens its choices.
static BALLOT_OPENING: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        regex(r#""issue_date"\s*:"#),
        regex(r#""ballot_hash"\s*:"#),
        regex(r#""config"\s*:"#),
    ]
});
static RANDOMNESS: LazyLock<Regex> = LazyLock::new(|| regex(r#""randomness"\s*:"#));
static OPENING_NAME: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)auditable[-_ ]?ballot|ballot[-_ ]?opening"));
// The election event export carries the bulletin boards' private signing keys under this name.
static KEY_MATERIAL_NAME: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)protocol[-_ ]?manager[-_ ]?keys"));
const ARCHIVE_DEPTH: usize = 3;
const MEMBER_LIMIT: u64 = 64 * 1024 * 1024;
/// How a finding names a part of the results the scanner could not inspect; the
/// scan fails closed, so such a part is refused like a secret.
pub const UNREADABLE: &str = "part the scanner cannot read";
const MINIMUM_SECRET: usize = 8;
const MINIMUM_POSITIONED_SECRET: usize = 4;
static SERVICE_NAME: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?m)^  ([a-z0-9][a-z0-9_.-]*):\s*$"));
static SERVICES_START: LazyLock<Regex> = LazyLock::new(|| regex(r"(?m)^services:\s*$"));
static BASIC_CREDENTIALS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)\bbasic\s+([A-Za-z0-9+/]{4,400}={0,2})"));
/// Service diagnostics run.sh writes, line by line in a fixed grammar. Lines outside
/// it are dropped before upload. Their identifier field is a Compose service or
/// container name, and some development credential values equal service names
/// (TRUSTEE1_PASSWORD is "trustee1"), so only that field is left out of the value check.
static DIAGNOSTICS: LazyLock<[(&'static str, Regex); 2]> = LazyLock::new(|| {
    [
        (
            "services.txt",
            regex(
                r"^(?P<id>[a-z0-9][a-z0-9_.-]*) (?:running|exited|created|restarting|paused|dead|removing) (?:healthy|unhealthy|starting)? ?-?\d+$",
            ),
        ),
        (
            "down.log",
            regex(
                r"^ *(?:Container|Network|Volume) (?P<id>[A-Za-z0-9_.-]+) +(?:Stopping|Stopped|Removing|Removed|Killing|Killed|Creating|Created|Started|Starting)$",
            ),
        ),
    ]
});
const DROPPED: &str = "[line dropped: not a Compose status line]";
// OVCS uses the development database name as its local password too. The field and paths
// below appear in the reviewed coverage index and Robot documentation. Do not whitelist
// the database name, or exempt other credentials in those strings.
const SIGNER_POLICY: &str = "electoral_log_signer_policy";
static PUBLIC_LOG_REFERENCES: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"electoral_log_signer_policy|electoral_log_bytes_per_ballot|services/electoral_log_(?:board|signers)\.rs|routes/voter_electoral_log\.rs",
    )
});

const KEY: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "credential",
    "api_key",
    "api-key",
    "apikey",
];

/// The places a credential goes, as the Python's CREDENTIAL_POSITIONS.
static POSITIONS: LazyLock<Vec<Pattern>> = LazyLock::new(|| {
    use Class::{
        AsciiLetter, Assign, NotBrace, NotHostEnd, NotUserEnd, Quote, Space, SpaceOrEquals,
        WordDash, WordDotDash,
    };
    use Elem::{Alt, Lit, NotAhead, NotBehind, Rep, Value};
    let key_start = r"(?i)password|passwd|pwd|secret|token|credential|api[_-]?key";
    vec![
        // KEY[\w.-]{0,40}["']?(?:\s{0,3}[:=]\s{0,3}|\s{1,3})["']?(VALUE)(?![\w-])
        Pattern::new(
            key_start,
            vec![
                Lit(KEY, true),
                Rep(WordDotDash, 0, 40, true),
                Rep(Quote, 0, 1, true),
                Alt(
                    vec![
                        vec![
                            Rep(Space, 0, 3, true),
                            Rep(Assign, 1, 1, true),
                            Rep(Space, 0, 3, true),
                        ],
                        vec![Rep(Space, 1, 3, true)],
                    ],
                    false,
                ),
                Rep(Quote, 0, 1, true),
                Value,
                NotAhead(WordDash),
            ],
        ),
        // --?[\w-]{0,40}KEY[\w-]{0,20}\s{1,3}["']?(VALUE)(?![\w-])
        Pattern::new(
            "-",
            vec![
                Lit(&["-"], false),
                Rep(Class::Dash, 0, 1, true),
                Rep(WordDash, 0, 40, true),
                Lit(KEY, true),
                Rep(WordDash, 0, 20, true),
                Rep(Space, 1, 3, true),
                Rep(Quote, 0, 1, true),
                Value,
                NotAhead(WordDash),
            ],
        ),
        // ://[^\s/@:]{0,200}:(VALUE)@
        Pattern::new(
            "://",
            vec![
                Lit(&["://"], false),
                Rep(NotHostEnd, 0, 200, true),
                Lit(&[":"], false),
                Value,
                Lit(&["@"], false),
            ],
        ),
        // (?i:authorization)["']?\s{0,3}[:=]\s{0,3}["']?(?i:basic\s+|bearer\s+|token\s+)?(VALUE)(?![\w-])
        Pattern::new(
            "(?i)authorization",
            vec![
                Lit(&["authorization"], true),
                Rep(Quote, 0, 1, true),
                Rep(Space, 0, 3, true),
                Rep(Assign, 1, 1, true),
                Rep(Space, 0, 3, true),
                Rep(Quote, 0, 1, true),
                Alt(
                    vec![
                        vec![Lit(&["basic"], true), Rep(Space, 1, usize::MAX, true)],
                        vec![Lit(&["bearer"], true), Rep(Space, 1, usize::MAX, true)],
                        vec![Lit(&["token"], true), Rep(Space, 1, usize::MAX, true)],
                    ],
                    true,
                ),
                Value,
                NotAhead(WordDash),
            ],
        ),
        // (?<![A-Za-z])(?i:pass|pw)[\w.-]{0,20}["']?\s{0,3}[:=]\s{0,3}["']?(VALUE)(?![\w-])
        Pattern::new(
            "(?i)pass|pw",
            vec![
                NotBehind(AsciiLetter),
                Lit(&["pass", "pw"], true),
                Rep(WordDotDash, 0, 20, true),
                Rep(Quote, 0, 1, true),
                Rep(Space, 0, 3, true),
                Rep(Assign, 1, 1, true),
                Rep(Space, 0, 3, true),
                Rep(Quote, 0, 1, true),
                Value,
                NotAhead(WordDash),
            ],
        ),
        // (?:\s-u|--user)[\s=]{1,3}["']?[^\s:"']{0,100}:(VALUE)(?![\w-])
        Pattern::new(
            r"\s-u|--user",
            vec![
                Alt(
                    vec![
                        vec![Rep(Space, 1, 1, true), Lit(&["-u"], false)],
                        vec![Lit(&["--user"], false)],
                    ],
                    false,
                ),
                Rep(SpaceOrEquals, 1, 3, true),
                Rep(Quote, 0, 1, true),
                Rep(NotUserEnd, 0, 100, true),
                Lit(&[":"], false),
                Value,
                NotAhead(WordDash),
            ],
        ),
        // "type"\s{0,3}:\s{0,3}"(?i:password)"[^{}]{0,300}?"value"\s{0,3}:\s{0,3}"(VALUE)"
        Pattern::new(
            r#""type""#,
            vec![
                Lit(&["\"type\""], false),
                Rep(Space, 0, 3, true),
                Lit(&[":"], false),
                Rep(Space, 0, 3, true),
                Lit(&["\""], false),
                Lit(&["password"], true),
                Lit(&["\""], false),
                Rep(NotBrace, 0, 300, false),
                Lit(&["\"value\""], false),
                Rep(Space, 0, 3, true),
                Lit(&[":"], false),
                Rep(Space, 0, 3, true),
                Lit(&["\""], false),
                Value,
                Lit(&["\""], false),
            ],
        ),
        // "value"\s{0,3}:\s{0,3}"(VALUE)"[^{}]{0,300}?"type"\s{0,3}:\s{0,3}"(?i:password)"
        Pattern::new(
            r#""value""#,
            vec![
                Lit(&["\"value\""], false),
                Rep(Space, 0, 3, true),
                Lit(&[":"], false),
                Rep(Space, 0, 3, true),
                Lit(&["\""], false),
                Value,
                Lit(&["\""], false),
                Rep(NotBrace, 0, 300, false),
                Lit(&["\"type\""], false),
                Rep(Space, 0, 3, true),
                Lit(&[":"], false),
                Rep(Space, 0, 3, true),
                Lit(&["\""], false),
                Lit(&["password"], true),
                Lit(&["\""], false),
            ],
        ),
    ]
});

/// Configured secret values and the variables that hold them, in file order.
pub type Secrets = IndexMap<String, String>;

fn chars(text: &str) -> usize {
    text.chars().count()
}

/// The values of the credential variables of an env file (at least four characters).
///
/// # Errors
/// When the file cannot be read.
pub fn configured_secrets(path: &Path) -> Result<Secrets> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut secrets = Secrets::new();
    for line in crate::libraries::py::splitlines(&text) {
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if line.starts_with('#') || !SECRET_NAME.is_match(name) {
            continue;
        }
        let value = value
            .trim()
            .trim_matches(|c| c == '\'' || c == '"')
            .to_string();
        if chars(&value) >= MINIMUM_POSITIONED_SECRET {
            let name = name.trim();
            let joined = match secrets.get(&value) {
                Some(earlier) if !earlier.is_empty() => {
                    if name.is_empty() {
                        earlier.clone()
                    } else {
                        format!("{earlier} or {name}")
                    }
                }
                _ => name.to_string(),
            };
            secrets.insert(value, joined);
        }
    }
    Ok(secrets)
}

/// The Compose service names of the `docker-compose*.yml` files in a directory.
pub fn service_names(directory: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Ok(entries) = std::fs::read_dir(directory) else {
        return names;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with("docker-compose") && name.ends_with(".yml")) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Some(start) = SERVICES_START.find(&text) {
            let rest = &text[start.end()..];
            let services = rest.split("\nvolumes:").next().unwrap_or_default();
            names.extend(
                SERVICE_NAME
                    .captures_iter(services)
                    .map(|capture| capture[1].to_string()),
            );
        }
    }
    names
}

/// Values refused anywhere, and values refused only where credentials go (all of them).
fn split_secrets(secrets: &Secrets, services: &BTreeSet<String>) -> Secrets {
    secrets
        .iter()
        .filter(|(value, _)| chars(value) >= MINIMUM_SECRET && !services.contains(*value))
        .map(|(value, name)| (value.clone(), name.clone()))
        .collect()
}

/// Python's `urllib.parse.unquote`: percent escapes decoded as UTF-8, invalid bytes replaced.
fn unquote(text: &str) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::new();
    let mut run: Vec<u8> = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 3 <= bytes.len()
            && bytes[index + 1].is_ascii_hexdigit()
            && bytes[index + 2].is_ascii_hexdigit()
        {
            if let Ok(byte) = u8::from_str_radix(&text[index + 1..index + 3], 16) {
                run.push(byte);
                index += 3;
                continue;
            }
        }
        if !run.is_empty() {
            out.push_str(&String::from_utf8_lossy(&run));
            run.clear();
        }
        let c = text[index..].chars().next().unwrap_or('\u{fffd}');
        out.push(c);
        index += c.len_utf8();
    }
    if !run.is_empty() {
        out.push_str(&String::from_utf8_lossy(&run));
    }
    out
}

fn positioned(text: &str, secrets: &Secrets) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if secrets.is_empty() {
        return names;
    }
    // Longest first, keeping file order among equal lengths, as Python's sorted(reverse=True).
    let mut ordered: Vec<(&String, &String)> = secrets.iter().collect();
    ordered.sort_by_key(|(value, _)| std::cmp::Reverse(chars(value)));
    let values: Vec<Vec<char>> = ordered
        .iter()
        .map(|(value, _)| value.chars().collect())
        .collect();
    let text = html::unescape(text);
    // JSON logged inside a string escapes its quotes; URL user information may be percent-encoded.
    let mut readings: Vec<String> = vec![text.clone()];
    for reading in [text.replace("\\\"", "\""), unquote(&text)] {
        if !readings.contains(&reading) {
            readings.push(reading);
        }
    }
    for position in POSITIONS.iter() {
        for reading in &readings {
            for index in position.captures(reading, &values) {
                names.insert(ordered[index].1.clone());
            }
        }
    }
    let lookup: std::collections::HashMap<&str, &str> = secrets
        .iter()
        .map(|(value, name)| (value.as_str(), name.as_str()))
        .collect();
    let engine = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(base64::engine::DecodePaddingMode::RequireCanonical),
    );
    for capture in BASIC_CREDENTIALS.captures_iter(&text) {
        let Ok(decoded) = engine.decode(&capture[1]) else {
            continue;
        };
        let decoded = String::from_utf8_lossy(&decoded);
        if let Some((_, password)) = decoded.split_once(':') {
            if let Some(name) = lookup.get(password) {
                names.insert((*name).to_string());
            }
        }
    }
    names
}

/// Whether `text` holds a configured value outside the public references that contain it.
fn contains_secret(text: &str, value: &str, name: &str) -> bool {
    if !text.contains(value) {
        return false;
    }
    if name == "ELECTORAL_LOG_PG_PASSWORD"
        && SIGNER_POLICY.strip_suffix("_signer_policy") == Some(value)
    {
        return without_public_references(text).contains(value);
    }
    true
}

/// `(?<![\w-])(REFERENCE)(?![\w-])` replaced by a space.
fn without_public_references(text: &str) -> String {
    let dashed = |c: char| positions::is_word(c) || c == '-';
    let mut out = String::new();
    let mut copied = 0;
    let mut at = 0;
    while let Some(found) = PUBLIC_LOG_REFERENCES.find_at(text, at) {
        let before = text[..found.start()].chars().next_back();
        let after = text[found.end()..].chars().next();
        if before.is_some_and(dashed) || after.is_some_and(dashed) {
            at = found.start()
                + text[found.start()..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
            continue;
        }
        out.push_str(&text[copied..found.start()]);
        out.push(' ');
        copied = found.end();
        at = found.end();
    }
    out.push_str(&text[copied..]);
    out
}

/// The grammar of a diagnostics file, by file name.
fn grammar(name: &str) -> Option<&'static Regex> {
    DIAGNOSTICS
        .iter()
        .find(|(file, _)| *file == name)
        .map(|(_, grammar)| grammar)
}

/// Keeps only grammar lines in the service diagnostics under a directory.
///
/// # Errors
/// When a diagnostics file cannot be rewritten.
pub fn redact_diagnostics(directory: &Path) -> Result<()> {
    for (name, grammar) in DIAGNOSTICS.iter() {
        for (path, problem) in listing(directory) {
            if problem.is_none() && path.file_name().is_some_and(|file| file == *name) {
                let bytes = std::fs::read(&path)?;
                let text = String::from_utf8_lossy(&bytes);
                let lines: Vec<&str> = crate::libraries::py::splitlines(&text)
                    .into_iter()
                    .map(|line| {
                        if grammar.is_match(line) {
                            line
                        } else {
                            DROPPED
                        }
                    })
                    .collect();
                std::fs::write(&path, lines.join("\n") + "\n")
                    .with_context(|| format!("writing {}", path.display()))?;
            }
        }
    }
    Ok(())
}

fn checked_text(name: &str, text: &str) -> String {
    let Some(grammar) = grammar(name) else {
        return text.to_string();
    };
    crate::libraries::py::splitlines(text)
        .into_iter()
        .map(|line| match grammar.captures(line) {
            Some(capture) => {
                let id = capture.name("id").map_or(0..0, |id| id.range());
                format!("{}{}", &line[..id.start], &line[id.end..])
            }
            None => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Python's `Path(name).suffix`, lower-cased.
fn suffix(name: &str) -> String {
    let last = name.rsplit('/').next().unwrap_or(name);
    match last.rfind('.') {
        Some(at) if at > 0 && at < last.len() - 1 => last[at..].to_lowercase(),
        _ => String::new(),
    }
}

fn base_name(name: &str) -> &str {
    name.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(name)
}

/// A finding for a part of the results the scanner could not inspect.
fn unreadable(place: &str, reason: impl std::fmt::Display) -> Finding {
    (place.to_string(), format!("{UNREADABLE}: {reason}"))
}

/// Every entry below `directory`, sorted by components as Python sorts `rglob("*")`:
/// the files to read (also through a symbolic link), and the entries the scanner
/// cannot read with the reason. Directories are listed only when they cannot be read.
fn listing(directory: &Path) -> Vec<(PathBuf, Option<String>)> {
    fn visit(directory: &Path, found: &mut Vec<(PathBuf, Option<String>)>) {
        let entries = match std::fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) => {
                found.push((directory.to_path_buf(), Some(error.to_string())));
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    found.push((directory.to_path_buf(), Some(error.to_string())));
                    continue;
                }
            };
            let path = entry.path();
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => visit(&path, found),
                Ok(kind) if kind.is_file() || (kind.is_symlink() && path.is_file()) => {
                    found.push((path, None));
                }
                Ok(kind) if kind.is_symlink() => {
                    found.push((path, Some("a symbolic link to no regular file".to_string())))
                }
                Ok(_) => found.push((path, Some("not a regular file".to_string()))),
                Err(error) => found.push((path, Some(error.to_string()))),
            }
        }
    }
    let mut found = Vec::new();
    visit(directory, &mut found);
    found.sort();
    found
}

/// The archive formats the scanner reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Archive {
    Zip,
    Tar,
    Gzip,
}

const ZIP_MAGIC: [&[u8]; 3] = [b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"];
const GZIP_MAGIC: &[u8] = &[0x1f, 0x8b];

/// Whether `data` carries a POSIX or GNU tar header's magic.
fn is_tar(data: &[u8]) -> bool {
    data.get(257..262) == Some(b"ustar")
}

/// The archive format of a file or member, by its bytes first and then by its name
/// (lower-cased): a name that promises an archive is read as one, so bytes that are
/// not that archive are a finding, never plain text.
fn archive_format(lower: &str, data: &[u8]) -> Option<Archive> {
    if ZIP_MAGIC.iter().any(|magic| data.starts_with(magic)) {
        return Some(Archive::Zip);
    }
    if data.starts_with(GZIP_MAGIC) {
        return Some(Archive::Gzip);
    }
    if is_tar(data) {
        return Some(Archive::Tar);
    }
    match suffix(lower).as_str() {
        ".zip" | ".xlsx" => Some(Archive::Zip),
        ".gz" | ".tgz" => Some(Archive::Gzip),
        ".tar" => Some(Archive::Tar),
        _ => None,
    }
}

/// One member of an archive: its name, and its bytes or why they were not read.
struct Member {
    name: String,
    content: std::result::Result<Vec<u8>, String>,
}

fn over_limit() -> String {
    format!("larger than {} MiB", MEMBER_LIMIT / (1024 * 1024))
}

/// At most [`MEMBER_LIMIT`] bytes of `reader`, or why they could not be read.
fn read_limited(reader: impl std::io::Read) -> std::result::Result<Vec<u8>, String> {
    let mut content = Vec::new();
    reader
        .take(MEMBER_LIMIT + 1)
        .read_to_end(&mut content)
        .map_err(|error| error.to_string())?;
    if content.len() as u64 > MEMBER_LIMIT {
        return Err(over_limit());
    }
    Ok(content)
}

/// The files of a zip archive. A member that cannot be opened or read, or is too
/// large, is kept with the reason.
fn zip_members(data: &[u8]) -> std::result::Result<Vec<Member>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data))
        .map_err(|error| format!("not a readable zip archive ({error})"))?;
    let mut members = Vec::new();
    for index in 0..archive.len() {
        let listed = archive
            .name_for_index(index)
            .map_or_else(|| format!("member {index}"), str::to_string);
        let mut file = match archive.by_index(index) {
            Ok(file) => file,
            Err(error) => {
                members.push(Member {
                    name: listed,
                    content: Err(format!("zip member that cannot be opened ({error})")),
                });
                continue;
            }
        };
        if file.is_dir() {
            continue;
        }
        let name = file.name().to_string();
        let content = if file.size() > MEMBER_LIMIT {
            Err(over_limit())
        } else {
            read_limited(&mut file)
                .map_err(|reason| format!("zip member that cannot be read ({reason})"))
        };
        members.push(Member { name, content });
    }
    Ok(members)
}

/// The files of a tar archive; any damage fails the whole archive.
fn tar_members(data: &[u8]) -> std::result::Result<Vec<Member>, String> {
    use tar::EntryType;
    let broken = |error: std::io::Error| format!("not a readable tar archive ({error})");
    let mut archive = tar::Archive::new(data);
    let mut members = Vec::new();
    for entry in archive.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let kind = entry.header().entry_type();
        let name = entry
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Entries without file data of their own.
        if matches!(
            kind,
            EntryType::Directory
                | EntryType::Symlink
                | EntryType::Link
                | EntryType::Char
                | EntryType::Block
                | EntryType::Fifo
        ) {
            continue;
        }
        // Regular files, and the extended headers the reader leaves in (a global pax header).
        let content = if !matches!(
            kind,
            EntryType::Regular
                | EntryType::Continuous
                | EntryType::XGlobalHeader
                | EntryType::XHeader
                | EntryType::GNULongName
                | EntryType::GNULongLink
        ) {
            Err(format!("tar member of type {kind:?}"))
        } else if entry.size() > MEMBER_LIMIT {
            Err(over_limit())
        } else {
            Ok(read_limited(&mut entry).map_err(|reason| broken(std::io::Error::other(reason)))?)
        };
        members.push(Member { name, content });
    }
    Ok(members)
}

/// What a gzip file holds: a tar archive's files, or the one file it compresses.
fn gzip_members(name: &str, data: &[u8]) -> std::result::Result<Vec<Member>, String> {
    let inflated = read_limited(flate2::read::MultiGzDecoder::new(data))
        .map_err(|reason| format!("not a readable gzip stream ({reason})"))?;
    let lower = name.to_lowercase();
    if is_tar(&inflated) || lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        return tar_members(&inflated);
    }
    let base = base_name(name.rsplit('!').next().unwrap_or(name));
    let inner = base
        .strip_suffix(".gz")
        .or_else(|| base.strip_suffix(".GZ"))
        .unwrap_or(base);
    Ok(vec![Member {
        name: inner.to_string(),
        content: Ok(inflated),
    }])
}

/// The text the scanner reads in a file that is not an archive: its bytes as text
/// (binary data, a database's pages, an image's metadata), and for a PDF also its
/// Flate-compressed streams. Explicitly allowed: what an image shows and the text a
/// PDF draws through font encodings are not read. The battery's PDF results report
/// is rendered from the results that are also published, and read, as HTML and JSON.
fn text_of(data: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(data).into_owned();
    if data.starts_with(b"%PDF-") {
        for stream in pdf_streams(data) {
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(&stream));
        }
    }
    text
}

/// The streams of a PDF that inflate as zlib data. Streams in other encodings
/// (images, fonts) are left to the byte scan.
fn pdf_streams(data: &[u8]) -> Vec<Vec<u8>> {
    let find = |haystack: &[u8], needle: &[u8], from: usize| {
        haystack
            .get(from..)?
            .windows(needle.len())
            .position(|window| window == needle)
            .map(|at| at + from)
    };
    let mut streams = Vec::new();
    let mut at = 0;
    while let Some(keyword) = find(data, b"stream", at) {
        at = keyword + b"stream".len();
        if data[..keyword].ends_with(b"end") {
            continue;
        }
        let start = match data.get(at..) {
            Some([b'\r', b'\n', ..]) => at + 2,
            Some([b'\n' | b'\r', ..]) => at + 1,
            _ => continue,
        };
        let Some(end) = find(data, b"endstream", start) else {
            break;
        };
        if let Ok(stream) = read_limited(flate2::read::ZlibDecoder::new(&data[start..end])) {
            streams.push(stream);
        }
        at = end + b"endstream".len();
    }
    streams
}

/// A file or archive member as the scanner reads it.
enum Document {
    /// Its name, which is checked.
    Name(String),
    /// Its text, which is checked.
    Text(String, String),
    /// A part the scanner could not read, and why.
    Unreadable(String, String),
}

/// The documents of a file and, inside archives, of each member it holds.
fn documents(name: &str, data: &[u8], depth: usize, found: &mut Vec<Document>) {
    found.push(Document::Name(name.to_string()));
    let lower = name.to_lowercase();
    let Some(format) = archive_format(&lower, data) else {
        found.push(Document::Text(name.to_string(), text_of(data)));
        return;
    };
    if depth >= ARCHIVE_DEPTH {
        found.push(Document::Unreadable(
            name.to_string(),
            format!("an archive nested more than {ARCHIVE_DEPTH} deep"),
        ));
        return;
    }
    let members = match format {
        Archive::Zip => zip_members(data),
        Archive::Tar => tar_members(data),
        Archive::Gzip => gzip_members(name, data),
    };
    match members {
        Err(reason) => found.push(Document::Unreadable(name.to_string(), reason)),
        Ok(members) => {
            for Member {
                name: member,
                content,
            } in members
            {
                let place = format!("{name}!{member}");
                match content {
                    Ok(content) => documents(&place, &content, depth + 1, found),
                    Err(reason) => {
                        found.push(Document::Name(place.clone()));
                        found.push(Document::Unreadable(place, reason));
                    }
                }
            }
        }
    }
}

/// One finding: where (a path, or `path!member`) and what.
pub type Finding = (String, String);

/// What the files under `directory` must not carry, in the order they are reported.
/// Anything the scanner cannot read (a directory, a file, an archive or a member of
/// one) is a finding too.
pub fn findings(directory: &Path, secrets: &Secrets, services: &BTreeSet<String>) -> Vec<Finding> {
    let mut found = Vec::new();
    for (path, problem) in listing(directory) {
        let shown = path.display().to_string();
        if let Some(problem) = problem {
            found.push(unreadable(&shown, problem));
            continue;
        }
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(error) => {
                found.push(unreadable(&shown, error));
                continue;
            }
        };
        let mut documents_found = Vec::new();
        documents(&shown, &data, 0, &mut documents_found);
        for document in documents_found {
            match document {
                Document::Name(place) => {
                    let member = place.rsplit('!').next().unwrap_or(&place);
                    let member_name = base_name(member);
                    if OPENING_NAME.is_match(member_name) {
                        found.push((
                            place.clone(),
                            "file named like an auditable ballot".to_string(),
                        ));
                    }
                    if KEY_MATERIAL_NAME.is_match(member_name) {
                        found.push((
                            place.clone(),
                            "file named like the bulletin boards' signing keys".to_string(),
                        ));
                    }
                }
                Document::Text(place, text) => {
                    let member = place.rsplit('!').next().unwrap_or(&place);
                    let member_name = base_name(member).to_string();
                    text_findings(&place, &member_name, &text, secrets, services, &mut found);
                }
                Document::Unreadable(place, reason) => found.push(unreadable(&place, reason)),
            }
        }
    }
    found
}

/// What `text` (from the file or archive member named `name`) must not carry.
fn text_findings(
    place: &str,
    name: &str,
    text: &str,
    secrets: &Secrets,
    services: &BTreeSet<String>,
    found: &mut Vec<Finding>,
) {
    let anywhere = split_secrets(secrets, services);
    if BALLOT_OPENING.iter().all(|pattern| pattern.is_match(text)) {
        found.push((place.to_string(), "auditable ballot".to_string()));
    }
    if RANDOMNESS.is_match(text) {
        found.push((
            place.to_string(),
            "ballot encryption randomness".to_string(),
        ));
    }
    let values_text = checked_text(name, text);
    let named: BTreeSet<String> = anywhere
        .iter()
        .filter(|(value, name)| contains_secret(&values_text, value, name))
        .map(|(_, name)| name.clone())
        .collect();
    for name in &named {
        found.push((place.to_string(), format!("value of {name}")));
    }
    for name in positioned(text, secrets).difference(&named) {
        found.push((
            place.to_string(),
            format!("value of {name} where a credential goes"),
        ));
    }
    for (description, pattern) in PATTERNS.iter() {
        if pattern.is_match(text) {
            found.push((place.to_string(), (*description).to_string()));
        }
    }
}

/// The env file and Compose directory of a checkout.
pub fn checkout_secrets(root: &Path) -> Result<(Secrets, BTreeSet<String>)> {
    Ok((
        configured_secrets(&root.join(".devcontainer/.env.development"))?,
        service_names(&root.join(".devcontainer")),
    ))
}

const USAGE: &str = "usage: step-robot scan-artifacts [--redact-diagnostics] DIRECTORY...";

/// The directories and whether to redact the diagnostics first, from the arguments in
/// any order; `--` ends the options.
fn arguments_of(arguments: &[String]) -> std::result::Result<(bool, Vec<&str>), String> {
    let mut redact = false;
    let mut directories = Vec::new();
    let mut options = true;
    for argument in arguments {
        match argument.as_str() {
            "--" if options => options = false,
            "--redact-diagnostics" if options => redact = true,
            option if options && option.starts_with('-') && option != "-" => {
                return Err(format!("unknown option {option}"));
            }
            directory => directories.push(directory),
        }
    }
    if directories.is_empty() {
        return Err("no directory to scan".to_string());
    }
    Ok((redact, directories))
}

/// `step-robot scan-artifacts [--redact-diagnostics] DIRECTORY...`.
///
/// # Errors
/// When a directory cannot be read, the env file cannot be read or a diagnostics
/// file rewritten.
pub fn run(arguments: &[String]) -> Result<u8> {
    let (redact, directories) = match arguments_of(arguments) {
        Ok(parsed) => parsed,
        Err(problem) => {
            eprintln!("step-robot scan-artifacts: {problem}\n{USAGE}");
            return Ok(2);
        }
    };
    for directory in &directories {
        std::fs::read_dir(directory)
            .with_context(|| format!("cannot read the directory {directory}"))?;
    }
    if redact {
        for directory in &directories {
            redact_diagnostics(Path::new(directory))?;
        }
    }
    let (secrets, services) = checkout_secrets(&super::root())?;
    let mut any = false;
    for directory in &directories {
        for (place, description) in findings(Path::new(directory), &secrets, &services) {
            eprintln!("Refusing to publish {place}: it contains a {description}");
            any = true;
        }
    }
    Ok(u8::from(any))
}
