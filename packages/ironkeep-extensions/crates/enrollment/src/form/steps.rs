// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The steps of a login around the form: one that leads there, and one after which there is nothing left to do.

use super::finish;
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Realm, Result},
    ik_login::{Move, Turn, extend::Step},
};

/// `redirect-to-register`: whoever wants to log in has to register first. What the client has said about them goes along.
#[derive(Debug)]
pub struct RedirectToRegister;

impl Step for RedirectToRegister {
    fn id(&self) -> &'static str {
        "redirect-to-register"
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn is_ready(&self, _: &Realm) -> bool {
        false
    }

    fn start<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async { Ok(Move::Go("login-actions/registration".into())) })
    }
}

/// `show-finish-and-restart-flow`: tells somebody that they are known already. The only way on is another login.
#[derive(Debug)]
pub struct ShowFinish;

impl Step for ShowFinish {
    fn id(&self) -> &'static str {
        "show-finish-and-restart-flow"
    }

    fn is_ready(&self, _: &Realm) -> bool {
        false
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async { Ok(finish::known_already(&turn.texts).into()) })
    }
}
