// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What people get who have forgotten their password, and the page that everybody sees then. The page is the same whether
//! somebody exists, how somebody is reached, and whether that worked. Only the events tell.

use ironkeep::{
    ik_core::{Result, event::EventKind},
    ik_login::{Href, Kind, Level, Page, Turn, rel},
    ik_store::UserRow,
};

/// Notes that this login has sent something: to load the page again must not do it once more.
pub const SENT: &str = "message about a forgotten password";
const TRIES: &str = "sequent-recovery";
/// So many messages somebody gets within a while, whoever asks for them. Milliseconds.
const MOST: i64 = 5;
const WINDOW: i64 = 15 * 60 * 1000;

/// A message in the forms that the channels want. The texts are named by their keys.
#[derive(Clone, Debug)]
pub struct Notice {
    pub text: &'static str,
    /// Subject, HTML and plain text.
    pub mail: Option<[&'static str; 3]>,
    /// For all but the subject, which gets the first one only.
    pub args: [String; 2],
}

/// Sends to the one channel that somebody has, and never to another one instead. The error is for the events.
pub async fn send(turn: &Turn, user: &UserRow, notice: &Notice) -> std::result::Result<(), String> {
    let _ = (&notice.args, notice.mail);
    tracing::warn!(realm = turn.realm.name, user = user.id, text = notice.text, "nothing here sends messages yet");
    Err("No sender delivers the channel".to_owned())
}

/// Whether somebody may get one more message now. This counts it.
pub async fn has_room(turn: &Turn, user: &UserRow) -> Result<bool> {
    let now = turn.web.clock.millis();
    let conn = turn.web.store.get().await?;
    Ok(conn.count(&turn.realm.id, TRIES, &user.id, now, now.saturating_add(WINDOW)).await? <= MOST)
}

/// Writes down what became of a message: the event `SEND_RESET_PASSWORD`.
pub async fn record(turn: &Turn, user: &UserRow, failure: Option<(&str, &str)>) {
    let event = turn.event(EventKind::SendResetPassword).user(&user.id);
    let event = match failure {
        Some((error, reason)) => event.error(error).detail("reason", reason),
        None => event,
    };
    turn.web.record(&turn.realm, event).await;
}

/// The page that says that something is on its way, if there is an account.
pub fn page(turn: &Turn, text: &str) -> Page {
    let texts = &turn.texts;
    Page::new(Kind::Info, texts.get("emailForgotTitle", &[])).message(Level::Success, texts.get(text, &[])).link(
        rel::LOGIN,
        texts.get("backToLogin", &[]),
        Href::here("login-actions/authenticate"),
    )
}
