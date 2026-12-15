// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The marker a vote carries for its notification, in the vote's
//! `vote_notification` annotation. It is written with the vote, so a vote cast
//! while its tenant has vote notifications is never without it, and it
//! says how the notification went.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::GenericClient;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use strum_macros::{Display, EnumString};
use uuid::Uuid;

/// The annotation of the vote that holds its marker.
pub const MARKER_ANNOTATION: &str = "vote_notification";

/// How long a pending marker may be overdue before the review task sends its
/// vote again: longer than a request may take, so an attempt that is still
/// being made is not repeated.
pub const OVERDUE_AFTER: Duration = Duration::from_secs(3 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Status {
    /// Whether a notification is due is not settled, or it is not delivered.
    Pending,
    Delivered,
    /// Refused for good by the endpoint.
    Failed,
    /// Not delivered within the retry window.
    Expired,
    /// The vote gives no notification.
    NotDue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub status: Status,
    /// The attempts made so far.
    #[serde(default)]
    pub attempts: u32,
    /// When the next attempt is due, while pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_attempt_at: Option<DateTime<Utc>>,
    /// When the status was last written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    /// Why no notification is due.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The elections the voter's session was authorized for, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorized_election_ids: Option<Vec<String>>,
}

impl Marker {
    /// The marker of a vote that is being cast.
    pub fn pending(authorized_election_ids: Option<&[String]>) -> Self {
        Marker {
            status: Status::Pending,
            attempts: 0,
            next_attempt_at: None,
            updated_at: None,
            reason: None,
            authorized_election_ids: authorized_election_ids.map(<[String]>::to_vec),
        }
    }

    /// The marker read from a vote's annotations, when it has one that can
    /// be read.
    pub fn of(annotations: Option<&Value>) -> Option<Self> {
        serde_json::from_value(annotations?.get(MARKER_ANNOTATION)?.clone()).ok()
    }

    pub fn is_pending(&self) -> bool {
        self.status == Status::Pending
    }

    /// The marker after one more attempt that settled it.
    pub fn settled(&self, status: Status, reason: Option<&str>) -> Self {
        Marker {
            status,
            attempts: self.attempts.saturating_add(1),
            next_attempt_at: None,
            updated_at: Some(Utc::now()),
            reason: reason.map(str::to_string),
            authorized_election_ids: self.authorized_election_ids.clone(),
        }
    }

    /// The marker after one more attempt that is to be repeated at `at`.
    pub fn postponed(&self, at: DateTime<Utc>) -> Self {
        Marker {
            next_attempt_at: Some(at),
            ..self.settled(Status::Pending, None)
        }
    }
}

/// Replaces the marker of a vote, as long as it is still pending with the
/// attempts `seen`: a vote sent twice has two tasks, and only the first to
/// write goes on. Returns whether it was written.
pub async fn replace(
    client: &impl GenericClient,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    cast_vote_id: &Uuid,
    seen: u32,
    marker: &Marker,
) -> Result<bool> {
    let marker = serde_json::to_value(marker)?;
    let written = client
        .execute(
            "UPDATE sequent_backend.cast_vote \
             SET annotations = jsonb_set(annotations, ARRAY[$4::text], $5::jsonb) \
             WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3 \
               AND annotations->$4::text->>'status' = $6 \
               AND COALESCE((annotations->$4::text->>'attempts')::bigint, 0) = $7",
            &[
                tenant_id,
                election_event_id,
                cast_vote_id,
                &MARKER_ANNOTATION,
                &marker,
                &Status::Pending.to_string(),
                &i64::from(seen),
            ],
        )
        .await
        .context("Error writing the vote's notification marker")?;
    Ok(written == 1)
}

/// A vote whose pending marker is overdue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overdue {
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub cast_vote_id: Uuid,
    pub attempts: u32,
}

/// Takes up to `limit` votes whose pending marker is overdue by
/// [`OVERDUE_AFTER`], oldest first, and makes their next attempt due now, so
/// that they are not taken again until they are overdue once more. A vote
/// that was never attempted is due from its casting.
///
/// The condition on the status is the one of the
/// `idx_cast_vote_notification_pending` index.
pub async fn take_overdue(client: &impl GenericClient, limit: i64) -> Result<Vec<Overdue>> {
    // The annotation and the status are written into the statement, not
    // passed to it, so that the planner can match the index's condition.
    let pending = Status::Pending;
    let statement = format!(
        "WITH overdue AS ( \
             SELECT tenant_id, election_event_id, id \
             FROM sequent_backend.cast_vote \
             WHERE annotations->'{MARKER_ANNOTATION}'->>'status' = '{pending}' \
               AND COALESCE( \
                       (annotations->'{MARKER_ANNOTATION}'->>'next_attempt_at')::timestamptz, \
                       created_at) < now() - make_interval(secs => $1) \
             ORDER BY created_at \
             LIMIT $2 \
             FOR UPDATE SKIP LOCKED) \
         UPDATE sequent_backend.cast_vote AS vote \
         SET annotations = jsonb_set(vote.annotations, \
                 '{{{MARKER_ANNOTATION},next_attempt_at}}', to_jsonb(now())) \
         FROM overdue \
         WHERE vote.tenant_id = overdue.tenant_id \
           AND vote.election_event_id = overdue.election_event_id \
           AND vote.id = overdue.id \
         RETURNING vote.tenant_id, vote.election_event_id, vote.id, \
             COALESCE((vote.annotations->'{MARKER_ANNOTATION}'->>'attempts')::bigint, 0)"
    );
    let rows = client
        .query(&statement, &[&OVERDUE_AFTER.as_secs_f64(), &limit])
        .await
        .context("Error taking the votes with an overdue notification")?;
    rows.iter()
        .map(|row| {
            let attempts: i64 = row.try_get(3)?;
            Ok(Overdue {
                tenant_id: row.try_get(0)?,
                election_event_id: row.try_get(1)?,
                cast_vote_id: row.try_get(2)?,
                attempts: u32::try_from(attempts).unwrap_or(u32::MAX),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_pending_marker_keeps_the_authorized_elections() {
        let marker = Marker::pending(Some(&["a".to_string()]));
        assert_eq!(
            serde_json::to_value(&marker).unwrap(),
            json!({"status": "pending", "attempts": 0, "authorized_election_ids": ["a"]})
        );
        assert_eq!(
            serde_json::to_value(Marker::pending(None)).unwrap(),
            json!({"status": "pending", "attempts": 0})
        );
    }

    #[test]
    fn an_attempt_counts_and_settles_or_postpones() {
        let pending = Marker::pending(Some(&["a".to_string()]));
        let at = Utc::now();
        let postponed = pending.postponed(at);
        assert!(postponed.is_pending());
        assert_eq!(postponed.attempts, 1);
        assert_eq!(postponed.next_attempt_at, Some(at));
        let settled = postponed.settled(Status::NotDue, Some("duplicate"));
        assert_eq!(settled.status, Status::NotDue);
        assert_eq!(settled.attempts, 2);
        assert_eq!(settled.next_attempt_at, None);
        assert_eq!(settled.reason.as_deref(), Some("duplicate"));
        assert_eq!(
            settled.authorized_election_ids,
            pending.authorized_election_ids
        );
    }

    #[test]
    fn a_marker_is_read_from_the_annotations() {
        let annotations = json!({
            "ip": "203.0.113.1",
            "vote_notification": {"status": "not_due", "attempts": 1, "reason": "duplicate"},
        });
        let marker = Marker::of(Some(&annotations)).unwrap();
        assert_eq!(marker.status, Status::NotDue);
        assert_eq!(Status::NotDue.to_string(), "not_due");
        assert!(Marker::of(Some(&json!({"ip": "203.0.113.1"}))).is_none());
        assert!(Marker::of(Some(&json!({"vote_notification": {"status": "other"}}))).is_none());
        assert!(Marker::of(None).is_none());
    }
}
