// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `expiry-username-password-form`: a login with a name and a password that may have an end. The name can be any attribute
//! that people know, and a realm can leave the password out, where another step asks for something else.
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
    ik_core::{Result, credential::PASSWORD, event::EventKind, lockout::Factor},
    ik_crypto::Secret,
    ik_login::{Kind, Level, Move, Page, Turn, extend::Step},
    ik_store::{Page as Rows, UserFilter, UserRow},
    ik_web::Params,
};

pub struct Expiry;

const ID: &str = "expiry-username-password-form";
/// Where the end of a password stands unless the realm says something else.
pub const END: &str = "sequent.read-only.expirationDate";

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
    let own = settings.text("passwordExpirationUserAttribute").map(str::trim).filter(|name| !name.is_empty());
    own.unwrap_or(END).to_owned()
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
            let name: String = form.given("username").unwrap_or_default().trim().chars().take(255).collect();
            let name = name.to_lowercase();
            turn.set_name(Some(name.clone()));
            turn.read_remember(form);
            if let Some(recaptcha) = &rules.recaptcha
                && !recaptcha.accepts(&turn.web, turn.call.ip, form).await
            {
                turn.wrong(WRONG).await;
                let page = page(turn, &rules, None).status(StatusCode::BAD_REQUEST);
                return Ok(page.message(Level::Error, turn.texts.get("recaptchaFailed", &[])).into());
            }
            if name.is_empty() {
                turn.wrong("user_not_found").await;
                return Ok(page(turn, &rules, Some("missingUsernameMessage")).into());
            }
            let user = find(turn, &rules.names, &name).await?;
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
            // What people have typed may be an attribute, and the directory of a user knows only the name.
            let known = user.as_ref().map_or(name, |user| user.username.clone());
            if let Some(error) = turn.compare_password(user.clone(), &known, &password).await? {
                let event = turn.event(EventKind::Login).error(error);
                let event = if let Some(user) = &user { event.user(&user.id) } else { event };
                turn.web.record(&turn.realm, event).await;
                return Ok(page(turn, &rules, Some("invalidUserMessage")).into());
            }
            let Some(user) = turn.user().cloned() else { return Ok(broken(turn, Unreadable("user"))) };
            if is_over(&user, &rules.end, turn.web.clock.now()) {
                turn.detail("reason", "expired_password");
                turn.wrong(WRONG).await;
                // As any other wrong password: the failures would tell the difference.
                turn.web.attempt(&turn.realm, &user, Factor::First, turn.call.ip, async { Ok(false) }).await?;
                turn.forget_user();
                return Ok(page(turn, &rules, Some("invalidUserMessage")).into());
            }
            Ok(Move::Pass)
        })
    }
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
    let page = turn.login_page(kind, wrong.map(|key| turn.texts.get(key, &[]).into_owned()));
    match &rules.recaptcha {
        Some(recaptcha) => recaptcha.dress(page, turn),
        None => page,
    }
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
