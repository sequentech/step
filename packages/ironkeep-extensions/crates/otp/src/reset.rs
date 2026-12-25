// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `reset-message-otp` and `reset-otp-sequent`: take credentials away in the flow for forgotten ones, so that the user sets
//! up new ones.

use crate::credential;
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Result, credential::OTP},
    ik_login::{Move, Turn, extend::Step},
};

/// Removes all credentials of a type.
pub(crate) struct Reset {
    id: &'static str,
    kind: &'static str,
}

pub(crate) const MESSAGE_OTP: Reset = Reset { id: "reset-message-otp", kind: credential::TYPE };
pub(crate) const ALL_OTP: Reset = Reset { id: "reset-otp-sequent", kind: OTP };

impl Step for Reset {
    fn id(&self) -> &'static str {
        self.id
    }

    fn needs_user(&self) -> bool {
        true
    }

    fn is_silent(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            // Whoever only knows a name must not take the second factor of somebody away.
            let Some(user) = turn.user().filter(|_| turn.is_proven()).map(|user| user.id.clone()) else {
                return Ok(Move::Skip);
            };
            let is_meant = |row: &ironkeep::ik_store::CredentialRow| row.kind == self.kind;
            let removed = turn.web.remove_credentials(&turn.realm.id, &user, is_meant).await?;
            turn.forget_credentials();
            tracing::debug!(
                realm = turn.realm.name,
                user,
                step = self.id,
                count = removed.len(),
                "credentials removed"
            );
            Ok(Move::Pass)
        })
    }
}
