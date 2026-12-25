// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a client knows about somebody already, and sends along: `login_hint__<attribute>=<value>`.
//!
//! The form shows it if the profile lets people write the attribute and see what is in it. Whoever sends a link decides
//! what it says, so nothing of it may be hidden from the person. Values never go to the log.

use ironkeep::{
    ik_core::{
        Realm,
        profile::{Attribute, By},
    },
    ik_login::Field,
    ik_web::Params,
};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Before the name of the attribute.
pub const PREFIX: &str = "login_hint__";
const MOST: usize = 5;
const LONGEST_NAME: usize = 128;
const LONGEST_VALUE: usize = 255;

/// The annotation of an attribute that says what hints may do.
const POLICY: &str = "loginHintPrefillPolicy";

/// The remark at a field that must stay as the hint says.
pub const CHANGED: &str = "loginHintReadOnlyFieldModified";

#[allow(clippy::expect_used, reason = "a constant pattern, which a test compiles")]
static HIDES: LazyLock<Regex> = LazyLock::new(|| {
    let visible = r"(?i)display\s*:\s*none|visibility\s*:\s*(?:hidden|collapse)";
    // Something that is only faint can be read.
    Regex::new(&format!(r"{visible}|opacity\s*:\s*0+(?:\.0*)?(?:[^.0-9]|\z)")).expect("a constant pattern")
});

/// The hints of a request are not as they should be. Then none of them counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Invalid login hint parameters")]
pub struct Invalid;

/// An attribute and the value for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub name: String,
    pub value: String,
}

/// Finds the hints among the parameters of a request.
pub fn read<'a>(params: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Vec<Hint>, Invalid> {
    let mut hints: Vec<Hint> = Vec::new();
    for (name, value) in params {
        let Some(name) = name.strip_prefix(PREFIX) else { continue };
        if hints.len() == MOST || !is_valid(name, value) || hints.iter().any(|hint| hint.name == name) {
            return Err(Invalid);
        }
        hints.push(Hint { name: name.to_owned(), value: value.to_owned() });
    }
    Ok(hints)
}

fn is_valid(name: &str, value: &str) -> bool {
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let is_blank = |c: char| c.is_whitespace() || c.is_control() || c == '\u{feff}';
    (1..=LONGEST_NAME).contains(&name.len())
        && name.chars().all(is_name)
        && value.chars().count() <= LONGEST_VALUE
        && !value.chars().all(is_blank)
}

/// What a hint may do with an attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Policy {
    /// It fills in the field, and people can change it.
    Editable,
    /// It fills in the field for good.
    ReadOnly,
    Ignore,
}

impl Policy {
    fn of(attribute: &Attribute) -> Self {
        let Some(policy) = annotation(attribute, POLICY) else { return Self::Editable };
        match policy.trim().to_ascii_uppercase().as_str() {
            "EDITABLE" => Self::Editable,
            "READ_ONLY" => Self::ReadOnly,
            "IGNORE" => Self::Ignore,
            _ => {
                tracing::warn!(attribute = attribute.name, "hints do not count here: nobody knows what {POLICY} says");
                Self::Ignore
            }
        }
    }
}

/// The hints that count in a form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefill {
    /// With whether people must leave it as it is.
    hints: Vec<(Hint, bool)>,
}

impl Prefill {
    /// Leaves out what the form for somebody new does not ask for, or would not show. `excluded` are names that the form
    /// leaves out itself.
    pub fn new(realm: &Realm, hints: Vec<Hint>, excluded: &[&str]) -> Self {
        let place = |hint: Hint| {
            let attribute = realm.profile.attribute(&hint.name);
            let attribute = attribute.filter(|one| one.may_edit(&realm.settings, By::User, true));
            let attribute = attribute.filter(|_| !excluded.contains(&hint.name.as_str()) && !is_password(&hint.name));
            match attribute.filter(|one| is_visible(one)).map(Policy::of) {
                Some(Policy::Editable) => Some((hint, false)),
                Some(Policy::ReadOnly) => Some((hint, true)),
                Some(Policy::Ignore) | None => {
                    // The name is safe to write down. The value is not.
                    tracing::debug!(attribute = hint.name, "a hint has no place in the form");
                    None
                }
            }
        };
        Self { hints: hints.into_iter().filter_map(place).collect() }
    }

    /// Fills in the fields if the form is shown for the first time. Those that must stay as they are always are: whatever
    /// somebody sent instead does not come back.
    pub fn fill_in(&self, fields: &mut [Field], is_again: bool) {
        for (hint, is_fixed) in &self.hints {
            let Some(field) = fields.iter_mut().find(|field| field.name == hint.name) else { continue };
            if *is_fixed || !is_again {
                field.value = Some(hint.value.clone());
            }
            field.readonly |= *is_fixed;
        }
    }

    /// The fields that came back with something else than they must have. Browsers do not let people change them, but
    /// anybody can send a form.
    pub fn changed<'a>(&'a self, typed: &'a Params) -> impl Iterator<Item = &'a str> {
        let fixed = self.hints.iter().filter(|(_, is_fixed)| *is_fixed).map(|(hint, _)| hint);
        let is_same = |hint: &&Hint| {
            let mut values = typed.all(&hint.name);
            values.next() == Some(hint.value.as_str()) && values.next().is_none()
        };
        fixed.filter(move |hint| !is_same(hint)).map(|hint| hint.name.as_str())
    }
}

fn is_password(name: &str) -> bool {
    matches!(name, "password" | "password-confirm")
}

/// An annotation as text, whatever it is in the file of the realm.
fn annotation(attribute: &Attribute, name: &str) -> Option<String> {
    let annotations = attribute.rep.annotations.as_ref()?;
    match annotations.get(name)? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        value => Some(value.to_string()),
    }
}

/// Whether people see what is in the field of an attribute. Annotations can hide it, in more than one way.
pub fn is_visible(attribute: &Attribute) -> bool {
    let is_true = |value: String| value.eq_ignore_ascii_case("true");
    let is_secret =
        |kind: String| matches!(kind.trim().to_ascii_lowercase().as_str(), "hidden" | "password" | "html5-password");
    if annotation(attribute, "hidden").is_some_and(is_true) || annotation(attribute, "inputType").is_some_and(is_secret)
    {
        return false;
    }
    let names = attribute.rep.annotations.iter().flat_map(|annotations| annotations.keys());
    !names.filter_map(|name| Some((name, name.strip_prefix("html-attribute:")?))).any(|(name, html)| {
        let value = || annotation(attribute, name).unwrap_or_default();
        match html.trim().to_ascii_lowercase().as_str() {
            // They count as soon as they are there, whatever they say.
            "disabled" | "hidden" | "inert" | "readonly" => true,
            "aria-hidden" => is_true(value()),
            "style" => HIDES.is_match(&value()),
            "type" => is_secret(value()),
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(query: &str) -> Result<Vec<Hint>, Invalid> {
        let params = Params::parse(query).map_err(|_| Invalid)?;
        read(params.iter())
    }

    #[test]
    fn reads_a_few_hints() {
        let query = "client_id=app&login_hint__a=one&login_hint__b=two&login_hint__c=a%26b%3Dc&login_hint__d=Jos%C3%A9";
        let hints = of(&format!("{query}&login_hint__e=5")).unwrap();
        let hints: Vec<_> = hints.iter().map(|hint| (hint.name.as_str(), hint.value.as_str())).collect();
        assert_eq!(hints, [("a", "one"), ("b", "two"), ("c", "a&b=c"), ("d", "José"), ("e", "5")]);
        assert_eq!(of("state=1&login_hint=somebody"), Ok(Vec::new()));
        assert_eq!(of(&format!("login_hint__{}={}", "a".repeat(128), "é".repeat(255))).unwrap().len(), 1);
    }

    #[test]
    fn takes_all_or_nothing() {
        let six: Vec<_> = (0..6).map(|n| format!("login_hint__f{n}=v")).collect();
        let table = [
            six.join("&"),
            "login_hint__username=".to_owned(),
            "login_hint__username=%20".to_owned(),
            "login_hint__username=%C2%A0".to_owned(),
            "login_hint__username=%EF%BB%BF".to_owned(),
            "login_hint__username=first&login_hint__username=second".to_owned(),
            "login_hint__user%6Eame=first&login_hint__username=second".to_owned(),
            "login_hint__first%20name=value".to_owned(),
            "login_hint__=value".to_owned(),
            format!("login_hint__{}=value", "a".repeat(129)),
            format!("login_hint__username={}", "a".repeat(256)),
        ];
        for query in table {
            assert_eq!(of(&query), Err(Invalid), "{query}");
        }
    }

    #[test]
    fn knows_styles_that_hide() {
        let hiding = ["display:none", "color: red; DISPLAY : none", "visibility:hidden", "visibility: collapse"];
        for style in hiding.into_iter().chain(["opacity:0", "opacity: 0.0;", "opacity:0.", "opacity:0 ;x:1"]) {
            assert!(HIDES.is_match(style), "{style}");
        }
        for style in ["color:red", "opacity:0.5", "opacity: 0.01", "opacity:1", "display:block", "visibility:visible"] {
            assert!(!HIDES.is_match(style), "{style}");
        }
    }
}
