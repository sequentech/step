// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The rules of a realm about what was read from a document: what has to be true, and what is kept.

use crate::{
    BadSettings,
    dates::Format,
    reading::{PRINTED, Reading},
    text,
};
use jiff::civil::Date;
use serde_json::Value;

/// What a rule says when it fails and has no message of its own.
pub const WRONG_ATTRIBUTES: &str = "scanovateAttributesError";
/// The entry for all types of documents without one of their own.
pub const DEFAULT: &str = "default";
/// The field that has a middle name which was read from the picture.
pub const MIDDLE_NAME: &str = "middle_name";

/// The entry of a setting that is an object with one for each type of document.
pub fn entry<'a>(all: &'a Value, document: Option<&str>) -> Option<&'a Value> {
    document.and_then(|document| all.get(document)).or_else(|| all.get(DEFAULT))
}

/// The rules for a type of document. A realm without the setting has none. Nothing is there if it has rules, but none for
/// this type and none for all others.
pub fn rules_for(setting: Option<&str>, document: Option<&str>) -> Result<Option<Vec<Value>>, BadSettings> {
    let Some(setting) = setting.filter(|setting| !setting.trim().is_empty()) else { return Ok(Some(Vec::new())) };
    let all: Value = serde_json::from_str(setting).map_err(|_| BadSettings::new("the rules are not JSON"))?;
    match entry(&all, document) {
        None => Ok(None),
        Some(Value::Array(rules)) => Ok(Some(rules.clone())),
        Some(_) => Err(BadSettings::new("the rules for a type of document have to be a list")),
    }
}

/// Checks a reading. Gives the message of the first rule that fails. `note` finds what the login has noted, which is what
/// somebody typed.
pub fn check(
    reading: &Reading,
    rules: &[Value],
    note: impl Fn(&str) -> Option<String>,
    today: Date,
) -> Result<Option<String>, BadSettings> {
    for rule in rules {
        let kind = Check::parse(&text_of(rule, "type")?)?;
        let expected = text_of(rule, kind.name())?;
        let path = text_of(rule, "attributePath")?;
        let passes = match reading.text(process(rule), &path) {
            Some(value) => kind.passes(rule, &expected, &value, &note, today)?,
            None => false,
        };
        if !passes {
            tracing::warn!(rule = kind.name(), path, "a document does not pass a rule");
            let message = rule.get("errorMsg").and_then(Value::as_str).unwrap_or(WRONG_ATTRIBUTES);
            return Ok(Some(message.to_owned()));
        }
    }
    Ok(None)
}

/// What a rule can ask for. What it expects is in the field with the same name.
#[derive(Clone, Copy, Debug)]
enum Check {
    Equal,
    EqualNote,
    AtLeast,
    SameDateAsNote,
    /// The date of the document is after the one in the rule, or after today.
    After,
}

impl Check {
    const ALL: [Self; 5] = [Self::Equal, Self::EqualNote, Self::AtLeast, Self::SameDateAsNote, Self::After];

    const fn name(self) -> &'static str {
        match self {
            Self::Equal => "equalValue",
            Self::EqualNote => "equalAuthnoteAttributeId",
            Self::AtLeast => "minValue",
            Self::SameDateAsNote => "equalDateAuthnoteAttributeId",
            Self::After => "isBeforeDateValue",
        }
    }

    fn parse(name: &str) -> Result<Self, BadSettings> {
        let kind = Self::ALL.into_iter().find(|kind| kind.name() == name);
        kind.ok_or_else(|| BadSettings::new(format!("there is no check named {name}")))
    }

    fn passes(
        self,
        rule: &Value,
        expected: &str,
        value: &str,
        note: impl Fn(&str) -> Option<String>,
        today: Date,
    ) -> Result<bool, BadSettings> {
        Ok(match self {
            Self::Equal => text::is_same(expected, value),
            Self::EqualNote => note(expected).is_some_and(|noted| text::is_same(&noted, value)),
            Self::AtLeast => {
                let least = number(expected).ok_or_else(|| BadSettings::new("a minimum is not a number"))?;
                number(value).is_some_and(|value| value >= least)
            }
            Self::SameDateAsNote => {
                let (theirs, ours) = (format(rule, "valueDateFormat")?, format(rule, "sourceDateFormat")?);
                let noted = note(expected).and_then(|noted| theirs.read(&noted));
                noted.is_some() && noted == ours.read(value)
            }
            Self::After => {
                let start = match expected {
                    now if now.eq_ignore_ascii_case("now") => Some(today),
                    date => format(rule, "valueDateFormat")?.read(date),
                };
                let ours = format(rule, "sourceDateFormat")?.read(value);
                start.zip(ours).is_some_and(|(start, ours)| start < ours)
            }
        })
    }
}

/// Something of the document that the login keeps, and shows for a last look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    pub name: String,
    pub value: String,
    pub is_date: bool,
}

/// What the login keeps of a reading. What is missing is kept as an empty text, so that people see that it is.
pub fn keep(reading: &Reading, rules: &[Value]) -> Result<Vec<Kept>, BadSettings> {
    let mut kept = Vec::new();
    for rule in rules {
        let (name, path) = (text_of(rule, "UserAttribute")?, text_of(rule, "attributePath")?);
        let is_date = match text_of(rule, "type")?.as_str() {
            "text" => false,
            "date" => true,
            other => return Err(BadSettings::new(format!("nothing can be kept as {other}"))),
        };
        // Without a sure answer about the picture, what somebody typed stays.
        if process(rule) == Some(PRINTED) && !reading.has_printed() {
            continue;
        }
        let mut value = reading.text(process(rule), &path).unwrap_or_default();
        if is_date && !value.is_empty() {
            let (source, target) = (format(rule, "sourceDateFormat")?, format(rule, "storeDateFormat")?);
            let date =
                source.read(&value).ok_or_else(|| BadSettings::new(format!("{path} is no date in this format")))?;
            value = target.write(date);
        }
        kept.push(Kept { name, value, is_date });
    }
    Ok(kept)
}

/// Where the middle name goes that is read from the picture, if a rule wants it.
pub fn printed_middle_name(rules: &[Value]) -> Option<&str> {
    let is_it = |rule: &&Value| {
        let path = rule.get("attributePath").and_then(Value::as_str).and_then(|path| path.strip_prefix('/'));
        process(rule) == Some(PRINTED) && path == Some(MIDDLE_NAME)
    };
    let names = rules.iter().filter(is_it).filter_map(|rule| rule.get("UserAttribute")?.as_str());
    names.into_iter().find(|name| !name.trim().is_empty())
}

fn process(rule: &Value) -> Option<&str> {
    rule.get("process").and_then(Value::as_str)
}

fn text_of(rule: &Value, field: &str) -> Result<String, BadSettings> {
    let text = match rule.get(field) {
        Some(Value::String(text)) => text.clone(),
        Some(value @ (Value::Bool(_) | Value::Number(_))) => value.to_string(),
        _ => String::new(),
    };
    if text.trim().is_empty() { Err(BadSettings::new(format!("a rule has no {field}"))) } else { Ok(text) }
}

fn format(rule: &Value, field: &str) -> Result<Format, BadSettings> {
    Format::parse(&text_of(rule, field)?)
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse().ok().filter(|number: &f64| number.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::tests::{TODAY, passport, reading};
    use serde_json::json;

    fn verdict(rules: Value, notes: &[(&str, &str)]) -> Result<Option<String>, BadSettings> {
        let note = |name: &str| Some(notes.iter().find(|(known, _)| *known == name)?.1.to_owned());
        check(&reading(), rules.as_array().unwrap(), note, TODAY)
    }

    fn rule(kind: &str, expected: &str, process: &str, path: &str) -> Value {
        json!([{"type": kind, kind: expected, "process": process, "attributePath": path}])
    }

    #[test]
    fn the_type_of_the_document_chooses_the_rules() {
        let count = |setting, document| rules_for(setting, document).unwrap().map(|rules| rules.len());
        let both = Some(r#"{"passport": [{"type": "text"}], "default": []}"#);
        assert_eq!(count(both, Some("passport")), Some(1));
        assert_eq!(count(both, Some("other")), Some(0));
        assert_eq!(count(both, None), Some(0));
        assert_eq!(count(Some(r#"{"passport": []}"#), Some("other")), None);
        assert_eq!(count(Some("  "), Some("passport")), Some(0));
        assert_eq!(count(None, Some("passport")), Some(0));
        for bad in ["{not json", r#"{"passport": {}}"#] {
            assert!(rules_for(Some(bad), Some("passport")).is_err(), "{bad}");
        }
    }

    #[test]
    fn values_are_compared() {
        let wrong = Some(WRONG_ATTRIBUTES.to_owned());
        for (kind, expected, process, path, result) in [
            ("equalValue", "juán", "ocr", "/first_name_english", None),
            ("equalValue", "true", "authentications", "/expiry_date_valid", None),
            ("equalValue", "ESP", "ocr", "/nationality_code", wrong.clone()),
            ("equalValue", "x", "ocr", "/middle_name_english", wrong.clone()),
            ("minValue", "0.5", "ocr", "/first_name_english", wrong.clone()),
            ("equalAuthnoteAttributeId", "number", "ocr", "/document_number", None),
            ("equalAuthnoteAttributeId", "other", "ocr", "/document_number", wrong.clone()),
            ("equalAuthnoteAttributeId", "nobody", "ocr", "/document_number", wrong.clone()),
        ] {
            let notes = [("number", " p1234567a "), ("other", "999")];
            assert_eq!(verdict(rule(kind, expected, process, path), &notes).unwrap(), result, "{kind} {expected}");
        }
        let mut own = rule("equalValue", "ESP", "ocr", "/nationality_code");
        own[0]["errorMsg"] = json!("customError");
        assert_eq!(verdict(own, &[]).unwrap().as_deref(), Some("customError"));
    }

    #[test]
    fn scores_have_a_minimum() {
        let mut scored = passport();
        scored["front"]["processing_result"]["fields"]["score"] = json!(0.80433);
        let scored = Reading::of(&scored, TODAY).unwrap();
        for (least, passes) in [("0.80433", true), ("0.9", false)] {
            let rules = rule("minValue", least, "ocr", "/score");
            let result = check(&scored, rules.as_array().unwrap(), |_| None, TODAY).unwrap();
            assert_eq!(result.is_none(), passes, "{least}");
        }
    }

    #[test]
    fn dates_are_compared_whatever_their_format() {
        let rules = json!([{
            "type": "equalDateAuthnoteAttributeId", "equalDateAuthnoteAttributeId": "dateOfBirth",
            "valueDateFormat": "dd/MM/yyyy", "sourceDateFormat": "yyyy-MM-dd", "process": "ocr",
            "attributePath": "/date_of_birth",
        }]);
        for (typed, passes) in [("15/01/1990", true), ("16/01/1990", false), ("garbage", false)] {
            assert_eq!(verdict(rules.clone(), &[("dateOfBirth", typed)]).unwrap().is_none(), passes, "{typed}");
        }
        assert!(verdict(rules, &[]).unwrap().is_some());
        for (expiry, passes) in [("300809", true), ("200809", false), ("260926", false), ("260927", true)] {
            let mut document = passport();
            document["front"]["processing_result"]["fields"]["date_of_expiry"] = json!(expiry);
            let rules = json!([{
                "type": "isBeforeDateValue", "isBeforeDateValue": "now", "sourceDateFormat": "yyyy-MM-dd",
                "process": "ocr", "attributePath": "/date_of_expiry",
            }]);
            let document = Reading::of(&document, TODAY).unwrap();
            let result = check(&document, rules.as_array().unwrap(), |_| None, TODAY).unwrap();
            assert_eq!(result.is_none(), passes, "{expiry}");
        }
    }

    #[test]
    fn the_first_rule_that_fails_counts() {
        let rules = json!([
            {"type": "equalValue", "equalValue": "JUAN", "process": "ocr", "attributePath": "/first_name_english"},
            {"type": "equalValue", "equalValue": "false", "process": "authentications",
             "attributePath": "/expiry_date_valid", "errorMsg": "expiredError"},
            {"type": "equalValue", "equalValue": "x", "process": "ocr", "attributePath": "/first_name_english",
             "errorMsg": "neverReached"},
        ]);
        assert_eq!(verdict(rules, &[]).unwrap().as_deref(), Some("expiredError"));
    }

    #[test]
    fn rules_that_make_no_sense_are_settings_to_repair() {
        for bad in [
            rule("regex", ".*", "ocr", "/first_name_english"),
            rule("minValue", "high", "ocr", "/document_number"),
            json!([{"type": "equalValue", "equalValue": "x"}]),
            json!([{"type": "equalValue", "attributePath": "/data"}]),
        ] {
            assert!(verdict(bad.clone(), &[]).is_err(), "{bad}");
        }
        for bad in [
            json!([{"attributePath": "/data", "type": "text"}]),
            json!([{"UserAttribute": "x", "process": "ocr", "attributePath": "/first_name_english", "type": "blob"}]),
            json!([{
                "UserAttribute": "dateOfBirth", "process": "ocr", "attributePath": "/first_name_english", "type": "date",
                "sourceDateFormat": "yyyy-MM-dd", "storeDateFormat": "yyyy-MM-dd",
            }]),
        ] {
            assert!(keep(&reading(), bad.as_array().unwrap()).is_err(), "{bad}");
        }
    }

    #[test]
    fn values_are_kept() {
        let rules = json!([
            {"UserAttribute": "firstName", "process": "ocr", "attributePath": "/first_name_english", "type": "text"},
            {"UserAttribute": "dateOfBirth", "process": "ocr", "attributePath": "/date_of_birth", "type": "date",
             "sourceDateFormat": "yyyy-MM-dd", "storeDateFormat": "dd/MM/yyyy"},
            {"UserAttribute": "suffix", "process": "ocr", "attributePath": "/suffix", "type": "text"},
            {"UserAttribute": "middleName", "process": "viz", "attributePath": "/middle_name", "type": "text"},
        ]);
        let rules = rules.as_array().unwrap();
        let kept = |name: &str, value: &str, is_date| Kept { name: name.into(), value: value.into(), is_date };
        let mut expected =
            vec![kept("firstName", "JUAN", false), kept("dateOfBirth", "15/01/1990", true), kept("suffix", "", false)];
        assert_eq!(keep(&reading(), rules).unwrap(), expected);
        expected.push(kept("middleName", "REYES", false));
        assert_eq!(keep(&reading().with_printed(MIDDLE_NAME, "REYES"), rules).unwrap(), expected);
        assert_eq!(printed_middle_name(rules), Some("middleName"));
        assert_eq!(printed_middle_name(&rules[..3]), None);
    }
}
