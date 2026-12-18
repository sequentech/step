// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The votes as vote notifications read them, and what a vote gives under
//! the election event's policies: whether its voter has cast all their
//! ballots, or their first in an election. It is read from the committed
//! votes when it is needed, so it is not stored.

use crate::postgres::ballot_style::get_published_area_ballot_emls;
use crate::postgres::cast_vote::get_voter_valid_cast_vote_annotations;
use crate::services::cast_votes::CastVoteStatus;
use crate::services::vote_notifications::marker::{Marker, Status};
use crate::services::vote_notifications::settings::EventPolicies;
use anyhow::Result;
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use sequent_core::ballot::BallotStyle;
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::types::vote_notification::{
    VoteNotificationPolicy, VoteNotificationRevotePolicy,
};
use serde_json::Value;
use std::collections::HashSet;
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
    /// The vote's notification marker, when it has one.
    pub notification: Option<Marker>,
}

impl TryFrom<Row> for Vote {
    type Error = anyhow::Error;
    fn try_from(row: Row) -> Result<Self> {
        Ok(Vote {
            id: row.try_get("id")?,
            tenant_id: row.try_get("tenant_id")?,
            election_event_id: row.try_get("election_event_id")?,
            election_id: row.try_get("election_id")?,
            area_id: row.try_get("area_id")?,
            voter_id: row.try_get("voter_id_string")?,
            status: row.try_get("status")?,
            created_at: row.try_get("created_at")?,
            notification: Marker::of(row.try_get::<_, Option<Value>>("annotations")?.as_ref()),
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

/// The elections with a ballot to cast for an area: those with a published
/// ballot style for it, as the voting portal lists them, that has a ballot.
#[instrument(skip(hasura_transaction), err)]
pub(super) async fn elections_with_ballot(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    area_id: &Uuid,
) -> Result<Vec<Uuid>> {
    let styles =
        get_published_area_ballot_emls(hasura_transaction, tenant_id, election_event_id, area_id)
            .await?;
    let mut elections = Vec::new();
    for (election_id, ballot_eml) in styles {
        if has_ballot(ballot_eml.as_deref()) && !elections.contains(&election_id) {
            elections.push(election_id);
        }
    }
    Ok(elections)
}

/// `elections` without the ones outside `authorized_election_ids`, when the
/// voter's session was authorized for some elections only. An ID of that
/// list that cannot be read is left out, as the election it names would be.
pub(super) fn authorized_only(
    mut elections: Vec<Uuid>,
    authorized_election_ids: Option<&[String]>,
) -> Vec<Uuid> {
    if let Some(authorized) = authorized_election_ids {
        let authorized: Vec<Uuid> = authorized
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect();
        elections.retain(|election_id| authorized.contains(election_id));
    }
    elections
}

/// The elections the voter of `vote` has a ballot to cast in: those of the
/// vote's area that the voter's session was authorized for.
#[instrument(
    skip(hasura_transaction, vote, authorized_election_ids),
    fields(cast_vote_id = %vote.id),
    err
)]
pub(super) async fn required_elections(
    hasura_transaction: &Transaction<'_>,
    vote: &Vote,
    authorized_election_ids: Option<&[String]>,
) -> Result<Vec<Uuid>> {
    let elections = elections_with_ballot(
        hasura_transaction,
        &vote.tenant_id,
        &vote.election_event_id,
        &vote.area_id,
    )
    .await?;
    Ok(authorized_only(elections, authorized_election_ids))
}

/// Whether a voter with a valid vote in the `voted` elections has cast all
/// their ballots: one in every one of `required`. With no election to vote
/// in there is nothing to have finished.
pub(super) fn all_cast(required: &[Uuid], voted: &HashSet<Uuid>) -> bool {
    !required.is_empty() && required.iter().all(|election| voted.contains(election))
}

/// Which of a voter's votes finishes them: the first, in the order they
/// were cast, that leaves a valid vote in every required election.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Finishing {
    /// The voter has ballots left.
    None,
    /// A vote cast before this one: the voter had finished already.
    Earlier,
    This,
    /// A vote cast after this one, with the status of its marker.
    Later(Option<Status>),
}

impl Finishing {
    /// Whether the vote it was read for is the one to notify. That is the
    /// finishing vote. An earlier vote stands in for it only when the
    /// finishing one was settled as giving no notification: its task ran
    /// before this vote was committed, and did not see the voter finished.
    pub(super) fn notifies(self) -> bool {
        matches!(
            self,
            Finishing::This | Finishing::Later(None | Some(Status::NotDue))
        )
    }
}

/// Which of `votes`, a voter's valid votes in the order they were cast as
/// (vote, election, marker status), finishes the voter for the vote `this`.
pub(super) fn finishing(
    required: &[Uuid],
    votes: &[(Uuid, Uuid, Option<Status>)],
    this: &Uuid,
) -> Finishing {
    let mut voted = HashSet::new();
    let mut after_this = false;
    for (vote, election, status) in votes {
        voted.insert(*election);
        if all_cast(required, &voted) {
            return match (vote == this, after_this) {
                (true, _) => Finishing::This,
                (false, true) => Finishing::Later(*status),
                (false, false) => Finishing::Earlier,
            };
        }
        after_this |= vote == this;
    }
    Finishing::None
}

/// What a vote gives under the policies of its election event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Due {
    /// Nothing so far: the voter has ballots left to cast.
    Nothing,
    /// Nothing: another vote of the voter is the one notified of.
    Duplicate,
    /// The notification of the voter, or of the voter in the vote's
    /// election.
    First,
    /// A notification of its own, of a voter already notified of.
    Again,
}

impl Due {
    /// What a vote cast after the one notified of gives.
    fn later(revote: VoteNotificationRevotePolicy) -> Self {
        match revote {
            VoteNotificationRevotePolicy::FirstVote => Due::Duplicate,
            VoteNotificationRevotePolicy::EveryVote => Due::Again,
        }
    }

    pub(super) fn notifies(self) -> bool {
        matches!(self, Due::First | Due::Again)
    }
}

/// What the vote `this` gives, among `votes`: its voter's valid votes in
/// the order they were cast, as (vote, election, marker status). `required`
/// are the elections the voter has a ballot in, read only when the voter
/// must cast them all.
fn due(
    policies: &EventPolicies,
    required: &[Uuid],
    votes: &[(Uuid, Uuid, Option<Status>)],
    this: &Uuid,
) -> Due {
    match policies.notify {
        VoteNotificationPolicy::Disabled => Due::Nothing,
        VoteNotificationPolicy::AllBallotsCast => match finishing(required, votes, this) {
            Finishing::None => Due::Nothing,
            finishing if finishing.notifies() => Due::First,
            Finishing::Earlier => Due::later(policies.revote),
            _ => Due::Duplicate,
        },
        VoteNotificationPolicy::EachElection => {
            let Some((_, election, _)) = votes.iter().find(|(vote, _, _)| vote == this) else {
                return Due::Nothing;
            };
            let first = votes
                .iter()
                .find(|(_, of, _)| of == election)
                .map(|(vote, _, _)| vote);
            if first == Some(this) {
                Due::First
            } else {
                Due::later(policies.revote)
            }
        }
    }
}

/// The valid votes of the voter of `vote`, in the order they were cast, as
/// (vote, election, marker status).
#[instrument(skip_all, fields(cast_vote_id = %vote.id), err)]
pub(super) async fn voter_votes(
    hasura_transaction: &Transaction<'_>,
    vote: &Vote,
) -> Result<Vec<(Uuid, Uuid, Option<Status>)>> {
    Ok(get_voter_valid_cast_vote_annotations(
        hasura_transaction,
        &vote.tenant_id,
        &vote.election_event_id,
        &vote.voter_id,
    )
    .await?
    .into_iter()
    .map(|(id, election_id, annotations)| {
        let marker = Marker::of(annotations.as_ref());
        (id, election_id, marker.map(|marker| marker.status))
    })
    .collect())
}

/// What `vote` gives under `policies`, read from its voter's valid votes.
/// `authorized_election_ids` are the elections the voter's session was
/// authorized for, when known.
#[instrument(
    skip(hasura_transaction, vote, authorized_election_ids),
    fields(cast_vote_id = %vote.id),
    err
)]
pub(super) async fn notification_due(
    hasura_transaction: &Transaction<'_>,
    vote: &Vote,
    policies: &EventPolicies,
    authorized_election_ids: Option<&[String]>,
) -> Result<Due> {
    let required = match policies.notify {
        VoteNotificationPolicy::AllBallotsCast => {
            required_elections(hasura_transaction, vote, authorized_election_ids).await?
        }
        _ => Vec::new(),
    };
    let votes = voter_votes(hasura_transaction, vote).await?;
    Ok(due(policies, &required, &votes, &vote.id))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use sequent_core::ballot::Contest;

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

    #[test]
    fn all_ballots_are_cast_with_a_vote_in_every_required_election() {
        let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
        let voted = HashSet::from([first]);
        assert!(all_cast(&[first], &voted));
        assert!(!all_cast(&[first, second], &voted));
        assert!(!all_cast(&[], &voted));
        let authorized = [first.to_string(), "not an id".to_string()];
        assert_eq!(
            authorized_only(vec![first, second], Some(&authorized)),
            [first]
        );
        assert_eq!(authorized_only(vec![first, second], None), [first, second]);
    }

    #[test]
    fn one_vote_of_a_voter_is_the_one_to_notify() {
        let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
        let [a, b, c] = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
        let required = [first, second];
        let pending = Some(Status::Pending);
        let votes = [
            (a, first, pending),
            (b, second, pending),
            (c, first, pending),
        ];
        assert_eq!(finishing(&required, &votes[..1], &a), Finishing::None);
        // Whatever the order the votes are read in, only the second notifies.
        assert_eq!(finishing(&required, &votes, &a), Finishing::Later(pending));
        assert_eq!(finishing(&required, &votes, &b), Finishing::This);
        assert_eq!(finishing(&required, &votes, &c), Finishing::Earlier);
        let notifying: Vec<bool> = [a, b, c]
            .iter()
            .map(|vote| finishing(&required, &votes, vote).notifies())
            .collect();
        assert_eq!(notifying, [false, true, false]);
        // The finishing vote gave nothing: the earlier one notifies.
        for (status, notifies) in [
            (Some(Status::NotDue), true),
            (None, true),
            (Some(Status::Delivered), false),
            (Some(Status::Failed), false),
            (Some(Status::Expired), false),
        ] {
            assert_eq!(Finishing::Later(status).notifies(), notifies);
        }
    }

    #[test]
    fn what_a_vote_gives_follows_the_policies_of_its_event() {
        let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
        let [a, b, c, d] = [
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        ];
        let required = [first, second];
        let pending = Some(Status::Pending);
        // The voter casts both ballots, then votes again in each election.
        let votes = [
            (a, first, pending),
            (b, second, pending),
            (c, first, pending),
            (d, second, pending),
        ];
        let given = |notify, revote| -> Vec<Due> {
            let policies = EventPolicies { notify, revote };
            [a, b, c, d]
                .iter()
                .map(|vote| due(&policies, &required, &votes, vote))
                .collect()
        };
        use VoteNotificationPolicy::{AllBallotsCast, Disabled, EachElection};
        use VoteNotificationRevotePolicy::{EveryVote, FirstVote};
        assert_eq!(
            given(AllBallotsCast, FirstVote),
            [Due::Duplicate, Due::First, Due::Duplicate, Due::Duplicate]
        );
        assert_eq!(
            given(AllBallotsCast, EveryVote),
            [Due::Duplicate, Due::First, Due::Again, Due::Again]
        );
        assert_eq!(
            given(EachElection, FirstVote),
            [Due::First, Due::First, Due::Duplicate, Due::Duplicate]
        );
        assert_eq!(
            given(EachElection, EveryVote),
            [Due::First, Due::First, Due::Again, Due::Again]
        );
        assert_eq!(given(Disabled, EveryVote), [Due::Nothing; 4]);

        // A voter with a ballot left gives nothing until it is cast, unless
        // each election is notified of on its own.
        let all = EventPolicies {
            notify: AllBallotsCast,
            revote: EveryVote,
        };
        let each = EventPolicies {
            notify: EachElection,
            revote: FirstVote,
        };
        assert_eq!(due(&all, &required, &votes[..1], &a), Due::Nothing);
        assert_eq!(due(&each, &required, &votes[..1], &a), Due::First);
        // A vote that is not among the voter's valid ones gives nothing.
        assert_eq!(due(&each, &required, &votes[..1], &b), Due::Nothing);
        assert!(Due::First.notifies() && Due::Again.notifies());
        assert!(!Due::Nothing.notifies() && !Due::Duplicate.notifies());
    }
}
