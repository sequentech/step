// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a scanner has read from a document.

use jiff::{ToSpan, civil::Date};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The fields of the document, in `ocr`, and the checks of the service, in `authentications`. Dates are `yyyy-MM-dd`.
/// Images are never in it. The rules of realms name what they want by a pointer into this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Reading(Value);

/// The sides that a result can have, in the order in which their fields count.
pub const SIDES: [&str; 3] = ["front", "back", "scan"];
pub const COMPLETED: &str = "completed";

/// Where the fields are, and where the checks.
const FIELDS: &str = "ocr";
const CHECKS: &str = "authentications";
/// Where the names are that somebody reads from the picture of the document itself: see [`crate::names`].
pub const PRINTED: &str = "viz";

/// The machine-readable zone has two digits for a year: which century is meant depends on the field.
const PAST: [&str; 2] = ["date_of_birth", "date_of_issue"];
const EXPIRY: &str = "date_of_expiry";
/// Nothing is valid for longer, so a later date belongs to the century before.
const LONGEST_VALIDITY: i32 = 50;

impl Reading {
    /// Puts the sides of a result together. Nothing if a side could not be read, or if the service has not finished.
    pub fn of(result: &Value, today: Date) -> Option<Self> {
        if result.get("status").and_then(Value::as_str) != Some(COMPLETED) {
            return None;
        }
        let sides: Vec<_> = sides(result).map(|(_, side)| side).collect();
        let is_read = |side: &&Value| side.get("status").and_then(Value::as_str) == Some("success");
        if sides.is_empty() || !sides.iter().all(is_read) {
            return None;
        }
        let mut fields = Map::new();
        for side in sides {
            merge(&mut fields, side.get("fields"));
        }
        let mut checks = Map::new();
        merge(&mut checks, result.get("auth"));
        for name in PAST {
            convert(&mut fields, name, |date| date > today);
        }
        let last = today.checked_add(LONGEST_VALIDITY.years()).unwrap_or(Date::MAX);
        convert(&mut fields, EXPIRY, |date| date > last);
        Some(Self(json!({FIELDS: fields, CHECKS: checks})))
    }

    /// The value at a pointer into one part, or into all of it. Nothing if it is missing or has parts itself.
    pub fn text(&self, process: Option<&str>, pointer: &str) -> Option<String> {
        let part = match process.filter(|name| !name.trim().is_empty()) {
            Some(name) => self.0.get(name)?,
            None => &self.0,
        };
        scalar(part.pointer(pointer)?)
    }

    /// A field of the document, if there is something in it.
    pub fn field(&self, name: &str) -> Option<String> {
        let text = scalar(self.0.get(FIELDS)?.get(name)?)?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    /// The same, but whatever is not a text counts as something that nobody expects.
    pub fn raw_field(&self, name: &str) -> Option<&Value> {
        self.0.get(FIELDS)?.get(name).filter(|value| !value.is_null())
    }

    pub fn check(&self, name: &str) -> Option<&Value> {
        self.0.get(CHECKS)?.get(name).filter(|value| !value.is_null())
    }

    /// Adds a name that was read from the picture.
    pub fn with_printed(mut self, name: &str, value: &str) -> Self {
        if let Some(parts) = self.0.as_object_mut() {
            parts.insert(PRINTED.to_owned(), json!({name: value}));
        }
        self
    }

    pub fn has_printed(&self) -> bool {
        self.0.get(PRINTED).is_some()
    }

    /// The names of the fields, and how many words each name has. This is for the log: it has nothing of the person.
    pub fn summary(&self) -> String {
        let fields = self.0.get(FIELDS).and_then(Value::as_object);
        let mut names: Vec<_> = fields
            .into_iter()
            .flatten()
            .map(|(name, value)| match value.as_str().filter(|_| name.contains("name")) {
                Some(text) => format!("{name}={}w", text.split_whitespace().count()),
                None => name.clone(),
            })
            .collect();
        names.sort();
        format!("[{}]", names.join(", "))
    }
}

/// What the service says about each side that it has processed.
pub fn sides(result: &Value) -> impl Iterator<Item = (&'static str, &Value)> {
    let side = |name| Some((name, result.get(name)?.get("processing_result").filter(|side| side.is_object())?));
    SIDES.into_iter().filter_map(side)
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(_) | Value::Number(_) => Some(value.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

/// Takes over what is not there yet, or empty.
fn merge(target: &mut Map<String, Value>, source: Option<&Value>) {
    for (name, value) in source.and_then(Value::as_object).into_iter().flatten() {
        let Some(new) = scalar(value) else { continue };
        let is_free = match target.get(name).and_then(scalar) {
            Some(old) => old.is_empty() && !new.is_empty(),
            None => true,
        };
        if is_free {
            target.insert(name.clone(), value.clone());
        }
    }
}

/// Writes a `yyMMdd` as `yyyy-MM-dd`. Anything else stays as it is.
fn convert(fields: &mut Map<String, Value>, name: &str, is_too_late: impl Fn(Date) -> bool) {
    let Some(text) = fields.get(name).and_then(scalar) else { return };
    if text.len() != 6 {
        return;
    }
    let number = |from: usize| {
        text.get(from..from + 2)?
            .bytes()
            .try_fold(0i8, |number, digit| digit.is_ascii_digit().then(|| number * 10 + (digit - b'0') as i8))
    };
    let (Some(year), Some(month), Some(day)) = (number(0), number(2), number(4)) else { return };
    let Ok(date) = Date::new(2000 + i16::from(year), month, day) else {
        tracing::warn!(field = name, "a document has a date that does not exist");
        return;
    };
    let date = if is_too_late(date) { date.checked_sub(100.years()).unwrap_or(date) } else { date };
    fields.insert(name.to_owned(), date.to_string().into());
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use jiff::civil::date;

    pub const TODAY: Date = date(2026, 9, 26);

    /// A passport, as the service sends it.
    pub fn passport() -> Value {
        json!({
            "status": "completed", "ocr_type": "passport", "request_id": "case-1-front",
            "front": {"processing_result": {
                "status": "success", "card_type": "MRZ",
                "fields": {
                    "mrz_type": "TD3", "document_type": "P", "issuing_country_code": "PHL", "document_number": "P1234567A",
                    "date_of_birth": "900115", "date_of_expiry": "310101", "nationality_code": "PHL", "gender": "M",
                    "first_name_english": "JUAN", "last_name_english": "DELA CRUZ", "personal_number": "",
                },
                "images": {"face_image": "aGVsbG8=", "input_image": "ZnJhbWU="},
            }},
            "auth": {
                "template_matching_valid": true, "document_in_frame_valid": true, "expiry_date_valid": true,
                "face_size_valid": true,
            },
        })
    }

    pub fn reading() -> Reading {
        Reading::of(&passport(), TODAY).unwrap()
    }

    fn side(name: &str, fields: Value) -> Value {
        json!({"status": "completed", name: {"processing_result": {"status": "success", "fields": fields}}})
    }

    #[test]
    fn a_document_is_read() {
        let expected = json!({
            "ocr": {
                "mrz_type": "TD3", "document_type": "P", "issuing_country_code": "PHL", "document_number": "P1234567A",
                "date_of_birth": "1990-01-15", "date_of_expiry": "2031-01-01", "nationality_code": "PHL", "gender": "M",
                "first_name_english": "JUAN", "last_name_english": "DELA CRUZ", "personal_number": "",
            },
            "authentications": {
                "template_matching_valid": true, "document_in_frame_valid": true, "expiry_date_valid": true,
                "face_size_valid": true,
            },
        });
        assert_eq!(reading().0, expected);
    }

    #[test]
    fn the_front_counts_first_and_every_side_has_to_be_readable() {
        let mut both = side("front", json!({"document_number": "N1", "first_name_english": ""}));
        both["back"] = side("back", json!({"document_number": "N2", "first_name_english": "JUAN"}))["back"].clone();
        let read = Reading::of(&both, TODAY).unwrap();
        assert_eq!(read.field("document_number").as_deref(), Some("N1"));
        assert_eq!(read.field("first_name_english").as_deref(), Some("JUAN"));
        both["back"]["processing_result"]["status"] = json!("card_not_detected");
        assert_eq!(Reading::of(&both, TODAY), None);
        assert!(Reading::of(&side("scan", json!({"document_number": "N1"})), TODAY).is_some());
        for status in ["internal error", "cannot read image", "", "aborted"] {
            both["status"] = json!(status);
            assert_eq!(Reading::of(&both, TODAY), None, "{status}");
        }
        assert_eq!(Reading::of(&json!({"status": "completed"}), TODAY), None);
    }

    #[test]
    fn years_with_two_digits_get_their_century() {
        for (field, text, expected) in [
            ("date_of_birth", "900115", "1990-01-15"),
            ("date_of_birth", "040703", "2004-07-03"),
            ("date_of_birth", "260926", "2026-09-26"),
            ("date_of_birth", "260927", "1926-09-27"),
            ("date_of_issue", "210102", "2021-01-02"),
            ("date_of_issue", "991231", "1999-12-31"),
            ("date_of_expiry", "310101", "2031-01-01"),
            ("date_of_expiry", "200101", "2020-01-01"),
            ("date_of_expiry", "990101", "1999-01-01"),
            ("date_of_birth", "15.01.1990", "15.01.1990"),
            ("date_of_birth", "901315", "901315"),
            ("date_of_birth", "9011é", "9011é"),
        ] {
            let read = Reading::of(&side("front", json!({field: text})), TODAY).unwrap();
            assert_eq!(read.field(field).as_deref(), Some(expected), "{field} {text}");
        }
    }

    #[test]
    fn values_are_found_by_pointer() {
        let read = reading();
        assert_eq!(read.text(Some("ocr"), "/document_number").as_deref(), Some("P1234567A"));
        assert_eq!(read.text(Some("authentications"), "/expiry_date_valid").as_deref(), Some("true"));
        assert_eq!(read.text(None, "/ocr/first_name_english").as_deref(), Some("JUAN"));
        for (process, pointer) in [
            (Some("ocr"), "/missing"),
            (Some("unknown"), "/document_number"),
            (None, "/ocr"),
            (Some("ocr"), "no-slash"),
        ] {
            assert_eq!(read.text(process, pointer), None, "{pointer}");
        }
    }

    #[test]
    fn a_summary_has_nothing_of_the_person() {
        let fields = json!({
            "first_name_english": "JUAN CARLOS", "last_name_english": "DELA CRUZ", "document_number": "P1234567A",
            "middle_name_english": " ", "date_of_birth": "1990-01-15",
        });
        assert_eq!(
            Reading::of(&side("front", fields), TODAY).unwrap().summary(),
            "[date_of_birth, document_number, first_name_english=2w, last_name_english=2w, middle_name_english=0w]",
        );
    }
}
