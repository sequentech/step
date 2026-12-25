// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `mfa-method-selector`: whoever has no second factor chooses which one to set up.

use crate::credential;
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        Result,
        credential::{OTP, PASSKEY},
    },
    ik_login::{Button, Kind, Level, Move, Page, Turn, Weight, extend::Action},
    ik_web::Params,
};

pub(crate) struct Selector;

/// The field with the choice.
const CHOICE: &str = "requiredActionName";
/// The credentials that count as a second factor, and the actions that set them up, in the order of the page.
const FACTORS: [&str; 3] = [OTP, credential::TYPE, PASSKEY];
/// What nobody can pass on by mistake comes first.
const SETUPS: [&str; 5] =
    ["webauthn-register-passwordless", "CONFIGURE_TOTP", "message-otp-ra", "email-otp-ra", "mobile-otp-ra"];

async fn has_factor(turn: &mut Turn) -> Result<bool> {
    Ok(turn.credentials().await?.iter().any(|row| FACTORS.contains(&row.kind.as_str())))
}

/// What this realm offers. Nothing else can be chosen: an action that nobody can do would be passed over, and the login
/// would be complete with the password alone.
fn offered(turn: &Turn) -> Vec<&'static str> {
    SETUPS.into_iter().filter(|alias| turn.can_do(alias)).collect()
}

/// The name of a way and what it is, as `Passkey. Setup a Passkey on this device.`: whoever has never heard of it has to
/// choose too.
fn label(turn: &Turn, alias: &str) -> String {
    let text = |part: &str| turn.texts.optional(&format!("requiredAction.{alias}{part}"), &[]);
    let name = text(".label").or_else(|| text("")).unwrap_or(alias.into());
    match text(".description") {
        Some(help) => format!("{name}. {help}"),
        None => name.into_owned(),
    }
}

fn page(turn: &Turn, wrong: Option<&str>) -> Page {
    let texts = &turn.texts;
    let button = |alias: &'static str| Button::new(Weight::Secondary, label(turn, alias)).named(CHOICE, alias);
    let buttons = offered(turn).into_iter().map(button).collect();
    let page = Page::new(Kind::Info, texts.get("selector2FATitle", &[])).text(texts.get("selector2FAText", &[]));
    let page = page.form(Vec::new(), buttons);
    match wrong {
        Some(key) => page.message(Level::Error, texts.get(key, &[])),
        None => page,
    }
}

impl Action for Selector {
    fn alias(&self) -> &'static str {
        "mfa-method-selector"
    }

    fn is_due<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async {
            let Some(user) = turn.user() else { return Ok(false) };
            let is_pending =
                |alias: &&str| user.required_actions.iter().any(|own| own == alias) || turn.is_demanded(alias);
            if SETUPS.iter().any(is_pending) || crate::trustee::is_verified(turn).await? {
                return Ok(false);
            }
            Ok(!has_factor(turn).await?)
        })
    }

    fn changes_proofs<'a>(&'a self, _: &'a Turn) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Ok(true) })
    }

    fn start<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async { Ok(if has_factor(turn).await? { Move::Pass } else { page(turn, None).into() }) })
    }

    fn answer<'a>(&'a self, turn: &'a mut Turn, _: Option<&'a str>, form: &'a Params) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            let chosen = form.get(CHOICE).unwrap_or_default();
            match offered(turn).into_iter().find(|alias| *alias == chosen) {
                Some(alias) => {
                    turn.demand(alias);
                    Ok(Move::Pass)
                }
                None => Ok(page(turn, Some("selector2FAInvalidChoice")).into()),
            }
        })
    }
}
