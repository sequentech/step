// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `reset-credential-notification`: sends the link to set another password to the channel that somebody has, and lets those
//! go on who have opened it.

use crate::{
    notice::{self, NOT_SENT},
    pace::Pace,
};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Result, action_token::Purpose, event::EventKind},
    ik_login::{Move, Turn, extend::Step},
};
use sequent_messaging::{Mail, Notice};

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
            let pace = Pace::usual();
            let result = send(turn).await;
            pace.keep().await;
            result?;
            Ok(notice::back_to_login(turn, "forgotPassword.success.contact.message"))
        })
    }
}

async fn send(turn: &mut Turn) -> Result<()> {
    // The login waits for a link in all cases, whether one is sent or not: the addresses of the next page tell whether it
    // does.
    let link = turn.link_without_mail(Purpose::ResetCredentials).await?;
    let Some(user) = turn.user().filter(|user| user.enabled).cloned() else { return Ok(()) };
    if !notice::has_room(turn, &user).await? {
        notice::note(turn, &user, Some((NOT_SENT, "Too many messages"))).await;
        return Ok(());
    }
    if notice::is_our_mail(turn, &user) {
        // Its error is in the events. Whoever asks sees the same as always.
        if turn.without_mails(EventKind::SendResetPassword).await.is_none() {
            turn.send_link(Purpose::ResetCredentials, EventKind::SendResetPassword).await?;
        }
        return Ok(());
    }
    let Some((address, seconds)) = link else { return Ok(()) };
    let minutes = (seconds / 60).to_string();
    let args = [minutes.as_str(), address.as_str()];
    let key = "forgotPassword.sms.text";
    let mail = Mail::new(&turn.texts, ("emailForgotTitle", &[]), key, key, &args);
    let message = Notice { key: key.to_owned(), args: args.map(str::to_owned).to_vec(), sms_args: None, mail };
    let failure = notice::send(turn, &user, &message).await.err();
    notice::note(turn, &user, failure.as_deref().map(|reason| (NOT_SENT, reason))).await;
    Ok(())
}
