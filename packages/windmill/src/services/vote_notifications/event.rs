// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The votes as vote notifications read them, and whether a voter has cast
//! all their ballots: the event a notification is sent for. It is read from
//! the committed votes when it is needed, so it is not stored.

use crate::services::cast_votes::CastVoteStatus;
use crate::services::vote_notifications::marker::{Marker, Status};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::GenericClient;
use sequent_core::ballot::BallotStyle;
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use serde_json::Value;
use std::collections::HashSet;
use tokio_postgres::Row;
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

/// The columns [`Vote::from_row`] reads, and the votes it can read.
pub(crate) const VOTE_COLUMNS: &str =
    "id, election_id, area_id, voter_id_string, status, created_at, annotations";
pub(crate) const VOTE_IS_COMPLETE: &str = "election_id IS NOT NULL AND area_id IS NOT NULL \
     AND voter_id_string IS NOT NULL AND created_at IS NOT NULL";

impl Vote {
    pub(crate) fn from_row(row: &Row, tenant_id: &Uuid, election_event_id: &Uuid) -> Result<Self> {
        Ok(Vote {
            id: row.try_get(0)?,
            tenant_id: *tenant_id,
            election_event_id: *election_event_id,
            election_id: row.try_get(1)?,
            area_id: row.try_get(2)?,
            voter_id: row.try_get(3)?,
            status: row.try_get(4)?,
            created_at: row.try_get(5)?,
            notification: Marker::of(row.try_get::<_, Option<Value>>(6)?.as_ref()),
        })
    }

    pub fn is_valid(&self) -> bool {
        self.status == CastVoteStatus::Valid.to_string()
    }

    pub fn is_in_progress(&self) -> bool {
        self.status == CastVoteStatus::InProgress.to_string()
    }
}

/// Reads a vote of a voter, or nothing when it does not exist.
pub async fn load_vote(
    client: &impl GenericClient,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    cast_vote_id: &Uuid,
) -> Result<Option<Vote>> {
    let row = client
        .query_opt(
            &format!(
                "SELECT {VOTE_COLUMNS} FROM sequent_backend.cast_vote \
                 WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3 \
                   AND {VOTE_IS_COMPLETE}"
            ),
            &[tenant_id, election_event_id, cast_vote_id],
        )
        .await
        .context("Error reading the vote")?;
    row.map(|row| Vote::from_row(&row, tenant_id, election_event_id))
        .transpose()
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
pub async fn elections_with_ballot(
    client: &impl GenericClient,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    area_id: &Uuid,
) -> Result<Vec<Uuid>> {
    let rows = client
        .query(
            "SELECT style.election_id, style.ballot_eml \
             FROM sequent_backend.ballot_style AS style \
             JOIN sequent_backend.ballot_publication AS publication ON \
                 publication.id = style.ballot_publication_id AND \
                 publication.tenant_id = style.tenant_id AND \
                 publication.election_event_id = style.election_event_id \
             WHERE style.tenant_id = $1 AND style.election_event_id = $2 \
               AND style.area_id = $3 AND style.deleted_at IS NULL \
               AND publication.is_generated IS TRUE \
               AND publication.published_at IS NOT NULL \
               AND publication.deleted_at IS NULL",
            &[tenant_id, election_event_id, area_id],
        )
        .await
        .context("Error reading the area's published ballot styles")?;
    let mut elections = Vec::new();
    for row in rows {
        let election_id: Uuid = row.try_get(0)?;
        let ballot_eml: Option<String> = row.try_get(1)?;
        if has_ballot(ballot_eml.as_deref()) && !elections.contains(&election_id) {
            elections.push(election_id);
        }
    }
    Ok(elections)
}

/// `elections` without the ones outside `authorized_election_ids`, when the
/// voter's session was authorized for some elections only. An ID of that
/// list that cannot be read is left out, as the election it names would be.
pub fn authorized_only(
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
pub async fn required_elections(
    client: &impl GenericClient,
    vote: &Vote,
    authorized_election_ids: Option<&[String]>,
) -> Result<Vec<Uuid>> {
    let elections = elections_with_ballot(
        client,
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
pub fn all_cast(required: &[Uuid], voted: &HashSet<Uuid>) -> bool {
    !required.is_empty() && required.iter().all(|election| voted.contains(election))
}

/// Which of a voter's votes finishes them: the first, in the order they
/// were cast, that leaves a valid vote in every required election.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finishing {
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
    pub fn notifies(self) -> bool {
        matches!(
            self,
            Finishing::This | Finishing::Later(None | Some(Status::NotDue))
        )
    }
}

/// Which of `votes`, a voter's valid votes in the order they were cast as
/// (vote, election, marker status), finishes the voter for the vote `this`.
pub fn finishing(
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

/// Which of the valid votes of the voter of `vote` finishes them, with a
/// vote in every one of `required`.
pub async fn finishing_vote(
    client: &impl GenericClient,
    vote: &Vote,
    required: &[Uuid],
) -> Result<Finishing> {
    let rows = client
        .query(
            "SELECT id, election_id, annotations FROM sequent_backend.cast_vote \
             WHERE tenant_id = $1 AND election_event_id = $2 \
               AND voter_id_string = $3 AND status = $4 AND election_id IS NOT NULL \
             ORDER BY created_at, id",
            &[
                &vote.tenant_id,
                &vote.election_event_id,
                &vote.voter_id,
                &CastVoteStatus::Valid.to_string(),
            ],
        )
        .await
        .context("Error reading the voter's votes")?;
    let votes = rows
        .iter()
        .map(|row| {
            let marker = Marker::of(row.try_get::<_, Option<Value>>(2)?.as_ref());
            Ok((
                row.try_get(0)?,
                row.try_get(1)?,
                marker.map(|marker| marker.status),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(finishing(required, &votes, &vote.id))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use sequent_core::ballot::Contest;

    /// The EML of a ballot style with one contest per item of `acclaimed`.
    pub(crate) fn style_eml(acclaimed: &[Option<bool>]) -> String {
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
}
