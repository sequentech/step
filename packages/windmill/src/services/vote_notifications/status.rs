// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The state of a vote's notification, in three columns of `cast_vote`:
//! `notification_status`, `notification_next_attempt_at` and
//! `notification_id`. A vote cast while its votes are notified of is inserted
//! `pending`, with no more than that. The voter's decision then settles it as
//! `not_due` (it carries no notification) or gives it the notification it
//! carries, until it is `delivered`, `failed` or `expired`.
//!
//! What a decision needs from the cast that is not in the vote's row, the
//! elections the voter's session was authorized for, is kept in the vote's
//! annotations under [`ANNOTATION`].

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::time::Duration;
use strum_macros::{Display, EnumString};
use uuid::Uuid;

/// The annotation of a vote that holds what its notification needs from the
/// cast.
pub const ANNOTATION: &str = "vote_notification";

/// How long a vote whose notification is being sent is kept from other
/// attempts: longer than an attempt takes (`webhook::REQUEST_TIMEOUT` plus
/// writing its outcome). An attempt that stops without writing its outcome
/// leaves the vote due again after it.
pub const CLAIM: Duration = Duration::from_secs(2 * 60);

/// How long the review leaves a vote that was never decided on to the task
/// sent after its commit.
pub const GRACE: Duration = Duration::from_secs(20);

/// The `notification_status` of a vote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
#[strum(serialize_all = "snake_case")]
pub enum Status {
    /// The voter's notifications are not decided yet, or the one the vote
    /// carries is to be sent at `notification_next_attempt_at`.
    Pending,
    /// The receiver accepted it.
    Delivered,
    /// The receiver refused it, or the voter has no username.
    Failed,
    /// It was not delivered within the retry window, or the vote was not
    /// confirmed within it and carries none.
    Expired,
    /// The vote carries no notification.
    NotDue,
}

/// The state of a vote's notification.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// `None` when the vote was cast while its votes were not notified of.
    pub status: Option<Status>,
    /// While pending, when the vote is next due. `None` for a vote that was
    /// never decided on.
    pub next_attempt_at: Option<DateTime<Utc>>,
    /// The notification the vote carries.
    pub id: Option<Uuid>,
}

impl State {
    /// Pending until `next_attempt_at`, with the notification it carries.
    pub fn pending(id: Option<Uuid>, next_attempt_at: DateTime<Utc>) -> Self {
        Self {
            status: Some(Status::Pending),
            next_attempt_at: Some(next_attempt_at),
            id,
        }
    }

    /// Settled for good.
    pub fn settled(status: Status, id: Option<Uuid>) -> Self {
        Self {
            status: Some(status),
            next_attempt_at: None,
            id,
        }
    }

    pub fn is_pending(&self) -> bool {
        self.status == Some(Status::Pending)
    }

    /// Pending, and to be decided on or attempted now.
    pub fn is_due(&self, now: DateTime<Utc>) -> bool {
        self.is_pending() && self.next_attempt_at.is_none_or(|at| at <= now)
    }

    /// Whether its notification is being sent, or is to be sent again later:
    /// a decision leaves it alone until then.
    pub fn is_held(&self, now: DateTime<Utc>) -> bool {
        self.is_pending() && self.id.is_some() && !self.is_due(now)
    }
}

/// The annotation of a vote cast in a session authorized for
/// `authorized_election_ids` only, or none when the session was authorized
/// for every election.
pub fn annotation(authorized_election_ids: Option<&[String]>) -> Option<Value> {
    authorized_election_ids.map(|ids| json!({ "authorized_election_ids": ids }))
}

/// The elections the session of a vote was authorized for, read from its
/// annotations. Also from the marker of a vote cast before the state moved to
/// its own columns, which kept them under the same name.
pub fn authorized_election_ids(annotations: Option<&Value>) -> Option<Vec<String>> {
    let ids = annotations?
        .get(ANNOTATION)?
        .get("authorized_election_ids")?;
    serde_json::from_value(ids.clone()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn a_status_is_written_in_snake_case() {
        for status in [
            Status::Pending,
            Status::Delivered,
            Status::Failed,
            Status::Expired,
            Status::NotDue,
        ] {
            assert_eq!(Status::from_str(&status.to_string()).unwrap(), status);
        }
        assert_eq!(Status::NotDue.to_string(), "not_due");
    }

    #[test]
    fn a_pending_vote_is_held_only_while_its_notification_waits() {
        let now = Utc::now();
        let (earlier, later) = (now - CLAIM, now + CLAIM);
        let id = Some(Uuid::nil());
        let never_decided = State {
            status: Some(Status::Pending),
            ..State::default()
        };
        for (state, due, held) in [
            (never_decided, true, false),
            (State::pending(id, now), true, false),
            (State::pending(id, earlier), true, false),
            (State::pending(id, later), false, true),
            // It carries nothing: nobody is sending it.
            (State::pending(None, later), false, false),
            (State::settled(Status::Delivered, id), false, false),
            (State::settled(Status::NotDue, None), false, false),
            (State::default(), false, false),
        ] {
            assert_eq!(state.is_due(now), due, "{state:?}");
            assert_eq!(state.is_held(now), held, "{state:?}");
        }
    }

    #[test]
    fn the_authorized_elections_are_kept_and_read_back() {
        let ids = ["a".to_string(), "b".to_string()];
        let annotations = json!({ "ip": "203.0.113.1", ANNOTATION: annotation(Some(&ids)) });
        assert_eq!(
            authorized_election_ids(Some(&annotations)),
            Some(ids.to_vec())
        );
        assert_eq!(annotation(None), None);
        assert_eq!(authorized_election_ids(Some(&json!({"ip": "x"}))), None);
        assert_eq!(authorized_election_ids(None), None);
        // A marker written before the state moved to its own columns.
        let marker = json!({ ANNOTATION: {
            "status": "pending", "attempts": 2, "authorized_election_ids": ["a"]
        }});
        assert_eq!(
            authorized_election_ids(Some(&marker)),
            Some(vec!["a".to_string()])
        );
    }
}
