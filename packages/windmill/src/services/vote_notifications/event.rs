// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The votes as vote notifications read them, and the notifications a voter's
//! votes give under the policies of their election event ([`Given`]). They
//! are read from the committed votes when they are needed.
//!
//! With `all-ballots-cast` a voter gives a notification with the vote that
//! finished them: the first of their valid votes, in the order they were
//! cast, after which they had a valid vote in every election they could still
//! vote in when that vote was cast. These are the elections of their area
//! with a ballot published by then, their session was authorized for, and
//! that were open on the vote's channel at the vote's time, by the rule the
//! voting portal applies to send a voter to the end of voting
//! (`sequent_core::services::voting_availability`).
//!
//! With `each-election` they give one with their first valid vote in each
//! election. With the revote policy `every-vote`, each valid vote after the
//! one that gave a notification gives another.

use crate::postgres::ballot_style::get_area_elections_for_notification;
use crate::services::cast_votes::CastVoteStatus;
use crate::services::vote_notifications::settings::EventPolicies;
use crate::services::vote_notifications::status::{self, State, Status};
use crate::services::vote_notifications::webhook::NAME;
use anyhow::Result;
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use sequent_core::ballot::{
    AreaPresentation, BallotStyle, ElectionEventStatus, ElectionStatus, VotingStatusChannel,
};
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::services::voting_availability::was_election_open_for_voting_at;
use sequent_core::types::hasura::core::VotingChannels;
use sequent_core::types::vote_notification::{
    VoteNotificationPolicy, VoteNotificationRevotePolicy,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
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
    pub notification: State,
    /// When an administrator had the notification sent again, if they did.
    pub requested_at: Option<DateTime<Utc>>,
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
        let status: Option<String> = row.try_get("notification_status")?;
        Ok(Vote {
            id: row.try_get("id")?,
            tenant_id: row.try_get("tenant_id")?,
            election_event_id: row.try_get("election_event_id")?,
            election_id: row.try_get("election_id")?,
            area_id: row.try_get("area_id")?,
            voter_id: row.try_get("voter_id_string")?,
            status: row.try_get("status")?,
            created_at: row.try_get("created_at")?,
            notification: State {
                status: status.and_then(|status| Status::from_str(&status).ok()),
                next_attempt_at: row.try_get("notification_next_attempt_at")?,
                id: row.try_get("notification_id")?,
            },
            requested_at: row.try_get("notification_requested_at")?,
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

    /// When the backoff and the retry window of its notification start: when
    /// it was cast, or had its notification sent again.
    pub fn since(&self) -> DateTime<Utc> {
        self.requested_at
            .map_or(self.created_at, |at| at.max(self.created_at))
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

/// An election with a ballot for an area, with what tells when it could be
/// voted in.
#[derive(Debug, Clone)]
pub(super) struct AreaElection {
    pub id: Uuid,
    /// When its ballot was first published for the area, also by a
    /// publication that a later one replaced.
    pub first_published_at: DateTime<Utc>,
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
                first_published_at: row.first_published_at,
                status: read_status(row.election_status),
                channels: row
                    .voting_channels
                    .and_then(|channels| serde_json::from_value(channels).ok()),
            });
        }
        Ok(loaded)
    }

    /// The elections the voter of `vote` could still vote in when it was
    /// cast: those with a ballot published by then, of the session's
    /// authorized ones, that were open on its channel at its time. The vote's
    /// own election is always one of them: a vote accepted in a grace period
    /// is cast after its election closed.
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
                    .is_none_or(|authorized| authorized.contains(&election.id))
            })
            .filter(|election| election.first_published_at <= vote.created_at)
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

/// The vote that finished the voter of `votes`, their valid votes in the
/// order they were cast: the first after which every election `required_at`
/// gives for it has a valid vote. `None` while the voter has ballots left.
pub(super) fn completion<'a>(
    votes: impl IntoIterator<Item = &'a Vote>,
    required_at: impl Fn(&Vote) -> Vec<Uuid>,
) -> Option<&'a Vote> {
    let mut voted = HashSet::new();
    votes.into_iter().find(|vote| {
        voted.insert(vote.election_id);
        required_at(vote)
            .iter()
            .all(|election| voted.contains(election))
    })
}

/// A notification that the votes of a voter give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Given {
    /// Its [`notification_id`].
    pub id: Uuid,
    /// The election it is of, when each election is notified of on its own.
    pub election_id: Option<Uuid>,
    /// The vote that gives it.
    pub vote_id: Uuid,
    /// When that vote was cast: the time the notification reports.
    pub voted_at: DateTime<Utc>,
}

/// The ID of a notification of a voter in an election event: of `election`
/// when each election is notified of on its own, and of the vote `again` when
/// it is one cast after the voter had been notified of. It is made of them,
/// so every attempt, a notification sent twice and the reconciliation all
/// give the same notification the same ID.
pub(super) fn notification_id(
    election_event_id: &Uuid,
    voter_id: &str,
    election: Option<&Uuid>,
    again: Option<&Uuid>,
) -> Uuid {
    let mut hash = Sha256::new();
    hash.update(b"vote-notification\0");
    hash.update(election_event_id.as_bytes());
    hash.update(NAME.as_bytes());
    hash.update(b"\0");
    hash.update(voter_id.as_bytes());
    if let Some(election) = election {
        hash.update(b"\0election\0");
        hash.update(election.as_bytes());
    }
    if let Some(vote) = again {
        hash.update(b"\0vote\0");
        hash.update(vote.as_bytes());
    }
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.finalize()[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// The notifications that `votes` give under `policies`, in their order.
/// `votes` are the valid votes of one voter in the order they were cast, and
/// `completion` the one that finished them.
pub(super) fn given(
    policies: &EventPolicies,
    votes: &[&Vote],
    completion: Option<Uuid>,
) -> Vec<Given> {
    let mut finished = false;
    let mut notified = HashSet::new();
    let mut given = Vec::new();
    for vote in votes {
        finished |= completion == Some(vote.id);
        let election_id = match policies.notify {
            VoteNotificationPolicy::EachElection => Some(vote.election_id),
            VoteNotificationPolicy::AllBallotsCast if finished => None,
            VoteNotificationPolicy::AllBallotsCast | VoteNotificationPolicy::Disabled => continue,
        };
        let again = !notified.insert(election_id);
        if again && policies.revote == VoteNotificationRevotePolicy::FirstVote {
            continue;
        }
        given.push(Given {
            id: notification_id(
                &vote.election_event_id,
                &vote.voter_id,
                election_id.as_ref(),
                again.then_some(&vote.id),
            ),
            election_id,
            vote_id: vote.id,
            voted_at: vote.created_at,
        });
    }
    given
}

/// The elections of each area, read once per area.
#[derive(Default)]
pub(super) struct Areas(HashMap<Uuid, AreaElections>);

impl Areas {
    /// The notifications that `votes` give under `policies` (see [`given`]).
    pub(super) async fn given(
        &mut self,
        hasura_transaction: &Transaction<'_>,
        policies: &EventPolicies,
        votes: &[&Vote],
    ) -> Result<Vec<Given>> {
        let completion = match policies.notify {
            VoteNotificationPolicy::AllBallotsCast => {
                self.completion(hasura_transaction, votes).await?
            }
            VoteNotificationPolicy::EachElection | VoteNotificationPolicy::Disabled => None,
        };
        Ok(given(policies, votes, completion.map(|vote| vote.id)))
    }

    /// The vote that finished the voter of `votes`, their valid votes in the
    /// order they were cast (see [`completion`]).
    pub(super) async fn completion<'a>(
        &mut self,
        hasura_transaction: &Transaction<'_>,
        votes: &[&'a Vote],
    ) -> Result<Option<&'a Vote>> {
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

    /// A valid vote in `election`, cast so many minutes after an epoch.
    pub(in crate::services::vote_notifications) fn vote(election: Uuid, minutes: i64) -> Vote {
        Vote {
            id: Uuid::new_v4(),
            tenant_id: Uuid::nil(),
            election_event_id: Uuid::nil(),
            election_id: election,
            area_id: Uuid::nil(),
            voter_id: "voter".to_string(),
            status: CastVoteStatus::Valid.to_string(),
            created_at: time(minutes),
            notification: State::default(),
            requested_at: None,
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
            first_published_at: time(0),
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

    fn finished(area: &AreaElections, votes: &[Vote]) -> Option<Uuid> {
        completion(votes, |vote| area.required_at(vote)).map(|vote| vote.id)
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
        assert_eq!(finished(&area, &votes), Some(second.id));
    }

    #[test]
    fn an_election_closed_before_the_vote_is_not_waited_for() {
        // B closed at 15: a voter who votes only in A at 20 has finished, as
        // the voting portal sends them to the end of voting.
        let area = area(vec![election(Some(0), None), election(Some(0), Some(15))]);
        let a = area.elections[0].id;
        let late = vote(a, 20);
        assert_eq!(finished(&area, &[late.clone()]), Some(late.id));
        // Before B closed, the same vote left B to vote in.
        assert_eq!(finished(&area, &[vote(a, 10)]), None);
    }

    #[test]
    fn an_election_not_open_yet_is_not_waited_for() {
        // B opens at 30: a vote in A at 20 finishes the voter.
        let area = area(vec![election(Some(0), None), election(Some(30), None)]);
        let (a, b) = (area.elections[0].id, area.elections[1].id);
        let early = vote(a, 20);
        assert_eq!(finished(&area, &[early.clone()]), Some(early.id));
        // A vote in A after B opened needs one in B too.
        assert_eq!(finished(&area, &[vote(a, 40)]), None);
        let both = [vote(a, 40), vote(b, 50)];
        assert_eq!(finished(&area, &both), Some(both[1].id));
    }

    #[test]
    fn an_election_not_published_yet_is_not_waited_for() {
        // B was open from the start, and its ballot was published at 30.
        let mut area = area(vec![election(Some(0), None), election(Some(0), None)]);
        area.elections[1].first_published_at = time(30);
        let (a, b) = (area.elections[0].id, area.elections[1].id);
        let early = vote(a, 20);
        assert_eq!(finished(&area, &[early.clone()]), Some(early.id));
        assert_eq!(finished(&area, &[vote(a, 30)]), None);
        // The vote's own election always counts.
        assert_eq!(finished(&area, &[vote(b, 20)]), None);
    }

    #[test]
    fn a_vote_cast_in_a_grace_period_finishes_its_voter() {
        // A closed at 15 and its vote was accepted at 16.
        let area = area(vec![election(Some(0), Some(15))]);
        let grace = vote(area.elections[0].id, 16);
        assert_eq!(finished(&area, &[grace.clone()]), Some(grace.id));
    }

    #[test]
    fn a_session_authorized_for_some_elections_needs_only_those() {
        let area = area(vec![election(Some(0), None), election(Some(0), None)]);
        let a = area.elections[0].id;
        let mut only_a = vote(a, 10);
        only_a.authorized_election_ids = Some(vec![a.to_string(), "not an id".to_string()]);
        assert_eq!(finished(&area, &[only_a.clone()]), Some(only_a.id));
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
        assert_eq!(finished(&area, &[kiosk.clone()]), Some(kiosk.id));
    }

    #[test]
    fn what_a_voter_gives_follows_the_policies_of_the_election_event() {
        use VoteNotificationPolicy::{AllBallotsCast, Disabled, EachElection};
        use VoteNotificationRevotePolicy::{EveryVote, FirstVote};
        // The voter casts both ballots, then votes again in each election.
        let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
        let votes = [
            vote(first, 10),
            vote(second, 20),
            vote(first, 30),
            vote(second, 40),
        ];
        let [a, b, c, d] = [0, 1, 2, 3].map(|index: usize| votes[index].id);
        let votes: Vec<&Vote> = votes.iter().collect();
        let gives = |notify, revote, votes: &[&Vote], completion| -> Vec<(Uuid, Option<Uuid>)> {
            given(&EventPolicies { notify, revote }, votes, completion)
                .into_iter()
                .map(|given| (given.vote_id, given.election_id))
                .collect()
        };
        let all = |notify, revote| gives(notify, revote, &votes, Some(b));
        assert_eq!(all(AllBallotsCast, FirstVote), [(b, None)]);
        assert_eq!(
            all(AllBallotsCast, EveryVote),
            [(b, None), (c, None), (d, None)]
        );
        assert_eq!(
            all(EachElection, FirstVote),
            [(a, Some(first)), (b, Some(second))]
        );
        assert_eq!(
            all(EachElection, EveryVote),
            [
                (a, Some(first)),
                (b, Some(second)),
                (c, Some(first)),
                (d, Some(second)),
            ]
        );
        assert!(all(Disabled, EveryVote).is_empty());

        // A voter with a ballot left gives nothing until it is cast, unless
        // each election is notified of on its own.
        assert!(gives(AllBallotsCast, EveryVote, &votes[..1], None).is_empty());
        assert_eq!(
            gives(EachElection, FirstVote, &votes[..1], None),
            [(a, Some(first))]
        );
    }

    #[test]
    fn a_notification_keeps_its_id() {
        let [event, election, again] = [1, 2, 3].map(Uuid::from_u128);
        let id = |election, again| notification_id(&event, "voter", election, again).to_string();
        // The receivers know the notifications by them: they cannot change.
        assert_eq!(id(None, None), "a873136c-740d-8948-bca6-d87b440ea5aa");
        assert_eq!(
            id(Some(&election), None),
            "61576947-9aac-8130-807f-7641d51885e9"
        );
        assert_eq!(
            id(None, Some(&again)),
            "d5635671-965e-8816-8891-d4de33ccf0e2"
        );
        assert_eq!(
            id(Some(&election), Some(&again)),
            "70244e97-02ea-8227-956f-a2b083ef1df5"
        );
        // Only a later vote is part of its notification's ID.
        let votes = [vote(election, 10), vote(election, 20)];
        let ids: Vec<Uuid> = given(
            &EventPolicies {
                notify: VoteNotificationPolicy::EachElection,
                revote: VoteNotificationRevotePolicy::EveryVote,
            },
            &votes.iter().collect::<Vec<_>>(),
            None,
        )
        .into_iter()
        .map(|given| given.id)
        .collect();
        let id = |again| notification_id(&Uuid::nil(), "voter", Some(&election), again);
        assert_eq!(ids, [id(None), id(Some(&votes[1].id))]);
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
