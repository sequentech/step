// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-robot scan-artifacts`: refuse to publish a results directory that
//! holds credentials or tokens. Ported from
//! `scripts/e2e/robot/battery/coverage/scan_artifacts.py`.
//!
//! Scans the files CI uploads (Robot outputs, screenshots, coverage reports,
//! service lists, bootstrap timings, evidence exports): text for the stack's
//! configured secret values, token shapes and auditable-ballot openings, every
//! file name for auditable-ballot downloads and the bulletin boards' key
//! material, PEM private keys. Zip and tar archives (also gzipped), nested up
//! to three deep, are read member by member, and a database as the text it
//! stores. Exit 1 names each file and finding, never the secret itself.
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
const TEXT: [&str; 9] = [
    ".xml", ".json", ".md", ".txt", ".log", ".csv", ".yml", ".yaml", ".html",
];
// Evidence carries exports: their members are read like files, and a database's text as stored.
const DATABASES: [&str; 2] = [".db", ".sqlite"];
const ARCHIVES: [&str; 4] = [".zip", ".tar", ".tgz", ".gz"];
const ARCHIVE_DEPTH: usize = 3;
const MEMBER_LIMIT: u64 = 64 * 1024 * 1024;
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
        r"electoral_log_signer_policy|services/electoral_log_(?:board|signers)\.rs|routes/voter_electoral_log\.rs",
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
        for path in walk(directory) {
            if path.file_name().is_some_and(|file| file == *name) && path.is_file() {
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

/// Every path below `directory`, sorted by components as Python sorts `rglob("*")`.
fn walk(directory: &Path) -> Vec<PathBuf> {
    fn visit(directory: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            found.push(path.clone());
            if is_dir {
                visit(&path, found);
            }
        }
    }
    let mut found = Vec::new();
    visit(directory, &mut found);
    found.sort();
    found
}

/// (name, bytes) of a zip or tar archive's files, or None when the bytes are neither.
fn archive_members(data: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    if let Ok(mut archive) = zip::ZipArchive::new(std::io::Cursor::new(data)) {
        let mut members = Vec::new();
        for index in 0..archive.len() {
            let Ok(mut file) = archive.by_index(index) else {
                continue;
            };
            if file.is_dir() || file.size() > MEMBER_LIMIT {
                continue;
            }
            let name = file.name().to_string();
            let mut content = Vec::new();
            if file.read_to_end(&mut content).is_ok() {
                members.push((name, content));
            }
        }
        return Some(members);
    }
    let gzipped = data.starts_with(&[0x1f, 0x8b]);
    let reader: Box<dyn std::io::Read> = if gzipped {
        Box::new(flate2::read::GzDecoder::new(data))
    } else {
        Box::new(data)
    };
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().ok()?;
    let mut members = Vec::new();
    let mut any = false;
    for entry in entries {
        let Ok(mut entry) = entry else {
            return if any { Some(members) } else { None };
        };
        any = true;
        if !entry.header().entry_type().is_file() || entry.size() > MEMBER_LIMIT {
            continue;
        }
        let name = entry
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut content = Vec::new();
        if entry.read_to_end(&mut content).is_err() {
            return None;
        }
        members.push((name, content));
    }
    any.then_some(members)
}

/// (where, text or None) for a file and, inside archives, for each member it holds.
fn documents(name: &str, data: &[u8], depth: usize, found: &mut Vec<(String, Option<String>)>) {
    found.push((name.to_string(), None));
    let lower = name.to_lowercase();
    let suffix = suffix(&lower);
    if TEXT.contains(&suffix.as_str()) || DATABASES.contains(&suffix.as_str()) {
        found.push((
            name.to_string(),
            Some(String::from_utf8_lossy(data).into_owned()),
        ));
        return;
    }
    if depth < ARCHIVE_DEPTH && (ARCHIVES.contains(&suffix.as_str()) || lower.ends_with(".tar.gz"))
    {
        for (member, content) in archive_members(data).unwrap_or_default() {
            documents(&format!("{name}!{member}"), &content, depth + 1, found);
        }
    }
}

/// One finding: where (a path, or `path!member`) and what.
pub type Finding = (String, String);

/// What the files under `directory` must not carry, in the order they are reported.
pub fn findings(directory: &Path, secrets: &Secrets, services: &BTreeSet<String>) -> Vec<Finding> {
    let mut found = Vec::new();
    for path in walk(directory) {
        if !path.is_file() {
            continue;
        }
        let shown = path.display().to_string();
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let suffix = suffix(&file_name);
        let scanned = TEXT.contains(&suffix.as_str())
            || DATABASES.contains(&suffix.as_str())
            || ARCHIVES.contains(&suffix.as_str());
        if !scanned {
            if OPENING_NAME.is_match(&file_name) {
                found.push((
                    shown.clone(),
                    "file named like an auditable ballot".to_string(),
                ));
            }
            if KEY_MATERIAL_NAME.is_match(&file_name) {
                found.push((
                    shown.clone(),
                    "file named like the bulletin boards' signing keys".to_string(),
                ));
            }
            continue;
        }
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        let mut documents_found = Vec::new();
        documents(&shown, &data, 0, &mut documents_found);
        for (place, text) in documents_found {
            let member = place.rsplit('!').next().unwrap_or(&place).to_string();
            let member_name = base_name(&member).to_string();
            match text {
                None => {
                    if OPENING_NAME.is_match(&member_name) {
                        found.push((
                            place.clone(),
                            "file named like an auditable ballot".to_string(),
                        ));
                    }
                    if KEY_MATERIAL_NAME.is_match(&member_name) {
                        found.push((
                            place.clone(),
                            "file named like the bulletin boards' signing keys".to_string(),
                        ));
                    }
                }
                Some(text) => {
                    text_findings(&place, &member_name, &text, secrets, services, &mut found);
                }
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

/// `step-robot scan-artifacts [--redact-diagnostics] DIRECTORY...`.
///
/// # Errors
/// When the env file cannot be read or a diagnostics file rewritten.
pub fn run(arguments: &[String]) -> Result<u8> {
    let redact = arguments
        .first()
        .is_some_and(|first| first == "--redact-diagnostics");
    let directories = if redact { &arguments[1..] } else { arguments };
    if directories.is_empty() {
        eprintln!("usage: step-robot scan-artifacts [--redact-diagnostics] DIRECTORY...");
        return Ok(2);
    }
    if redact {
        for directory in directories {
            redact_diagnostics(Path::new(directory))?;
        }
    }
    let (secrets, services) = checkout_secrets(&super::root())?;
    let mut any = false;
    for directory in directories {
        for (place, description) in findings(Path::new(directory), &secrets, &services) {
            eprintln!("Refusing to publish {place}: it contains a {description}");
            any = true;
        }
    }
    Ok(u8::from(any))
}
