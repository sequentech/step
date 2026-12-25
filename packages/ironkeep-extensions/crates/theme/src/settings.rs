// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the attributes of a realm say about its pages, apart from the look.

use ironkeep::ik_core::{Realm, text::Texts};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioInstructions {
    #[default]
    Disabled,
    Recorded,
    /// The browser reads the text where there is no recording.
    RecordedOrSynthesized,
}

/// Settings that the pages of the old themes read. An attribute that is missing or says something unknown means the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// `voter-accessibility-settings-policy`: whether pages offer larger texts, more contrast and so on.
    pub accessibility: bool,
    /// `audio-instructions-policy`
    pub audio: AudioInstructions,
    /// `login-validation-policy`: the browser sends forms as they are, and only the server says what is wrong.
    pub only_server_validates: bool,
    /// `credential-field-position`: the credential comes before the name of the user.
    pub credential_first: bool,
    /// `loginHintUsernamePolicy`: the name that the application passes on cannot be changed.
    pub locks_hinted_username: bool,
}

impl Settings {
    pub fn of(realm: &Realm) -> Self {
        Self::read(|name| realm.attribute(name))
    }

    fn read<'a>(attribute: impl Fn(&str) -> Option<&'a str>) -> Self {
        let is = |name: &str, value: &str| attribute(name) == Some(value);
        Self {
            accessibility: is("voter-accessibility-settings-policy", "enabled"),
            audio: match attribute("audio-instructions-policy") {
                Some("recorded") => AudioInstructions::Recorded,
                Some("recorded-or-synthesized") => AudioInstructions::RecordedOrSynthesized,
                _ => AudioInstructions::Disabled,
            },
            only_server_validates: is("login-validation-policy", "SERVER_ONLY"),
            credential_first: is("credential-field-position", "FIRST"),
            locks_hinted_username: is("loginHintUsernamePolicy", "READ_ONLY"),
        }
    }
}

/// The groups below `accessibility.` in our texts, with what people can choose.
const ACCESSIBILITY: &[(&str, &[&str])] = &[
    ("textSize", &["default", "large", "larger"]),
    ("contrast", &["default", "high"]),
    ("textSpacing", &["default", "wide"]),
    ("motion", &["default", "reduced"]),
];

/// The data of the element `sequent-accessibility`.
pub fn accessibility_data(texts: &Texts) -> Value {
    let text = |key: &str, gaps: &[&str]| Value::from(texts.get(&format!("accessibility.{key}"), gaps));
    let mut all: Map<_, _> = ["button", "title", "description", "reset", "close", "resetDone"]
        .into_iter()
        .map(|key| (key.to_owned(), text(key, &[])))
        .collect();
    // The element fills these gaps, which have names there.
    all.insert("applied".to_owned(), text("applied", &["{{setting}}", "{{value}}"]));
    for (group, choices) in ACCESSIBILITY {
        let names = ["label"].iter().chain(*choices);
        let names = names.map(|name| ((*name).to_owned(), text(&format!("{group}.{name}"), &[])));
        all.insert((*group).to_owned(), names.collect::<Map<_, _>>().into());
    }
    json!({ "texts": all })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_choose() {
        assert_eq!(Settings::read(|_| None), Settings::default());
        assert_eq!(Settings::read(|_| Some("something else")), Settings::default());
        let all = |name: &str| {
            Some(match name {
                "voter-accessibility-settings-policy" => "enabled",
                "audio-instructions-policy" => "recorded",
                "login-validation-policy" => "SERVER_ONLY",
                "credential-field-position" => "FIRST",
                "loginHintUsernamePolicy" => "READ_ONLY",
                _ => return None,
            })
        };
        let wanted = Settings {
            accessibility: true,
            audio: AudioInstructions::Recorded,
            only_server_validates: true,
            credential_first: true,
            locks_hinted_username: true,
        };
        assert_eq!(Settings::read(all), wanted);
    }

    #[test]
    fn the_dialog_has_its_texts() {
        ironkeep::install(vec![crate::EXTENSION]);
        for language in ["en", "es", "tl", "de"] {
            let texts = Texts::ours(language);
            let data = accessibility_data(&texts);
            assert!(!data.to_string().contains("accessibility."), "{language}: {data}");
            assert_eq!(data["texts"]["applied"], "{{setting}}: {{value}}");
        }
        assert_eq!(accessibility_data(&Texts::ours("en"))["texts"]["textSize"]["larger"], "Larger");
    }
}
