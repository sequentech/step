// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Sends again, when an administrator asks for it, the notifications of an
//! election event that were not sent: refused by the receiver, not delivered
//! in time, or of votes that were not notified of because they were not
//! confirmed in time or notifications were off.
//!
//! Their votes are left pending again, those of each voter due [`INTERVAL`]
//! after the voter before, and the review sends them as any other. A vote
//! that carries a notification keeps its ID, so the receiver can tell that
//! it is the same one. The backoff and the retry window of the voter's
//! notifications count from the time their votes are due.

use crate::postgres::cast_vote::{reopen_vote_notifications, VotersToReopen};
use crate::services::vote_notifications::notify::state_transaction;
use crate::services::vote_notifications::status::Status;
use anyhow::{Context, Result};
use chrono::{DateTime, SubsecRound, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tracing::{info, instrument};
use uuid::Uuid;

/// The time between two voters: on average 100 of them a second, half the
/// votes a second that vote notifications are sized for, so that the receiver
/// and the workers have room for the votes that are being cast.
pub(super) const INTERVAL: Duration = Duration::from_millis(10);

/// Votes left pending in each transaction, with the rest of their last voter.
const PAGE: i64 = 1000;

/// Which of the votes that were not notified of are to be.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Unsent {
    /// The receiver refused the notification, or the voter had no username.
    Failed,
    /// The notification was not delivered, or the vote not confirmed, within
    /// the retry window.
    Expired,
    /// Notifications were off.
    Off,
}

impl Unsent {
    /// The status of these votes.
    fn status(self) -> Option<Status> {
        match self {
            Unsent::Failed => Some(Status::Failed),
            Unsent::Expired => Some(Status::Expired),
            Unsent::Off => None,
        }
    }
}

/// What was left pending again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resent {
    pub votes: i64,
    pub voters: i64,
    /// When the last voter is due.
    pub until: DateTime<Utc>,
}

/// Leaves pending again the votes of the election event that are `unsent`.
/// It can be repeated: a vote left pending is not unsent any more.
#[instrument(skip(pool), err)]
pub async fn resend(
    pool: &Pool,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    unsent: &[Unsent],
) -> Result<Resent> {
    resend_by(PAGE, pool, tenant_id, election_event_id, unsent).await
}

pub(super) async fn resend_by(
    page: i64,
    pool: &Pool,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    unsent: &[Unsent],
) -> Result<Resent> {
    let statuses: Vec<Option<Status>> = unsent.iter().map(|unsent| unsent.status()).collect();
    // With the microseconds PostgreSQL keeps.
    let start = Utc::now().trunc_subsecs(6);
    let mut resent = Resent {
        votes: 0,
        voters: 0,
        until: start,
    };
    let mut after = String::new();
    let mut client = pool.get().await.context("Error getting DB pool")?;
    loop {
        let due_at = start + INTERVAL * u32::try_from(resent.voters)?;
        let transaction = state_transaction(&mut client).await?;
        let reopened = reopen_vote_notifications(
            &transaction,
            tenant_id,
            election_event_id,
            &statuses,
            &VotersToReopen {
                after: &after,
                votes: page,
                due_at,
                interval: INTERVAL,
            },
        )
        .await?;
        transaction.commit().await?;
        let Some(last_voter) = reopened.last_voter else {
            break;
        };
        after = last_voter;
        resent.votes += reopened.votes;
        resent.voters += reopened.voters;
        resent.until = due_at + INTERVAL * u32::try_from(reopened.voters - 1)?;
    }
    info!(
        votes = resent.votes,
        voters = resent.voters,
        until = %resent.until,
        "Vote notifications left pending again"
    );
    Ok(resent)
}
