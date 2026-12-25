// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `forgot-password-choose-user`: asks for the name and the mail address of whoever has forgotten the password. Both have to
//! belong together. If they do not, everything goes on as for somebody whose message is on its way.

use crate::{
    notice::SENT,
    recaptcha::Recaptcha,
    settings::{Unreadable, complain},
};
use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{Result, event::EventKind},
    ik_crypto::digest::ct_eq,
    ik_login::{Button, Field, FieldKind, Href, Kind, Level, Move, Page, Turn, extend::Step, rel},
    ik_store::UserRow,
    ik_web::Params,
};

pub struct ChooseUser;

const ID: &str = "forgot-password-choose-user";
/// The address as it was typed, for the page that comes back.
const ADDRESS: &str = "address of a forgotten password";
/// Characters of a name or an address.
const LONGEST: usize = 255;

impl Step for ChooseUser {
    fn id(&self) -> &'static str {
        ID
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            // Whoever follows a link, or has said who it is before.
            if turn.user().is_some() || turn.is_for_nobody() {
                return Ok(Move::Pass);
            }
            Ok(match Recaptcha::read(turn) {
                Ok(recaptcha) => ask(turn, recaptcha.as_ref(), Wrong::Nothing).into(),
                Err(why) => broken(turn, why),
            })
        })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let recaptcha = match Recaptcha::read(turn) {
                Ok(recaptcha) => recaptcha,
                Err(why) => return Ok(broken(turn, why)),
            };
            let read =
                |name: &str| -> String { form.given(name).unwrap_or_default().trim().chars().take(LONGEST).collect() };
            let (name, address) = (read("username"), read("email"));
            // Whoever asks again wants another message.
            turn.remove_note(SENT);
            turn.set_name(Some(name.clone()));
            turn.set_note(ADDRESS, &address);
            if let Some(recaptcha) = &recaptcha
                && !recaptcha.accepts(&turn.web, turn.call.ip, form).await
            {
                note(turn, "invalid_user_credentials").await;
                return Ok(ask(turn, Some(recaptcha), Wrong::Captcha).into());
            }
            if name.is_empty() {
                note(turn, "username_missing").await;
                return Ok(ask(turn, recaptcha.as_ref(), Wrong::Name).into());
            }
            if address.is_empty() {
                note(turn, "invalid_user_credentials").await;
                return Ok(ask(turn, recaptcha.as_ref(), Wrong::Address).into());
            }
            let user = {
                let found = turn.web.seek_user(&turn.realm, &name).await?;
                // An address in place of the name is not the name.
                found.filter(|user| user.service_client.is_none() && user.username == name.to_lowercase())
            };
            match user.filter(|user| has_address(user, &address)) {
                Some(user) if user.enabled => turn.set_user(user),
                other => {
                    note(turn, if other.is_some() { "user_disabled" } else { "user_not_found" }).await;
                    turn.be_nobody();
                }
            }
            Ok(Move::Pass)
        })
    }
}

fn has_address(user: &UserRow, address: &str) -> bool {
    // The time does not tell how much of an address is right.
    user.email.as_ref().is_some_and(|own| ct_eq(own.to_lowercase().as_bytes(), address.to_lowercase().as_bytes()))
}

fn broken(turn: &Turn, why: Unreadable) -> Move {
    complain(&turn.realm, ID, why);
    turn.refuse("invalid_config", StatusCode::INTERNAL_SERVER_ERROR, "internalServerError", &[])
}

async fn note(turn: &Turn, error: &str) {
    turn.web.record(&turn.realm, turn.event(EventKind::ResetPassword).error(error)).await;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrong {
    Nothing,
    Name,
    Address,
    Captcha,
}

fn ask(turn: &Turn, recaptcha: Option<&Recaptcha>, wrong: Wrong) -> Page {
    let texts = &turn.texts;
    let error = |is_wrong: bool, key: &str| is_wrong.then(|| texts.get(key, &[]).into_owned());
    let name = Field::text("username", texts.get("username", &[])).autocomplete("username").required();
    let name = name.autofocus().value(turn.name()).error(error(wrong == Wrong::Name, "missingUsernameMessage"));
    let address = Field::new("email", FieldKind::Email, texts.get("email", &[])).autocomplete("email").required();
    let address = address.value(turn.note::<String>(ADDRESS).filter(|address| !address.is_empty()));
    let address = address.error(error(wrong == Wrong::Address, "missingEmailMessage"));
    let button = Button::primary(texts.get("doSubmit", &[]));
    let mut page = Page::new(Kind::ForgotPassword, texts.get("emailForgotTitle", &[]))
        .text(texts.get("emailInstructionUsername", &[]))
        .form(vec![name.max_length(255), address.max_length(255)], vec![button])
        .link(rel::LOGIN, texts.get("backToLogin", &[]), Href::here("login-actions/authenticate"));
    if wrong == Wrong::Captcha {
        page = page.message(Level::Error, texts.get("recaptchaFailed", &[]));
    }
    if wrong != Wrong::Nothing {
        page = page.status(StatusCode::BAD_REQUEST);
    }
    match recaptcha {
        Some(recaptcha) => recaptcha.dress(page, turn),
        None => page,
    }
}
