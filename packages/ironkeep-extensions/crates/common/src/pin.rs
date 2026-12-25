// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Realms in which the password is a PIN: digits that a letter shows in groups. The attributes of the realm say so:
//! `credential-input-policy`, `credential-input-pattern` with a `d` for each digit and a hyphen between two groups, and
//! `credential-input-placeholder`, which stands in the place of a digit until it is typed.

use ironkeep::{
    ik_core::{Realm, text::Texts},
    ik_login::Field,
};

const USUAL_PATTERN: &str = "dddd-dddd-dddd-dddd";
const DIGIT: char = 'd';
const MOST_GROUPS: usize = 8;
const LONGEST_GROUP: usize = 12;
const MOST_DIGITS: usize = 64;

/// How a realm asks for a PIN.
#[derive(Debug, PartialEq, Eq)]
pub struct Pin {
    /// How it is written, or nothing if the pattern of the realm is none. Then what was typed counts as it is.
    written: Option<String>,
}

impl Pin {
    /// Nothing if passwords in this realm are what they are everywhere.
    pub fn of(realm: &Realm) -> Option<Self> {
        Self::read(|name| realm.attribute(name))
    }

    fn read<'a>(attribute: impl Fn(&str) -> Option<&'a str>) -> Option<Self> {
        if !matches!(attribute("credential-input-policy"), Some("structured" | "pattern")) {
            return None;
        }
        let pattern = attribute("credential-input-pattern").unwrap_or(USUAL_PATTERN);
        let empty = attribute("credential-input-placeholder").and_then(placeholder).unwrap_or(DIGIT);
        Some(Self { written: is_pattern(pattern).then(|| pattern.replace(DIGIT, empty.encode_utf8(&mut [0; 4]))) })
    }

    /// The digits of a PIN that was typed as the letter shows it, with hyphens or spaces. Nothing if it is anything else.
    pub fn digits(&self, typed: &str) -> Option<String> {
        self.written.as_ref()?;
        let is_between = |c: char| c == '-' || c.is_ascii_whitespace();
        let digits: String = typed.chars().filter(|c| !is_between(*c)).collect();
        (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())).then_some(digits)
    }

    /// Makes the field for the password ask for the PIN.
    pub fn ask(&self, texts: &Texts, field: &mut Field) {
        field.label = texts.get("structuredCredentialLabel", &[]).into_owned();
        field.help = texts.optional("structuredCredentialHint", &[]).map(Into::into);
        field.placeholder.clone_from(&self.written);
    }

    /// What people read if they could not log in, whatever was wrong.
    pub fn error(texts: &Texts) -> String {
        texts.get("structuredCredentialError", &[]).into_owned()
    }
}

fn is_pattern(pattern: &str) -> bool {
    let is_group = |group: &str| (1..=LONGEST_GROUP).contains(&group.len()) && group.chars().all(|c| c == DIGIT);
    pattern.split('-').count() <= MOST_GROUPS
        && pattern.split('-').all(is_group)
        && pattern.matches(DIGIT).count() <= MOST_DIGITS
}

/// One character that nobody takes for a digit, for what stands between groups or for a digit that is hidden.
fn placeholder(text: &str) -> Option<char> {
    let mut all = text.chars();
    let only = all.next().filter(|_| all.next().is_none())?;
    (!only.is_ascii_digit() && !only.is_whitespace() && !only.is_control() && !"-*".contains(only)).then_some(only)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn pin(policy: &str, pattern: Option<&str>, placeholder: Option<&str>) -> Option<Pin> {
        Pin::read(|name| match name {
            "credential-input-policy" => Some(policy),
            "credential-input-pattern" => pattern,
            "credential-input-placeholder" => placeholder,
            _ => None,
        })
    }

    #[test]
    fn realms_say_how_a_pin_is_written() {
        assert_eq!(pin("standard", None, None), None);
        let written = |pattern, placeholder| pin("structured", pattern, placeholder).unwrap().written;
        assert_eq!(written(None, None).unwrap(), USUAL_PATTERN);
        assert_eq!(written(Some("ddd-ddd"), Some("#")).unwrap(), "###-###");
        assert_eq!(pin("pattern", Some("ddd-ddd"), None).unwrap().written.unwrap(), "ddd-ddd");
        for wrong in ["1", "-", "*", " ", "##"] {
            assert_eq!(written(Some("dd"), Some(wrong)).unwrap(), "dd", "{wrong:?}");
        }
        let too_long = [["d"; 9].join("-"), "d".repeat(13), ["d".repeat(11).as_str(); 6].join("-")];
        for wrong in ["4-4", "dd--dd", "dd-", "DD"].into_iter().chain(too_long.iter().map(String::as_str)) {
            assert_eq!(written(Some(wrong), None), None, "{wrong}");
        }
    }

    #[test]
    fn only_digits_can_be_typed_in_groups() {
        let pin = pin("structured", None, None).unwrap();
        for typed in ["0234567890123456", "0234-5678-9012-3456", " 0234 5678\t9012 3456\n"] {
            assert_eq!(pin.digits(typed).unwrap(), "0234567890123456");
        }
        for typed in ["", "-- ", "correct-horse", "1234-567a", "\u{661}\u{662}"] {
            assert_eq!(pin.digits(typed), None, "{typed:?}");
        }
        assert_eq!(Pin { written: None }.digits("12-34"), None);
    }
}
