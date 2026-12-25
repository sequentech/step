// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `enrollment-window-check`: refuses registrations for a post that takes none now, and tells the page when each does.

use super::windows::{Entry, POST_FIELD, State, Window, Windows, with_zone};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{Result, text::Texts, user::NewUser},
    ik_login::{
        Move, Remarks, Turn,
        extend::{Part, Sheet},
    },
    ik_web::Params,
};
use jiff::Timestamp;
use serde_json::{Value, json};

#[derive(Debug)]
pub struct WindowCheck;

impl Part for WindowCheck {
    fn id(&self) -> &'static str {
        "enrollment-window-check"
    }

    /// Gives the page `enrollmentWindows`, one object for each post that has a window:
    ///
    /// - `embassy`: the post, as the field of this name has it.
    /// - `state`: `before`, `open`, `closed` or `not-configured`. The form can only be sent for a post that is `open`, or
    ///   that is not in the list.
    /// - `opens` and `closes`: moments (RFC 3339), if there are limits, and `zone` and `closeZone`, where people read them.
    /// - `text`: what to say when somebody chooses the post, if there is something to say.
    fn show<'a>(&'a self, turn: &'a mut Turn, sheet: &'a mut Sheet) -> BoxFuture<'a, Result<Option<Move>>> {
        Box::pin(async {
            let windows = Windows::of(&turn.realm);
            if !windows.posts().is_empty() {
                let now = now(turn);
                let posts = windows.posts().iter().map(|(post, entry)| describe(&turn.texts, post, entry, now));
                sheet.data.insert("enrollmentWindows".to_owned(), posts.collect());
            }
            Ok(None)
        })
    }

    fn check<'a>(
        &'a self,
        turn: &'a mut Turn,
        typed: &'a Params,
        _: &'a mut NewUser,
        wrong: &'a mut Remarks,
    ) -> BoxFuture<'a, Result<Option<Move>>> {
        Box::pin(async {
            let post = typed.get(POST_FIELD);
            let Some(entry) = Windows::of(&turn.realm).entry(post) else { return Ok(None) };
            let state = entry.state_at(now(turn));
            let post = post.unwrap_or_default().to_owned();
            if let Some(key) = refusal(state) {
                log(&turn.realm.name, &post, state, &entry);
                if !post.is_empty() {
                    turn.blame_detail(POST_FIELD, post.as_str());
                }
                wrong.push((POST_FIELD.to_owned(), turn.texts.get(key, &[&post]).into_owned()));
            }
            Ok(None)
        })
    }
}

fn now(turn: &Turn) -> Timestamp {
    Timestamp::from_millisecond(turn.web.clock.millis()).unwrap_or_default()
}

/// The text for a post that takes nobody.
fn refusal(state: State) -> Option<&'static str> {
    match state {
        State::Open => None,
        State::Before | State::Closed => Some("enrollment.postNotOpen"),
        State::NotConfigured => Some("enrollment.postNotConfigured"),
    }
}

fn log(realm: &str, post: &str, state: State, entry: &Entry) {
    match &entry.0 {
        Err(problem) => tracing::error!(realm, post, problem, "nobody can enroll here: the window cannot be checked"),
        Ok(_) => tracing::info!(realm, post, state = state.as_str(), "somebody could not enroll"),
    }
}

fn describe(texts: &Texts, post: &str, entry: &Entry, now: Timestamp) -> Value {
    let state = entry.state_at(now);
    let mut row = json!({"embassy": post, "state": state.as_str()});
    let window = entry.0.as_ref().ok();
    let limits = window.map(|window| {
        [
            ("opens", window.opens.map(|at| at.to_string())),
            ("closes", window.closes.map(|at| at.to_string())),
            ("zone", Some(window.zone.name.clone())),
            ("closeZone", Some(window.close_zone.name.clone())),
        ]
    });
    let rest = limits.into_iter().flatten().chain([("text", text(texts, post, state, window))]);
    if let Some(row) = row.as_object_mut() {
        row.extend(rest.filter_map(|(name, value)| Some((name.to_owned(), value?.into()))));
    }
    row
}

/// What to say about a post. Nothing, if it is open without an end.
fn text(texts: &Texts, post: &str, state: State, window: Option<&Window>) -> Option<String> {
    let time = |at: Timestamp, zone: &super::windows::Zone| (zone.date_time(texts, at), zone.label(texts, at));
    let opens = window.and_then(|window| Some(time(window.opens?, &window.zone)));
    let closes = window.and_then(|window| Some(time(window.closes?, &window.close_zone)));
    let whole = |(at, zone): &(String, String)| with_zone(texts, at, zone);
    let text = match (state, &opens, &closes) {
        (State::Open, _, Some((at, zone))) => texts.get("enrollment.openUntil", &[at, zone]),
        (State::Open, _, None) => return None,
        (State::Before, Some(opens), Some(closes)) => {
            texts.get("enrollment.opensOn", &[post, &whole(opens), &whole(closes)])
        }
        (State::Before, Some(opens), None) => texts.get("enrollment.opensOnWithoutClose", &[post, &whole(opens)]),
        (state, ..) => texts.get(refusal(state)?, &[post]),
    };
    Some(text.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_the_page_needs() {
        let attribute = json!({
            "election_id": "e1", "opens_at": "2028-02-08T20:00:00Z", "closes_at": "2028-05-08T10:00:00Z",
            "time_zone": "Asia/Dubai", "close_time_zone": "Asia/Manila",
        });
        let texts = Texts::ours("en");
        let row = |entry: &Entry, now: &str| describe(&texts, "Dubai", entry, now.parse().unwrap());
        let entry = Entry::read(&attribute);
        let before = row(&entry, "2028-01-01T00:00:00Z");
        assert_eq!(before["embassy"], "Dubai");
        assert_eq!(before["state"], "before");
        assert_eq!((&before["opens"], &before["zone"]), (&json!("2028-02-08T20:00:00Z"), &json!("Asia/Dubai")));
        assert_eq!((&before["closes"], &before["closeZone"]), (&json!("2028-05-08T10:00:00Z"), &json!("Asia/Manila")));
        // The texts themselves come with the theme.
        assert_eq!(before["text"], "enrollment.opensOn");
        assert_eq!(row(&entry, "2028-03-01T00:00:00Z")["text"], "enrollment.openUntil");
        assert_eq!(row(&entry, "2028-06-01T00:00:00Z")["text"], "enrollment.postNotOpen");

        let unlimited = Entry::read(&json!({"election_id": "e1", "time_zone": "UTC"}));
        let expected = json!({"embassy": "Dubai", "state": "open", "zone": "UTC", "closeZone": "UTC"});
        assert_eq!(row(&unlimited, "2028-01-01T00:00:00Z"), expected);
        let without_end =
            Entry::read(&json!({"election_id": "e1", "time_zone": "UTC", "opens_at": "2028-02-08T20:00:00Z"}));
        assert_eq!(row(&without_end, "2028-01-01T00:00:00Z")["text"], "enrollment.opensOnWithoutClose");

        let unknown = Entry::read(&json!({"problem": "ambiguous-post"}));
        let expected = json!({"embassy": "Dubai", "state": "not-configured", "text": "enrollment.postNotConfigured"});
        assert_eq!(row(&unknown, "2028-01-01T00:00:00Z"), expected);
    }
}
