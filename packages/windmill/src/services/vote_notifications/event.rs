// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The votes as vote notifications read them, and whether a voter has cast
//! all their ballots: the event a notification is sent for. It is read from
//! the committed votes when it is needed, so it is not stored.

use crate::services::cast_votes::CastVoteStatus;
use crate::services::vote_notifications::marker::Marker;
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

/// Whether the voter of `vote` has a valid vote in every one of `required`.
/// With `before_vote`, only the votes cast before `vote` count: what was true
/// before it.
pub async fn all_ballots_cast(
    client: &impl GenericClient,
    vote: &Vote,
    required: &[Uuid],
    before_vote: bool,
) -> Result<bool> {
    let rows = client
        .query(
            "SELECT DISTINCT election_id FROM sequent_backend.cast_vote \
             WHERE tenant_id = $1 AND election_event_id = $2 \
               AND voter_id_string = $3 AND status = $4 AND election_id IS NOT NULL \
               AND (NOT $5::bool OR (created_at, id) < ($6::timestamptz, $7::uuid))",
            &[
                &vote.tenant_id,
                &vote.election_event_id,
                &vote.voter_id,
                &CastVoteStatus::Valid.to_string(),
                &before_vote,
                &vote.created_at,
                &vote.id,
            ],
        )
        .await
        .context("Error reading the elections the voter has voted in")?;
    let voted = rows
        .iter()
        .map(|row| row.try_get(0))
        .collect::<Result<HashSet<Uuid>, _>>()?;
    Ok(all_cast(required, &voted))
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
}
