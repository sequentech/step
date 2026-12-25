// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the voter of the census gets from an application.

use super::{note, typed, typed_values};
use ik_core::{
    Realm, Result, profile,
    user::{TERMS_AND_CONDITIONS, accept_terms},
};
use ik_login::Turn;
use ik_model::Map;
use ik_store::{Conn, UserRow};
use ironkeep::{ik_core, ik_login, ik_model, ik_store};

/// Voters with this document keep the first and the middle name of the census: the part of a passport that machines read
/// has both in one field.
const PASSPORT: &str = "philippinePassport";
const EMAIL: &str = "email";
/// Where the voter votes.
const POST: &str = "embassy";
/// Set by the step that has sent a code to the address.
const EMAIL_VERIFIED: &str = "Email verified";

/// The first attribute that has a value although nobody who enrolls may have one.
pub(super) fn already_set<'a>(user: &UserRow, attributes: &'a [String]) -> Option<&'a str> {
    let has_value = |name: &&String| {
        let values = profile::values(user, name);
        let is_filled = values.first().is_some_and(|value| !value.trim().is_empty());
        // An address counts only if somebody has proven it.
        is_filled && (*name != EMAIL || user.email_verified)
    };
    attributes.iter().find(has_value).map(String::as_str)
}

/// Whether the post in the application is that of the census. Without an answer it is not said to be another one.
pub(super) fn post_differs(fields_match: Option<&Map<bool>>) -> bool {
    fields_match.and_then(|fields| fields.get(POST)) == Some(&false)
}

fn keeps_registry_name(attribute: &str, document: Option<&str>) -> bool {
    document == Some(PASSPORT) && matches!(attribute, "firstName" | "middleName")
}

/// The changes that an application makes to a voter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Changes {
    values: Vec<(String, Vec<String>)>,
    has_proven_email: bool,
    accepts_terms: bool,
}

impl Changes {
    /// Of the attributes that the step may update, those that were typed.
    pub fn of(turn: &Turn, attributes: &[String], fields_match: Option<&Map<bool>>) -> Self {
        let documents = typed_values(turn, note::DOCUMENT_TYPE).unwrap_or_default();
        let document = documents.first().map(String::as_str);
        let is_yes = |name: &str, yes: &str| typed(turn, name).is_some_and(|text| text.eq_ignore_ascii_case(yes));
        let has_terms =
            turn.realm.required_action(TERMS_AND_CONDITIONS).is_some_and(|action| action.enabled == Some(true));
        Self {
            values: select(attributes, document, post_differs(fields_match), |name| typed_values(turn, name)),
            has_proven_email: is_yes(EMAIL_VERIFIED, "true"),
            accepts_terms: has_terms && is_yes(note::TERMS_ACCEPTED, "on"),
        }
    }

    /// The address that the voter would get.
    pub fn email(&self) -> Option<&str> {
        let (_, values) = self.values.iter().find(|(name, _)| name == EMAIL)?;
        values.first().map(|email| email.trim()).filter(|email| !email.is_empty())
    }

    /// Time is in seconds.
    pub fn apply(&self, user: &mut UserRow, now: i64) {
        for (name, values) in &self.values {
            profile::set_values(user, name, values.clone());
        }
        user.email_verified |= self.has_proven_email;
        user.enabled = true;
        if self.accepts_terms {
            accept_terms(user, now);
        }
    }
}

fn select(
    attributes: &[String],
    document: Option<&str>,
    is_other_post: bool,
    typed: impl Fn(&str) -> Option<Vec<String>>,
) -> Vec<(String, Vec<String>)> {
    let may_change = |name: &&String| !(is_other_post && *name == POST) && !keeps_registry_name(name, document);
    attributes.iter().filter(may_change).filter_map(|name| Some((name.clone(), typed(name)?))).collect()
}

/// Whether another user has the address that this one would get, in a realm where each has its own.
pub(super) async fn email_is_taken(conn: &Conn, realm: &Realm, user: &str, email: Option<&str>) -> Result<bool> {
    let Some(email) = email.filter(|_| !realm.settings.login.duplicate_emails) else { return Ok(false) };
    let holder = conn.user_by_email(&realm.id, email).await?;
    Ok(holder.is_some_and(|holder| holder.id != user))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn passports_do_not_change_the_names_of_the_census() {
        for (attribute, document, keeps) in [
            ("firstName", Some(PASSPORT), true),
            ("middleName", Some(PASSPORT), true),
            ("lastName", Some(PASSPORT), false),
            ("email", Some(PASSPORT), false),
            ("middleName", Some("philSysID"), false),
            ("middleName", None, false),
        ] {
            assert_eq!(keeps_registry_name(attribute, document), keeps, "{attribute} {document:?}");
        }
    }

    #[test]
    fn only_what_was_typed_changes() {
        let typed = |name: &str| (name != "missing").then(|| vec![format!("new {name}")]);
        let names = |document, is_other_post| {
            let all = list(&["firstName", "embassy", "missing", "email"]);
            select(&all, document, is_other_post, typed).into_iter().map(|(name, _)| name).collect::<Vec<_>>()
        };
        assert_eq!(names(None, false), ["firstName", "embassy", "email"]);
        // The census decides about the post if it knows another one.
        assert_eq!(names(None, true), ["firstName", "email"]);
        assert_eq!(names(Some(PASSPORT), false), ["embassy", "email"]);
    }

    #[test]
    fn whoever_has_enrolled_already_has_values() {
        let mut user = UserRow { email: Some("ada@example.test".to_owned()), ..UserRow::default() };
        user.attributes.0.insert("empty".to_owned(), vec![" ".to_owned()]);
        user.attributes.0.insert("full".to_owned(), vec!["x".to_owned()]);
        assert_eq!(already_set(&user, &list(&["email", "empty", "none"])), None);
        assert_eq!(already_set(&user, &list(&["empty", "full"])), Some("full"));
        user.email_verified = true;
        assert_eq!(already_set(&user, &list(&["empty", "email"])), Some("email"));
    }

    #[test]
    fn an_application_makes_a_voter_usable() {
        let mut user = UserRow::default();
        let changes = Changes {
            values: vec![
                ("email".to_owned(), list(&[" Ada@Example.test "])),
                ("languages".to_owned(), list(&["en", "es"])),
            ],
            has_proven_email: true,
            accepts_terms: true,
        };
        assert_eq!(changes.email(), Some("Ada@Example.test"));
        changes.apply(&mut user, 7);
        assert_eq!(user.email.as_deref(), Some("ada@example.test"));
        assert_eq!(user.attributes.0.get("languages"), Some(&list(&["en", "es"])));
        assert!(user.enabled && user.email_verified);
        assert_eq!(profile::values(&user, "terms_and_conditions"), ["7"]);
    }

    #[test]
    fn another_post_is_one_that_the_census_denies() {
        let fields = |matches| Map::from([(POST.to_owned(), matches)]);
        assert!(post_differs(Some(&fields(false))));
        assert!(!post_differs(Some(&fields(true))) && !post_differs(Some(&Map::new())) && !post_differs(None));
    }
}
