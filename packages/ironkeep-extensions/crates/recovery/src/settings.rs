// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! How realms write the settings of our steps down. An empty setting is one that is not there.
//!
//! Somebody who has mistyped a limit or a policy believes that it holds. So what cannot be read is an error, and the step
//! lets nobody in.

use ironkeep::{ik_core::Realm, ik_login::Turn};
use std::fmt;

/// Stands between the values of a setting with several.
const SEPARATOR: &str = "##";

/// A setting that cannot be read. The value is not part of it: it goes to the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable(pub &'static str);

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the setting {} cannot be used", self.0)
    }
}

/// Reads one setting. In tests it is a table.
pub trait Settings {
    fn text(&self, name: &str) -> Option<&str>;

    /// The values of a setting with several, without empty ones.
    fn list(&self, name: &str) -> Vec<String> {
        self.columns(name).into_iter().filter(|value| !value.is_empty()).collect()
    }

    /// The same with empty ones, for settings whose values belong to those of another setting.
    fn columns(&self, name: &str) -> Vec<String> {
        let split = |text: &str| text.split(SEPARATOR).map(|value| value.trim().to_owned()).collect();
        self.text(name).map(split).unwrap_or_default()
    }

    /// A number that is not less than `least`.
    fn number(&self, name: &'static str, default: i64, least: i64) -> Result<i64, Unreadable> {
        let Some(text) = self.text(name).map(str::trim).filter(|text| !text.is_empty()) else { return Ok(default) };
        text.parse().ok().filter(|number| *number >= least).ok_or(Unreadable(name))
    }

    fn is_on(&self, name: &str) -> bool {
        self.text(name).is_some_and(|text| text.trim().eq_ignore_ascii_case("true"))
    }

    /// One of a few words, in upper or lower case. The first is the default.
    fn choice<T: Copy>(&self, name: &'static str, choices: &[(&str, T)]) -> Result<T, Unreadable> {
        let text = self.text(name).map(str::trim).filter(|text| !text.is_empty());
        let mut choices = choices.iter();
        let found = match text {
            None => choices.next(),
            Some(text) => choices.find(|(word, _)| word.eq_ignore_ascii_case(text)),
        };
        found.map(|(_, choice)| *choice).ok_or(Unreadable(name))
    }
}

impl Settings for Turn {
    fn text(&self, name: &str) -> Option<&str> {
        self.setting(name)
    }
}

/// Writes down that a step cannot work, for whoever looks after the realm.
pub fn complain(realm: &Realm, step: &str, why: impl fmt::Display) {
    tracing::error!(realm = realm.name, authenticator = step, %why, "a step of a flow is not set up correctly");
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Settings of a test.
    pub struct Table(BTreeMap<String, String>);

    pub fn table(settings: &[(&str, &str)]) -> Table {
        Table(settings.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect())
    }

    impl Settings for Table {
        fn text(&self, name: &str) -> Option<&str> {
            self.0.get(name).map(String::as_str).filter(|value| !value.is_empty())
        }
    }

    #[test]
    fn values_are_read_or_refused() {
        let settings = table(&[("a", " x ## ##y"), ("n", " 7 "), ("bad", "7x"), ("on", "TRUE"), ("empty", "")]);
        assert_eq!(settings.list("a"), ["x", "y"]);
        assert_eq!(settings.columns("a"), ["x", "", "y"]);
        assert_eq!(settings.columns("none"), Vec::<String>::new());
        assert_eq!(settings.number("n", 1, 0), Ok(7));
        assert_eq!(settings.number("n", 1, 8), Err(Unreadable("n")));
        assert_eq!(settings.number("empty", 1, 0), Ok(1));
        assert_eq!(settings.number("bad", 1, 0), Err(Unreadable("bad")));
        assert!(settings.is_on("on") && !settings.is_on("n") && !settings.is_on("none"));
        let choices = [("KEEP", 1), ("END", 2)];
        assert_eq!(settings.choice("empty", &choices), Ok(1));
        assert_eq!(table(&[("c", "end")]).choice("c", &choices), Ok(2));
        assert_eq!(settings.choice("bad", &choices), Err(Unreadable("bad")));
    }
}
