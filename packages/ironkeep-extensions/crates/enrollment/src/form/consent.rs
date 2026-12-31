// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Where the form asks for the consent to messages: beside the choice of a channel, or as a notice before the button.
//!
//! The second one needs a text that somebody has approved for this version of the consent, in every language of the realm.
//! It is in the attribute [`REALM_ATTRIBUTE`] of the realm. A form that wants the notice and has none takes nobody: people
//! would agree to something that they cannot read. Only where the consent stands changes: it is asked for, checked and
//! noted all the same.

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error as _, MapAccess, Visitor},
};
use std::{collections::BTreeMap, fmt};

pub const REALM_ATTRIBUTE: &str = "sequent.message-consent-placement";

const LONGEST: usize = 16_384;
const MOST_LANGUAGES: usize = 16;
const LONGEST_TEXT: usize = 2_000;

/// The text that somebody has approved, for the page.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Approved {
    scope: Scope,
    consent_version: String,
    notice: Languages,
    consent_label: Languages,
}

/// What the consent is about. Nothing else may move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
enum Scope {
    #[serde(rename = "TRANSACTIONAL")]
    Transactional,
}

/// A text in several languages, by their tags.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Languages(BTreeMap<String, String>);

impl<'de> Deserialize<'de> for Languages {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Reader;
        impl<'de> Visitor<'de> for Reader {
            type Value = Languages;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("texts by language")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Languages, A::Error> {
                let mut texts = BTreeMap::new();
                while let Some((tag, text)) = map.next_entry::<String, String>()? {
                    // Nothing of the text goes into the error, which goes to the log.
                    if !is_tag(&tag) || !is_text(&text) || texts.insert(tag, text).is_some() {
                        return Err(A::Error::custom("a language or its text is not as it should be"));
                    }
                }
                Ok(Languages(texts))
            }
        }
        from.deserialize_map(Reader)
    }
}

/// `en`, `pt-BR`, `zh-Hant-TW`.
fn is_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let is_language = |part: &str| (2..=3).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_lowercase());
    let is_more = |part: &str| (2..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric());
    parts.next().is_some_and(is_language) && parts.clone().count() <= 2 && parts.all(is_more)
}

fn is_text(text: &str) -> bool {
    let is_bad = |c: char| c.is_control() && c != '\n';
    !text.trim().is_empty() && text.chars().count() <= LONGEST_TEXT && !text.contains(is_bad)
}

impl Approved {
    /// Reads the attribute. Nothing, if it is not exactly as it should be, or for another version than the current one.
    pub fn read(attribute: Option<&str>, version: &str) -> Option<Self> {
        let text = attribute.filter(|text| !text.trim().is_empty())?;
        let refuse = |why: &str| {
            tracing::warn!("{REALM_ATTRIBUTE} does not count: {why}");
            None
        };
        if text.len() > LONGEST {
            return refuse("it is too long");
        }
        let Ok(approved) = serde_json::from_str::<Self>(text) else { return refuse("it is not as it should be") };
        let (notice, label) = (&approved.notice.0, &approved.consent_label.0);
        if version.trim().is_empty() || approved.consent_version != version {
            refuse("it is for another version of the consent")
        } else if notice.is_empty() || notice.len() > MOST_LANGUAGES || !notice.keys().eq(label.keys()) {
            refuse("each language needs both texts")
        } else {
            Some(approved)
        }
    }

    /// Whether everybody can read it: the language of this page, the usual one, and all others that people can choose.
    pub fn speaks<'a>(&self, languages: impl IntoIterator<Item = &'a str>) -> bool {
        languages.into_iter().all(|tag| self.notice.0.contains_key(tag))
    }

    /// The notice in a language, if it was approved together with this label. Another label would be another consent, and
    /// the same version always means the same words.
    pub fn notice(&self, language: &str, label: &str) -> Option<&str> {
        let is_same = self.consent_label.0.get(language).is_some_and(|approved| approved == label);
        self.notice.0.get(language).filter(|_| is_same).map(String::as_str)
    }
}

/// Where the consent stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Beside the choice of a channel.
    Inline,
    /// Before the button that sends the form.
    BeforeSubmit(Approved),
    /// It should be before the button, but there is no text for that. Nobody can register.
    Missing,
}

impl Placement {
    /// Where the consent of a form stands whose setting wants it before the button. Where the form has terms, the consent
    /// stays where it is, so that there are no two statements before the button. `approved` is the text for this page.
    pub fn before_submit(has_terms: bool, approved: Option<Approved>) -> Self {
        match approved {
            _ if has_terms => Self::Inline,
            Some(approved) => Self::BeforeSubmit(approved),
            None => Self::Missing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn approved() -> Value {
        // Not the words of anybody.
        json!({
            "scope": "TRANSACTIONAL", "consentVersion": "1",
            "notice": {"en": "Synthetic notice.", "tl": "Synthetic TL notice."},
            "consentLabel": {"en": "Synthetic label.", "tl": "Synthetic TL label."},
        })
    }

    fn read(value: &Value) -> Option<Approved> {
        Approved::read(Some(&value.to_string()), "1")
    }

    #[test]
    fn reads_what_was_approved() {
        assert_eq!(serde_json::to_value(read(&approved()).unwrap()).unwrap(), approved());
        let mut lines = approved();
        lines["notice"]["en"] = "a\nb".into();
        assert!(read(&lines).is_some());
        for (attribute, version) in [(None, "1"), (Some(" "), "1")] {
            assert_eq!(Approved::read(attribute, version), None);
        }
        for version in ["", " ", "2"] {
            assert_eq!(Approved::read(Some(&approved().to_string()), version), None, "{version:?}");
        }
    }

    #[test]
    fn takes_nothing_else() {
        let texts = r#""notice":{"en":"N"},"consentLabel":{"en":"L"}"#;
        let head = r#""scope":"TRANSACTIONAL","consentVersion":"1""#;
        let table = [
            "{".to_owned(),
            "[]".to_owned(),
            "\"TRANSACTIONAL\"".to_owned(),
            "{} {}".to_owned(),
            format!("{{{head},{texts}}} {{}}"),
            // Another shape.
            format!(r#"{{{head},"notice":{{"en":"N"}}}}"#),
            format!(r#"{{{head},{texts},"beforeSubmit":true}}"#),
            format!(r#"{{"scope":"TRANSACTIONAL",{head},{texts}}}"#),
            // Another scope or version.
            format!(r#"{{"scope":"MARKETING","consentVersion":"1",{texts}}}"#),
            format!(r#"{{"scope":"transactional","consentVersion":"1",{texts}}}"#),
            format!(r#"{{"scope":null,"consentVersion":"1",{texts}}}"#),
            format!(r#"{{"scope":"TRANSACTIONAL","consentVersion":"2",{texts}}}"#),
            format!(r#"{{"scope":"TRANSACTIONAL","consentVersion":1,{texts}}}"#),
            format!(r#"{{"scope":"TRANSACTIONAL","consentVersion":" 1",{texts}}}"#),
            // Languages without both texts.
            format!(r#"{{{head},"notice":{{"en":"N"}},"consentLabel":{{"en":"L","tl":"L"}}}}"#),
            format!(r#"{{{head},"notice":{{}},"consentLabel":{{}}}}"#),
            format!(r#"{{{head},"notice":{{"en":"N","en":"M"}},"consentLabel":{{"en":"L"}}}}"#),
            // No texts.
            format!(r#"{{{head},"notice":{{"en":" "}},"consentLabel":{{"en":"L"}}}}"#),
            format!(r#"{{{head},"notice":{{"en":1}},"consentLabel":{{"en":"L"}}}}"#),
            format!(r#"{{{head},"notice":{{"en":["N"]}},"consentLabel":{{"en":"L"}}}}"#),
            format!(r#"{{{head},"notice":{{"en":"N\u0007"}},"consentLabel":{{"en":"L"}}}}"#),
            format!(r#"{{{head},"notice":"N","consentLabel":{{"en":"L"}}}}"#),
            // No languages.
            format!(r#"{{{head},"notice":{{"__proto__":"N"}},"consentLabel":{{"__proto__":"L"}}}}"#),
            format!(r#"{{{head},"notice":{{"EN":"N"}},"consentLabel":{{"EN":"L"}}}}"#),
        ];
        for text in table {
            assert_eq!(Approved::read(Some(&text), "1"), None, "{text}");
        }
        assert!(Approved::read(Some(&format!("{{{head},{texts}}}")), "1").is_some());
    }

    #[test]
    fn has_limits() {
        let mut long = approved();
        long["notice"]["en"] = "x".repeat(LONGEST_TEXT).into();
        assert!(read(&long).is_some());
        long["notice"]["en"] = "x".repeat(LONGEST_TEXT + 1).into();
        assert!(read(&long).is_none());
        let padded = format!("{}{}", approved(), " ".repeat(LONGEST));
        assert!(Approved::read(Some(&padded), "1").is_none());
        let mut many = approved();
        let tags = ('a'..='z').take(MOST_LANGUAGES + 1).map(|last| (format!("l{last}"), Value::from("N")));
        let texts: serde_json::Map<_, _> = tags.collect();
        (many["notice"], many["consentLabel"]) = (texts.clone().into(), texts.into());
        assert!(read(&many).is_none());
    }

    #[test]
    fn needs_all_languages_of_the_realm() {
        let approved = read(&approved()).unwrap();
        assert!(approved.speaks(["en", "tl", "en"]));
        assert!(!approved.speaks(["en", "es", "tl"]));
    }

    #[test]
    fn stays_beside_the_channel_where_there_are_terms() {
        let approved = read(&approved());
        assert_eq!(Placement::before_submit(true, approved.clone()), Placement::Inline);
        assert_eq!(Placement::before_submit(true, None), Placement::Inline);
        assert_eq!(Placement::before_submit(false, None), Placement::Missing);
        assert!(matches!(Placement::before_submit(false, approved), Placement::BeforeSubmit(_)));
    }

    #[test]
    fn knows_tags() {
        for (tag, is_good) in [("en", true), ("fil", true), ("pt-BR", true), ("zh-Hant-TW", true), ("e", false)] {
            assert_eq!(is_tag(tag), is_good, "{tag}");
        }
        for tag in ["engl", "en-", "en-B", "a-b-c", "en-US-x1-y2", "en_US", ""] {
            assert!(!is_tag(tag), "{tag}");
        }
    }
}
