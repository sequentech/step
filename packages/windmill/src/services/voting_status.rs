use crate::postgres::election::get_elections;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::election_event::update_election_event_status;
// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::celery_app::try_get_celery_app;
use crate::services::election_event_board::get_election_event_board;
use crate::services::election_event_status;
use crate::services::electoral_log::*;
use crate::tasks::publish_electoral_log_checkpoint::publish_electoral_log_checkpoint;
use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use electoral_log::messages::newtypes::{ElectoralLogCheckpointReason, VotingChannelString};
use sequent_core::ballot::ElectionEventStatus;
use sequent_core::ballot::ElectionStatus;
use sequent_core::ballot::VotingStatus;
use sequent_core::ballot::VotingStatusChannel;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::types::hasura::core::Election;
use sequent_core::types::hasura::core::ElectionEvent;
use sequent_core::types::hasura::core::VotingChannels;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use tracing::info;
use tracing::instrument;

use super::election_event_status::get_election_event_status;

#[derive(Serialize, Deserialize, Debug)]
pub struct UpdateElectionVotingStatusInput {
    pub election_event_id: String,
    pub election_id: String,
    pub voting_status: VotingStatus,
    pub voting_channels: Option<Vec<VotingStatusChannel>>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct UpdateElectionVotingStatusOutput {
    pub election_id: String,
}

#[instrument(err)]
pub async fn update_election_status(
    tenant_id: String,
    user_id: Option<&str>,
    username: Option<&str>,
    hasura_transaction: &Transaction<'_>,
    election_event_id: &str,
    election_id: &str,
    voting_status: &VotingStatus,
    voting_channels: &Option<Vec<VotingStatusChannel>>,
) -> Result<()> {
    // Read-modify-write of the event's and the Post's status: lock them (the
    // event row and the election row) before reading.
    election_event_status::lock_status_rows(
        hasura_transaction,
        &tenant_id,
        election_event_id,
        Some(election_id),
    )
    .await?;
    let election_event =
        get_election_event_by_id(&hasura_transaction, &tenant_id, election_event_id)
            .await
            .with_context(|| "error getting election event")?;
    let mut event_status =
        get_election_event_status(election_event.status.clone()).unwrap_or(Default::default());

    let voting_channels = resolve_voting_channels(&election_event, voting_channels)?;
    // The board entries go once every channel changed and the close made
    // its seals, so a refusal or a failed seal hook can't leave an entry on
    // the log that the database rolled back (VOTE-FREEZE).
    let mut changed_channels = vec![];
    for voting_channel in &voting_channels {
        if election_event_status::change_election_voting_status(
            &tenant_id,
            user_id,
            username,
            election_event_id,
            election_id,
            voting_status,
            *voting_channel,
            &hasura_transaction,
        )
        .await?
        {
            changed_channels.push(*voting_channel);
        }
    }
    let posts_open = if *voting_status == VotingStatus::CLOSED {
        channels_open_at_posts(hasura_transaction, &tenant_id, election_event_id).await?
    } else {
        HashSet::new()
    };
    let mut event_changed = vec![];
    for voting_channel in voting_channels {
        let current_event_status = event_status.status_by_channel(voting_channel);
        let Some(next_event_status) = event_status_following_post(
            &current_event_status,
            voting_status,
            posts_open.contains(&voting_channel),
        ) else {
            continue;
        };
        info!("Election event status {voting_channel:?}: {current_event_status:?} -> {next_event_status:?}");
        if next_event_status == VotingStatus::OPEN {
            event_status
                .close_early_voting_if_online_status_change(voting_channel, VotingStatus::OPEN);
        }
        event_status.set_status_by_channel(voting_channel, next_event_status);
        event_changed.push((voting_channel, next_event_status));
    }
    let channels_changed = !changed_channels.is_empty();
    for (voting_channel, next_event_status) in event_changed {
        update_board_on_status_change(
            &hasura_transaction,
            &tenant_id,
            user_id,
            username,
            election_event.id.to_string(),
            election_event.bulletin_board_reference.clone(),
            next_event_status,
            voting_channel,
            None,
            Some(vec![election_id.to_string()]),
        )
        .await?;
    }
    for voting_channel in changed_channels {
        election_event_status::post_election_status_change(
            hasura_transaction,
            &tenant_id,
            user_id,
            username,
            election_event_id,
            election_id,
            election_event.bulletin_board_reference.clone(),
            voting_status,
            voting_channel,
        )
        .await?;
    }
    // The event's voting status follows the Post's, past the checks above.
    crate::postgres::trusted_write(hasura_transaction).await?;
    update_election_event_status(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        serde_json::to_value(&event_status).with_context(|| "Error parsing status")?,
    )
    .await
    .with_context(|| "Error updating election event status")?;

    if let Some(reason) = voting_checkpoint_reason(voting_status).filter(|_| channels_changed) {
        queue_voting_checkpoint(&tenant_id, election_event_id, reason).await;
    }

    Ok(())
}

/// The channels a status change applies to: the ones asked for, else the
/// event's enabled channels, else all of them.
pub fn resolve_voting_channels(
    election_event: &ElectionEvent,
    voting_channels: &Option<Vec<VotingStatusChannel>>,
) -> Result<Vec<VotingStatusChannel>> {
    Ok(if let Some(channel) = voting_channels {
        info!("Reading input voting channels {channel:?}");
        channel.clone()
    } else if let Some(channels) = election_event.voting_channels.clone() {
        info!("Election voting channels {channels:?}");
        let voting_channels: VotingChannels =
            deserialize_value(channels).context("Failed to deserialize event voting_channels")?;

        let mut election_channels = vec![];

        if VotingStatusChannel::ONLINE
            .channel_from(&voting_channels)
            .unwrap_or(false)
        {
            election_channels.push(VotingStatusChannel::ONLINE)
        }

        if VotingStatusChannel::KIOSK
            .channel_from(&voting_channels)
            .unwrap_or(false)
        {
            election_channels.push(VotingStatusChannel::KIOSK)
        }

        if VotingStatusChannel::EARLY_VOTING
            .channel_from(&voting_channels)
            .unwrap_or(false)
        {
            election_channels.push(VotingStatusChannel::EARLY_VOTING)
        }

        if VotingStatusChannel::TELEPHONE
            .channel_from(&voting_channels)
            .unwrap_or(false)
        {
            election_channels.push(VotingStatusChannel::TELEPHONE)
        }

        election_channels
    } else {
        info!("Default voting channels");
        // Update all if none are configured
        vec![
            VotingStatusChannel::ONLINE,
            VotingStatusChannel::KIOSK,
            VotingStatusChannel::EARLY_VOTING,
            VotingStatusChannel::TELEPHONE,
        ]
    })
}

#[instrument(err)]
pub async fn update_board_on_status_change(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    user_id: Option<&str>,
    username: Option<&str>,
    election_event_id: String,
    board_reference: Option<Value>,
    voting_status: VotingStatus,
    voting_channel: VotingStatusChannel,
    election_id: Option<String>,
    elections_ids: Option<Vec<String>>,
) -> Result<()> {
    let board_name =
        get_election_event_board(board_reference).with_context(|| "missing bulletin board")?;
    let elections_ids_vec = match election_id.clone() {
        Some(election_id) => Some(vec![election_id]),
        None => elections_ids.clone(),
    };

    let electoral_log = if let Some(user_id) = user_id {
        ElectoralLog::for_admin_user(
            hasura_transaction,
            &board_name,
            tenant_id,
            &election_event_id,
            user_id,
            username.map(|val| val.to_string()),
            elections_ids_vec,
            None,
        )
        .await?
    } else {
        ElectoralLog::new(
            hasura_transaction,
            tenant_id,
            Some(&election_event_id),
            board_name.as_str(),
        )
        .await?
    };

    let maybe_election_id = match election_id {
        Some(election_id) => Some(election_id),
        None => None,
    };
    match voting_status {
        VotingStatus::NOT_STARTED => {
            // Nothing to do?
        }
        VotingStatus::OPEN => {
            electoral_log
                .post_election_open(
                    election_event_id,
                    maybe_election_id,
                    elections_ids,
                    VotingChannelString(voting_channel.to_string()),
                    user_id.map(|id| id.to_string()),
                    username.map(|username| username.to_string()),
                )
                .await
                .with_context(|| "error posting to the electoral log")?;
        }
        VotingStatus::PAUSED => {
            electoral_log
                .post_election_pause(
                    election_event_id,
                    maybe_election_id,
                    VotingChannelString(voting_channel.to_string()),
                    user_id.map(|id| id.to_string()),
                    username.map(|username| username.to_string()),
                )
                .await
                .with_context(|| "error posting to the electoral log")?;
        }
        VotingStatus::CLOSED => {
            electoral_log
                .post_election_close(
                    election_event_id,
                    maybe_election_id,
                    elections_ids,
                    VotingChannelString(voting_channel.to_string()),
                    user_id.map(|id| id.to_string()),
                    username.map(|username| username.to_string()),
                )
                .await
                .with_context(|| "error posting to the electoral log")?;
        }
    };
    Ok(())
}

/// How the event's status in a channel follows a change of one of its Posts
/// to `post_status` there, `None` when it stays as it is: it opens with a
/// Post that opens (unless an event-wide pause holds it), and closes with
/// the last Post whose voting is open or paused there (`any_post_open`
/// says whether one still is, after the change). The voting portal needs
/// both statuses open, and a tenant reset needs both closed.
pub fn event_status_following_post(
    event_status: &VotingStatus,
    post_status: &VotingStatus,
    any_post_open: bool,
) -> Option<VotingStatus> {
    match post_status {
        VotingStatus::OPEN => matches!(
            event_status,
            VotingStatus::NOT_STARTED | VotingStatus::CLOSED
        )
        .then_some(VotingStatus::OPEN),
        VotingStatus::CLOSED => {
            (event_status.is_open() && !any_post_open).then_some(VotingStatus::CLOSED)
        }
        VotingStatus::NOT_STARTED | VotingStatus::PAUSED => None,
    }
}

/// The channels in which a Post of the event has voting open or paused.
async fn channels_open_at_posts(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<HashSet<VotingStatusChannel>> {
    let elections = get_elections(hasura_transaction, tenant_id, election_event_id)
        .await
        .with_context(|| "Error obtaining elections")?;
    let mut open = HashSet::new();
    for election in elections {
        let status =
            election_event_status::get_election_status(election.status.clone()).unwrap_or_default();
        for channel in ALL_CHANNELS {
            if status.status_by_channel(channel).is_open() {
                open.insert(channel);
            }
        }
    }
    Ok(open)
}

const ALL_CHANNELS: [VotingStatusChannel; 4] = [
    VotingStatusChannel::ONLINE,
    VotingStatusChannel::KIOSK,
    VotingStatusChannel::EARLY_VOTING,
    VotingStatusChannel::TELEPHONE,
];

/// Longest wait for queueing a checkpoint publication when voting opens or closes.
const CHECKPOINT_QUEUE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The checkpoint published when voting changes to `status`, if any.
pub fn voting_checkpoint_reason(status: &VotingStatus) -> Option<ElectoralLogCheckpointReason> {
    match status {
        VotingStatus::OPEN => Some(ElectoralLogCheckpointReason::VotingOpened),
        VotingStatus::CLOSED => Some(ElectoralLogCheckpointReason::VotingClosed),
        VotingStatus::NOT_STARTED | VotingStatus::PAUSED => None,
    }
}

/// Queue the publication of a checkpoint of the event's electoral log after voting
/// opened or closed and the change was logged.
///
/// Best effort, and the change never waits for it: periodic checkpoints cover the
/// log while voting is open, and every completed tally publishes another checkpoint
/// and audits all of them. Like the change's log entries, the publication happens
/// even if the caller's transaction later rolls back.
pub async fn queue_voting_checkpoint(
    tenant_id: &str,
    election_event_id: &str,
    reason: ElectoralLogCheckpointReason,
) {
    // An unreachable task-queue database fails the send: the change goes on
    // without its checkpoint.
    let send = async {
        try_get_celery_app()
            .await?
            .send_task(publish_electoral_log_checkpoint::new(
                tenant_id.to_string(),
                election_event_id.to_string(),
                reason,
            ))
            .await?;
        anyhow::Ok(())
    };
    match tokio::time::timeout(CHECKPOINT_QUEUE_TIMEOUT, send).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::error!(
            "Could not queue the {reason} electoral-log checkpoint for event {election_event_id}: {error:?}"
        ),
        Err(_) => tracing::error!(
            "Timed out queueing the {reason} electoral-log checkpoint for event {election_event_id}"
        ),
    }
}

#[derive(Debug)]
pub struct ElectionStatusInfo {
    pub total_not_started_votes: i64,
    pub total_open_votes: i64,
    pub total_closed_votes: i64,
    pub total_started_votes: i64,
}

#[instrument(skip(election), ret)]
pub fn get_election_status_info(election: &Election) -> ElectionStatusInfo {
    let mut total_not_started_votes: i64 = 0;
    let mut total_open_votes: i64 = 0;
    let mut total_closed_votes: i64 = 0;
    let mut total_started_votes: i64 = 0;

    let election_status = election.status.clone();
    let status: Option<ElectionStatus> =
        election_status.and_then(|status_json| deserialize_value(status_json).ok());

    let election_voting_channels = election.voting_channels.clone();
    let voting_channels: Option<VotingChannels> = election_voting_channels
        .and_then(|voting_channels_json| deserialize_value(voting_channels_json).ok());

    match status.clone() {
        Some(status) => {
            match status.voting_status {
                // If voting hasn't started yet, increment the count for not
                // opened votes
                VotingStatus::NOT_STARTED => total_not_started_votes += 1,
                // If voting is open, increment the count for
                //open votes and started votes
                VotingStatus::OPEN => {
                    total_open_votes += 1;
                    total_started_votes += 1;
                }
                // If voting is paused, increment the count for started votes
                // Consider the vote as having been open before paused
                VotingStatus::PAUSED => total_started_votes += 1,
                // If voting is closed:
                VotingStatus::CLOSED => {
                    // Consider the vote as having been open before closing
                    total_started_votes += 1;
                    // Check the voting channels to determine if any additional
                    // conditions apply
                    match voting_channels {
                        // If there is a kiosk channel active then check if the
                        // kiosk-specific voting status is closed.
                        Some(VotingChannels {
                            kiosk: Some(true), ..
                        }) => {
                            if status.kiosk_voting_status == VotingStatus::CLOSED {
                                total_closed_votes += 1;
                            }
                        }
                        // For all other cases, if online voting channel is
                        // closed, then the election is considered closed
                        _ => {
                            total_closed_votes += 1;
                        }
                    }
                }
            }
        }
        // If deserialization of the election status failed, do nothing.
        None => {}
    };

    ElectionStatusInfo {
        total_not_started_votes,
        total_open_votes,
        total_closed_votes,
        total_started_votes,
    }
}

#[cfg(test)]
mod voting_checkpoint_tests {
    use super::*;

    #[test]
    fn opening_and_closing_voting_publish_checkpoints() {
        assert_eq!(
            voting_checkpoint_reason(&VotingStatus::OPEN),
            Some(ElectoralLogCheckpointReason::VotingOpened)
        );
        assert_eq!(
            voting_checkpoint_reason(&VotingStatus::CLOSED),
            Some(ElectoralLogCheckpointReason::VotingClosed)
        );
        assert_eq!(voting_checkpoint_reason(&VotingStatus::PAUSED), None);
        assert_eq!(voting_checkpoint_reason(&VotingStatus::NOT_STARTED), None);
    }
}

#[cfg(test)]
mod event_follows_posts_tests {
    use super::*;

    #[test]
    fn the_event_opens_with_a_post_that_opens() {
        for event in [VotingStatus::NOT_STARTED, VotingStatus::CLOSED] {
            assert_eq!(
                event_status_following_post(&event, &VotingStatus::OPEN, true),
                Some(VotingStatus::OPEN),
                "{event:?}"
            );
        }
        assert_eq!(
            event_status_following_post(&VotingStatus::OPEN, &VotingStatus::OPEN, true),
            None
        );
    }

    /// An event-wide pause holds every Post: one opening doesn't resume the rest.
    #[test]
    fn a_paused_event_stays_paused_while_a_post_opens() {
        assert_eq!(
            event_status_following_post(&VotingStatus::PAUSED, &VotingStatus::OPEN, true),
            None
        );
    }

    #[test]
    fn the_event_closes_with_its_last_open_post() {
        for event in [VotingStatus::OPEN, VotingStatus::PAUSED] {
            assert_eq!(
                event_status_following_post(&event, &VotingStatus::CLOSED, false),
                Some(VotingStatus::CLOSED),
                "{event:?}"
            );
        }
    }

    #[test]
    fn the_event_stays_open_while_another_post_is_open_or_paused() {
        for event in [VotingStatus::OPEN, VotingStatus::PAUSED] {
            assert_eq!(
                event_status_following_post(&event, &VotingStatus::CLOSED, true),
                None,
                "{event:?}"
            );
        }
    }

    #[test]
    fn a_closing_post_leaves_an_event_that_never_opened_or_already_closed() {
        for event in [VotingStatus::NOT_STARTED, VotingStatus::CLOSED] {
            assert_eq!(
                event_status_following_post(&event, &VotingStatus::CLOSED, false),
                None,
                "{event:?}"
            );
        }
    }

    #[test]
    fn pausing_a_post_leaves_the_event_as_it_is() {
        for event in [
            VotingStatus::NOT_STARTED,
            VotingStatus::OPEN,
            VotingStatus::PAUSED,
            VotingStatus::CLOSED,
        ] {
            for any_post_open in [false, true] {
                assert_eq!(
                    event_status_following_post(&event, &VotingStatus::PAUSED, any_post_open),
                    None
                );
                assert_eq!(
                    event_status_following_post(&event, &VotingStatus::NOT_STARTED, any_post_open),
                    None
                );
            }
        }
    }
}
