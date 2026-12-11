// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The voter event of an accepted vote, the source of a vote notification.
//! It is built from the committed votes when it is needed, so it is not
//! stored.

use crate::services::cast_votes::CastVoteStatus;
use crate::services::vote_notifications::marker::Marker;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::GenericClient;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use strum_macros::{Display, EnumString};
use uuid::Uuid;

/// The kinds of voter event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString)]
pub enum VoterEventType {
    #[serde(rename = "vote_cast")]
    #[strum(serialize = "vote_cast")]
    VoteCast,
}

/// What a contract is told about an accepted vote. It names the voter and
/// the election, never the area, the ballot or its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoterEvent {
    /// The ID of the vote.
    pub event_id: Uuid,
    #[serde(rename = "type")]
    pub event_type: VoterEventType,
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub election_id: Uuid,
    pub voter_id: String,
    pub username: Option<String>,
    pub cast_at: DateTime<Utc>,
    /// Whether the voter has a valid vote in every election they have a
    /// ballot to cast in: those with a published ballot style for their
    /// area, without the ones their session was not authorized for and the
    /// ones whose contests are all acclaimed.
    pub all_ballots_cast: bool,
}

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

impl Vote {
    pub fn is_valid(&self) -> bool {
        self.status == CastVoteStatus::Valid.to_string()
    }

    pub fn is_in_progress(&self) -> bool {
        self.status == CastVoteStatus::InProgress.to_string()
    }

    pub fn event(&self, username: Option<String>, all_ballots_cast: bool) -> VoterEvent {
        VoterEvent {
            event_id: self.id,
            event_type: VoterEventType::VoteCast,
            tenant_id: self.tenant_id,
            election_event_id: self.election_event_id,
            election_id: self.election_id,
            voter_id: self.voter_id.clone(),
            username,
            cast_at: self.created_at,
            all_ballots_cast,
        }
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
            "SELECT election_id, area_id, voter_id_string, status, created_at, annotations \
             FROM sequent_backend.cast_vote \
             WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3 \
               AND election_id IS NOT NULL AND area_id IS NOT NULL \
               AND voter_id_string IS NOT NULL AND created_at IS NOT NULL",
            &[tenant_id, election_event_id, cast_vote_id],
        )
        .await
        .context("Error reading the vote")?;
    row.map(|row| {
        Ok(Vote {
            id: *cast_vote_id,
            tenant_id: *tenant_id,
            election_event_id: *election_event_id,
            election_id: row.try_get(0)?,
            area_id: row.try_get(1)?,
            voter_id: row.try_get(2)?,
            status: row.try_get(3)?,
            created_at: row.try_get(4)?,
            notification: Marker::of(row.try_get::<_, Option<Value>>(5)?.as_ref()),
        })
    })
    .transpose()
}

/// What is read of a ballot style to tell whether it has a ballot to cast.
#[derive(Deserialize)]
struct StyleContests {
    #[serde(default)]
    contests: Vec<StyleContest>,
}

#[derive(Deserialize)]
struct StyleContest {
    #[serde(default)]
    is_acclaimed: Option<bool>,
}

/// Whether a ballot style has a ballot to cast. It has none when it has
/// contests and all of them are acclaimed, as the voting portal reads it: the
/// voter is shown the election and no vote is cast. A style that cannot be
/// read counts as having one, so a voter is never taken as finished early.
fn has_ballot(ballot_eml: Option<&str>) -> bool {
    let Some(style) = ballot_eml.and_then(|eml| serde_json::from_str::<StyleContests>(eml).ok())
    else {
        return true;
    };
    style.contests.is_empty()
        || style
            .contests
            .iter()
            .any(|contest| !contest.is_acclaimed.unwrap_or(false))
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

/// The elections the voter of `vote` has a ballot to cast in: those of the
/// vote's area, without the ones outside `authorized_election_ids` when the
/// voter's session was authorized for some of them only. An ID of that list
/// that cannot be read is left out, as the election it names would be.
pub async fn required_elections(
    client: &impl GenericClient,
    vote: &Vote,
    authorized_election_ids: Option<&[String]>,
) -> Result<Vec<Uuid>> {
    let mut required = elections_with_ballot(
        client,
        &vote.tenant_id,
        &vote.election_event_id,
        &vote.area_id,
    )
    .await?;
    if let Some(authorized) = authorized_election_ids {
        let authorized: Vec<Uuid> = authorized
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect();
        required.retain(|election_id| authorized.contains(election_id));
    }
    Ok(required)
}

/// Whether the voter of `vote` has a valid vote in every one of `required`.
/// With `before_vote`, only the votes cast before `vote` count: what was true
/// before it. With no election to vote in there is nothing to have finished.
pub async fn all_ballots_cast(
    client: &impl GenericClient,
    vote: &Vote,
    required: &[Uuid],
    before_vote: bool,
) -> Result<bool> {
    if required.is_empty() {
        return Ok(false);
    }
    let all: bool = client
        .query_one(
            "SELECT NOT EXISTS ( \
                 SELECT 1 FROM unnest($3::uuid[]) AS required(election_id) \
                 WHERE NOT EXISTS ( \
                     SELECT 1 FROM sequent_backend.cast_vote AS vote \
                     WHERE vote.tenant_id = $1 AND vote.election_event_id = $2 \
                       AND vote.election_id = required.election_id \
                       AND vote.voter_id_string = $4 AND vote.status = $5 \
                       AND (NOT $6::bool OR (vote.created_at, vote.id) < \
                                ($7::timestamptz, $8::uuid))))",
            &[
                &vote.tenant_id,
                &vote.election_event_id,
                &required,
                &vote.voter_id,
                &CastVoteStatus::Valid.to_string(),
                &before_vote,
                &vote.created_at,
                &vote.id,
            ],
        )
        .await
        .context("Error reading the voter's remaining elections")?
        .try_get(0)?;
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_event_names_the_voter_and_the_election_only() {
        let vote = Vote {
            id: Uuid::nil(),
            tenant_id: Uuid::nil(),
            election_event_id: Uuid::nil(),
            election_id: Uuid::nil(),
            area_id: Uuid::new_v4(),
            voter_id: "voter".to_string(),
            status: CastVoteStatus::Valid.to_string(),
            created_at: DateTime::parse_from_rfc3339("2026-01-02T03:04:05.678Z")
                .unwrap()
                .into(),
            notification: None,
        };
        let nil = Uuid::nil().to_string();
        assert_eq!(
            serde_json::to_value(vote.event(Some("username".to_string()), true)).unwrap(),
            json!({
                "event_id": nil,
                "type": "vote_cast",
                "tenant_id": nil,
                "election_event_id": nil,
                "election_id": nil,
                "voter_id": "voter",
                "username": "username",
                "cast_at": "2026-01-02T03:04:05.678Z",
                "all_ballots_cast": true,
            })
        );
        assert_eq!(VoterEventType::VoteCast.to_string(), "vote_cast");
    }

    #[test]
    fn a_style_with_only_acclaimed_contests_has_no_ballot() {
        assert!(has_ballot(None));
        assert!(has_ballot(Some("not json")));
        assert!(has_ballot(Some(r#"{"contests": []}"#)));
        assert!(has_ballot(Some(
            r#"{"contests": [{"is_acclaimed": true}, {"is_acclaimed": false}]}"#
        )));
        assert!(has_ballot(Some(r#"{"contests": [{}]}"#)));
        assert!(!has_ballot(Some(
            r#"{"contests": [{"is_acclaimed": true}, {"is_acclaimed": true}]}"#
        )));
    }
}
