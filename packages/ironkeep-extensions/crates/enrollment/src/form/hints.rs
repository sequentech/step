// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a client knows about somebody already, and sends along: `login_hint__<attribute>=<value>`.
//!
//! The form shows it if the profile lets people write the attribute and see what is in it. Whoever sends a link decides
//! what it says, so nothing of it may be hidden from the person, and nothing of it is proven. Values never go to the log.
//!
//! The form takes hints if its part [`Prefills`] is in the flow, or if the setting `prefill-parameters-policy` of the part
//! that takes the voter says so.

use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        Realm, Result,
        profile::{Attribute, By},
        user::NewUser,
    },
    ik_login::{
        Move, Remarks, Turn,
        extend::{Family, Part, Sheet},
    },
    ik_web::Params,
};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Before the name of the attribute.
const PREFIX: &str = "login_hint__";
/// Characters, of at most four bytes.
const LONGEST_VALUE: usize = 255;

/// The hints among the parameters of a request. If one of them is not as it should be, there is no login: all or nothing.
pub(super) const FAMILY: Family = Family {
    prefix: PREFIX,
    most: 5,
    longest: (128, 4 * LONGEST_VALUE),
    is_valid,
    objection: "Invalid login hint parameters",
};

/// The annotation of an attribute that says what hints may do.
const POLICY: &str = "loginHintPrefillPolicy";

/// The remark at a field that must stay as the hint says.
const CHANGED: &str = "loginHintReadOnlyFieldModified";

#[allow(clippy::expect_used, reason = "a constant pattern, which a test compiles")]
static HIDES: LazyLock<Regex> = LazyLock::new(|| {
    let visible = r"(?i)display\s*:\s*none|visibility\s*:\s*(?:hidden|collapse)";
    // Something that is only faint can be read.
    Regex::new(&format!(r"{visible}|opacity\s*:\s*0+(?:\.0*)?(?:[^.0-9]|\z)")).expect("a constant pattern")
});

fn is_valid(name: &str, value: &str) -> bool {
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let is_blank = |c: char| c.is_whitespace() || c.is_control() || c == '\u{feff}';
    !name.is_empty()
        && name.chars().all(is_name)
        && value.chars().count() <= LONGEST_VALUE
        && !value.chars().all(is_blank)
        // What was no UTF-8 in the address.
        && !value.contains(char::REPLACEMENT_CHARACTER)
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

/// `login-hint-registration-prefill`: the form takes hints, whatever makes the account.
#[derive(Debug)]
pub struct Prefills;

impl Part for Prefills {
    fn id(&self) -> &'static str {
        "login-hint-registration-prefill"
    }

    fn only_asks(&self) -> bool {
        true
    }

    fn show<'a>(&'a self, turn: &'a mut Turn, sheet: &'a mut Sheet) -> BoxFuture<'a, Result<Option<Move>>> {
        Prefill::of(turn, &[]).fill_in(sheet);
        Box::pin(async { Ok(None) })
    }

    fn check<'a>(
        &'a self,
        turn: &'a mut Turn,
        typed: &'a Params,
        _: &'a mut NewUser,
        wrong: &'a mut Remarks,
    ) -> BoxFuture<'a, Result<Option<Move>>> {
        Box::pin(async {
            let remarks = Prefill::of(turn, &[]).changed(turn, typed);
            if !remarks.is_empty() {
                turn.blame("invalid_registration");
                wrong.extend(remarks);
            }
            Ok(None)
        })
    }
}

/// An attribute and the value that a hint has for it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hint {
    name: String,
    value: String,
    /// People must leave it as it is.
    is_fixed: bool,
}

/// The hints that count in a form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Prefill(Vec<Hint>);

impl Prefill {
    /// Leaves out what the form for somebody new does not ask for, or would not show. `excluded` are names that the form
    /// leaves out itself.
    pub fn of(turn: &Turn, excluded: &[&str]) -> Self {
        let place = |(name, value): (&str, &str)| {
            let policy = place(&turn.realm, name).filter(|_| !excluded.contains(&name)).unwrap_or(Policy::Ignore);
            if policy == Policy::Ignore {
                // The name is safe to write down. The value is not.
                tracing::debug!(attribute = name, "a hint has no place in the form");
                return None;
            }
            Some(Hint { name: name.to_owned(), value: value.to_owned(), is_fixed: policy == Policy::ReadOnly })
        };
        Self(turn.parameters(PREFIX).filter_map(place).collect())
    }

    /// Fills in the fields if the form is shown for the first time. Those that must stay as they are always are: whatever
    /// somebody sent instead does not come back.
    pub fn fill_in(&self, sheet: &mut Sheet) {
        for hint in &self.0 {
            let Some(field) = sheet.fields.iter_mut().find(|field| field.name == hint.name) else { continue };
            if hint.is_fixed || !sheet.is_again {
                field.value = Some(hint.value.clone());
            }
            field.readonly |= hint.is_fixed;
        }
    }

    /// Remarks about the fields that came back with something else than they must have. Browsers do not let people change
    /// them, but anybody can send a form.
    pub fn changed(&self, turn: &Turn, typed: &Params) -> Remarks {
        let is_same = |hint: &&Hint| {
            let mut values = typed.all(&hint.name);
            values.next() == Some(hint.value.as_str()) && values.next().is_none()
        };
        let changed = self.0.iter().filter(|hint| hint.is_fixed && !is_same(hint));
        changed.map(|hint| (hint.name.clone(), turn.texts.get(CHANGED, &[]).into_owned())).collect()
    }
}

/// What a hint may do with an attribute, if the form for somebody new has a field for it that people can see.
fn place(realm: &Realm, name: &str) -> Option<Policy> {
    let attribute = realm.profile.attribute(name)?;
    let is_address = name == "username" && realm.settings.login.email_as_username;
    let has_field = attribute.may_edit(&realm.settings, By::User, true) && !is_password(name) && !is_address;
    (has_field && is_visible(attribute)).then(|| Policy::of(attribute))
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
fn is_visible(attribute: &Attribute) -> bool {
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

    /// The limits themselves are up to Ironkeep, which has tests for them.
    #[test]
    fn knows_a_good_hint() {
        let good = [("a", "a&b=c"), ("first-name_2.b", "José"), ("a", " x "), ("a", &"é".repeat(255)), ("a", "%zz")];
        for (name, value) in good {
            assert!(is_valid(name, value) && value.len() <= FAMILY.longest.1, "{name}={value}");
        }
        let long = "a".repeat(256);
        let blank = ["", " ", "\u{a0}", "\u{feff}", "\t\n", "\u{fffd}", &long].map(|value| ("username", value));
        for (name, value) in blank.into_iter().chain([("first name", "value"), ("", "value"), ("é", "value")]) {
            assert!(!is_valid(name, value), "{name}={value}");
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
