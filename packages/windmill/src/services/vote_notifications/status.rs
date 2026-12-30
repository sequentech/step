// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The state of a vote's notification, in two columns of `cast_vote`:
//! `notification_status` and `notification_next_attempt_at`. A vote cast
//! while its tenant has vote notifications is inserted `pending`; the voter's
//! decision then clears it (no notification from this vote), or the vote
//! carries the voter's notification until it is `delivered` or `failed`.
//!
//! What a decision needs from the cast that is not in the vote's row, the
//! elections the voter's session was authorized for, is kept in the vote's
//! annotations under [`ANNOTATION`].

use serde_json::{json, Value};
use std::time::Duration;
use strum_macros::{Display, EnumString};

/// The annotation of a vote that holds what its notification needs from the
/// cast.
pub const ANNOTATION: &str = "vote_notification";

/// How long a vote whose notification is being sent is kept from other
/// attempts: longer than an attempt takes (`webhook::REQUEST_TIMEOUT` plus
/// reading the settings and keys). An attempt that stops without writing its
/// outcome leaves the vote due again after it.
pub const CLAIM: Duration = Duration::from_secs(2 * 60);

/// How long the review leaves a vote that was never attempted to the task
/// sent after its commit.
pub const GRACE: Duration = Duration::from_secs(60);

/// The `notification_status` of a vote. No status: the vote carries no
/// notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
#[strum(serialize_all = "snake_case")]
pub enum Status {
    /// The voter's notification is not decided yet, or it is to be sent at
    /// `notification_next_attempt_at`.
    Pending,
    /// The receiver accepted it.
    Delivered,
    /// The receiver refused it, or the retry window ended first.
    Failed,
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
        for status in [Status::Pending, Status::Delivered, Status::Failed] {
            assert_eq!(Status::from_str(&status.to_string()).unwrap(), status);
        }
        assert_eq!(Status::Delivered.to_string(), "delivered");
        assert!(Status::from_str("not_due").is_err());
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
