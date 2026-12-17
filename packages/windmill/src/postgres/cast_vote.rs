// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::cast_votes::{CastVote, CastVoteStatus};
use crate::services::vote_notifications::event::Vote;
use crate::services::vote_notifications::marker::{
    Marker, Overdue, Status as MarkerStatus, MARKER_ANNOTATION,
};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use sequent_core::ballot::VotingStatusChannel;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::public_ballot_lookup::{
    PublicBallotLookupPolicy, PUBLIC_BALLOT_LOOKUP_POLICY_KEY,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;
use tokio_postgres::row::Row;
use tracing::instrument;
use uuid::Uuid;

#[derive(Serialize)]
struct CastVoteAnnotations<'a> {
    ip: Option<&'a str>,
    country: Option<&'a str>,
    voting_channel: VotingStatusChannel,
    #[serde(skip_serializing_if = "Option::is_none")]
    vote_notification: Option<&'a Value>,
}

#[derive(Clone, Copy)]
pub(crate) enum CastVoteRelation {
    Production,
    #[cfg(test)]
    StatisticsTest,
}

impl CastVoteRelation {
    /// PostgreSQL identifiers cannot be query parameters. Keeping the relation
    /// selector closed prevents caller-controlled text from reaching the SQL.
    fn sql_identifier(self) -> &'static str {
        match self {
            Self::Production => "sequent_backend.cast_vote",
            #[cfg(test)]
            Self::StatisticsTest => "pg_temp.cast_vote_stats_test",
        }
    }
}

pub(crate) fn count_distinct_voters_by_channel_query(
    cast_vote_relation: CastVoteRelation,
    filter_by_election: bool,
) -> String {
    let election_filter = if filter_by_election {
        "AND election_id = $5"
    } else {
        ""
    };
    let cast_vote_relation = cast_vote_relation.sql_identifier();

    format!(
        r#"
            WITH latest_valid_votes AS (
                SELECT DISTINCT ON (voter_id_string)
                    voter_id_string,
                    COALESCE(annotations->>'voting_channel', $4) AS channel
                FROM {cast_vote_relation}
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    status = $3 AND
                    voter_id_string IS NOT NULL
                    {election_filter}
                ORDER BY
                    voter_id_string,
                    created_at DESC NULLS LAST,
                    id DESC
            )
            SELECT
                channel,
                COUNT(*) AS count
            FROM latest_valid_votes
            GROUP BY channel
            ORDER BY channel;
            "#
    )
}

pub(crate) fn count_votes_per_day_query(cast_vote_relation: CastVoteRelation) -> String {
    let cast_vote_relation = cast_vote_relation.sql_identifier();

    format!(
        r#"
            WITH resolution AS (
                SELECT
                    CASE $9
                        WHEN 'minute' THEN interval '1 minute'
                        WHEN 'hour' THEN interval '1 hour'
                        ELSE interval '1 day'
                    END AS bucket_interval
            ),
            range_bounds AS (
                SELECT
                    CASE
                        WHEN $10::integer IS NULL THEN date_trunc($9, $3::timestamp)
                        ELSE date_trunc($9, CURRENT_TIMESTAMP AT TIME ZONE $5)
                            - bucket_interval * ($10::integer - 1)
                    END AS start_bucket,
                    CASE
                        WHEN $10::integer IS NULL THEN date_trunc($9, $4::timestamp)
                        ELSE date_trunc($9, CURRENT_TIMESTAMP AT TIME ZONE $5)
                    END AS end_bucket,
                    bucket_interval
                FROM resolution
            )
            SELECT
                series.bucket,
                series.bucket::date AS day,
                COALESCE(v.annotations->>'voting_channel', $8) AS channel,
                COUNT(v.id) AS day_count
            FROM range_bounds bounds
            CROSS JOIN LATERAL generate_series(
                bounds.start_bucket,
                bounds.end_bucket,
                bounds.bucket_interval
            ) AS series(bucket)
            LEFT JOIN {cast_vote_relation} v
                ON date_trunc($9, v.created_at AT TIME ZONE $5) = series.bucket
                AND v.tenant_id = $1
                AND v.election_event_id = $2
                AND (v.election_id = $6 OR $6 IS NULL)
                AND v.status = $7
                AND (v.created_at AT TIME ZONE $5) >= bounds.start_bucket
                AND (v.created_at AT TIME ZONE $5)
                    < bounds.end_bucket + bounds.bucket_interval
            GROUP BY
                series.bucket,
                COALESCE(v.annotations->>'voting_channel', $8)
            ORDER BY
                series.bucket,
                channel;
            "#
    )
}

fn cast_vote_annotations(
    voter_ip: &Option<String>,
    voter_country: &Option<String>,
    voting_channel: VotingStatusChannel,
    vote_notification: Option<&Value>,
) -> Result<Value> {
    Ok(serde_json::to_value(CastVoteAnnotations {
        ip: voter_ip.as_deref(),
        country: voter_country.as_deref(),
        voting_channel,
        vote_notification,
    })?)
}

#[instrument(
    skip(
        hasura_transaction,
        content,
        cast_ballot_signature,
        ciphertext_fingerprints
    ),
    err
)]
pub async fn insert_cast_vote(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    area_id: &Uuid,
    content: &str,
    voter_id_string: &str,
    ballot_id: &str,
    cast_ballot_signature: &[u8],
    voter_ip: &Option<String>,
    voter_country: &Option<String>,
    voting_channel: VotingStatusChannel,
    initial_status: CastVoteStatus,
    ciphertext_fingerprints: &[String],
    vote_notification: Option<&Value>,
) -> Result<CastVote> {
    let status = initial_status.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.cast_vote
                (tenant_id, election_event_id, election_id, area_id, voter_id_string, ballot_id, content, cast_ballot_signature, annotations, status, ciphertext_fingerprints)
                VALUES(
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    COALESCE($9::jsonb, '{}'),
                    $10,
                    $11
                )
                RETURNING
                    id, ballot_id, election_id, election_event_id, tenant_id,
                    area_id, created_at, last_updated_at, cast_ballot_signature,
                    voter_id_string, status;
            "#,
        )
        .await?;

    let annotations =
        cast_vote_annotations(voter_ip, voter_country, voting_channel, vote_notification)?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &tenant_id,
                &election_event_id,
                &election_id,
                &area_id,
                &voter_id_string,
                &ballot_id,
                &content,
                &cast_ballot_signature,
                &annotations,
                &status,
                &ciphertext_fingerprints,
            ],
        )
        .await
        .map_err(|err| anyhow::Error::new(err).context("Error inserting cast vote"))?;

    if rows.len() != 1 {
        return Err(anyhow!("Unexpected rows affected {}", rows.len()));
    }
    let row = rows.into_iter().next().unwrap();
    Ok(CastVote {
        id: row.try_get::<_, Uuid>("id")?.to_string(),
        tenant_id: row.try_get::<_, Uuid>("tenant_id")?.to_string(),
        election_id: row
            .try_get::<_, Option<Uuid>>("election_id")?
            .map(|id| id.to_string()),
        election_event_id: row.try_get::<_, Uuid>("election_event_id")?.to_string(),
        area_id: row
            .try_get::<_, Option<Uuid>>("area_id")?
            .map(|id| id.to_string()),
        created_at: row.try_get("created_at")?,
        last_updated_at: row.try_get("last_updated_at")?,
        // INSERT does not transform content. Keep the API response identical
        // without reading the encrypted ballot back out of TOAST storage.
        content: Some(content.to_owned()),
        voter_id_string: row.try_get("voter_id_string")?,
        ballot_id: row.try_get("ballot_id")?,
        cast_ballot_signature: row.try_get("cast_ballot_signature")?,
        status: row.try_get::<_, String>("status")?.parse()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The condition of `idx_cast_vote_notification_pending` (migration
    /// `1795400000000_cast_vote_notification_pending_index`).
    #[test]
    fn take_overdue_names_the_pending_marker_as_its_index_does() {
        let condition = format!(
            "annotations->'{MARKER_ANNOTATION}'->>'status' = '{}'",
            MarkerStatus::Pending
        );
        let statement = include_str!("sql/take_overdue_cast_vote_notifications.sql");
        assert!(statement.contains(&condition), "{statement}");
        assert!(statement.contains(&format!("'{{{MARKER_ANNOTATION},next_attempt_at}}'")));
    }

    #[test]
    fn cast_vote_annotations_include_voting_channel() {
        let annotations = cast_vote_annotations(
            &Some("203.0.113.1".to_string()),
            &Some("CO".to_string()),
            VotingStatusChannel::TELEPHONE,
            None,
        )
        .unwrap();

        assert_eq!(annotations["ip"], "203.0.113.1");
        assert_eq!(annotations["country"], "CO");
        assert_eq!(annotations["voting_channel"], "TELEPHONE");
        assert!(annotations.get("vote_notification").is_none());
    }

    #[test]
    fn cast_vote_annotations_include_the_vote_notification_marker() {
        let marker = serde_json::json!({"status": "pending", "attempts": 0});
        let annotations =
            cast_vote_annotations(&None, &None, VotingStatusChannel::ONLINE, Some(&marker))
                .unwrap();

        assert_eq!(annotations["vote_notification"], marker);
    }
}

/// Atomically moves a cast vote from `expected_status` to `new_status`, scoped
/// to its tenant and event. Returns `false` without any change when the row is
/// no longer in `expected_status`, so concurrent workers cannot apply the same
/// transition twice.
#[instrument(skip(hasura_transaction), err)]
pub async fn compare_and_set_cast_vote_status(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    cast_vote_id: &Uuid,
    expected_status: CastVoteStatus,
    new_status: CastVoteStatus,
) -> Result<bool> {
    let expected_status = expected_status.to_string();
    let new_status = new_status.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                UPDATE sequent_backend.cast_vote
                SET
                    status = $1,
                    last_updated_at = NOW()
                WHERE
                    id = $2 AND
                    status = $3 AND
                    tenant_id = $4 AND
                    election_event_id = $5
            "#,
        )
        .await?;

    let updated = hasura_transaction
        .execute(
            &statement,
            &[
                &new_status,
                &cast_vote_id,
                &expected_status,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error updating cast vote: {}", err))?;

    Ok(updated == 1)
}

/// Loads a single cast vote by id within the given tenant and event, or `None`
/// when no such row exists.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_cast_vote_by_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    cast_vote_id: &Uuid,
) -> Result<Option<CastVote>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    id,
                    ballot_id,
                    election_id,
                    election_event_id,
                    tenant_id,
                    area_id,
                    created_at,
                    last_updated_at,
                    content,
                    cast_ballot_signature,
                    voter_id_string,
                    status
                FROM sequent_backend.cast_vote
                WHERE id = $1 AND tenant_id = $2 AND election_event_id = $3
            "#,
        )
        .await?;

    hasura_transaction
        .query_opt(
            &statement,
            &[
                cast_vote_id,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await?
        .map(TryInto::try_into)
        .transpose()
}

/// Used by the datafix flow to recognise a re-vote before sending `SetVoted`:
/// a voter who already holds a `valid` vote is not notified to VoterView a
/// second time. <br/>
/// Returns whether the voter already has at least one `valid` cast vote in
/// the cast_vote table for this election event.
#[instrument(skip(hasura_transaction), err)]
pub async fn has_valid_cast_vote(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    voter_id_string: &str,
) -> Result<bool> {
    let status = CastVoteStatus::Valid.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT EXISTS (
                    SELECT 1
                    FROM sequent_backend.cast_vote
                    WHERE
                        tenant_id = $1 AND
                        election_event_id = $2 AND
                        voter_id_string = $3 AND
                        status = $4
                ) AS found
            "#,
        )
        .await?;

    let row = hasura_transaction
        .query_one(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &voter_id_string,
                &status,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error checking for valid cast votes: {}", err))?;

    Ok(row.get("found"))
}

/// Answers the public "Locate your ballot" check: whether a ballot with this
/// exact Ballot ID is recorded in the ballot box of the election. <br/>
/// Only `valid` and `in-progress` ballots count: both are in the ballot box,
/// and answering the same for them keeps a re-vote private. A `discarded`
/// ballot is not found. <br/>
/// The election event's `public_ballot_lookup_policy` is checked in the same
/// query, so a disabled policy, an unknown event and a wrong election are all
/// plain "not found" and cost one round trip.
#[instrument(skip(hasura_transaction, ballot_id), err)]
pub async fn is_ballot_publicly_recorded(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    ballot_id: &str,
) -> Result<bool> {
    let statuses = vec![
        CastVoteStatus::Valid.to_string(),
        CastVoteStatus::InProgress.to_string(),
    ];
    let enabled = PublicBallotLookupPolicy::Enabled.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT EXISTS (
                    SELECT 1
                    FROM sequent_backend.cast_vote cv
                    JOIN sequent_backend.election_event ee ON
                        ee.id = cv.election_event_id AND
                        ee.tenant_id = cv.tenant_id
                    WHERE
                        cv.election_event_id = $2 AND
                        cv.election_id = $3 AND
                        cv.ballot_id = $4 AND
                        cv.tenant_id = $1 AND
                        cv.status = ANY($5) AND
                        ee.presentation->>$7 = $6
                ) AS found
            "#,
        )
        .await?;

    let row = hasura_transaction
        .query_one(
            &statement,
            &[
                tenant_id,
                election_event_id,
                election_id,
                &ballot_id,
                &statuses,
                &enabled,
                &PUBLIC_BALLOT_LOOKUP_POLICY_KEY,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error looking up a ballot: {}", err))?;

    Ok(row.get("found"))
}

/// Counts the `in-progress` votes in a contest area, whose Datafix outcome is
/// not resolved yet. Tally extraction must wait because they are not countable.
#[instrument(skip(hasura_transaction), err)]
pub async fn count_unresolved_cast_votes(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    area_id: &Uuid,
) -> Result<i64> {
    let unresolved_status = CastVoteStatus::InProgress.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT COUNT(*) AS count
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    election_id = $3 AND
                    area_id = $4 AND
                    status = $5
            "#,
        )
        .await?;

    let row = hasura_transaction
        .query_one(
            &statement,
            &[
                tenant_id,
                election_event_id,
                election_id,
                area_id,
                &unresolved_status,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error counting cast votes by status: {}", err))?;

    Ok(row.get("count"))
}

/// Discards every `valid` or `in-progress` ballot of the voter for the event.
/// Used when an admin disables a Datafix voter: the ballots are discarded
/// unconditionally as part of the disable, regardless of whether the
/// `SetNotVoted` notification to VoterView succeeds — a divergence between the
/// platform and VoterView is caught by the separate manual reconciliation
/// process. Returns the ids of the discarded ballots.
#[instrument(skip(hasura_transaction), err)]
pub async fn discard_voter_cast_votes(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    voter_id_string: &str,
) -> Result<Vec<Uuid>> {
    let discarded_status = CastVoteStatus::Discarded.to_string();
    let active_statuses = vec![
        CastVoteStatus::Valid.to_string(),
        CastVoteStatus::InProgress.to_string(),
    ];
    let statement = hasura_transaction
        .prepare(
            r#"
                UPDATE sequent_backend.cast_vote
                SET
                    status = $4,
                    last_updated_at = NOW()
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    voter_id_string = $3 AND
                    status = ANY($5)
                RETURNING id
            "#,
        )
        .await?;

    let rows = hasura_transaction
        .query(
            &statement,
            &[
                tenant_id,
                election_event_id,
                &voter_id_string,
                &discarded_status,
                &active_statuses,
            ],
        )
        .await?;
    rows.iter()
        .map(|row| row.try_get("id"))
        .collect::<std::result::Result<Vec<Uuid>, _>>()
        .map_err(Into::into)
}

/// Snapshot of a voter's cast-vote states within one event, gathered in a single
/// query to drive the disabled-voter release decisions.
#[derive(Debug, Clone, Copy)]
pub struct VoterCastVoteState {
    /// At least one ballot is `in-progress`.
    pub has_unresolved_vote: bool,
    /// At least one ballot is `valid`.
    pub has_valid_vote: bool,
}

/// Computes `VoterCastVoteState` for the voter in a single round-trip.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_voter_cast_vote_state(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    voter_id_string: &str,
) -> Result<VoterCastVoteState> {
    let unresolved_status = CastVoteStatus::InProgress.to_string();
    let valid_status = CastVoteStatus::Valid.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                WITH voter_votes AS MATERIALIZED (
                    SELECT status
                    FROM sequent_backend.cast_vote
                    WHERE
                        tenant_id = $1 AND
                        election_event_id = $2 AND
                        voter_id_string = $3
                )
                SELECT
                    EXISTS (
                        SELECT 1 FROM voter_votes
                        WHERE status = $4
                    ) AS has_unresolved_vote,
                    EXISTS (
                        SELECT 1 FROM voter_votes
                        WHERE status = $5
                    ) AS has_valid_vote
            "#,
        )
        .await?;

    let row = hasura_transaction
        .query_one(
            &statement,
            &[
                tenant_id,
                election_event_id,
                &voter_id_string,
                &unresolved_status,
                &valid_status,
            ],
        )
        .await?;
    Ok(VoterCastVoteState {
        has_unresolved_vote: row.get("has_unresolved_vote"),
        has_valid_vote: row.get("has_valid_vote"),
    })
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_cast_votes(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    voter_id_string: &str,
    statuses: &[CastVoteStatus],
) -> Result<Vec<CastVote>> {
    let statuses: Vec<String> = statuses.iter().map(|status| status.to_string()).collect();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    id,
                    ballot_id,
                    election_id,
                    election_event_id,
                    tenant_id,
                    election_id,
                    area_id,
                    created_at,
                    last_updated_at,
                    labels,
                    annotations,
                    content,
                    cast_ballot_signature,
                    voter_id_string,
                    election_event_id,
                    status
                FROM
                    sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    election_id = $3 AND
                    voter_id_string = $4 AND
                    status = ANY($5)
                ;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &tenant_id,
                &election_event_id,
                &election_id,
                &voter_id_string,
                &statuses,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error getting cast votes: {}", err))?;

    let cast_votes: Vec<CastVote> = rows
        .into_iter()
        .map(|row| -> Result<CastVote> { row.try_into() })
        .collect::<Result<Vec<CastVote>>>()?;

    Ok(cast_votes)
}

/// Precomputes unresolved and valid ballot state for every voter with an
/// active cast vote in an event. Reconciliation needs both states: an
/// `in-progress` ballot is expected during a Datafix freeze and must never be
/// mistaken for "not voted" merely because it is not valid yet.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_voter_cast_vote_states_for_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<HashMap<String, VoterCastVoteState>> {
    let unresolved_status = CastVoteStatus::InProgress.to_string();
    let valid_status = CastVoteStatus::Valid.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    voter_id_string,
                    bool_or(status = $3) AS has_unresolved_vote,
                    bool_or(status = $4) AS has_valid_vote
                FROM sequent_backend.cast_vote
                WHERE tenant_id = $1
                    AND election_event_id = $2
                    AND status IN ($3, $4)
                    AND voter_id_string IS NOT NULL
                GROUP BY voter_id_string
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &unresolved_status,
                &valid_status,
            ],
        )
        .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| {
            row.get::<_, Option<String>>("voter_id_string")
                .map(|voter_id| {
                    (
                        voter_id,
                        VoterCastVoteState {
                            has_unresolved_vote: row.get("has_unresolved_vote"),
                            has_valid_vote: row.get("has_valid_vote"),
                        },
                    )
                })
        })
        .collect())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_cast_votes_by_election_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
) -> Result<Vec<CastVote>> {
    let status = CastVoteStatus::Valid.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT 
                    *
                FROM
                    sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    election_id = $3 AND
                    status = $4
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(election_id)?,
                &status,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error getting cast votes: {}", err))?;

    let cast_votes: Vec<CastVote> = rows
        .into_iter()
        .map(|row| -> Result<CastVote> { row.try_into() })
        .collect::<Result<Vec<CastVote>>>()?;

    Ok(cast_votes)
}

/// A vote as vote notifications read it, or `None` when it does not exist or
/// lacks the election, area, voter or time they need.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_cast_vote_for_notification(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    cast_vote_id: &Uuid,
) -> Result<Option<Vote>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    id,
                    tenant_id,
                    election_event_id,
                    election_id,
                    area_id,
                    voter_id_string,
                    status,
                    created_at,
                    annotations
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    id = $3 AND
                    election_id IS NOT NULL AND
                    area_id IS NOT NULL AND
                    voter_id_string IS NOT NULL AND
                    created_at IS NOT NULL
            "#,
        )
        .await
        .context("Error reading the vote")?;

    hasura_transaction
        .query_opt(&statement, &[tenant_id, election_event_id, cast_vote_id])
        .await
        .context("Error reading the vote")?
        .map(Vote::try_from)
        .transpose()
}

/// The valid votes of an election event that vote notifications can read,
/// oldest first.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_valid_cast_votes_for_notification(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<Vec<Vote>> {
    let status = CastVoteStatus::Valid.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    id,
                    tenant_id,
                    election_event_id,
                    election_id,
                    area_id,
                    voter_id_string,
                    status,
                    created_at,
                    annotations
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    status = $3 AND
                    election_id IS NOT NULL AND
                    area_id IS NOT NULL AND
                    voter_id_string IS NOT NULL AND
                    created_at IS NOT NULL
                ORDER BY created_at, id
            "#,
        )
        .await
        .context("Error reading the election event's votes")?;

    hasura_transaction
        .query(&statement, &[tenant_id, election_event_id, &status])
        .await
        .context("Error reading the election event's votes")?
        .into_iter()
        .map(Vote::try_from)
        .collect()
}

/// How many votes of an election event have a vote notification marker in
/// each status, and when the oldest of them was cast.
#[instrument(skip(hasura_transaction), err)]
pub async fn count_cast_vote_notification_markers(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<Vec<(String, i64, Option<DateTime<Utc>>)>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    annotations->$3::text->>'status' AS status,
                    count(*) AS votes,
                    min(created_at) AS oldest
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    annotations->$3::text->>'status' IS NOT NULL
                GROUP BY 1
            "#,
        )
        .await
        .context("Error counting the election event's vote notifications")?;

    hasura_transaction
        .query(
            &statement,
            &[tenant_id, election_event_id, &MARKER_ANNOTATION],
        )
        .await
        .context("Error counting the election event's vote notifications")?
        .into_iter()
        .map(|row| {
            Ok((
                row.try_get("status")?,
                row.try_get("votes")?,
                row.try_get("oldest")?,
            ))
        })
        .collect()
}

/// The id, election and annotations of each valid vote of a voter in an
/// election event, in the order they were cast.
#[instrument(skip(hasura_transaction, voter_id_string), err)]
pub async fn get_voter_valid_cast_vote_annotations(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    voter_id_string: &str,
) -> Result<Vec<(Uuid, Uuid, Option<Value>)>> {
    let status = CastVoteStatus::Valid.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT id, election_id, annotations
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    voter_id_string = $3 AND
                    status = $4 AND
                    election_id IS NOT NULL
                ORDER BY created_at, id
            "#,
        )
        .await
        .context("Error reading the voter's votes")?;

    hasura_transaction
        .query(
            &statement,
            &[tenant_id, election_event_id, &voter_id_string, &status],
        )
        .await
        .context("Error reading the voter's votes")?
        .into_iter()
        .map(|row| {
            Ok((
                row.try_get("id")?,
                row.try_get("election_id")?,
                row.try_get("annotations")?,
            ))
        })
        .collect()
}

/// Replaces the vote notification marker of a vote, as long as it is still
/// pending with `seen_attempts` attempts: a vote sent twice has two tasks, and
/// only the first to write goes on. Returns whether it was written.
#[instrument(skip(hasura_transaction, marker), err)]
pub async fn compare_and_set_cast_vote_notification_marker(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    cast_vote_id: &Uuid,
    seen_attempts: u32,
    marker: &Marker,
) -> Result<bool> {
    let marker = serde_json::to_value(marker)?;
    let statement = hasura_transaction
        .prepare(
            r#"
                UPDATE sequent_backend.cast_vote
                SET annotations = jsonb_set(annotations, ARRAY[$4::text], $5::jsonb)
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    id = $3 AND
                    annotations->$4::text->>'status' = $6 AND
                    COALESCE((annotations->$4::text->>'attempts')::bigint, 0) = $7
            "#,
        )
        .await
        .context("Error writing the vote's notification marker")?;

    let written = hasura_transaction
        .execute(
            &statement,
            &[
                tenant_id,
                election_event_id,
                cast_vote_id,
                &MARKER_ANNOTATION,
                &marker,
                &MarkerStatus::Pending.to_string(),
                &i64::from(seen_attempts),
            ],
        )
        .await
        .context("Error writing the vote's notification marker")?;
    Ok(written == 1)
}

/// Takes up to `limit` votes whose pending vote notification marker is
/// overdue by `overdue_after`, oldest first, and makes their next attempt due
/// now, so that they are not taken again until they are overdue once more. A
/// vote that was never attempted is due from its casting.
///
/// The statement names the marker's annotation and status literally, not as
/// parameters, so that the planner can match the condition of the
/// `idx_cast_vote_notification_pending` index.
#[instrument(skip(hasura_transaction), err)]
pub async fn take_overdue_cast_vote_notifications(
    hasura_transaction: &Transaction<'_>,
    overdue_after: Duration,
    limit: i64,
) -> Result<Vec<Overdue>> {
    let statement = hasura_transaction
        .prepare(include_str!("sql/take_overdue_cast_vote_notifications.sql"))
        .await
        .context("Error taking the votes with an overdue notification")?;

    hasura_transaction
        .query(&statement, &[&overdue_after.as_secs_f64(), &limit])
        .await
        .context("Error taking the votes with an overdue notification")?
        .into_iter()
        .map(|row| {
            let attempts: i64 = row.try_get("attempts")?;
            Ok(Overdue {
                tenant_id: row.try_get("tenant_id")?,
                election_event_id: row.try_get("election_event_id")?,
                cast_vote_id: row.try_get("id")?,
                attempts: u32::try_from(attempts).unwrap_or(u32::MAX),
            })
        })
        .collect()
}
