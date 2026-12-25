// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `multi-attribute-password-form` and `multi-attribute-password-direct`: a login with some attributes and a secret instead
//! of a name and a password, on a page and at the token endpoint. Who that is and what counts as a failure is up to the
//! [resolver](crate::resolver).

use crate::{
    dates,
    resolver::{self, Failure, Rules, WRONG},
    settings::{Settings, Unreadable, complain},
};
use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{Result, credential::PASSWORD, event::EventKind, profile::By},
    ik_crypto::Secret,
    ik_login::{Field, FieldKind, Kind, Level, Move, Page, Turn, extend::Step, field_of},
    ik_web::Params,
};
use std::collections::BTreeMap;

/// The page.
pub struct Form;
/// The same for programs, such as the one that answers phone calls. It has the settings that tell that one what to ask for.
pub struct Direct;

const FORM: &str = "multi-attribute-password-form";
const DIRECT: &str = "multi-attribute-password-direct";
/// The order of dates in profiles, and in what browsers send.
const USUAL_ORDER: &str = "YYYY-MM-DD";

/// The settings of the page.
struct Questions {
    rules: Rules,
    attributes: Vec<String>,
    /// Whether people may leave out what the profile does not require.
    has_optional: bool,
    logs_out: bool,
}

impl Questions {
    fn read(settings: &impl Settings) -> std::result::Result<Self, Unreadable> {
        let attributes = settings.list("matchAttributes");
        if attributes.is_empty() {
            return Err(Unreadable("matchAttributes"));
        }
        Ok(Self {
            rules: Rules::read(settings)?,
            attributes,
            has_optional: settings.is_on("honorUserProfileRequired"),
            logs_out: settings
                .choice("existingUserSessionPolicy", &[("KEEP", false), ("TERMINATE_BEFORE_LOGIN", true)])?,
        })
    }
}

impl Step for Form {
    fn id(&self) -> &'static str {
        FORM
    }

    fn checks(&self) -> &'static [&'static str] {
        &[PASSWORD]
    }

    fn method(&self) -> Option<&'static str> {
        Some("password")
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let questions = match Questions::read(turn) {
                Ok(questions) => questions,
                Err(why) => return Ok(broken(turn, FORM, why)),
            };
            if questions.logs_out {
                turn.log_browser_out().await?;
            }
            Ok(page(turn, &questions, None).into())
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let questions = match Questions::read(turn) {
                Ok(questions) => questions,
                Err(why) => return Ok(broken(turn, FORM, why)),
            };
            turn.read_remember(form);
            // Whoever an earlier answer was about, this one is about somebody else until it has proven who.
            turn.forget_user();
            turn.set_name(None);
            let values = typed(turn, &questions.attributes, form);
            let asked = asked(&questions.attributes, &values, |name| is_optional(turn, &questions, name));
            let secret = Secret::new(form.given("password").unwrap_or_default());
            match resolver::resolve(turn, FORM, &questions.rules, &asked, &values, &secret).await? {
                Ok(()) => Ok(Move::Pass),
                Err(failure) => {
                    note(turn, failure).await;
                    turn.forget_user();
                    turn.set_name(None);
                    Ok(page(turn, &questions, Some(form)).into())
                }
            }
        })
    }
}

/// Nobody can log in with a step that is not set up. What is wrong is for administrators, who have the log.
fn broken(turn: &Turn, step: &str, why: Unreadable) -> Move {
    complain(&turn.realm, step, why);
    turn.refuse("invalid_config", StatusCode::INTERNAL_SERVER_ERROR, "internalServerError", &[])
}

async fn note(turn: &Turn, failure: Failure) {
    let mut event = turn.event(EventKind::Login).error(failure.error);
    if let Some(user) = failure.user {
        event = event.user(&user.id);
    }
    turn.web.record(&turn.realm, event).await;
}

fn is_optional(turn: &Turn, questions: &Questions, name: &str) -> bool {
    questions.has_optional
        && turn
            .realm
            .profile
            .attribute(name)
            .is_some_and(|attribute| !attribute.is_required(&turn.realm.settings, By::User, None))
}

/// What people have to be found by. If they have left out everything that they may, that is all of it again: nobody is
/// found by nothing.
fn asked(all: &[String], values: &BTreeMap<String, String>, is_optional: impl Fn(&str) -> bool) -> Vec<String> {
    let has_value = |name: &String| values.get(name).is_some_and(|value| !value.trim().is_empty());
    let kept: Vec<_> = all.iter().filter(|name| has_value(name) || !is_optional(name)).cloned().collect();
    if kept.is_empty() { all.to_vec() } else { kept }
}

fn typed(turn: &Turn, attributes: &[String], form: &Params) -> BTreeMap<String, String> {
    let value = |name: &String| {
        let value = form.given(name)?;
        let is_date = question(turn, name).kind == FieldKind::Date;
        Some((name.clone(), if is_date { dates::canonical(value, USUAL_ORDER) } else { value.to_owned() }))
    };
    attributes.iter().filter_map(value).collect()
}

/// The field for an attribute.
fn question(turn: &Turn, name: &str) -> Field {
    let Some(attribute) = turn.realm.profile.attribute(name) else {
        return Field::text(name.to_owned(), turn.texts.get(name, &[]));
    };
    let mut field = field_of(&turn.texts, attribute);
    if field.kind == FieldKind::List {
        // One of the values is enough.
        field.kind = if field.options.is_empty() { FieldKind::Text } else { FieldKind::Select };
    }
    field
}

/// The page of a login with a name, with other questions in place of the name. It says that something was wrong, and not
/// what. `again` is an answer that comes back, without the secret.
fn page(turn: &Turn, questions: &Questions, again: Option<&Params>) -> Page {
    let mut page = turn.login_page(Kind::UsernamePassword, None);
    if again.is_some() {
        page = page.message(Level::Error, turn.texts.get("invalidCredentialsMessage", &[]));
    }
    let Some(form) = &mut page.form else { return page };
    let others = std::mem::take(&mut form.fields).into_iter().filter(|field| field.name != "username");
    let fields = questions.attributes.iter().enumerate().map(|(index, name)| Field {
        autofocus: index == 0,
        required: !is_optional(turn, questions, name),
        value: again.and_then(|form| form.given(name)).map(|value| value.chars().take(255).collect()),
        ..question(turn, name)
    });
    form.fields = fields.chain(others.map(|field| Field { autofocus: false, ..field })).collect();
    page
}

/// What a program sends: the names of the parameters are those of the attributes.
#[derive(Debug, PartialEq, Eq)]
struct Sent {
    /// With the order of the digits, for dates.
    attributes: Vec<(String, Option<String>)>,
    secret: String,
}

impl Sent {
    fn read(settings: &impl Settings) -> std::result::Result<Self, Unreadable> {
        let (names, kinds) = (settings.list("maps_to"), settings.list("kind"));
        if names.is_empty() || names.len() != kinds.len() {
            return Err(Unreadable("maps_to"));
        }
        let is_secret = |kind: &String| kind.eq_ignore_ascii_case("secret");
        let mut secrets = names.iter().zip(&kinds).filter(|(_, kind)| is_secret(kind)).map(|(name, _)| name.clone());
        let (Some(secret), None) = (secrets.next(), secrets.next()) else { return Err(Unreadable("kind")) };
        let mut orders = settings.columns("date_format").into_iter();
        let mut order = || orders.next().filter(|order| !order.is_empty());
        let others = names.iter().zip(&kinds).filter(|(_, kind)| !is_secret(kind));
        let attributes: Vec<_> = others.map(|(name, _)| (name.clone(), order())).collect();
        if attributes.is_empty() {
            return Err(Unreadable("kind"));
        }
        Ok(Self { attributes, secret })
    }

    fn values(&self, params: &Params) -> BTreeMap<String, String> {
        let value = |(name, order): &(String, Option<String>)| {
            let value = params.given(name)?;
            let value = order.as_ref().map_or_else(|| value.to_owned(), |order| dates::canonical(value, order));
            Some((name.clone(), value))
        };
        self.attributes.iter().filter_map(value).collect()
    }
}

impl Step for Direct {
    fn id(&self) -> &'static str {
        DIRECT
    }

    fn checks(&self) -> &'static [&'static str] {
        &[PASSWORD]
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            turn.forget_user();
            turn.set_name(None);
            let wrong = |turn: &Turn, error| turn.refuse(error, StatusCode::BAD_REQUEST, "invalidUserMessage", &[]);
            let Some(params) = turn.params().cloned() else {
                complain(&turn.realm, DIRECT, "it is for logins without pages");
                return Ok(wrong(turn, WRONG));
            };
            let (sent, rules) = match Sent::read(turn).and_then(|sent| Ok((sent, Rules::read(turn)?))) {
                Ok(settings) => settings,
                Err(why) => {
                    complain(&turn.realm, DIRECT, why);
                    let failure = resolver::refuse(turn, &Secret::new("")).await?;
                    return Ok(wrong(turn, failure.error));
                }
            };
            let asked: Vec<_> = sent.attributes.iter().map(|(name, _)| name.clone()).collect();
            let secret = Secret::new(params.given(&sent.secret).unwrap_or_default());
            let found = resolver::resolve(turn, DIRECT, &rules, &asked, &sent.values(&params), &secret).await?;
            Ok(match found {
                Ok(()) => Move::Pass,
                Err(failure) => {
                    // For the event. The login ends here.
                    if let Some(user) = failure.user {
                        turn.set_user(*user);
                    }
                    wrong(turn, failure.error)
                }
            })
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::settings::tests::table;

    #[test]
    fn optional_attributes_can_be_left_out() {
        let all = ["badge".to_owned(), "born".to_owned()];
        let typed = |values: &[(&str, &str)]| -> BTreeMap<String, String> {
            values.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
        };
        let born = |name: &str| name == "born";
        assert_eq!(asked(&all, &typed(&[("badge", "1"), ("born", " ")]), born), ["badge"]);
        assert_eq!(asked(&all, &typed(&[("badge", "1"), ("born", "2")]), born), all);
        assert_eq!(asked(&all, &typed(&[("born", "2")]), born), all, "whatever is required stays");
        assert_eq!(asked(&all, &typed(&[]), |_| true), all, "nobody is found by nothing");
    }

    #[test]
    fn programs_are_told_apart_by_settings() {
        let settings = [("maps_to", "born##badge##password"), ("kind", "identifier##identifier##SECRET")];
        let sent = Sent::read(&table(&[settings[0], settings[1], ("date_format", "DDMMYYYY## ")])).unwrap();
        let wanted = Sent {
            attributes: vec![("born".to_owned(), Some("DDMMYYYY".to_owned())), ("badge".to_owned(), None)],
            secret: "password".to_owned(),
        };
        assert_eq!(sent, wanted);
        let params = Params::parse("born=17051990&badge=17051990&password=1").unwrap();
        let values = sent.values(&params);
        assert_eq!(values.get("born").map(String::as_str), Some("1990-05-17"));
        assert_eq!(values.get("badge").map(String::as_str), Some("17051990"));
        for (names, kinds, wrong) in [
            ("", "", "maps_to"),
            ("a##b", "identifier", "maps_to"),
            ("a##b", "identifier##identifier", "kind"),
            ("a##b", "secret##secret", "kind"),
            ("a", "secret", "kind"),
        ] {
            assert_eq!(Sent::read(&table(&[("maps_to", names), ("kind", kinds)])), Err(Unreadable(wrong)), "{kinds}");
        }
    }
}
