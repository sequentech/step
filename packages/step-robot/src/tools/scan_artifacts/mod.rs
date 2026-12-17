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
//! bulletin boards' key material. Zip (also .xlsx), tar, gzip and zlib data,
//! nested up to three deep, is read member by member, and an archive's own
//! bytes too (a zip comment, data around a tar's blocks); a database is read as
//! the text it stores, a PDF also through its Flate streams, and any bytes also
//! as the UTF-16 text and the base64 runs they hold (what an image shows and
//! text a PDF draws through font encodings are not read: see `text_of`).
//! The scan fails closed: a directory, file, archive or member it cannot read,
//! data in a compressed format it has no decoder for (xz, bzip2, Zstandard,
//! lzma, 7-Zip, RAR), a member over 64 MiB and an archive nested deeper are
//! findings too. Exit 1 names each file and finding, never the secret itself.
//! --redact-diagnostics first reduces services.txt and down.log to their
//! Compose status lines, and refuses to rewrite one that is a symbolic link.
//!
//! The configured values are those of the env file's credential variables
//! (PASSWORD, PASSWD, SECRET, TOKEN, the key and salt names, DATABASE_URL, and a
//! name that is or ends in `_PASS`). A variable that names a setting of one
//! (SECRETS_BACKEND, a `_TYPE`, `_MODE`, `_FILE`...) holds a word, not a secret,
//! and a value with an unexpanded Compose reference (`${NAME}`, `$NAME`) holds
//! none of its own: the referenced variable's value is read on its own line.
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
    regex("PASSWORD|PASSWD|SECRET|TOKEN|ACCESS_KEY|API_KEY|PRIVATE_KEY|SALT|DATABASE_URL|(?:^|_)PASS$")
});
/// Variables named like a credential that choose how one is kept or used
/// (SECRETS_BACKEND=EnvVarMasterSecret): their values are settings, not secrets.
static SETTING_NAME: LazyLock<Regex> = LazyLock::new(|| {
    regex("_(?:BACKEND|PROVIDER|TYPE|KIND|MODE|POLICY|FILE|PATH|DIR|ENABLED|SECONDS|TIMEOUT|TTL)$")
});
/// A Compose interpolation in an env value: `${NAME}` or `$NAME`, `$$` being a dollar.
static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:^|[^$])(?:\$\$)*\$(?:\{|[A-Za-z_])"));
/// A key's quote as a report may carry it: plain, escaped inside a JSON string (`\"`,
/// also escaped more than once) or a Python repr's `'`.
const KEY_QUOTE: &str = r#"\\*["']"#;

/// A key of a JSON object or Python dict, with any of [`KEY_QUOTE`]'s quotes, and its colon.
fn quoted_key(keys: &str) -> Regex {
    regex(&format!(r"{KEY_QUOTE}(?:{keys}){KEY_QUOTE}\s*:"))
}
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
            regex(&format!(
                r"{}\s*{KEY_QUOTE}",
                quoted_key("access_token|refresh_token|id_token").as_str()
            )),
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
            regex(r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----"),
        ),
    ]
});
// A downloaded auditable ballot (sequent-core AuditableBallot) opens its choices.
static BALLOT_OPENING: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    [
        quoted_key("issue_date"),
        quoted_key("ballot_hash"),
        quoted_key("config"),
    ]
});
static RANDOMNESS: LazyLock<Regex> = LazyLock::new(|| quoted_key("randomness"));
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
/// A run of base64, standard or URL-safe, long enough to hold a credential and its key.
static BASE64_RUN: LazyLock<Regex> =
    LazyLock::new(|| regex(&format!("[A-Za-z0-9+/_-]{{{MINIMUM_BASE64},}}={{0,2}}")));
const MINIMUM_BASE64: usize = 16;
/// The shortest run of UTF-16 code units read as text outside a byte-order-marked file.
const MINIMUM_UTF16_RUN: usize = 4;
const UTF16_LE_MARK: &[u8] = &[0xff, 0xfe];
const UTF16_BE_MARK: &[u8] = &[0xfe, 0xff];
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
        let (name, value) = (name.trim(), value.trim());
        if line.starts_with('#') || !SECRET_NAME.is_match(name) || SETTING_NAME.is_match(name) {
            continue;
        }
        // Compose expands the references of an unquoted or double-quoted value; the
        // secret is the referenced variable's own value, read on its own line.
        let literal = value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'');
        if !literal && REFERENCE.is_match(value) {
            continue;
        }
        let value = value.trim_matches(|c| c == '\'' || c == '"').to_string();
        if chars(&value) >= MINIMUM_POSITIONED_SECRET {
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
                let entry = std::fs::symlink_metadata(&path)
                    .with_context(|| format!("reading {}", path.display()))?;
                if entry.file_type().is_symlink() {
                    anyhow::bail!(
                        "refusing to rewrite {}: it is a symbolic link",
                        path.display()
                    );
                }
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

/// The archive formats the scanner reads, and the compressed ones it has no decoder for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Archive {
    Zip,
    Tar,
    Gzip,
    Zlib,
    Unopened(Compression),
}

/// Compressed formats the scanner cannot decompress. Their data is never read, so a
/// file or member in one (by its bytes, or a name that promises one) is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compression {
    Xz,
    Bzip2,
    Zstandard,
    Lzma,
    SevenZip,
    Rar,
}

impl Compression {
    const ALL: [Self; 6] = [
        Self::Xz,
        Self::Bzip2,
        Self::Zstandard,
        Self::Lzma,
        Self::SevenZip,
        Self::Rar,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Xz => "xz",
            Self::Bzip2 => "bzip2",
            Self::Zstandard => "Zstandard",
            Self::Lzma => "lzma",
            Self::SevenZip => "7-Zip",
            Self::Rar => "RAR",
        }
    }

    fn magic(self) -> &'static [u8] {
        match self {
            Self::Xz => b"\xfd7zXZ\x00",
            Self::Bzip2 => b"BZh",
            Self::Zstandard => b"\x28\xb5\x2f\xfd",
            Self::Lzma => b"\x5d\x00\x00",
            Self::SevenZip => b"7z\xbc\xaf\x27\x1c",
            Self::Rar => b"Rar!\x1a\x07",
        }
    }

    fn suffixes(self) -> &'static [&'static str] {
        match self {
            Self::Xz => &[".xz", ".txz"],
            Self::Bzip2 => &[".bz2", ".tbz", ".tbz2"],
            Self::Zstandard => &[".zst", ".zstd", ".tzst"],
            Self::Lzma => &[".lzma", ".tlz"],
            Self::SevenZip => &[".7z"],
            Self::Rar => &[".rar"],
        }
    }

    /// Whether `data` starts as this format does. A bzip2 header goes on with its
    /// block size, a digit from 1 to 9.
    fn opens(self, data: &[u8]) -> bool {
        data.starts_with(self.magic())
            && (self != Self::Bzip2 || data.get(3).is_some_and(|size| (b'1'..=b'9').contains(size)))
    }
}

const ZIP_MAGIC: [&[u8]; 3] = [b"PK\x03\x04", b"PK\x05\x06", b"PK\x07\x08"];
const GZIP_MAGIC: &[u8] = &[0x1f, 0x8b];
const ZLIB_SUFFIXES: [&str; 2] = [".zz", ".zlib"];

/// Whether `data` carries a POSIX or GNU tar header's magic.
fn is_tar(data: &[u8]) -> bool {
    data.get(257..262) == Some(b"ustar")
}

/// Whether `data` opens with a zlib header (RFC 1950): deflate, a window of at most
/// 32 KiB, and a check that makes the first two bytes a multiple of 31. Two bytes
/// promise little, so data is read as a zlib stream only when it inflates.
fn is_zlib(data: &[u8]) -> bool {
    matches!(data, [method, flags, ..]
        if method & 0x0f == 8 && method >> 4 <= 7
            && (u16::from(*method) * 256 + u16::from(*flags)) % 31 == 0)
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
    if let Some(compression) = Compression::ALL.into_iter().find(|c| c.opens(data)) {
        return Some(Archive::Unopened(compression));
    }
    if is_tar(data) {
        return Some(Archive::Tar);
    }
    let suffix = suffix(lower);
    if let Some(compression) = Compression::ALL
        .into_iter()
        .find(|c| c.suffixes().contains(&suffix.as_str()))
    {
        return Some(Archive::Unopened(compression));
    }
    match suffix.as_str() {
        ".zip" | ".xlsx" => Some(Archive::Zip),
        ".gz" | ".tgz" => Some(Archive::Gzip),
        ".tar" => Some(Archive::Tar),
        suffix if ZLIB_SUFFIXES.contains(&suffix) => Some(Archive::Zlib),
        _ if is_zlib(data) && inflate(data).is_ok() => Some(Archive::Zlib),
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

/// The data of a zlib stream, at most [`MEMBER_LIMIT`] bytes.
fn inflate(data: &[u8]) -> std::result::Result<Vec<u8>, String> {
    read_limited(flate2::read::ZlibDecoder::new(data))
}

/// The name of the one file a compressed file holds: its own, without the compression's suffix.
fn compressed_member(name: &str, suffixes: &[&str]) -> String {
    let base = base_name(name.rsplit('!').next().unwrap_or(name));
    let lower = base.to_lowercase();
    suffixes
        .iter()
        .find(|suffix| lower.ends_with(*suffix))
        .map_or(base, |suffix| &base[..base.len() - suffix.len()])
        .to_string()
}

/// An archive's members, and for a compressed tar archive also the tar's own bytes,
/// which are read with the archive's.
type Opened = (Vec<Member>, Option<Vec<u8>>);

/// What a compressed stream holds once inflated: a tar archive's files, or the one
/// file it compresses (named as the stream, without `suffixes`).
fn inflated_members(
    name: &str,
    inflated: Vec<u8>,
    tar: bool,
    suffixes: &[&str],
) -> std::result::Result<Opened, String> {
    if tar || is_tar(&inflated) {
        return Ok((tar_members(&inflated)?, Some(inflated)));
    }
    let member = Member {
        name: compressed_member(name, suffixes),
        content: Ok(inflated),
    };
    Ok((vec![member], None))
}

/// What a zlib stream holds.
fn zlib_members(name: &str, data: &[u8]) -> std::result::Result<Opened, String> {
    let inflated =
        inflate(data).map_err(|reason| format!("not a readable zlib stream ({reason})"))?;
    inflated_members(name, inflated, false, &ZLIB_SUFFIXES)
}

/// What a gzip file holds.
fn gzip_members(name: &str, data: &[u8]) -> std::result::Result<Opened, String> {
    let inflated = read_limited(flate2::read::MultiGzDecoder::new(data))
        .map_err(|reason| format!("not a readable gzip stream ({reason})"))?;
    let lower = name.to_lowercase();
    let tar = lower.ends_with(".tar.gz") || lower.ends_with(".tgz");
    inflated_members(name, inflated, tar, &[".gz"])
}

/// The text the scanner reads in a file, or in an archive's own bytes: its bytes as
/// text (binary data, a database's pages, an image's metadata), the UTF-16 text they
/// hold, for a PDF also its Flate-compressed streams, and then the text its base64
/// runs decode to. Explicitly allowed: what an image shows and the text a PDF draws
/// through font encodings are not read. The battery's PDF results report is rendered
/// from the results that are also published, and read, as HTML and JSON.
fn text_of(data: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(data).into_owned();
    let mut extra = utf16_texts(data);
    if data.starts_with(b"%PDF-") {
        extra.extend(
            pdf_streams(data)
                .iter()
                .map(|stream| String::from_utf8_lossy(stream).into_owned()),
        );
    }
    for reading in extra {
        text.push('\n');
        text.push_str(&reading);
    }
    for decoded in base64_texts(&text) {
        text.push('\n');
        text.push_str(&decoded);
    }
    text
}

/// The UTF-16 text in `data`: all of it after a byte-order mark, and otherwise every
/// run of at least [`MINIMUM_UTF16_RUN`] printable ASCII characters encoded as UTF-16,
/// little- or big-endian at either byte alignment (as `strings -el` and `-eb` read a
/// file), so text a program saved in UTF-16 inside binary data is read too.
fn utf16_texts(data: &[u8]) -> Vec<String> {
    let decode = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|pair| unit([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = data.strip_prefix(UTF16_LE_MARK) {
        return vec![decode(rest, u16::from_le_bytes)];
    }
    if let Some(rest) = data.strip_prefix(UTF16_BE_MARK) {
        return vec![decode(rest, u16::from_be_bytes)];
    }
    if !data.contains(&0) {
        return Vec::new();
    }
    let mut runs = Vec::new();
    for little_endian in [true, false] {
        for start in [0, 1] {
            let mut run = String::new();
            for pair in data.get(start..).unwrap_or_default().chunks_exact(2) {
                let (low, high) = if little_endian {
                    (pair[0], pair[1])
                } else {
                    (pair[1], pair[0])
                };
                if high == 0 && (low.is_ascii_graphic() || low.is_ascii_whitespace()) {
                    run.push(char::from(low));
                    continue;
                }
                if run.len() >= MINIMUM_UTF16_RUN {
                    runs.push(std::mem::take(&mut run));
                }
                run.clear();
            }
            if run.len() >= MINIMUM_UTF16_RUN {
                runs.push(run);
            }
        }
    }
    runs
}

/// The text the base64 runs of `text` decode to, standard or URL-safe, padded or not;
/// runs that decode to binary data are left out.
fn base64_texts(text: &str) -> Vec<String> {
    let config = base64::engine::GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent);
    let standard = base64::engine::GeneralPurpose::new(&base64::alphabet::STANDARD, config);
    let url_safe = base64::engine::GeneralPurpose::new(&base64::alphabet::URL_SAFE, config);
    BASE64_RUN
        .find_iter(text)
        .filter_map(|run| {
            let run = run.as_str().trim_end_matches('=');
            let url = run.contains(['-', '_']);
            if url && run.contains(['+', '/']) {
                return None;
            }
            // A last character alone holds no whole byte.
            let run = if run.len() % 4 == 1 {
                &run[..run.len() - 1]
            } else {
                run
            };
            let engine = if url { &url_safe } else { &standard };
            let decoded = String::from_utf8(engine.decode(run).ok()?).ok()?;
            (!decoded
                .chars()
                .any(|c| c.is_control() && !c.is_whitespace()))
            .then_some(decoded)
        })
        .collect()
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
    /// An archive's own bytes as text, which are checked for what its members do not
    /// already show: a zip comment, data after a tar's end or before its first header.
    Container(String, String),
}

/// The documents of a file and, inside archives, of each member it holds.
fn documents(name: &str, data: &[u8], depth: usize, found: &mut Vec<Document>) {
    found.push(Document::Name(name.to_string()));
    let lower = name.to_lowercase();
    let Some(format) = archive_format(&lower, data) else {
        found.push(Document::Text(name.to_string(), text_of(data)));
        return;
    };
    let mut own = text_of(data);
    if let Some(tar) = archive_documents(name, data, format, depth, found) {
        own.push('\n');
        own.push_str(&text_of(&tar));
    }
    found.push(Document::Container(name.to_string(), own));
}

/// The documents of the members of an archive; for a compressed tar archive, also
/// the tar's own bytes.
fn archive_documents(
    name: &str,
    data: &[u8],
    format: Archive,
    depth: usize,
    found: &mut Vec<Document>,
) -> Option<Vec<u8>> {
    if depth >= ARCHIVE_DEPTH {
        found.push(Document::Unreadable(
            name.to_string(),
            format!("an archive nested more than {ARCHIVE_DEPTH} deep"),
        ));
        return None;
    }
    let opened = match format {
        Archive::Zip => zip_members(data).map(|members| (members, None)),
        Archive::Tar => tar_members(data).map(|members| (members, None)),
        Archive::Gzip => gzip_members(name, data),
        Archive::Zlib => zlib_members(name, data),
        Archive::Unopened(compression) => Err(format!(
            "{} data the scanner has no decoder for",
            compression.name()
        )),
    };
    match opened {
        Err(reason) => {
            found.push(Document::Unreadable(name.to_string(), reason));
            None
        }
        Ok((members, tar)) => {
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
            tar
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
                Document::Container(place, text) => {
                    let member = place.rsplit('!').next().unwrap_or(&place);
                    let member_name = base_name(member).to_string();
                    let mut own = Vec::new();
                    text_findings(&place, &member_name, &text, secrets, services, &mut own);
                    let inside = format!("{place}!");
                    let shown: BTreeSet<String> = found
                        .iter()
                        .filter(|(at, _)| at.starts_with(&inside))
                        .map(|(_, what)| what.clone())
                        .collect();
                    found.extend(own.into_iter().filter(|(_, what)| !shown.contains(what)));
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
