// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Manual verification: somebody of the staff has checked who a voter is, and asks for a link that they hand over. Whoever
//! opens it is that voter, chooses a password and is logged in.
//!
//! Two sides decide. This server says who may manage the users of the realm. The platform says whether this voter was
//! verified, once when the link is made and once more when it is used.

mod address;
mod endpoint;
mod link;
mod platform;
mod staff;

pub(crate) use endpoint::router;
pub(crate) use link::Link;
pub use platform::Platform;

use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Realm, Result},
    ik_login::{Move, Turn, extend::Step},
};

/// The application of the voters.
const CLIENT: &str = "voting-portal";

/// `manual-verification-config`: no step at all, only the place where administrators find the settings of the links. If a
/// login needs it, nobody gets past it.
pub(crate) struct Config;

/// Its name in flows.
const CONFIG: &str = "manual-verification-config";

impl Step for Config {
    fn id(&self) -> &'static str {
        CONFIG
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn is_ready(&self, _: &Realm) -> bool {
        false
    }

    fn start<'a>(&'a self, _: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async { Ok(Move::Skip) })
    }
}
