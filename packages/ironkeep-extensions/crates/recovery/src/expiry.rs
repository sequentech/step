// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `expiry-username-password-form`: a login with a name and a password that may have an end. The name can be any attribute
//! that people know, and a realm can leave the password out, where another step asks for something else. If an earlier step
//! has found out who it is, this one asks for the password of that person only.
//!
//! Whoever fails learns nothing, as with our usual page: neither that a name does not exist, nor that a password was right
//! but is over.

use crate::{
    recaptcha::Recaptcha,
    resolver::WRONG,
    settings::{Settings, Unreadable, complain},
};
use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{
        Realm, Result,
        credential::PASSWORD,
        event::EventKind,
        lockout::{Factor, Verdict},
    },
    ik_crypto::Secret,
    ik_login::{Kind, Level, Move, Page, Turn, extend::Step, rel},
    ik_store::{Page as Rows, UserFilter, UserRow},
    ik_web::Params,
};
use std::collections::BTreeSet;

pub struct Expiry;

const ID: &str = "expiry-username-password-form";
/// Where the end of a password stands unless the realm says something else.
pub const END: &str = "sequent.read-only.expirationDate";

/// The settings with the name of another attribute for it: that of the steps here, and that of the enrollment form.
const NAMES: [&str; 2] = [NAME, "password-expiration-user-attribute"];
const NAME: &str = "passwordExpirationUserAttribute";

/// Values that differ only in upper and lower case. If there are more, nobody is meant.
const MOST: u8 = 20;

struct Rules {
    names: Vec<String>,
    end: String,
    has_password: bool,
    recaptcha: Option<Recaptcha>,
}

impl Rules {
    fn read(settings: &impl Settings) -> std::result::Result<Self, Unreadable> {
        let mut names = settings.list("usernameAttributes");
        if names.is_empty() {
            names.push("username".to_owned());
        }
        Ok(Self {
            names,
            end: end(settings),
            has_password: !settings.is_on("disablePassword"),
            recaptcha: Recaptcha::read(settings)?,
        })
    }
}

/// The attribute with the end of a password.
pub fn end(settings: &impl Settings) -> String {
    let own = settings.text(NAME).map(str::trim).filter(|name| !name.is_empty());
    own.unwrap_or(END).to_owned()
}

/// All attributes that have the end of a password in a realm. They are about one password only, so they go with it: whoever
/// sets another one has it without an end.
pub fn ends(realm: &Realm) -> Vec<String> {
    let settings = realm.authenticator_configs.iter().filter_map(|step| step.config.as_ref());
    let own = settings.flat_map(|settings| NAMES.iter().filter_map(|name| settings.get(*name)));
    let own = own.map(|name| name.trim()).filter(|name| !name.is_empty());
    let ends: BTreeSet<&str> = own.chain([END]).collect();
    ends.into_iter().map(str::to_owned).collect()
}

/// Whether the password of a user is over, at a time in seconds. An end that nobody can read has passed.
fn is_over(user: &UserRow, end: &str, now: i64) -> bool {
    let end = user.attributes.0.get(end).and_then(|values| values.first()).map(|text| text.trim());
    end.filter(|end| !end.is_empty()).is_some_and(|end| end.parse::<i64>().map_or(true, |end| now > end))
}

impl Step for Expiry {
    fn id(&self) -> &'static str {
        ID
    }

    fn checks(&self) -> &'static [&'static str] {
        &[PASSWORD]
    }

    fn method(&self) -> Option<&'static str> {
        Some("password")
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            Ok(match Rules::read(turn) {
                Ok(rules) if is_known(turn) && !rules.has_password && rules.recaptcha.is_none() => Move::Pass,
                Ok(rules) => page(turn, &rules, None).into(),
                Err(why) => broken(turn, why),
            })
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let rules = match Rules::read(turn) {
                Ok(rules) => rules,
                Err(why) => return Ok(broken(turn, why)),
            };
            let is_known = is_known(turn);
            if !is_known {
                let name: String = form.given("username").unwrap_or_default().trim().chars().take(255).collect();
                turn.set_name(Some(name.to_lowercase()));
            }
            let name = turn.name().unwrap_or_default().to_owned();
            turn.read_remember(form);
            if let Some(recaptcha) = &rules.recaptcha
                && !recaptcha.accepts(&turn.web, turn.call.ip, form).await
            {
                turn.wrong(WRONG).await;
                let page = page(turn, &rules, None).status(StatusCode::BAD_REQUEST);
                return Ok(page.message(Level::Error, turn.texts.get("recaptchaFailed", &[])).into());
            }
            if !is_known && name.is_empty() {
                turn.wrong("user_not_found").await;
                return Ok(page(turn, &rules, Some("missingUsernameMessage")).into());
            }
            if is_known && !rules.has_password {
                return Ok(Move::Pass);
            }
            let user = if is_known { turn.user().cloned() } else { find(turn, &rules.names, &name).await? };
            if !rules.has_password {
                match user.filter(|user| user.enabled) {
                    Some(user) => turn.set_user(user),
                    None => {
                        turn.wrong("user_not_found").await;
                        turn.be_nobody();
                    }
                }
                return Ok(Move::Pass);
            }
            let password = Secret::new(form.given("password").unwrap_or_default());
            let wrong = if is_known { "invalidPasswordMessage" } else { "invalidUserMessage" };
            // What people have typed may be an attribute, and the directory of a user knows only the name.
            let known = user.as_ref().map_or(name, |user| user.username.clone());
            let now = turn.web.clock.now();
            let error = match user.as_ref().filter(|user| !password.is_empty() && is_over(user, &rules.end, now)) {
                Some(user) => Some(fail(turn, user, &password).await?),
                None => turn.compare_password(user.clone(), &known, &password).await?,
            };
            if let Some(error) = error {
                let event = turn.event(EventKind::Login).error(error);
                let event = if let Some(user) = &user { event.user(&user.id) } else { event };
                turn.web.record(&turn.realm, event).await;
                return Ok(page(turn, &rules, Some(wrong)).into());
            }
            Ok(Move::Pass)
        })
    }
}

/// Whether an earlier step has asked who it is, even if there is no such user.
fn is_known(turn: &Turn) -> bool {
    turn.user().is_some() || turn.is_for_nobody()
}

/// Counts a failure of somebody whose password is over, and says for the event what it was. It counts like any other wrong
/// password, and takes the same time, or people could tell the difference.
async fn fail(turn: &mut Turn, user: &UserRow, password: &Secret) -> Result<&'static str> {
    let mut is_right = false;
    let compare = async {
        is_right = turn.web.compare_password_uncounted(&turn.realm, user, password).await?;
        Ok(false)
    };
    let verdict = turn.web.attempt(&turn.realm, user, Factor::First, turn.call.ip, compare).await?;
    if matches!(verdict, Verdict::Locked | Verdict::Out) {
        turn.web.compare_with_nobody(&turn.realm, password).await?;
    }
    if is_right {
        turn.detail("reason", "expired_password");
    }
    Ok(verdict.event_error(WRONG).unwrap_or(WRONG))
}

/// The user with this name, or with this value in one of the attributes, in their order. A value that several have is
/// nobody's.
async fn find(turn: &Turn, attributes: &[String], name: &str) -> Result<Option<UserRow>> {
    for attribute in attributes {
        let user = if attribute.eq_ignore_ascii_case("username") {
            let user = turn.web.seek_user(&turn.realm, name).await?;
            user.filter(|user| user.username == name)
        } else if attribute.eq_ignore_ascii_case("email") {
            if !name.contains('@') {
                continue;
            }
            turn.web.store.get().await?.user_by_email(&turn.realm.id, name).await?
        } else if name.contains('\0') {
            continue;
        } else {
            let attributes = vec![(attribute.clone(), name.to_owned())];
            let filter = UserFilter { attributes, people: true, ..UserFilter::default() };
            let rows = Rows::new(0, i64::from(MOST));
            let mut users = turn.web.store.get().await?.users(&turn.realm.id, &filter, rows).await?;
            let is_cut = users.len() >= usize::from(MOST);
            // The filter takes upper and lower case for the same. Whoever logs in has to have this very value.
            users.retain(|user| user.attributes.0.get(attribute).is_some_and(|own| own.iter().any(|own| own == name)));
            if is_cut || users.len() > 1 {
                tracing::warn!(realm = turn.realm.name, attribute, "several people have the same value to log in with");
                return Ok(None);
            }
            users.pop()
        };
        if let Some(user) = user.filter(|user| user.service_client.is_none()) {
            return Ok(Some(user));
        }
    }
    Ok(None)
}

fn page(turn: &Turn, rules: &Rules, wrong: Option<&str>) -> Page {
    let kind = if rules.has_password { Kind::UsernamePassword } else { Kind::Username };
    let wrong = wrong.map(|key| turn.texts.get(key, &[]).into_owned());
    let page =
        if is_known(turn) { without_name(turn.login_page(kind, None), wrong) } else { turn.login_page(kind, wrong) };
    match &rules.recaptcha {
        Some(recaptcha) => recaptcha.dress(page, turn),
        None => page,
    }
}

/// The page for somebody whose name is known: nothing on it leads to another account.
fn without_name(mut page: Page, wrong: Option<String>) -> Page {
    if page.kind == Kind::UsernamePassword {
        page.kind = Kind::Password;
    }
    page.providers.clear();
    page.links.retain(|link| link.rel != rel::REGISTER);
    if let Some(form) = &mut page.form {
        form.fields.retain(|field| field.name != "username");
        if let Some(password) = form.fields.iter_mut().find(|field| field.name == "password") {
            (password.autofocus, password.error) = (true, wrong);
        }
    }
    page
}

fn broken(turn: &Turn, why: Unreadable) -> Move {
    complain(&turn.realm, ID, why);
    turn.refuse("invalid_config", StatusCode::INTERNAL_SERVER_ERROR, "internalServerError", &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::tests::table;

    #[test]
    fn passwords_end() {
        let user = |end: Option<&str>| {
            let mut user = UserRow::default();
            if let Some(end) = end {
                user.attributes.0.insert(END.to_owned(), vec![end.to_owned()]);
            }
            user
        };
        for (end, wanted) in [
            (None, false),
            (Some(""), false),
            (Some("100"), false),
            (Some("99"), true),
            (Some("101"), false),
            (Some("soon"), true),
        ] {
            assert_eq!(is_over(&user(end), END, 100), wanted, "{end:?}");
        }
        assert_eq!(end(&table(&[])), END);
        assert_eq!(end(&table(&[("passwordExpirationUserAttribute", "until")])), "until");
    }
}
