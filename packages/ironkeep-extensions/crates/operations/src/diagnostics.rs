// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Why the scan of a document failed, as the log keeps it. The scan writes these details, and whoever reads the log knows
//! their names and values. Everything that is not on this list stays out, whoever has written it.

use crate::log::is_uuid;
use jiff::Timestamp;
use std::collections::BTreeMap;

/// The error of such an event.
pub const ERROR: &str = "scanovate_verification_failed";
const PREFIX: &str = "scanovate_";
/// Bytes of a value.
const LONGEST: usize = 80;

const MISSING: &str = "missing";
const HIDDEN: &str = "unrecognized_redacted";
const STATUS: &[&str] = &[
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
    "unknown",
];
const CHECK: &[&str] = &[MISSING, "true", "false", "invalid"];

/// What a detail may say.
enum Rule {
    OneOf(&'static [&'static str]),
    /// A choice from a list that the realm offers, and not the number of a document.
    Choice,
    Id,
    /// A code of three digits.
    HttpStatus,
    Count,
    /// Between 0 and 1 with four digits, or one of these words.
    Score(&'static [&'static str]),
    /// Three letters, or one of the words for what is not there or not known.
    Country,
}

fn rule(name: &str) -> Option<Rule> {
    use Rule::{Choice, Count, Country, HttpStatus, Id, OneOf, Score};
    Some(match name {
        "entered_document_type" | "entered_embassy" | "entered_country" => Choice,
        "entered_email_state"
        | "entered_phone_state"
        | "entered_document_number_state"
        | "extracted_document_number_state" => OneOf(&[MISSING, "present_redacted", "unknown"]),
        "case_id" | "attempt_id" => Id,
        "service_error" => OneOf(&[
            "http_error",
            "timeout",
            "connection",
            "tls",
            "transport",
            "malformed_response",
            "provider_response",
            "interrupted",
        ]),
        "config_component" => OneOf(&[
            "capture",
            "liveness",
            "face_match",
            "document_liveness",
            "ocr",
            "validation_rules",
            "storage_rules",
        ]),
        "http_status" => HttpStatus,
        "stage" => OneOf(&[
            "configuration",
            "capture",
            "liveness",
            "face_document",
            "face_holding",
            "document_liveness",
            "ocr",
            "validation",
        ]),
        "error" | "failure_reason" => OneOf(&[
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
        ]),
        "can_retry" => OneOf(&["true", "false"]),
        "failed_attempts" => Count,
        "liveness_status" | "ocr_front_status" | "ocr_front_result" | "ocr_back_status" | "ocr_back_result"
        | "ocr_scan_status" | "ocr_scan_result" => OneOf(STATUS),
        "liveness_passed"
        | "liveness_injection"
        | "check_template_matching_valid"
        | "check_document_in_frame_valid"
        | "check_expiry_date_valid"
        | "check_face_size_valid"
        | "check_barcode_valid" => OneOf(CHECK),
        "liveness_injection_score" => Score(&[MISSING, "invalid"]),
        "face_match_document" | "face_match_holding" | "document_liveness" => Score(&["invalid"]),
        "injection_policy" => OneOf(&["required", "advisory"]),
        "extracted_issuing_country" | "extracted_nationality" => Country,
        "extracted_document_type" => OneOf(&["P", "I", "A", "C", "V", "ID", "TD1", "TD2", "TD3", MISSING, HIDDEN]),
        _ => return None,
    })
}

impl Rule {
    fn allows(&self, value: &str) -> bool {
        let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
        match self {
            Self::OneOf(words) => words.contains(&value),
            Self::Choice => is_choice(value),
            Self::Id => is_uuid(value) && !value.bytes().any(|byte| byte.is_ascii_uppercase()),
            Self::HttpStatus => value.len() == 3 && digits(value) && ("100"..="599").contains(&value),
            Self::Count => (1..=4).contains(&value.len()) && digits(value),
            Self::Score(words) => {
                let is_part = value.strip_prefix("0.").is_some_and(|part| part.len() == 4 && digits(part));
                is_part || value == "1.0000" || words.contains(&value)
            }
            Self::Country => {
                let is_code = value.len() == 3 && value.bytes().all(|byte| byte.is_ascii_uppercase());
                is_code || value == MISSING || value == HIDDEN
            }
        }
    }
}

fn is_choice(value: &str) -> bool {
    let is_plain = |c: char| c.is_alphanumeric() || " ._()'/-".contains(c);
    let mut digits = 0;
    let has_number = value.bytes().any(|byte| {
        digits = if byte.is_ascii_digit() { digits + 1 } else { 0 };
        digits == 5
    });
    !value.is_empty() && value.chars().all(is_plain) && !has_number
}

/// The details that are on the list, and when it happened. `time` is in milliseconds since 1970.
pub fn filter(details: &BTreeMap<String, String>, time: i64) -> BTreeMap<String, String> {
    let is_allowed = |name: &str, value: &str| {
        let rule = name.strip_prefix(PREFIX).and_then(rule);
        value.len() <= LONGEST && rule.is_some_and(|rule| rule.allows(value))
    };
    let kept = details.iter().filter(|(name, value)| is_allowed(name, value));
    let mut kept: BTreeMap<_, _> = kept.map(|(name, value)| (name.clone(), value.clone())).collect();
    if let Some(time) = Some(time).filter(|time| *time > 0).and_then(instant) {
        kept.insert(format!("{PREFIX}occurred_at"), time);
    }
    kept
}

/// As readers of the log expect it: with milliseconds, or without them if there are none.
fn instant(millis: i64) -> Option<String> {
    let time = Timestamp::from_millisecond(millis).ok()?;
    let format = if millis % 1000 == 0 { "%Y-%m-%dT%H:%M:%SZ" } else { "%Y-%m-%dT%H:%M:%S%.3fZ" };
    Some(time.strftime(format).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_detail_may_say() {
        let allowed = [
            ("entered_embassy", "Embassy of X (North)"),
            ("case_id", "00000000-0000-4000-8000-000000000005"),
            ("http_status", "503"),
            ("failed_attempts", "12"),
            ("document_liveness", "0.9000"),
            ("face_match_holding", "invalid"),
            ("liveness_injection_score", "missing"),
            ("extracted_nationality", "PHL"),
            ("extracted_document_type", "TD3"),
            ("ocr_scan_result", "fail_to_recognize_mrz"),
        ];
        let refused = [
            ("entered_embassy", "P12345"),
            ("entered_embassy", ""),
            ("entered_embassy", "a@b"),
            ("case_id", "synthetic-session"),
            ("case_id", "00000000-0000-4000-8000-00000000000F"),
            ("http_status", "999"),
            ("http_status", "+50"),
            ("failed_attempts", "12345"),
            ("document_liveness", "0.90000"),
            ("face_match_holding", "missing"),
            ("extracted_nationality", "Philippines"),
            ("raw_response", "true"),
            ("occurred_at", "2026-05-11T15:00:00Z"),
        ];
        for (name, value) in allowed {
            assert!(rule(name).is_some_and(|rule| rule.allows(value)), "{name} {value}");
        }
        for (name, value) in refused {
            assert!(!rule(name).is_some_and(|rule| rule.allows(value)), "{name} {value}");
        }
    }

    #[test]
    fn times_have_three_digits_or_none() {
        assert_eq!(instant(1_778_511_600_123).as_deref(), Some("2026-05-11T15:00:00.123Z"));
        assert_eq!(instant(1_778_511_600_120).as_deref(), Some("2026-05-11T15:00:00.120Z"));
        assert_eq!(instant(1_778_511_600_000).as_deref(), Some("2026-05-11T15:00:00Z"));
    }
}
