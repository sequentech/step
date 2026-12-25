// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What events may say about an attempt: enough to find out what went wrong, and nothing of the person. Every name and every
//! value has to be one of those below, whoever wrote it.

use regex::Regex;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

pub const PREFIX: &str = "scanovate_";
pub const MISSING: &str = "missing";
pub const UNKNOWN: &str = "unknown";
const INVALID: &str = "invalid";
const PRESENT: &str = "present_redacted";
/// Stands for a value that nobody expects.
pub const REDACTED: &str = "unrecognized_redacted";

/// What somebody had typed before the scan, taken down once.
pub const ENTERED: [&str; 6] = [
    "entered_email_state",
    "entered_phone_state",
    "entered_document_number_state",
    "entered_document_type",
    "entered_embassy",
    "entered_country",
];

/// The checks of the scanner.
pub const CHECKS: [&str; 5] =
    ["template_matching_valid", "document_in_frame_valid", "expiry_date_valid", "face_size_valid", "barcode_valid"];

/// The part of the settings that has a mistake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Component {
    Capture,
    Liveness,
    FaceMatch,
    DocumentLiveness,
    Ocr,
    ValidationRules,
    StorageRules,
}

impl Component {
    const ALL: [Self; 7] = [
        Self::Capture,
        Self::Liveness,
        Self::FaceMatch,
        Self::DocumentLiveness,
        Self::Ocr,
        Self::ValidationRules,
        Self::StorageRules,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Liveness => "liveness",
            Self::FaceMatch => "face_match",
            Self::DocumentLiveness => "document_liveness",
            Self::Ocr => "ocr",
            Self::ValidationRules => "validation_rules",
            Self::StorageRules => "storage_rules",
        }
    }
}

/// Why a service gave no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// With its status.
    Http(u16),
    Timeout,
    Connection,
    Tls,
    Transport,
    Malformed,
}

impl Trouble {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http(_) => "http_error",
            Self::Timeout => "timeout",
            Self::Connection => "connection",
            Self::Tls => "tls",
            Self::Transport => "transport",
            Self::Malformed => "malformed_response",
        }
    }
}

const TROUBLES: [&str; 8] = [
    "http_error",
    "timeout",
    "connection",
    "tls",
    "transport",
    "malformed_response",
    "provider_response",
    "interrupted",
];
const STAGES: [&str; 8] =
    ["configuration", "capture", "liveness", "face_document", "face_holding", "document_liveness", "ocr", "validation"];
const STATUSES: [&str; 12] = [
    "completed",
    "success",
    "pending",
    "session_started",
    "expired",
    "aborted",
    "client_error",
    "card_not_detected",
    "fail_to_recognize_mrz",
    "failed",
    "error",
    UNKNOWN,
];
const REASONS: [&str; 11] = [
    "scanovateInternalError",
    "scanovateVerificationFailedError",
    "scanovateDocumentAuthenticationError",
    "scanovateDocumentUnreadableError",
    "scanovateAttributesError",
    "scanovateScoringError",
    "scanovateMaxRetriesError",
    "scanovateCaptureInvalidError",
    "scanovateLivenessError",
    "scanovateFaceMismatchError",
    "scanovateFaceNotFoundError",
];
const DOCUMENTS: [&str; 9] = ["P", "I", "A", "C", "V", "ID", "TD1", "TD2", "TD3"];

/// The details of one request.
#[derive(Clone, Debug, Default)]
pub struct Report(BTreeMap<String, String>);

impl Report {
    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        self.0.insert(name.to_owned(), value.into());
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// All of them, with the names that events use.
    pub fn all(&self) -> impl Iterator<Item = (String, &str)> {
        self.0.iter().map(|(name, value)| (format!("{PREFIX}{name}"), value.as_str()))
    }

    /// Those that events about failures may have, which leave the realm.
    pub fn allowed(&self) -> impl Iterator<Item = (String, &str)> {
        self.0
            .iter()
            .filter(|(name, value)| is_allowed(name, value))
            .map(|(name, value)| (format!("{PREFIX}{name}"), value.as_str()))
    }
}

pub fn is_allowed(name: &str, value: &str) -> bool {
    let is_score = || matches_all(&SCORE, value);
    if value.chars().count() > 80 {
        return false;
    }
    match name {
        "entered_document_type" | "entered_embassy" | "entered_country" => is_harmless(value),
        "entered_email_state"
        | "entered_phone_state"
        | "entered_document_number_state"
        | "extracted_document_number_state" => [MISSING, PRESENT, UNKNOWN].contains(&value),
        "case_id" | "attempt_id" => matches_all(&ID, value),
        "service_error" => TROUBLES.contains(&value),
        "config_component" => Component::ALL.iter().any(|component| component.as_str() == value),
        "http_status" => value.len() == 3 && value.parse().is_ok_and(|status: u16| (100..600).contains(&status)),
        "stage" => STAGES.contains(&value),
        "error" | "failure_reason" => REASONS.contains(&value),
        "can_retry" => ["true", "false"].contains(&value),
        "failed_attempts" => value.len() <= 4 && !value.is_empty() && value.bytes().all(|digit| digit.is_ascii_digit()),
        "liveness_status" | "ocr_front_status" | "ocr_front_result" | "ocr_back_status" | "ocr_back_result"
        | "ocr_scan_status" | "ocr_scan_result" => STATUSES.contains(&value),
        "liveness_passed" | "liveness_injection" => is_check(value),
        "liveness_injection_score" => value == MISSING || value == INVALID || is_score(),
        "injection_policy" => ["required", "advisory"].contains(&value),
        "extracted_issuing_country" | "extracted_nationality" => {
            [MISSING, REDACTED].contains(&value) || matches_all(&COUNTRY, value)
        }
        "extracted_document_type" => [MISSING, REDACTED].contains(&value) || DOCUMENTS.contains(&value),
        "face_match_document" | "face_match_holding" | "document_liveness" => value == INVALID || is_score(),
        _ => name.strip_prefix("check_").is_some_and(|check| CHECKS.contains(&check) && is_check(value)),
    }
}

fn is_check(value: &str) -> bool {
    [MISSING, "true", "false", INVALID].contains(&value)
}

macro_rules! patterns {
    ($($name:ident = $pattern:literal;)*) => {
        $(static $name: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($pattern).ok());)*

        #[cfg(test)]
        const PATTERNS: &[&LazyLock<Option<Regex>>] = &[$(&$name),*];
    };
}

patterns! {
    SCORE = r"^(?:0\.[0-9]{4}|1\.0000)$";
    ID = "^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$";
    COUNTRY = "^[A-Z]{3}$";
    CHOICE = r"^[\p{L}\p{N} ._()'/-]{1,80}$";
    NUMBER = "[0-9]{5}";
}

/// A pattern that is wrong, which a test rules out, matches nothing.
fn matches_all(pattern: &LazyLock<Option<Regex>>, value: &str) -> bool {
    pattern.as_ref().is_some_and(|pattern| pattern.is_match(value))
}

/// Whether something can be the name of a choice. Numbers with many digits belong to people.
fn is_harmless(value: &str) -> bool {
    matches_all(&CHOICE, value) && !matches_all(&NUMBER, value)
}

/// Whether there is something, without what it is.
pub fn presence(value: Option<&str>) -> &'static str {
    if value.is_none_or(|value| value.trim().is_empty()) { MISSING } else { PRESENT }
}

/// What somebody chose, if the realm offers it.
pub fn choice<'a>(value: Option<&'a str>, offered: &BTreeSet<String>) -> &'a str {
    match value.filter(|value| !value.trim().is_empty()) {
        None => MISSING,
        Some(value) if offered.contains(value) && is_harmless(value) => value,
        Some(_) => REDACTED,
    }
}

pub fn status(value: &str) -> &str {
    if STATUSES.contains(&value) { value } else { UNKNOWN }
}

pub fn country(value: Option<&Value>) -> &str {
    known(value, |value| matches_all(&COUNTRY, value))
}

pub fn document(value: Option<&Value>) -> &str {
    known(value, |value| DOCUMENTS.contains(&value))
}

fn known(value: Option<&Value>, is_known: impl Fn(&str) -> bool) -> &str {
    match value {
        None => MISSING,
        Some(Value::String(text)) if text.trim().is_empty() => MISSING,
        Some(Value::String(text)) if is_known(text) => text,
        Some(_) => REDACTED,
    }
}

pub fn score(value: f64) -> String {
    if (0.0..=1.0).contains(&value) { format!("{value:.4}") } else { INVALID.to_owned() }
}

/// The verdict of a check, which is a yes or a no.
pub fn check(value: Option<&Value>) -> &'static str {
    match value {
        None | Some(Value::Null) => MISSING,
        Some(Value::Bool(true)) => "true",
        Some(Value::Bool(false)) => "false",
        Some(_) => INVALID,
    }
}

/// The name of an error. Rules of realms can have texts of their own in its place, and those are not for events.
pub fn reason(key: &str) -> &str {
    if REASONS.contains(&key) { key } else { "scanovateAttributesError" }
}

/// An id of ours, for the log. Strangers can send others.
pub fn id(value: &str) -> &str {
    if matches_all(&ID, value) { value } else { "unavailable" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patterns_are_right() {
        assert!(PATTERNS.iter().all(|pattern| pattern.is_some()));
    }

    #[test]
    fn events_have_only_what_is_known() {
        let id = "0b9d8f3e-6a56-4c4b-9a3f-0d2f1a7b8c9d";
        for (name, value) in [
            ("attempt_id", id),
            ("stage", "ocr"),
            ("error", "scanovateFaceMismatchError"),
            ("failed_attempts", "3"),
            ("http_status", "503"),
            ("service_error", "timeout"),
            ("config_component", "storage_rules"),
            ("ocr_back_result", "card_not_detected"),
            ("face_match_document", "0.6701"),
            ("document_liveness", "1.0000"),
            ("liveness_injection_score", "missing"),
            ("check_barcode_valid", "false"),
            ("extracted_nationality", "PHL"),
            ("extracted_document_type", "TD3"),
            ("entered_embassy", "Embassy (Madrid)"),
            ("entered_email_state", "present_redacted"),
        ] {
            assert!(is_allowed(name, value), "{name}={value}");
        }
        for (name, value) in [
            ("attempt_id", "P1234567A"),
            ("stage", "viz_ocr"),
            ("error", "My own text"),
            ("failed_attempts", "12345"),
            ("http_status", "999"),
            ("face_match_document", "0.67012"),
            ("face_match_document", "1.0001"),
            ("liveness_status", "JUAN"),
            ("check_first_name", "true"),
            ("check_barcode_valid", "JUAN"),
            ("extracted_nationality", "Philippines"),
            ("extracted_document_type", "P1234567A"),
            ("entered_country", "12345"),
            ("entered_country", "a@b"),
            ("entered_email_state", "a@b.example"),
            ("viz_tier", "A"),
            ("name", "JUAN"),
        ] {
            assert!(!is_allowed(name, value), "{name}={value}");
        }
        assert!(!is_allowed("entered_country", &"x".repeat(81)));
        let mut report = Report::default();
        report.set("stage", "ocr");
        report.set("viz_tier", "A");
        assert_eq!(report.allowed().collect::<Vec<_>>(), [("scanovate_stage".to_owned(), "ocr")]);
        assert_eq!(report.all().count(), 2);
    }

    #[test]
    fn values_are_replaced_by_what_may_be_said() {
        assert_eq!((presence(None), presence(Some(" ")), presence(Some("a@b"))), (MISSING, MISSING, PRESENT));
        let offered = BTreeSet::from(["Madrid".to_owned(), "123456".to_owned()]);
        for (value, expected) in
            [(None, MISSING), (Some("Madrid"), "Madrid"), (Some("Paris"), REDACTED), (Some("123456"), REDACTED)]
        {
            assert_eq!(choice(value, &offered), expected, "{value:?}");
        }
        assert_eq!((status("aborted"), status("JUAN")), ("aborted", UNKNOWN));
        assert_eq!(country(Some(&json!("PHL"))), "PHL");
        assert_eq!(country(Some(&json!("Spain"))), REDACTED);
        assert_eq!(country(Some(&json!(7))), REDACTED);
        assert_eq!(document(None), MISSING);
        assert_eq!(
            (score(0.67005), score(1.0), score(1.2), score(f64::NAN)),
            (format!("{:.4}", 0.67005), "1.0000".into(), INVALID.into(), INVALID.into())
        );
        assert_eq!((check(Some(&json!(true))), check(Some(&json!("yes"))), check(None)), ("true", INVALID, MISSING));
        assert_eq!(reason("Own text"), "scanovateAttributesError");
        assert_eq!(id("x\ny"), "unavailable");
    }
}
