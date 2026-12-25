// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `otl-action-token`: a link that a step sends in place of a code. Whoever opens it has shown that the message reached
//! them, and the login goes on where it waits.
//!
//! A link counts for the message that it came with, and for nothing else: a newer message replaces it, and somebody who goes
//! back and changes the address forgets it. So nobody can confirm an address with a link that went to another one.

use futures_util::future::BoxFuture;
use http::StatusCode;
use ironkeep::{
    ik_core::{Result, event::EventKind},
    ik_login::{Move, Turn, extend::LinkKind},
};
use serde_json::{Map, Value, json};

pub struct OneTimeLink;

/// The type of the tokens.
pub const KIND: &str = "otl-action-token";
/// The claim with the id of the message.
const CLAIM: &str = "code-id";
/// The note with the id of the last message. Whoever sends one writes it.
const MESSAGE: &str = "sequent.otp-code-id";
/// The note that says whether the link of that message was opened. Without it no link is expected.
const VISITED: &str = "one-time-link.visited";

/// What a login knows about its link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// None was sent, or it was forgotten.
    None,
    Sent,
    Opened,
}

/// Expects the link of the message with this id, and no other one from now on. Gives the claims of its token.
pub fn expect(turn: &mut Turn, message: &str) -> Map<String, Value> {
    turn.set_note(MESSAGE, message);
    turn.set_note(VISITED, "false");
    Map::from_iter([(CLAIM.to_owned(), json!(message))])
}

/// No link counts any more, for example because somebody goes back to change the address.
pub fn forget(turn: &mut Turn) {
    turn.remove_note(VISITED);
}

pub fn standing(turn: &Turn) -> Standing {
    match turn.note::<String>(VISITED).as_deref() {
        Some("true") => Standing::Opened,
        Some(_) => Standing::Sent,
        None => Standing::None,
    }
}

impl LinkKind for OneTimeLink {
    fn id(&self) -> &'static str {
        KIND
    }

    /// Mails open in the browser of the program for them, or on the phone. So the login goes on there, and not where it has
    /// begun any more.
    fn moves_login(&self) -> bool {
        true
    }

    fn follow<'a>(&'a self, turn: &'a mut Turn, claims: &'a Map<String, Value>) -> BoxFuture<'a, Result<Move>> {
        Box::pin(async move {
            let expected = turn.note::<String>(MESSAGE);
            if let Err(stale) = check(standing(turn), expected.as_deref(), claims) {
                let (error, text) = stale.explain();
                let event = turn.event(EventKind::IdentityProviderLinkAccount).error(error);
                turn.web.record(&turn.realm, event).await;
                return Ok(turn.refuse(error, StatusCode::BAD_REQUEST, text, &[]));
            }
            turn.set_note(VISITED, "true");
            // Only the step that has sent the link knows what it proves, so it says so when it has its turn again.
            let origin = turn.user().map(|user| user.id.as_str()).unwrap_or_default();
            let event = turn.event(EventKind::IdentityProviderLinkAccount);
            let event = event.detail("context", format!("originUserId = {origin}"));
            turn.web.record(&turn.realm, event).await;
            Ok(Move::Pass)
        })
    }
}

/// Why a link does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stale {
    /// No login waits for a link here.
    NoLogin,
    /// The login waits for another one, or for none any more.
    Replaced,
}

impl Stale {
    /// The error of the event, and the key of the text.
    const fn explain(self) -> (&'static str, &'static str) {
        match self {
            Self::NoLogin => ("not_allowed", "expiredActionTokenNoSessionMessage"),
            Self::Replaced => ("invalid_token", "staleCodeMessage"),
        }
    }
}

fn check(standing: Standing, expected: Option<&str>, claims: &Map<String, Value>) -> Result<(), Stale> {
    let expected = expected.ok_or(Stale::NoLogin)?;
    let is_same = claims.get(CLAIM).and_then(Value::as_str) == Some(expected);
    if is_same && standing == Standing::Sent { Ok(()) } else { Err(Stale::Replaced) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_link_of_the_last_message_counts() {
        let table = [
            ("the live one", Standing::Sent, Some("1"), json!({"code-id": "1"}), Ok(())),
            ("forgotten by going back", Standing::None, Some("1"), json!({"code-id": "1"}), Err(Stale::Replaced)),
            ("replaced by a newer one", Standing::Sent, Some("2"), json!({"code-id": "1"}), Err(Stale::Replaced)),
            ("opened already", Standing::Opened, Some("1"), json!({"code-id": "1"}), Err(Stale::Replaced)),
            ("without its message", Standing::Sent, Some("1"), json!({}), Err(Stale::Replaced)),
            ("with an empty one", Standing::Sent, Some("1"), json!({"code-id": null}), Err(Stale::Replaced)),
            ("of no login", Standing::None, None, json!({"code-id": "1"}), Err(Stale::NoLogin)),
        ];
        for (name, standing, expected, claims, result) in table {
            let claims = claims.as_object().cloned().unwrap_or_default();
            assert_eq!(check(standing, expected, &claims), result, "{name}");
        }
    }
}
