// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What came out of an application, and the page that says so.

use super::{
    note,
    platform::{Decision, Status},
};
use crate::form::{
    entered,
    finish::{Notice, UnderReview, complete, refused, under_review},
    windows::{POST_FIELD, Windows, reply_by, reply_by_text},
};
use ironkeep::ik_login::{Page, Turn};
use jiff::Timestamp;
use sequent_common::names::setting;
use sequent_messaging::{Courier, NoticeTo, destination::display, notice::MOBILE};

pub(super) const EMAIL_IN_USE: &str = "EMAIL_IN_USE";
/// Reasons that say all there is to say. A list of fields that do not match would only tell strangers more.
const PLAIN_REASONS: [&str; 4] = ["ALREADY_APPROVED", EMAIL_IN_USE, "PHONE_IN_USE", "PASSPORT_IN_USE"];

/// What came out of an application, as the login remembers it: the page can be loaded again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Outcome {
    pub status: Status,
    pub reason: Option<String>,
    /// The fields that differ from the census, by the names that people know, with what they have typed.
    pub mismatches: Vec<(String, Option<String>)>,
}

impl Outcome {
    pub fn new(turn: &Turn, decision: &Decision) -> Self {
        let mismatches = decision.fields_match.iter().flatten().filter(|(_, matches)| !**matches);
        let mismatches = mismatches.map(|(name, _)| (label(turn, name), typed(turn, name))).collect();
        Self { status: decision.status, reason: decision.reason.clone(), mismatches }
    }

    pub fn late_rejection() -> Self {
        Self { status: Status::Rejected, reason: Some(EMAIL_IN_USE.to_owned()), mismatches: Vec::new() }
    }

    pub fn remembered(turn: &Turn) -> Option<Self> {
        let is_complete = turn.note::<bool>(note::COMPLETED)?;
        let status = turn.note(note::STATUS).filter(|_| is_complete)?;
        let mismatches = turn.note(note::MISMATCHES).unwrap_or_default();
        Some(Self { status, reason: turn.note(note::REASON), mismatches })
    }

    pub fn remember(&self, turn: &mut Turn) {
        turn.set_note(note::COMPLETED, true);
        turn.set_note(note::STATUS, self.status);
        turn.set_note(note::REASON, &self.reason);
        turn.set_note(note::MISMATCHES, &self.mismatches);
    }

    /// The fields that the voter may hear about.
    pub fn shown(&self) -> &[(String, Option<String>)] {
        let is_plain = self.reason.as_deref().is_some_and(|reason| PLAIN_REASONS.contains(&reason));
        if self.status == Status::Rejected && is_plain { &[] } else { &self.mismatches }
    }

    pub fn page(&self, turn: &mut Turn) -> Page {
        let reason = self.reason.as_deref().filter(|reason| !reason.is_empty());
        match self.status {
            Status::Accepted => complete(&turn.texts),
            Status::Rejected => refused(&turn.texts, reason, self.shown()),
            Status::Pending => {
                let time = answer_until(turn);
                let reference = turn.note::<String>(note::SUPPORT_REFERENCE);
                let channel = notice_channel(turn);
                let notice = channel.as_ref().map(|(channel, address)| Notice { channel, address: Some(address) });
                let (reply_by, reference) = (time.as_deref(), reference.as_deref());
                under_review(
                    &turn.texts,
                    UnderReview { reason, differences: self.shown(), reply_by, notice, reference },
                )
            }
        }
    }
}

/// The time until which there will be an answer, for people. It stays the same when the page is loaded again.
fn answer_until(turn: &mut Turn) -> Option<String> {
    let noted = turn.note::<String>(note::REPLY_BY);
    let now = Timestamp::from_millisecond(turn.web.clock.millis()).ok()?;
    let at = reply_by(noted.as_deref(), turn.setting("reply-by-hours"), now)?;
    if noted.is_none() {
        turn.set_note(note::REPLY_BY, at.to_string());
    }
    let post = typed(turn, POST_FIELD);
    Some(reply_by_text(&turn.texts, at, Windows::of(&turn.realm).entry(post.as_deref()).as_ref()))
}

/// Where the answer goes: the channel, and the address without most of it.
fn notice_channel(turn: &Turn) -> Option<(String, String)> {
    if courier(turn) == Some(Courier::None) {
        return None;
    }
    let to = NoticeTo::of_enrollment(turn, mobile_attribute(turn)).channel?;
    Some((to.channel.name().to_owned(), display(to.channel, &to.destination)))
}

/// The attribute with the number for SMS.
pub(super) fn mobile_attribute(turn: &Turn) -> &str {
    turn.setting(setting::TEL_USER_ATTRIBUTE).unwrap_or(MOBILE)
}

/// With what decisions are sent. None if the setting says something that nobody knows.
pub(super) fn courier(turn: &Turn) -> Option<Courier> {
    Courier::parse(turn.setting(setting::MESSAGE_COURIER))
}

/// What the voter has typed for a field, but no contacts: the platform has not compared them.
fn typed(turn: &Turn, name: &str) -> Option<String> {
    entered::fields(turn).remove(name).filter(|value| !value.trim().is_empty())
}

/// What forms call an attribute: the text of its name, else what the profile says.
fn label(turn: &Turn, name: &str) -> String {
    let Some(attribute) = turn.realm.profile.attribute(name) else { return name.to_owned() };
    let text = turn.texts.optional(name, &[]);
    text.map_or_else(|| turn.texts.resolve(&attribute.display_name()), std::borrow::Cow::into_owned)
}

/// The page that says that something has failed on our side. The support finds the enrollment by the session.
pub(super) fn failure(turn: &Turn, key: &str, session: &str) -> Page {
    let texts = &turn.texts;
    let text = texts.rich(key, &[session]).map_or_else(|| key.to_owned(), |text| text.text());
    Page::error(texts.get("errorTitle", &[]), text, http::StatusCode::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(status: Status, reason: &str) -> Outcome {
        let mismatches = vec![("Last name".to_owned(), Some("Cruz".to_owned()))];
        Outcome { status, reason: Some(reason.to_owned()), mismatches }
    }

    #[test]
    fn some_reasons_hide_the_fields_that_differ() {
        for (status, reason, is_shown) in [
            (Status::Rejected, "INSUFFICIENT_INFORMATION", true),
            (Status::Rejected, "NO_VOTER", true),
            (Status::Rejected, "DETAILS_DIFFER", true),
            (Status::Rejected, "ALREADY_APPROVED", false),
            (Status::Rejected, "EMAIL_IN_USE", false),
            (Status::Rejected, "PHONE_IN_USE", false),
            (Status::Rejected, "PASSPORT_IN_USE", false),
            (Status::Pending, "INSUFFICIENT_INFORMATION", true),
            // Somebody looks at it, so it is no secret from the voter.
            (Status::Pending, "EMAIL_IN_USE", true),
        ] {
            let shown = outcome(status, reason);
            assert_eq!(!shown.shown().is_empty(), is_shown, "{status:?} {reason}");
        }
    }
}
