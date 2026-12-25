// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What people get who have forgotten their password, and what everybody sees then. That is the same whether somebody
//! exists, how somebody is reached, and whether that worked. Only the events tell.

use ironkeep::{
    ik_core::{Result, event::EventKind},
    ik_login::{Course, Level, Move, Turn},
    ik_store::UserRow,
};
use sequent_common::names::user::MOBILE_NUMBER;
use sequent_messaging::{
    Channel, Courier, Notice, NoticeTo, Ours, Post,
    notice::Route,
    post::record,
    voter::{VoterChannel, first},
};

const TRIES: &str = "sequent-recovery";
/// So many messages somebody gets within a while, whoever asks for them. Milliseconds.
const MOST: i64 = 5;
const WINDOW: i64 = 15 * 60 * 1000;
/// The error of the event for whatever was not sent, by any channel.
pub const NOT_SENT: &str = "email_send_failed";

/// How this server sends if no other one does it: to the one channel that somebody has.
fn ours(user: &UserRow) -> Ours {
    Ours {
        courier: Courier::Chosen,
        email: user.email.clone(),
        number: first(&user.attributes.0, MOBILE_NUMBER).map(str::to_owned),
    }
}

/// Whether the message is a mail that this server sends itself.
pub fn is_our_mail(turn: &Turn, user: &UserRow) -> bool {
    let route = NoticeTo::of_user(Some(user)).route(Post::of(turn).sender(), ours(user));
    matches!(route, Route::Ours(_)) && VoterChannel::of(user).is_some_and(|own| own.channel == Channel::Email)
}

/// Sends to the one channel that somebody has, and never to another one instead. The error is for the events.
pub async fn send(turn: &Turn, user: &UserRow, notice: &Notice) -> std::result::Result<(), String> {
    let post = Post::of(turn);
    let outcome = post.send_notice(&NoticeTo::of_user(Some(user)), ours(user), notice, None).await;
    let outcome = outcome.map_err(|error| {
        tracing::warn!(realm = turn.realm.name, user = user.id, key = notice.key, %error, "a notice was not sent");
        error.to_string()
    })?;
    record(turn, EventKind::SendResetPassword, &outcome.sent).await;
    if outcome.is_on_its_way() { Ok(()) } else { Err(outcome.failure().to_owned()) }
}

/// Whether somebody may get one more message now. This counts it.
pub async fn has_room(turn: &Turn, user: &UserRow) -> Result<bool> {
    let now = turn.web.clock.millis();
    let conn = turn.web.store.get().await?;
    Ok(conn.count(&turn.realm.id, TRIES, &user.id, now, now.saturating_add(WINDOW)).await? <= MOST)
}

/// Writes down what became of a message: the event `SEND_RESET_PASSWORD`.
pub async fn note(turn: &Turn, user: &UserRow, failure: Option<(&str, &str)>) {
    let event = turn.event(EventKind::SendResetPassword).user(&user.id);
    let event = match failure {
        Some((error, reason)) => event.error(error).detail("reason", reason),
        None => event,
    };
    turn.web.record(&turn.realm, event).await;
}

/// Back to the login, which says that something is on its way if there is an account. Whoever has got a password can type it
/// there at once.
pub fn back_to_login(turn: &mut Turn, text: &str) -> Move {
    let text = turn.texts.get(text, &[]).into_owned();
    turn.say(Level::Success, text);
    Move::Over(Course::Login)
}
