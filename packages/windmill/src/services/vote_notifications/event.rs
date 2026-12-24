// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The votes as vote notifications read them, and when a voter has cast all
//! their ballots: the event a notification is sent for. It is read from the
//! committed votes when it is needed, so it is not stored.
//!
//! A voter has finished with the first of their valid votes, in the order
//! they were cast, after which they had a valid vote in every election they
//! could still vote in when that vote was cast: the elections of their area
//! with a ballot, their session was authorized for, and that were open on the
//! vote's channel at the vote's time, by the rule the voting portal applies
//! to send a voter to the end of voting
//! (`sequent_core::services::voting_availability`).

use crate::postgres::ballot_style::get_area_elections_for_notification;
use crate::services::cast_votes::CastVoteStatus;
use crate::services::vote_notifications::status::{self, Status};
use anyhow::Result;
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use sequent_core::ballot::{
    AreaPresentation, BallotStyle, ElectionEventStatus, ElectionStatus, VotingStatusChannel,
};
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::services::voting_availability::was_election_open_for_voting_at;
use sequent_core::types::hasura::core::VotingChannels;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use tokio_postgres::Row;
use tracing::instrument;
use uuid::Uuid;

/// A vote as the notifications read it.
#[derive(Debug, Clone)]
pub struct Vote {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub election_id: Uuid,
    pub area_id: Uuid,
    pub voter_id: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    /// The vote's `notification_status`.
    pub notification: Option<Status>,
    pub next_attempt_at: Option<DateTime<Utc>>,
    /// The channel the vote was cast through, from its annotations.
    pub voting_channel: Option<VotingStatusChannel>,
    /// The elections the voter's session was authorized for, when it was not
    /// authorized for all.
    pub authorized_election_ids: Option<Vec<String>>,
}

impl TryFrom<Row> for Vote {
    type Error = anyhow::Error;
    fn try_from(row: Row) -> Result<Self> {
        let annotations: Option<Value> = row.try_get("annotations")?;
        let notification: Option<String> = row.try_get("notification_status")?;
        Ok(Vote {
            id: row.try_get("id")?,
            tenant_id: row.try_get("tenant_id")?,
            election_event_id: row.try_get("election_event_id")?,
            election_id: row.try_get("election_id")?,
            area_id: row.try_get("area_id")?,
            voter_id: row.try_get("voter_id_string")?,
            status: row.try_get("status")?,
            created_at: row.try_get("created_at")?,
            notification: notification.and_then(|status| Status::from_str(&status).ok()),
            next_attempt_at: row.try_get("notification_next_attempt_at")?,
            voting_channel: annotations
                .as_ref()
                .and_then(|annotations| annotations.get("voting_channel"))
                .and_then(|channel| serde_json::from_value(channel.clone()).ok()),
            authorized_election_ids: status::authorized_election_ids(annotations.as_ref()),
        })
    }
}

impl Vote {
    pub fn is_valid(&self) -> bool {
        self.status == CastVoteStatus::Valid.to_string()
    }

    pub fn is_in_progress(&self) -> bool {
        self.status == CastVoteStatus::InProgress.to_string()
    }

    pub fn is_pending(&self) -> bool {
        self.notification == Some(Status::Pending)
    }

    fn is_kiosk(&self) -> bool {
        self.voting_channel == Some(VotingStatusChannel::KIOSK)
    }
}

/// Whether a ballot style has a ballot to cast. It has none when it has
/// contests and all of them are acclaimed, as the voting portal reads it: the
/// voter is shown the election and no vote is cast. A style that cannot be
/// read counts as having one, so a voter is never taken as finished early.
fn has_ballot(ballot_eml: Option<&str>) -> bool {
    let Some(style) = ballot_eml.and_then(|eml| deserialize_str::<BallotStyle>(eml).ok()) else {
        return true;
    };
    style.contests.is_empty() || style.votable_contests().next().is_some()
}

/// A status column: its default when it is empty, nothing when it cannot be
/// read.
fn read_status<T: DeserializeOwned + Default>(value: Option<Value>) -> Option<T> {
    match value {
        None | Some(Value::Null) => Some(T::default()),
        Some(value) => serde_json::from_value(value).ok(),
    }
}

/// An election with a ballot for an area, with what tells when it was open.
#[derive(Debug, Clone)]
pub(super) struct AreaElection {
    pub id: Uuid,
    /// `None` when the election's status cannot be read: it is then taken to
    /// be open, so that a voter is never taken as finished early.
    pub status: Option<ElectionStatus>,
    pub channels: Option<VotingChannels>,
}

/// The elections with a ballot for an area, with the statuses of their
/// election event and the area's presentation.
#[derive(Debug, Clone, Default)]
pub(super) struct AreaElections {
    pub elections: Vec<AreaElection>,
    /// `None` when the event's status cannot be read: every election is then
    /// taken to be open.
    pub event: Option<ElectionEventStatus>,
    pub area: Option<AreaPresentation>,
}

impl AreaElections {
    /// The elections with a published ballot style for the area, as the
    /// voting portal lists them, that have a ballot.
    #[instrument(skip(hasura_transaction), err)]
    pub(super) async fn load(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &Uuid,
        election_event_id: &Uuid,
        area_id: &Uuid,
    ) -> Result<Self> {
        let rows = get_area_elections_for_notification(
            hasura_transaction,
            tenant_id,
            election_event_id,
            area_id,
        )
        .await?;
        let mut loaded = AreaElections::default();
        let mut first = true;
        for row in rows {
            if first {
                loaded.event = read_status(row.event_status);
                loaded.area = row
                    .area_presentation
                    .and_then(|presentation| serde_json::from_value(presentation).ok());
                first = false;
            }
            if !has_ballot(row.ballot_eml.as_deref())
                || loaded
                    .elections
                    .iter()
                    .any(|election| election.id == row.election_id)
            {
                continue;
            }
            loaded.elections.push(AreaElection {
                id: row.election_id,
                status: read_status(row.election_status),
                channels: row
                    .voting_channels
                    .and_then(|channels| serde_json::from_value(channels).ok()),
            });
        }
        Ok(loaded)
    }

    /// The elections the voter of `vote` could still vote in when it was
    /// cast: those with a ballot, of the session's authorized ones, that were
    /// open on its channel at its time. The vote's own election is always
    /// one of them: a vote accepted in a grace period is cast after its
    /// election closed.
    pub(super) fn required_at(&self, vote: &Vote) -> Vec<Uuid> {
        let authorized: Option<Vec<Uuid>> = vote.authorized_election_ids.as_ref().map(|ids| {
            ids.iter()
                .filter_map(|id| Uuid::parse_str(id).ok())
                .collect()
        });
        let mut required: Vec<Uuid> = self
            .elections
            .iter()
            .filter(|election| {
                authorized
                    .as_ref()
                    .map_or(true, |authorized| authorized.contains(&election.id))
            })
            .filter(|election| match (&election.status, &self.event) {
                (Some(status), Some(event)) => was_election_open_for_voting_at(
                    status,
                    event,
                    election.channels.as_ref(),
                    self.area.as_ref(),
                    vote.is_kiosk(),
                    vote.created_at,
                ),
                _ => true,
            })
            .map(|election| election.id)
            .collect();
        if !required.contains(&vote.election_id) {
            required.push(vote.election_id);
        }
        required
    }
}

/// The vote that finished a voter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Completion {
    pub vote_id: Uuid,
    /// When it was cast: the time the notification reports.
    pub voted_at: DateTime<Utc>,
}

/// The vote that finished the voter of `votes`, their valid votes in the
/// order they were cast: the first after which every election `required_at`
/// gives for it has a valid vote. `None` while the voter has ballots left.
pub(super) fn completion<'a>(
    votes: impl IntoIterator<Item = &'a Vote>,
    required_at: impl Fn(&Vote) -> Vec<Uuid>,
) -> Option<Completion> {
    let mut voted = HashSet::new();
    for vote in votes {
        voted.insert(vote.election_id);
        if required_at(vote)
            .iter()
            .all(|election| voted.contains(election))
        {
            return Some(Completion {
                vote_id: vote.id,
                voted_at: vote.created_at,
            });
        }
    }
    None
}

/// The elections of each area, read once per area.
#[derive(Default)]
pub(super) struct Areas(HashMap<Uuid, AreaElections>);

impl Areas {
    /// The vote that finished the voter of `votes`, their valid votes in the
    /// order they were cast (see [`completion`]).
    pub(super) async fn completion(
        &mut self,
        hasura_transaction: &Transaction<'_>,
        votes: &[&Vote],
    ) -> Result<Option<Completion>> {
        for vote in votes {
            if !self.0.contains_key(&vote.area_id) {
                let elections = AreaElections::load(
                    hasura_transaction,
                    &vote.tenant_id,
                    &vote.election_event_id,
                    &vote.area_id,
                )
                .await?;
                self.0.insert(vote.area_id, elections);
            }
        }
        Ok(completion(votes.iter().copied(), |vote| {
            self.0
                .get(&vote.area_id)
                .map(|area| area.required_at(vote))
                .unwrap_or_else(|| vec![vote.election_id])
        }))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use chrono::Duration;
    use sequent_core::ballot::{Contest, PeriodDates, VotingStatus};

    /// The EML of a ballot style with one contest per item of `acclaimed`.
    pub(in crate::services::vote_notifications) fn style_eml(acclaimed: &[Option<bool>]) -> String {
        let contests = acclaimed
            .iter()
            .enumerate()
            .map(|(index, is_acclaimed)| Contest {
                id: format!("contest-{index}"),
                is_acclaimed: *is_acclaimed,
                ..Default::default()
            })
            .collect();
        serde_json::to_string(&BallotStyle {
            id: String::new(),
            tenant_id: String::new(),
            election_event_id: String::new(),
            election_id: String::new(),
            num_allowed_revotes: None,
            description: None,
            public_key: None,
            area_id: String::new(),
            area_presentation: None,
            contests,
            election_event_presentation: None,
            election_presentation: None,
            election_dates: None,
            election_event_annotations: None,
            election_annotations: None,
            area_annotations: None,
            multi_contest_encoding_mode: None,
        })
        .unwrap()
    }

    #[test]
    fn a_style_with_only_acclaimed_contests_has_no_ballot() {
        let has = |acclaimed: &[Option<bool>]| has_ballot(Some(&style_eml(acclaimed)));
        assert!(has_ballot(None));
        assert!(has_ballot(Some("not json")));
        assert!(has(&[]));
        assert!(has(&[Some(true), Some(false)]));
        assert!(has(&[None]));
        assert!(!has(&[Some(true), Some(true)]));
    }

    fn time(minutes: i64) -> DateTime<Utc> {
        DateTime::<Utc>::UNIX_EPOCH + Duration::minutes(minutes)
    }

    fn vote(election: Uuid, minutes: i64) -> Vote {
        Vote {
            id: Uuid::new_v4(),
            tenant_id: Uuid::nil(),
            election_event_id: Uuid::nil(),
            election_id: election,
            area_id: Uuid::nil(),
            voter_id: "voter".to_string(),
            status: CastVoteStatus::Valid.to_string(),
            created_at: time(minutes),
            notification: Some(Status::Pending),
            next_attempt_at: None,
            voting_channel: Some(VotingStatusChannel::ONLINE),
            authorized_election_ids: None,
        }
    }

    /// An election open online from `opened` to `closed` (minutes).
    fn election(opened: Option<i64>, closed: Option<i64>) -> AreaElection {
        let status = ElectionStatus {
            voting_status: if closed.is_some() {
                VotingStatus::CLOSED
            } else if opened.is_some() {
                VotingStatus::OPEN
            } else {
                VotingStatus::NOT_STARTED
            },
            voting_period_dates: PeriodDates {
                first_started_at: opened.map(time),
                last_started_at: opened.map(time),
                first_stopped_at: closed.map(time),
                last_stopped_at: closed.map(time),
                ..Default::default()
            },
            ..Default::default()
        };
        AreaElection {
            id: Uuid::new_v4(),
            status: Some(status),
            channels: None,
        }
    }

    fn area(elections: Vec<AreaElection>) -> AreaElections {
        AreaElections {
            elections,
            event: Some(ElectionEventStatus {
                voting_status: VotingStatus::OPEN,
                voting_period_dates: PeriodDates {
                    first_started_at: Some(time(0)),
                    last_started_at: Some(time(0)),
                    ..Default::default()
                },
                ..Default::default()
            }),
            area: None,
        }
    }

    fn finished(area: &AreaElections, votes: &[Vote]) -> Option<Completion> {
        completion(votes, |vote| area.required_at(vote))
    }

    #[test]
    fn a_voter_finishes_with_a_vote_in_every_open_election() {
        let area = area(vec![election(Some(0), None), election(Some(0), None)]);
        let (a, b) = (area.elections[0].id, area.elections[1].id);
        let first = vote(a, 10);
        assert_eq!(finished(&area, &[first.clone()]), None);
        let second = vote(b, 20);
        let revote = vote(a, 30);
        let votes = [first, second.clone(), revote];
        assert_eq!(
            finished(&area, &votes),
            Some(Completion {
                vote_id: second.id,
                voted_at: time(20),
            })
        );
    }

    #[test]
    fn an_election_closed_before_the_vote_is_not_waited_for() {
        // B closed at 15: a voter who votes only in A at 20 has finished, as
        // the voting portal sends them to the end of voting.
        let area = area(vec![election(Some(0), None), election(Some(0), Some(15))]);
        let a = area.elections[0].id;
        let late = vote(a, 20);
        assert_eq!(finished(&area, &[late.clone()]).unwrap().vote_id, late.id);
        // Before B closed, the same vote left B to vote in.
        assert_eq!(finished(&area, &[vote(a, 10)]), None);
    }

    #[test]
    fn an_election_not_open_yet_is_not_waited_for() {
        // B opens at 30: a vote in A at 20 finishes the voter.
        let area = area(vec![election(Some(0), None), election(Some(30), None)]);
        let (a, b) = (area.elections[0].id, area.elections[1].id);
        let early = vote(a, 20);
        assert_eq!(finished(&area, &[early.clone()]).unwrap().vote_id, early.id);
        // A vote in A after B opened needs one in B too.
        assert_eq!(finished(&area, &[vote(a, 40)]), None);
        let both = [vote(a, 40), vote(b, 50)];
        assert_eq!(finished(&area, &both).unwrap().vote_id, both[1].id);
    }

    #[test]
    fn a_vote_cast_in_a_grace_period_finishes_its_voter() {
        // A closed at 15 and its vote was accepted at 16.
        let area = area(vec![election(Some(0), Some(15))]);
        let grace = vote(area.elections[0].id, 16);
        assert_eq!(finished(&area, &[grace.clone()]).unwrap().vote_id, grace.id);
    }

    #[test]
    fn a_session_authorized_for_some_elections_needs_only_those() {
        let area = area(vec![election(Some(0), None), election(Some(0), None)]);
        let a = area.elections[0].id;
        let mut only_a = vote(a, 10);
        only_a.authorized_election_ids = Some(vec![a.to_string(), "not an id".to_string()]);
        assert_eq!(
            finished(&area, &[only_a.clone()]).unwrap().vote_id,
            only_a.id
        );
        assert_eq!(finished(&area, &[vote(a, 10)]), None);
    }

    #[test]
    fn a_status_that_cannot_be_read_keeps_the_election_required() {
        let mut area = area(vec![election(Some(0), None), election(Some(0), Some(5))]);
        area.elections[1].status = None;
        assert_eq!(finished(&area, &[vote(area.elections[0].id, 10)]), None);
        let mut area = area.clone();
        area.elections[1] = election(Some(0), Some(5));
        area.event = None;
        assert_eq!(finished(&area, &[vote(area.elections[0].id, 10)]), None);
    }

    #[test]
    fn a_kiosk_vote_reads_the_kiosk_channel() {
        // Online open, kiosk never opened: a kiosk vote in A needs nothing in B.
        let area = area(vec![election(Some(0), None), election(Some(0), None)]);
        let mut kiosk = vote(area.elections[0].id, 10);
        kiosk.voting_channel = Some(VotingStatusChannel::KIOSK);
        assert_eq!(finished(&area, &[kiosk.clone()]).unwrap().vote_id, kiosk.id);
    }

    #[test]
    fn a_vote_is_read_with_its_channel_and_authorized_elections() {
        let annotations = serde_json::json!({
            "voting_channel": "KIOSK",
            status::ANNOTATION: {"authorized_election_ids": ["a"]},
        });
        let channel: Option<VotingStatusChannel> =
            serde_json::from_value(annotations["voting_channel"].clone()).ok();
        assert_eq!(channel, Some(VotingStatusChannel::KIOSK));
        assert_eq!(
            status::authorized_election_ids(Some(&annotations)),
            Some(vec!["a".to_string()])
        );
    }
}
