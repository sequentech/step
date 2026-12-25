// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `reset-credential-notification`: sends the link to set another password to the channel that somebody has, and lets those
//! go on who have opened it.

use crate::{
    notice::{self, Notice, SENT},
    pace::Pace,
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Result, action_token::Purpose},
    ik_login::{Move, Turn, extend::Step},
};

pub struct ResetLink;

impl Step for ResetLink {
    fn id(&self) -> &'static str {
        "reset-credential-notification"
    }

    fn needs_user(&self) -> bool {
        true
    }

    fn start<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async {
            if let Some(user) = turn.user().cloned().filter(|_| turn.goes_on_with(&Purpose::ResetCredentials)) {
                turn.set_proven_user(user);
                return Ok(Move::Pass);
            }
            if turn.note::<bool>(SENT).is_none() {
                turn.set_note(SENT, true);
                let pace = Pace::usual();
                let result = send(turn).await;
                pace.keep().await;
                result?;
            }
            Ok(notice::page(turn, "forgotPassword.success.contact.message").into())
        })
    }
}

async fn send(turn: &mut Turn) -> Result<()> {
    let Some(user) = turn.user().filter(|user| user.enabled).cloned() else { return Ok(()) };
    if !notice::has_room(turn, &user).await? {
        notice::record(turn, &user, Some(("email_send_failed", "Too many messages"))).await;
        return Ok(());
    }
    let Some((address, seconds)) = turn.link_without_mail(Purpose::ResetCredentials).await? else { return Ok(()) };
    let message = Notice { text: "forgotPassword.sms.text", mail: None, args: [(seconds / 60).to_string(), address] };
    let failure = notice::send(turn, &user, &message).await.err();
    notice::record(turn, &user, failure.as_deref().map(|reason| ("email_send_failed", reason))).await;
    Ok(())
}
