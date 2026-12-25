// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Conditions about the application, the user and what earlier steps have noted. What is not there at all, such as a user
//! or a note, never lets a flow run, also if the answer is turned around: only what was looked at can be different.

use crate::settings::{NEGATE, first_value, has, note};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Result, pattern::Pattern},
    ik_login::{Turn, extend::Condition},
};

/// `conditional-client`: whether one of these applications asks for the login.
pub(crate) struct ByClient;
/// `conditional-user-attr`: whether the user has an attribute with something in it.
pub(crate) struct HasAttribute;
/// `conditional-auth-note`: whether an earlier step has noted this.
pub(crate) struct HasNote;
/// `conditional-email-verified`: whether the address of the user is known to be theirs.
pub(crate) struct EmailVerified;

impl Condition for ByClient {
    fn id(&self) -> &'static str {
        "conditional-client"
    }

    fn holds<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            let is_named = turn.setting("conditional-client").is_some_and(|list| names(list, &turn.client.client_id));
            Ok(is_named != has(turn, NEGATE))
        })
    }
}

/// Whether a client is in a list with commas.
fn names(list: &str, client: &str) -> bool {
    list.split(',').any(|name| name.trim() == client)
}

impl Condition for HasAttribute {
    fn id(&self) -> &'static str {
        "conditional-user-attr"
    }

    fn holds<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            let Some(user) = turn.user() else { return Ok(false) };
            let value = turn.setting("userAttribute").and_then(|name| first_value(user, name));
            Ok(value.is_some_and(|value| !value.trim().is_empty()) != has(turn, NEGATE))
        })
    }
}

impl Condition for HasNote {
    fn id(&self) -> &'static str {
        "conditional-auth-note"
    }

    fn holds<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            let noted = turn.setting("conditional-auth-note-key").and_then(|key| note(turn, key));
            let Some(noted) = noted else { return Ok(false) };
            let wanted = match turn.setting("conditional-auth-note-value") {
                None => Wanted::Nothing,
                Some(pattern) if has(turn, "value-is-regex") => Wanted::Pattern(pattern),
                Some(text) => Wanted::Text(text),
            };
            let fits = wanted.fits(&noted).unwrap_or_else(|| {
                tracing::warn!(realm = turn.realm.name, "the pattern of a condition does not work");
                false
            });
            Ok(fits != has(turn, NEGATE))
        })
    }
}

/// What a note should say.
enum Wanted<'a> {
    Nothing,
    Text(&'a str),
    /// It describes the whole note.
    Pattern(&'a str),
}

impl Wanted<'_> {
    /// None if nobody can tell, because the pattern is wrong or takes too long.
    fn fits(&self, note: &str) -> Option<bool> {
        match self {
            Self::Nothing => Some(note.trim().is_empty()),
            Self::Text(text) => Some(*text == note),
            Self::Pattern(pattern) => Pattern::new(pattern).ok()?.fits(note),
        }
    }
}

impl Condition for EmailVerified {
    fn id(&self) -> &'static str {
        "conditional-email-verified"
    }

    fn holds<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            // Realms have this condition also without any settings, and then it never holds.
            let (Some(user), Some(_)) = (turn.user(), turn.setting(NEGATE)) else { return Ok(false) };
            Ok(user.email_verified != has(turn, NEGATE))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_are_named_in_a_list() {
        for (list, is_named) in [
            ("portal", true),
            ("kiosk, portal", true),
            (" portal ,kiosk", true),
            ("portal-kiosk", false),
            ("Portal", false),
            ("", false),
            (",", false),
        ] {
            assert_eq!(names(list, "portal"), is_named, "{list}");
        }
    }

    #[test]
    fn notes_fit_exactly_or_as_a_whole() {
        use Wanted::{Nothing, Pattern, Text};
        for (wanted, note, fits) in [
            (Text("yes"), "yes", Some(true)),
            (Text("yes"), "YES", Some(false)),
            (Text("proof-[0-9]+"), "proof-17", Some(false)),
            (Text("proof-[0-9]+"), "proof-[0-9]+", Some(true)),
            (Pattern("proof-[0-9]+"), "proof-17", Some(true)),
            (Pattern("proof-[0-9]+"), "prefix-proof-17", Some(false)),
            (Pattern("(One CA)|(Other CA)"), "Other CA", Some(true)),
            (Pattern("(One CA)|(Other CA)"), "Third CA", Some(false)),
            (Pattern("["), "a", None),
            (Nothing, "", Some(true)),
            (Nothing, " \t", Some(true)),
            (Nothing, "proof", Some(false)),
        ] {
            assert_eq!(wanted.fits(note), fits, "{note}");
        }
    }
}
