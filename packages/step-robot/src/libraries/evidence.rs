// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Downloadable evidence and portal-view data of a battery case, for the
//! Election Test Explorer. Ported from
//! `scripts/e2e/robot/battery/common/evidence.py`; both capture the same files.
//!
//! Contract v1, sections 1-3. With `STEP_E2E_EVIDENCE_DIR` set, the
//! `end_test` hook of every library that holds a case's election event
//! (`BatteryElection`, `TallyStack`, `EventContracts`' configured events,
//! `PluralityElection`) calls [`capture_test`]. A case that failed, or the
//! first case of its suite file that has an event and passed, gets
//! `$STEP_E2E_EVIDENCE_DIR/<test id>/` with the files below and
//! `evidence.json`, written last. The first hook to create that directory
//! captures; any other hook of the same case finds it and stops. The first
//! passing case of a suite file claims `.story-samples/<digest of the suite
//! file>` in the same root.
//!
//! Capture never fails the case, keeps to [`CAPTURE_SECONDS`] in total and
//! records its own errors in the manifest's `problems`. It reads the stack as
//! step-cli and the admin portal do, the same way on both products: the
//! columns of each table come from Hasura's own schema.
//!
//! - `election-event-export.zip`: harvest's `export_election_event`, the
//!   mutation `step-cli export-election-event` sends (no voters, no encrypted
//!   parts), its task polled, the document fetched with `fetchDocument`.
//! - `tally-results.tar` (velvet's plain tar; `.tar.gz` if it is gzip data), `.db`, `.xlsx` and `results-report.html`, `.pdf`,
//!   `.json`: the newest tally's results event archive (what `step-cli
//!   download-tally-results` fetches) and reports, and its execution's results
//!   database and spreadsheet, fetched with `fetchDocument` and the event.
//! - `electoral-log.json`: every entry `listElectoralLog` lists for the event.
//! - `event-logs.json`: the event's `sequent_backend_tasks_execution` rows.
//! - `admin-event.json`, `admin-tally.json`: the views of contract section 3.
//! - `voter-preview.json`: a complete `show` message of the voter-preview
//!   embed (`sequent.voter-preview`, version 2) for one area of the newest
//!   publication.
//!
//! Tokens, passwords, keys and Datafix annotations are removed from every
//! JSON file.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Map, Value as Json};
use sha2::Digest;

use super::journeys::client::{self, Body, Http, Keycloak};
use super::journeys::diagnostics;
use super::product;
use crate::exec::Ctx;

/// The environment variable that names the lane's evidence root.
pub const ROOT_VARIABLE: &str = "STEP_E2E_EVIDENCE_DIR";
/// The manifest of a case's evidence.
pub const MANIFEST: &str = "evidence.json";
/// The directory of the suite files' story-sample claims.
pub const SAMPLES: &str = ".story-samples";
const VERSION: u64 = 1;
/// The time a case's capture may take, in seconds.
pub const CAPTURE_SECONDS: f64 = 60.0;
const REQUEST_SECONDS: f64 = 30.0;
const EXPORT_POLL_SECONDS: f64 = 2.0;
/// The largest file, in bytes (the contract's 25 MB).
pub const FILE_LIMIT: usize = 25_000_000;
/// The most a case's evidence may hold, in bytes (the contract's 60 MB).
pub const TEST_LIMIT: usize = 60_000_000;
const LOG_PAGE: usize = 500;
const LOG_LIMIT: usize = 20_000;
const PROBLEM_LENGTH: usize = 300;

/// Roles of the administrator's token, accepted for these actions on both products.
const LOG_ROLE: &str = "admin-user";
const DOCUMENT_ROLE: &str = "document-download";
const EXPORT_ROLE: &str = "election-event-read";

const EVENT_TABLES: [(&str, &str); 5] = [
    ("elections", "sequent_backend_election"),
    ("contests", "sequent_backend_contest"),
    ("candidates", "sequent_backend_candidate"),
    ("areas", "sequent_backend_area"),
    ("areaContests", "sequent_backend_area_contest"),
];
const RESULT_TABLES: [(&str, &str); 6] = [
    ("elections", "sequent_backend_results_election"),
    ("contests", "sequent_backend_results_contest"),
    ("candidates", "sequent_backend_results_contest_candidate"),
    ("areas", "sequent_backend_results_election_area"),
    ("areaContests", "sequent_backend_results_area_contest"),
    (
        "areaCandidates",
        "sequent_backend_results_area_contest_candidate",
    ),
];
const LOG_ROW: &str = "ElectoralLogRow";
const EVENT_TABLE: &str = "sequent_backend_election_event";
const TALLY_SESSION: &str = "sequent_backend_tally_session";
const TALLY_EXECUTION: &str = "sequent_backend_tally_session_execution";
const TASKS: &str = "sequent_backend_tasks_execution";

/// Results event documents and execution documents: (owner, key, file, kind,
/// label, media type).
const TALLY_DOCUMENTS: [(&str, &str, &str, &str, &str, &str); 6] = [
    (
        "results",
        "tar_gz",
        "tally-results.tar.gz",
        "tally-export",
        "Tally results archive",
        "application/gzip",
    ),
    (
        "execution",
        "sqlite",
        "tally-results.db",
        "tally-export",
        "Tally results database",
        "application/vnd.sqlite3",
    ),
    (
        "results",
        "html",
        "results-report.html",
        "report",
        "Results report",
        "text/html",
    ),
    (
        "results",
        "pdf",
        "results-report.pdf",
        "report",
        "Results report (PDF)",
        "application/pdf",
    ),
    (
        "results",
        "json",
        "results-report.json",
        "report",
        "Results report (JSON)",
        "application/json",
    ),
    (
        "execution",
        "xlsx",
        "tally-results.xlsx",
        "tally-export",
        "Tally results spreadsheet",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
];

const EXPORT: &str = "mutation ($event: String, $options: ExportOptions) {
  export_election_event(election_event_id: $event, export_configurations: $options) {
    document_id task_execution { id }
  }
}";
const TASK_STATUS: &str = "query ($id: uuid!) {
  rows: sequent_backend_tasks_execution(where: {id: {_eq: $id}}) { execution_status logs }
}";
const FETCH_DOCUMENT: &str = "query ($event: String, $document: String!) {
  fetchDocument(election_event_id: $event, document_id: $document) { url }
}";
const PUBLICATION: &str = "query ($event: uuid!) {
  rows: sequent_backend_ballot_publication(where: {election_event_id: {_eq: $event},
    is_generated: {_eq: true}, published_at: {_is_null: false}, deleted_at: {_is_null: true}},
    order_by: {published_at: desc}, limit: 1) { id election_ids }
}";
const STYLES: &str = "query ($event: uuid!, $publication: uuid!) {
  rows: sequent_backend_ballot_style(where: {election_event_id: {_eq: $event},
    ballot_publication_id: {_eq: $publication}, deleted_at: {_is_null: true}}) {
    election_id area_id ballot_eml
  }
}";
const RESULTS_EVENT: &str = "query ($id: uuid!) {
  rows: sequent_backend_results_event(where: {id: {_eq: $id}}) { documents }
}";

const REDACTED: &str = "<redacted>";
const DROPPED_PREFIX: &str = "datafix:";
const DROPPED_KEYS: [&str; 1] = ["randomness"];

#[allow(clippy::expect_used)]
fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid pattern")
}

static NAME: LazyLock<Regex> = LazyLock::new(|| regex(r"^[A-Za-z0-9._-]{1,120}$"));
/// Export members that hold private keys: windmill's protocol manager signing keys.
static SECRET_MEMBER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(^|/)export_protocol_manager_keys[^/]*$"));
const GZIP: &[u8] = b"\x1f\x8b";
static SECRET_KEY: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)password|passwd|psw|secret|token|credential|private_?key|api_?key|salt")
});
static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?s)-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----.*?(?:-----END (?:[A-Z0-9]+ )*PRIVATE KEY-----|\z)",
    )
});

/// What one capture step could not do; it becomes a problem of the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureError(pub String);

impl CaptureError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl From<client::Error> for CaptureError {
    fn from(error: client::Error) -> Self {
        let failure: crate::library::Failure = error.into();
        Self(failure.message)
    }
}

/// The stack as the capture reads it.
pub trait Services {
    /// Monotonic seconds.
    fn now(&self) -> f64;
    /// Waits.
    fn sleep(&mut self, seconds: f64);
    /// Hasura as administrator (secret): `data`.
    ///
    /// # Errors
    /// A refused or unreachable request.
    fn admin(&mut self, query: &str, variables: Json) -> Result<Json, CaptureError>;
    /// Hasura with the administrator's token and `role`: `data`.
    ///
    /// # Errors
    /// A refused or unreachable request.
    fn as_admin_user(
        &mut self,
        role: &str,
        query: &str,
        variables: Json,
    ) -> Result<Json, CaptureError>;
    /// The bytes at `url`.
    ///
    /// # Errors
    /// A status other than 200, or a transport failure.
    fn download(&mut self, url: &str) -> Result<Vec<u8>, CaptureError>;
}

/// `value` without credentials: secret-named keys masked, Datafix annotations,
/// randomness and private keys removed, tokens and the environment's
/// credential values redacted.
pub fn sanitize(value: &Json) -> Json {
    match value {
        Json::Object(map) => {
            let mut kept = Map::new();
            for (key, item) in map {
                if key.starts_with(DROPPED_PREFIX) || DROPPED_KEYS.contains(&key.as_str()) {
                    continue;
                }
                let empty = match item {
                    Json::Null => true,
                    Json::String(text) => text.is_empty(),
                    Json::Array(items) => items.is_empty(),
                    Json::Object(entries) => entries.is_empty(),
                    Json::Bool(_) | Json::Number(_) => false,
                };
                if SECRET_KEY.is_match(key) && !empty && !item.is_boolean() {
                    kept.insert(key.clone(), json!(REDACTED));
                } else {
                    kept.insert(key.clone(), sanitize(item));
                }
            }
            Json::Object(kept)
        }
        Json::Array(items) => Json::Array(items.iter().map(sanitize).collect()),
        Json::String(text) => Json::String(
            PRIVATE_KEY
                .replace_all(&diagnostics::redact(text), REDACTED)
                .into_owned(),
        ),
        other => other.clone(),
    }
}

fn dumps(value: &Json) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(&sanitize(value)).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// The evidence root of this lane, or `None` when capture is off.
pub fn evidence_root() -> Option<PathBuf> {
    std::env::var(ROOT_VARIABLE)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The reason to capture this case (contract section 2), or `None`.
///
/// Claims the case's directory, and for a passing case its suite file's story
/// sample, so a second hook of the same case, or a later case of the same
/// file, captures nothing.
///
/// # Errors
/// When the root cannot be written.
pub fn claim(
    root: &Path,
    test_id: &str,
    source: &str,
    status: &str,
) -> std::io::Result<Option<&'static str>> {
    if !matches!(status, "PASS" | "FAIL") || !NAME.is_match(test_id) {
        return Ok(None);
    }
    let directory = root.join(test_id);
    if directory.exists() {
        return Ok(None);
    }
    if status == "PASS" {
        let samples = root.join(SAMPLES);
        std::fs::create_dir_all(&samples)?;
        let digest = hex(&sha2::Sha256::digest(source.as_bytes()));
        let marker = samples.join(digest.get(..32).unwrap_or(&digest));
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(None),
            Err(error) => return Err(error),
        };
        write!(file, "{source}\n{test_id}\n")?;
    }
    if let Some(parent) = directory.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::create_dir(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(None),
        Err(error) => return Err(error),
    }
    Ok(Some(if status == "FAIL" {
        "failed"
    } else {
        "story-sample"
    }))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The files, views and problems of one case's evidence, within its time and
/// size budget, and the services it reads.
pub struct Capture<'a> {
    directory: PathBuf,
    services: &'a mut dyn Services,
    budget: f64,
    deadline: f64,
    files: Vec<Json>,
    views: Vec<Json>,
    /// Capture errors, never fatal.
    pub problems: Vec<String>,
    total: usize,
    /// The most this case's evidence may hold, in bytes.
    pub(crate) test_limit: usize,
    columns: Option<BTreeMap<String, Vec<String>>>,
}

impl<'a> Capture<'a> {
    /// A capture into `directory` that may take `budget` seconds.
    pub fn new(directory: PathBuf, services: &'a mut dyn Services, budget: f64) -> Self {
        let deadline = services.now() + budget;
        Self {
            directory,
            services,
            budget,
            deadline,
            files: Vec::new(),
            views: Vec::new(),
            problems: Vec::new(),
            total: 0,
            test_limit: TEST_LIMIT,
            columns: None,
        }
    }

    fn remaining(&self) -> f64 {
        self.deadline - self.services.now()
    }

    /// `action(self)`, or `None` with a problem when it fails or the budget is spent.
    fn step<T>(
        &mut self,
        label: &str,
        action: impl FnOnce(&mut Self) -> Result<T, CaptureError>,
    ) -> Option<T> {
        if self.remaining() <= 0.0 {
            self.problems.push(format!(
                "{label}: skipped, the capture used up its {} s",
                self.budget
            ));
            return None;
        }
        match action(self) {
            Ok(value) => Some(value),
            Err(error) => {
                self.problem(label, &error.0);
                None
            }
        }
    }

    /// Records a problem, redacted, on one line and cut to its length.
    pub fn problem(&mut self, label: &str, text: &str) {
        let text = diagnostics::redact(text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let text: String = text.chars().take(PROBLEM_LENGTH).collect();
        self.problems.push(format!("{label}: {text}"));
    }

    fn check(&self) -> Result<(), CaptureError> {
        if self.remaining() <= 0.0 {
            return Err(CaptureError::new(format!(
                "the capture used up its {} s",
                self.budget
            )));
        }
        Ok(())
    }

    fn admin(&mut self, query: &str, variables: Json) -> Result<Json, CaptureError> {
        self.check()?;
        self.services.admin(query, variables)
    }

    fn as_admin_user(
        &mut self,
        role: &str,
        query: &str,
        variables: Json,
    ) -> Result<Json, CaptureError> {
        self.check()?;
        self.services.as_admin_user(role, query, variables)
    }

    fn download(&mut self, url: &str) -> Result<Vec<u8>, CaptureError> {
        self.check()?;
        self.services.download(url)
    }

    fn write(&mut self, name: &str, data: &[u8], label: &str) -> Result<bool, CaptureError> {
        if !NAME.is_match(name) {
            return Err(CaptureError::new(format!("unusable file name {name:?}")));
        }
        let size = data.len();
        if size > FILE_LIMIT {
            self.problems.push(format!(
                "{label}: {name} has {size} bytes, more than a file may have ({FILE_LIMIT}); left out"
            ));
            return Ok(false);
        }
        if self.total.saturating_add(size) > self.test_limit {
            self.problems.push(format!(
                "{label}: {name} has {size} bytes, more than the case's evidence may still hold \
                 ({} in all); left out",
                self.test_limit
            ));
            return Ok(false);
        }
        std::fs::write(self.directory.join(name), data)
            .map_err(|error| CaptureError::new(format!("OSError: {error}")))?;
        self.total = self.total.saturating_add(size);
        Ok(true)
    }

    fn add_file(
        &mut self,
        name: &str,
        kind: &str,
        label: &str,
        media_type: &str,
        data: &[u8],
    ) -> Result<(), CaptureError> {
        if self.write(name, data, label)? {
            self.files
                .push(json!({"file": name, "kind": kind, "label": label, "mediaType": media_type}));
        }
        Ok(())
    }

    fn add_view(
        &mut self,
        kind: &str,
        label: &str,
        name: &str,
        value: &Json,
    ) -> Result<(), CaptureError> {
        if self.write(name, &dumps(value), label)? {
            self.views
                .push(json!({"kind": kind, "label": label, "file": name}));
        }
        Ok(())
    }

    /// Writes `evidence.json` through a temporary file and returns it.
    ///
    /// # Errors
    /// When the manifest cannot be written.
    pub fn finish(
        &mut self,
        test_id: &str,
        name: &str,
        reason: &str,
        event: &str,
        product_name: Option<&str>,
    ) -> std::io::Result<Json> {
        let manifest = json!({
            "version": VERSION,
            "test": test_id,
            "name": name,
            "reason": reason,
            "product": product_name,
            "electionEventId": event,
            "files": self.files,
            "views": self.views,
            "problems": self.problems,
        });
        let partial = self.directory.join(format!("{MANIFEST}.tmp"));
        let mut text = serde_json::to_vec_pretty(&manifest).unwrap_or_default();
        text.push(b'\n');
        std::fs::write(&partial, text)?;
        std::fs::rename(&partial, self.directory.join(MANIFEST))?;
        Ok(manifest)
    }

    // ----- Hasura's schema --------------------------------------------------------------------

    /// The scalar columns of a table (or of the electoral log row).
    fn columns(&mut self, type_name: &str) -> Result<Vec<String>, CaptureError> {
        if self.columns.is_none() {
            let types: Vec<&str> = std::iter::once(EVENT_TABLE)
                .chain(EVENT_TABLES.iter().map(|(_, table)| *table))
                .chain([TALLY_SESSION, TALLY_EXECUTION])
                .chain(RESULT_TABLES.iter().map(|(_, table)| *table))
                .chain([TASKS, LOG_ROW])
                .collect();
            let aliases: Vec<String> = types
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    format!(
                        "t{index}: __type(name: \"{name}\") {{ name fields {{ name type {{ kind \
                         ofType {{ kind ofType {{ kind ofType {{ kind }} }} }} }} }} }}"
                    )
                })
                .collect();
            let data = self.admin(&format!("query {{\n{}\n}}", aliases.join("\n")), json!({}))?;
            let mut found = BTreeMap::new();
            for described in data.as_object().into_iter().flat_map(Map::values) {
                let Some(name) = described.get("name").and_then(Json::as_str) else {
                    continue;
                };
                let fields = described
                    .get("fields")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|field| field.get("type").is_some_and(scalar))
                    .filter_map(|field| field.get("name").and_then(Json::as_str))
                    .map(str::to_string)
                    .collect();
                found.insert(name.to_string(), fields);
            }
            self.columns = Some(found);
        }
        match self
            .columns
            .as_ref()
            .and_then(|columns| columns.get(type_name))
        {
            Some(fields) if !fields.is_empty() => Ok(fields.clone()),
            _ => Err(CaptureError::new(format!(
                "Hasura's schema has no {type_name}"
            ))),
        }
    }

    /// Every scalar column of the rows of `table` whose uuid `column` is `value`.
    fn rows(
        &mut self,
        table: &str,
        column: &str,
        value: &str,
        order: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Json>, CaptureError> {
        let fields = self.columns(table)?.join(" ");
        let extra = limit.map(|n| format!(", limit: {n}")).unwrap_or_default();
        let query = format!(
            "query ($value: uuid!) {{ rows: {table}(where: {{{column}: {{_eq: $value}}}}, \
             order_by: {order}{extra}) {{ {fields} }} }}"
        );
        let data = self.admin(&query, json!({"value": value}))?;
        Ok(list(data.get("rows")))
    }

    fn fetch_document(&mut self, event: &str, document: &str) -> Result<Vec<u8>, CaptureError> {
        let data = self.as_admin_user(
            DOCUMENT_ROLE,
            FETCH_DOCUMENT,
            json!({"event": event, "document": document}),
        )?;
        let url = data
            .get("fetchDocument")
            .and_then(|found| found.get("url"))
            .and_then(Json::as_str)
            .ok_or_else(|| CaptureError::new("KeyError: 'url'"))?
            .to_string();
        self.download(&url)
    }
}

fn scalar(kind: &Json) -> bool {
    let mut kind = kind;
    while let Some(inner) = kind.get("ofType").filter(|inner| !inner.is_null()) {
        kind = inner;
    }
    matches!(
        kind.get("kind").and_then(Json::as_str),
        Some("SCALAR" | "ENUM")
    )
}

fn list(value: Option<&Json>) -> Vec<Json> {
    value.and_then(Json::as_array).cloned().unwrap_or_default()
}

fn text(value: Option<&Json>) -> Option<String> {
    value
        .and_then(Json::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// The administrator's view of the event.
fn admin_event(capture: &mut Capture<'_>, event: &str) -> Result<Json, CaptureError> {
    let rows = capture.rows(EVENT_TABLE, "id", event, "{id: asc}", None)?;
    let [row] = rows.as_slice() else {
        return Err(CaptureError::new(format!(
            "the event {event} is not stored"
        )));
    };
    let mut view = Map::new();
    view.insert("version".into(), json!(VERSION));
    view.insert(
        "tenantId".into(),
        row.get("tenant_id").cloned().unwrap_or(Json::Null),
    );
    view.insert("electionEvent".into(), row.clone());
    for (key, table) in EVENT_TABLES {
        let rows = capture.rows(table, "election_event_id", event, "{id: asc}", None)?;
        view.insert(key.into(), Json::Array(rows));
    }
    Ok(Json::Object(view))
}

/// The area with the most published ballot styles; the lowest id among equals.
pub fn preview_area(styles: &[Json]) -> Option<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for style in styles {
        if let Some(area) = text(style.get("area_id")) {
            *counts.entry(area).or_default() += 1;
        }
    }
    let most = counts.values().copied().max()?;
    counts
        .into_iter()
        .find(|(_, count)| *count == most)
        .map(|(area, _)| area)
}

/// The default language and the enabled languages of an event row.
pub fn languages_of(event_row: &Json) -> (String, Vec<String>) {
    let configuration = event_row
        .get("presentation")
        .and_then(|presentation| presentation.get("language_conf"));
    let default = text(configuration.and_then(|c| c.get("default_language_code")));
    let mut languages: Vec<String> = configuration
        .and_then(|c| c.get("enabled_language_codes"))
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_string)
        .collect();
    if languages.is_empty() {
        languages = vec![default.clone().unwrap_or_else(|| "en".to_string())];
    }
    let language = default
        .filter(|code| languages.contains(code))
        .or_else(|| languages.first().cloned())
        .unwrap_or_else(|| "en".to_string());
    (language, languages)
}

/// The voter-preview embed's `show` message for one area of the newest
/// publication, or `None` when the event published no ballot.
fn voter_preview(capture: &mut Capture<'_>, event: &str) -> Result<Option<Json>, CaptureError> {
    let publications = list(
        capture
            .admin(PUBLICATION, json!({"event": event}))?
            .get("rows"),
    );
    let Some(publication) = publications.first() else {
        return Ok(None);
    };
    let publication_id = text(publication.get("id")).unwrap_or_default();
    let styles: Vec<Json> = list(
        capture
            .admin(
                STYLES,
                json!({"event": event, "publication": publication_id}),
            )?
            .get("rows"),
    )
    .into_iter()
    .filter(|row| text(row.get("ballot_eml")).is_some() && text(row.get("area_id")).is_some())
    .collect();
    let Some(area) = preview_area(&styles) else {
        return Err(CaptureError::new(
            "the published ballot has no ballot style",
        ));
    };
    let mut ballot_styles = Vec::new();
    for row in &styles {
        if text(row.get("area_id")).as_deref() == Some(area.as_str()) {
            let eml = text(row.get("ballot_eml")).unwrap_or_default();
            ballot_styles.push(
                serde_json::from_str::<Json>(&eml)
                    .map_err(|error| CaptureError::new(format!("JSONDecodeError: {error}")))?,
            );
        }
    }
    ballot_styles.sort_by_key(|style| match style.get("election_id") {
        Some(Json::String(id)) => id.clone(),
        Some(other) => other.to_string(),
        None => "None".to_string(),
    });
    let rows = capture.rows(EVENT_TABLE, "id", event, "{id: asc}", None)?;
    let [event_row] = rows.as_slice() else {
        return Err(CaptureError::new(format!(
            "ValueError: expected one event row, found {}",
            rows.len()
        )));
    };
    let published = publication.get("election_ids").and_then(Json::as_array);
    let mut elections = Vec::new();
    // The publication preview opens every published election (prepare_publication_preview.rs).
    for mut election in capture.rows(
        "sequent_backend_election",
        "election_event_id",
        event,
        "{id: asc}",
        None,
    )? {
        if let Some(published) = published {
            if !election.get("id").is_some_and(|id| published.contains(id)) {
                continue;
            }
        }
        let mut status = election
            .get("status")
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default();
        status.insert("voting_status".into(), json!("OPEN"));
        if let Some(fields) = election.as_object_mut() {
            fields.insert("status".into(), Json::Object(status));
        }
        elections.push(election);
    }
    let (language, languages) = languages_of(event_row);
    let election_id = ballot_styles
        .first()
        .and_then(|style| style.get("election_id"))
        .cloned()
        .unwrap_or(Json::Null);
    Ok(Some(json!({
        "protocol": "sequent.voter-preview",
        "version": 2,
        "type": "show",
        "tenantId": event_row.get("tenant_id").cloned().unwrap_or(Json::Null),
        "areaId": area,
        "electionId": election_id,
        "screen": "start",
        "language": language,
        "languages": languages,
        "channel": "online",
        "document": {
            "ballot_styles": ballot_styles,
            "elections": elections,
            "election_event": event_row,
            "support_materials": [],
            "documents": [],
        },
    })))
}

fn event_logs(capture: &mut Capture<'_>, event: &str) -> Result<Json, CaptureError> {
    let tasks = capture.rows(TASKS, "election_event_id", event, "{created_at: asc}", None)?;
    Ok(json!({"version": VERSION, "electionEventId": event, "tasks": tasks}))
}

fn electoral_log(capture: &mut Capture<'_>, event: &str) -> Result<Json, CaptureError> {
    let fields = capture.columns(LOG_ROW)?.join(" ");
    let query = format!(
        "query ($event: String, $limit: Int, $offset: Int) {{\n  listElectoralLog(election_event_id: \
         $event, limit: $limit, offset: $offset, order_by: {{id: asc}}) {{\n    items {{ {fields} }} \
         total {{ aggregate {{ count }} }}\n  }}\n}}"
    );
    let mut items: Vec<Json> = Vec::new();
    let mut total = Json::Null;
    let mut complete = false;
    while items.len() < LOG_LIMIT && capture.remaining() > 0.0 {
        let page = capture.as_admin_user(
            LOG_ROLE,
            &query,
            json!({"event": event, "limit": LOG_PAGE, "offset": items.len()}),
        )?;
        let listed = page.get("listElectoralLog").cloned().unwrap_or(Json::Null);
        let rows = list(listed.get("items"));
        if let Some(count) = listed
            .get("total")
            .and_then(|t| t.get("aggregate"))
            .and_then(|a| a.get("count"))
        {
            total = count.clone();
        }
        let short = rows.len() < LOG_PAGE;
        items.extend(rows);
        if short
            || total
                .as_u64()
                .is_some_and(|count| items.len() as u64 >= count)
        {
            complete = true;
            break;
        }
    }
    if !complete {
        let total_text = if total.is_null() {
            "None".to_string()
        } else {
            total.to_string()
        };
        capture.problems.push(format!(
            "electoral log: kept the first {} of {total_text} entries",
            items.len()
        ));
    }
    Ok(json!({"version": VERSION, "electionEventId": event, "total": total, "items": items}))
}

/// The execution with results and the highest message id; the first among equals.
fn latest_execution(executions: &[Json]) -> Option<&Json> {
    executions
        .iter()
        .rev()
        .filter(|row| text(row.get("results_event_id")).is_some())
        .max_by_key(|row| {
            row.get("current_message_id")
                .and_then(Json::as_i64)
                .unwrap_or(0)
        })
}

/// The newest tally of the event as the admin portal's tally page reads it.
fn admin_tally(capture: &mut Capture<'_>, event: &str) -> Result<Option<Json>, CaptureError> {
    let sessions = capture.rows(
        TALLY_SESSION,
        "election_event_id",
        event,
        "{created_at: desc}",
        Some(1),
    )?;
    let Some(session) = sessions.into_iter().next() else {
        return Ok(None);
    };
    let session_id = text(session.get("id")).unwrap_or_default();
    let executions = capture.rows(
        TALLY_EXECUTION,
        "tally_session_id",
        &session_id,
        "{created_at: asc}",
        None,
    )?;
    let results_event =
        latest_execution(&executions).and_then(|row| text(row.get("results_event_id")));
    let mut results = Map::new();
    for (key, table) in RESULT_TABLES {
        let rows = match &results_event {
            Some(id) => capture.rows(table, "results_event_id", id, "{id: asc}", None)?,
            None => Vec::new(),
        };
        results.insert(key.into(), Json::Array(rows));
    }
    Ok(Some(json!({
        "version": VERSION,
        "tenantId": session.get("tenant_id").cloned().unwrap_or(Json::Null),
        "electionEventId": event,
        "tallySession": session,
        "executions": executions,
        "results": results,
    })))
}

fn tally_documents(
    capture: &mut Capture<'_>,
    event: &str,
    tally: &Json,
) -> Result<(), CaptureError> {
    let executions = list(tally.get("executions"));
    let Some(latest) = latest_execution(&executions) else {
        capture
            .problems
            .push("tally documents: the tally has no execution with results".to_string());
        return Ok(());
    };
    let execution = latest.get("documents").cloned().unwrap_or(Json::Null);
    let results_event = text(latest.get("results_event_id")).unwrap_or_default();
    let rows = list(
        capture
            .admin(RESULTS_EVENT, json!({"id": results_event}))?
            .get("rows"),
    );
    let results = rows
        .first()
        .and_then(|row| row.get("documents"))
        .cloned()
        .unwrap_or(Json::Null);
    for (owner, key, name, kind, label, media_type) in TALLY_DOCUMENTS {
        let documents = if owner == "execution" {
            &execution
        } else {
            &results
        };
        if let Some(document) = text(documents.get(key)) {
            capture.step(&label.to_lowercase(), |capture| {
                let data = capture.fetch_document(event, &document)?;
                let (name, media_type) = archive_type(name, media_type, &data);
                capture.add_file(name, kind, label, media_type, &data)
            });
        }
    }
    Ok(())
}

fn export_options() -> Json {
    json!({
        "is_encrypted": false,
        "encrypt_with_password": false,
        "include_voters": false,
        "activity_logs": false,
        "bulletin_board": false,
        "publications": true,
        "s3_files": false,
        "scheduled_events": true,
        "reports": false,
        "applications": false,
        "tally": false,
        "include_certificates": false,
    })
}

fn event_export(capture: &mut Capture<'_>, event: &str) -> Result<(), CaptureError> {
    let started = capture.as_admin_user(
        EXPORT_ROLE,
        EXPORT,
        json!({"event": event, "options": export_options()}),
    )?;
    let export = started
        .get("export_election_event")
        .cloned()
        .unwrap_or(Json::Null);
    let document = text(export.get("document_id"));
    let task = text(export.get("task_execution").and_then(|t| t.get("id")));
    let (Some(document), Some(task)) = (document, task) else {
        return Err(CaptureError::new("harvest started no export task"));
    };
    loop {
        let rows = list(capture.admin(TASK_STATUS, json!({"id": task}))?.get("rows"));
        let status = rows
            .first()
            .and_then(|row| row.get("execution_status"))
            .and_then(Json::as_str)
            .map(str::to_string);
        match status.as_deref() {
            Some("SUCCESS") => break,
            Some(ended @ ("FAILED" | "CANCELLED")) => {
                let logs = rows.first().and_then(|row| row.get("logs"));
                return Err(CaptureError::new(format!(
                    "the export task ended {ended}{}",
                    last_log_line(logs)
                )));
            }
            _ => {}
        }
        if capture.remaining() < EXPORT_POLL_SECONDS + 1.0 {
            return Err(CaptureError::new(format!(
                "the export task was still {} when the capture's time ran out",
                status.as_deref().unwrap_or("None")
            )));
        }
        capture.services.sleep(EXPORT_POLL_SECONDS);
    }
    let data = capture.fetch_document(event, &document)?;
    if !data.starts_with(b"PK") {
        return Err(CaptureError::new(
            "the exported document is not a zip archive",
        ));
    }
    let (data, left_out) = without_secret_members(data).map_err(|error| {
        CaptureError::new(format!(
            "the exported document is not a readable zip archive: {error}"
        ))
    })?;
    let label = if left_out.is_empty() {
        "Election event export"
    } else {
        "Election event export without the protocol manager keys"
    };
    capture.add_file(
        "election-event-export.zip",
        "event-export",
        label,
        "application/zip",
        &data,
    )
}

/// The first line of the task's last log entry after ": ", or an empty string.
fn last_log_line(logs: Option<&Json>) -> String {
    list(logs)
        .iter()
        .rev()
        .find_map(|entry| text(entry.get("log_text")))
        .and_then(|log| log.trim().lines().next().map(|line| format!(": {line}")))
        .unwrap_or_default()
}

/// The file name and media type of a downloaded tally document.
///
/// Velvet stores the tally archive under the key "tar_gz" as a plain tar, so the
/// name follows the bytes: gzip data keeps ".tar.gz", anything else becomes ".tar".
pub fn archive_type<'a>(name: &'a str, media_type: &'a str, data: &[u8]) -> (&'a str, &'a str) {
    match name.strip_suffix(".gz") {
        Some(tar) if tar.ends_with(".tar") && !data.starts_with(GZIP) => (tar, "application/x-tar"),
        _ => (name, media_type),
    }
}

/// The export zip without the protocol manager signing keys, and the names left out.
///
/// Windmill adds export_protocol_manager_keys-<event>.csv, the boards' private
/// signing keys, to every export that includes publications (services/export/
/// export_election_event.rs, both products); evidence never carries them.
pub fn without_secret_members(data: Vec<u8>) -> zip::result::ZipResult<(Vec<u8>, Vec<String>)> {
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(&data))?;
    let left_out: Vec<String> = source
        .file_names()
        .filter(|name| SECRET_MEMBER.is_match(name))
        .map(str::to_string)
        .collect();
    if left_out.is_empty() {
        return Ok((data, left_out));
    }
    let mut target = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let member = source.by_index_raw(index)?;
        if !left_out.iter().any(|name| name == member.name()) {
            target.raw_copy_file(member)?;
        }
    }
    Ok((target.finish()?.into_inner(), left_out))
}

/// Every source in turn, cheapest first; each failure is a problem and the next one runs.
pub fn collect(capture: &mut Capture<'_>, event: &str) {
    if let Some(view) = capture.step("admin event view", |c| admin_event(c, event)) {
        capture.step("admin event view", |c| {
            c.add_view(
                "admin-event",
                "Event in the admin portal",
                "admin-event.json",
                &view,
            )
        });
    }
    if let Some(Some(preview)) = capture.step("voter preview", |c| voter_preview(c, event)) {
        capture.step("voter preview", |c| {
            c.add_view(
                "voter-ballot",
                "Ballot in the voting portal",
                "voter-preview.json",
                &preview,
            )
        });
    }
    if let Some(logs) = capture.step("event logs", |c| event_logs(c, event)) {
        capture.step("event logs", |c| {
            c.add_file(
                "event-logs.json",
                "event-log",
                "Event logs (tasks)",
                "application/json",
                &dumps(&logs),
            )
        });
    }
    if let Some(log) = capture.step("electoral log", |c| electoral_log(c, event)) {
        capture.step("electoral log", |c| {
            c.add_file(
                "electoral-log.json",
                "electoral-log",
                "Electoral log",
                "application/json",
                &dumps(&log),
            )
        });
    }
    if let Some(Some(tally)) = capture.step("tally view", |c| admin_tally(c, event)) {
        capture.step("tally view", |c| {
            c.add_view(
                "admin-tally",
                "Tally in the admin portal",
                "admin-tally.json",
                &tally,
            )
        });
        capture.step("tally documents", |c| tally_documents(c, event, &tally));
    }
    // Last: it adds a task to the event and waits for it.
    capture.step("event export", |c| event_export(c, event));
}

/// The stack itself; every request gives up at the capture's deadline.
pub struct StackServices {
    start: Instant,
    deadline: f64,
    token: Option<String>,
}

impl StackServices {
    /// Services for one capture of `budget` seconds.
    ///
    /// # Errors
    /// When the stack's endpoints are not configured.
    pub fn new(budget: f64) -> Result<Self, CaptureError> {
        for name in [
            "SUPER_ADMIN_TENANT_ID",
            "HASURA_ENDPOINT",
            "KEYCLOAK_URL",
            "AWS_S3_PRIVATE_URI",
        ] {
            client::env(name).map_err(|_| CaptureError::new(format!("KeyError: '{name}'")))?;
        }
        Ok(Self {
            start: Instant::now(),
            deadline: budget,
            token: None,
        })
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs_f64((self.deadline - self.now()).clamp(1.0, REQUEST_SECONDS))
    }

    fn graphql(
        &self,
        headers: &[(&str, &str)],
        query: &str,
        variables: Json,
    ) -> Result<Json, CaptureError> {
        let url = client::hasura_url().map_err(|failure| CaptureError(failure.message))?;
        let body = json!({"query": query, "variables": variables});
        let response =
            Http::with_timeout(self.timeout()).request("POST", &url, Body::Json(&body), headers)?;
        if response.status != 200 {
            return Err(CaptureError::new(format!(
                "Hasura answered HTTP {}",
                response.status
            )));
        }
        let mut body = response
            .json()
            .map_err(|failure| CaptureError(failure.message))?;
        if let Some(errors) = body
            .get("errors")
            .and_then(Json::as_array)
            .filter(|errors| !errors.is_empty())
        {
            let messages: Vec<String> = errors
                .iter()
                .map(|error| match error.get("message") {
                    Some(Json::String(message)) => message.clone(),
                    _ => error.to_string(),
                })
                .collect();
            return Err(CaptureError::new(format!(
                "Hasura answered: {}",
                messages.join("; ")
            )));
        }
        Ok(body.get_mut("data").map(Json::take).unwrap_or(Json::Null))
    }
}

impl Services for StackServices {
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn sleep(&mut self, seconds: f64) {
        std::thread::sleep(Duration::from_secs_f64(seconds.max(0.0)));
    }

    fn admin(&mut self, query: &str, variables: Json) -> Result<Json, CaptureError> {
        let secret = client::env("HASURA_ADMIN_SECRET")
            .map_err(|_| CaptureError::new("KeyError: 'HASURA_ADMIN_SECRET'"))?;
        self.graphql(&[("x-hasura-admin-secret", &secret)], query, variables)
    }

    fn as_admin_user(
        &mut self,
        role: &str,
        query: &str,
        variables: Json,
    ) -> Result<Json, CaptureError> {
        if self.token.is_none() {
            let variable = |name: &str| {
                client::env(name).map_err(|_| CaptureError::new(format!("KeyError: '{name}'")))
            };
            let form: Vec<(String, String)> = vec![
                ("grant_type".into(), "password".into()),
                ("client_id".into(), "api-key-client".into()),
                ("client_secret".into(), variable("API_KEY_CLIENT_SECRET")?),
                ("username".into(), variable("ADMIN_USERNAME")?),
                ("password".into(), variable("ADMIN_PASSWORD")?),
                ("scope".into(), "openid".into()),
            ];
            let realm = client::tenant_realm().map_err(|failure| CaptureError(failure.message))?;
            let url =
                Keycloak::token_url(&realm).map_err(|failure| CaptureError(failure.message))?;
            let response =
                Http::with_timeout(self.timeout()).request("POST", &url, Body::Form(&form), &[])?;
            if response.status != 200 {
                return Err(CaptureError::new(format!(
                    "the administrator's token grant answered HTTP {}",
                    response.status
                )));
            }
            let body = response
                .json()
                .map_err(|failure| CaptureError(failure.message))?;
            self.token = Some(
                text(body.get("access_token"))
                    .ok_or_else(|| CaptureError::new("KeyError: 'access_token'"))?,
            );
        }
        let authorization = format!("Bearer {}", self.token.as_deref().unwrap_or_default());
        self.graphql(
            &[("Authorization", &authorization), ("x-hasura-role", role)],
            query,
            variables,
        )
    }

    fn download(&mut self, url: &str) -> Result<Vec<u8>, CaptureError> {
        let response = Http::with_timeout(self.timeout()).get(url)?;
        if response.status != 200 {
            return Err(CaptureError::new(format!(
                "the download answered HTTP {}",
                response.status
            )));
        }
        Ok(response.body)
    }
}

/// The clock of a capture whose services could not start.
struct Stopped(Instant);

impl Services for Stopped {
    fn now(&self) -> f64 {
        self.0.elapsed().as_secs_f64()
    }
    fn sleep(&mut self, _seconds: f64) {}
    fn admin(&mut self, _query: &str, _variables: Json) -> Result<Json, CaptureError> {
        Err(CaptureError::new("no services"))
    }
    fn as_admin_user(&mut self, _: &str, _: &str, _: Json) -> Result<Json, CaptureError> {
        Err(CaptureError::new("no services"))
    }
    fn download(&mut self, _url: &str) -> Result<Vec<u8>, CaptureError> {
        Err(CaptureError::new("no services"))
    }
}

/// A finished case, as an `end_test` hook sees it.
pub struct Case<'a> {
    /// The Robot test id (`s1-s2-t3`).
    pub id: &'a str,
    /// The test's name.
    pub name: &'a str,
    /// Robot's final status: PASS, FAIL, SKIP or NOT RUN.
    pub status: &'a str,
    /// The suite file.
    pub source: &'a str,
}

/// Captures a finished case's evidence when the policy asks for it; the
/// manifest, or `None`. `services` defaults to the stack itself. Never fails.
pub fn capture_case(
    root: Option<&Path>,
    case: &Case<'_>,
    event: Option<&str>,
    services: Option<&mut dyn Services>,
) -> Option<Json> {
    let root = root?;
    let event = event.filter(|event| !event.is_empty())?;
    let reason = claim(root, case.id, case.source, case.status).ok()??;
    let product_name = product::product().ok();
    let directory = root.join(case.id);
    let mut stack;
    let mut stopped;
    let (services, startup): (&mut dyn Services, Option<CaptureError>) = match services {
        Some(services) => (services, None),
        None => match StackServices::new(CAPTURE_SECONDS) {
            Ok(started) => {
                stack = started;
                (&mut stack, None)
            }
            Err(error) => {
                stopped = Stopped(Instant::now());
                (&mut stopped, Some(error))
            }
        },
    };
    let mut capture = Capture::new(directory, services, CAPTURE_SECONDS);
    match startup {
        Some(error) => capture.problem("capture", &error.0),
        None => collect(&mut capture, event),
    }
    capture
        .finish(case.id, case.name, reason, event, product_name.as_deref())
        .ok()
}

/// [`capture_case`] for a library's `end_test` hook: the running test's id,
/// name, final status and suite file, the lane's evidence root and the stack.
/// Nothing in a dry run; a panic in the capture is caught.
pub fn capture_test(ctx: &Ctx<'_>, event: Option<&str>) -> Option<Json> {
    if ctx.dry_run() {
        return None;
    }
    let root = evidence_root()?;
    let (id, status) = (ctx.test_id()?, ctx.test_status()?);
    let name = ctx.test_name().unwrap_or_default();
    let source = ctx.suite_source().to_string_lossy().into_owned();
    let case = Case {
        id: &id,
        name: &name,
        status: &status,
        source: &source,
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        capture_case(Some(&root), &case, event, None)
    }))
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests;
