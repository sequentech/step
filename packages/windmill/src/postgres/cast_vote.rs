// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::cast_votes::{CastVote, CastVoteStatus};
use crate::services::vote_notifications::event::Vote;
use crate::services::vote_notifications::status::{
    State as NotificationState, Status as NotificationStatus,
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
use tokio_postgres::types::ToSql;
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
    notification_pending: bool,
) -> Result<CastVote> {
    let status = initial_status.to_string();
    let notification_status = NotificationStatus::Pending.to_string();
    // Named only for a vote whose notification is pending: the votes of other
    // election events do not depend on the column's migration.
    let (notification_column, notification_value) = if notification_pending {
        (", notification_status", ", $12")
    } else {
        ("", "")
    };
    let statement = hasura_transaction
        .prepare(&format!(
            r#"
                INSERT INTO
                    sequent_backend.cast_vote
                (tenant_id, election_event_id, election_id, area_id, voter_id_string, ballot_id, content, cast_ballot_signature, annotations, status, ciphertext_fingerprints{notification_column})
                VALUES(
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    COALESCE($9::jsonb, '{{}}'),
                    $10,
                    $11{notification_value}
                )
                RETURNING
                    id, ballot_id, election_id, election_event_id, tenant_id,
                    area_id, created_at, last_updated_at, cast_ballot_signature,
                    voter_id_string, status;
            "#
        ))
        .await?;

    let annotations =
        cast_vote_annotations(voter_ip, voter_country, voting_channel, vote_notification)?;

    let mut params: Vec<&(dyn ToSql + Sync)> = vec![
        tenant_id,
        election_event_id,
        election_id,
        area_id,
        &voter_id_string,
        &ballot_id,
        &content,
        &cast_ballot_signature,
        &annotations,
        &status,
        &ciphertext_fingerprints,
    ];
    if notification_pending {
        params.push(&notification_status);
    }

    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &params)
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

    /// The condition of `idx_cast_vote_notification_due_by_tenant` (migration
    /// `1797940800000_cast_vote_notification_due_by_tenant`).
    #[test]
    fn the_due_votes_are_found_by_the_condition_of_their_index() {
        let statement = include_str!("sql/get_due_vote_notification_voters.sql");
        assert!(statement.contains(&format!(
            "notification_status = '{}'",
            NotificationStatus::Pending
        )));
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
    fn cast_vote_annotations_include_the_vote_notification_annotation() {
        let marker = serde_json::json!({"authorized_election_ids": ["a"]});
        let annotations =
            cast_vote_annotations(&None, &None, VotingStatusChannel::ONLINE, Some(&marker))
                .unwrap();

        assert_eq!(annotations["vote_notification"], marker);
    }

    const TENANT: Uuid = Uuid::from_u128(1);
    const EVENT: Uuid = Uuid::from_u128(2);
    const ELECTION: Uuid = Uuid::from_u128(3);
    const OTHER_ELECTION: Uuid = Uuid::from_u128(4);
    const BALLOT_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// Creates the tables that a lookup reads, with their indexes and one
    /// event, and runs `setup`. They exist only in the test's transaction,
    /// which is never committed.
    async fn create_tables(transaction: &Transaction<'_>, presentation: Value, setup: &str) {
        transaction
            .batch_execute(
                "CREATE SCHEMA IF NOT EXISTS sequent_backend;
                 CREATE TABLE sequent_backend.election_event (
                     id UUID, tenant_id UUID, presentation JSONB
                 );
                 CREATE TABLE sequent_backend.cast_vote (
                     tenant_id UUID, election_event_id UUID, election_id UUID,
                     ballot_id TEXT, status TEXT
                 );
                 CREATE INDEX ON sequent_backend.cast_vote USING hash (ballot_id);
                 CREATE INDEX ON sequent_backend.cast_vote
                     (tenant_id, election_event_id, election_id);",
            )
            .await
            .expect("the tables");
        transaction
            .execute(
                "INSERT INTO sequent_backend.election_event VALUES ($1, $2, $3)",
                &[&EVENT, &TENANT, &presentation],
            )
            .await
            .expect("an election event");
        transaction.batch_execute(setup).await.expect("the setup");
    }

    /// Looks `BALLOT_ID` up in `ELECTION` after `setup`.
    async fn look_up(event: &Uuid, presentation: Value, setup: &str) -> PublicBallotRecord {
        let pool = crate::services::database::hasura_test_pool();
        let mut client = pool.get().await.expect("a database connection");
        let transaction = client.transaction().await.expect("a transaction");
        create_tables(&transaction, presentation, setup).await;
        get_public_ballot_record(&transaction, &TENANT, event, &ELECTION, BALLOT_ID)
            .await
            .expect("an answer")
    }

    fn cast(election: &Uuid, ballot_id: &str, status: CastVoteStatus) -> String {
        format!(
            "INSERT INTO sequent_backend.cast_vote VALUES
                 ('{TENANT}', '{EVENT}', '{election}', '{ballot_id}', '{status}');"
        )
    }

    fn enabled() -> Value {
        serde_json::json!({ PUBLIC_BALLOT_LOOKUP_POLICY_KEY: "enabled" })
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_ballot_in_the_ballot_box_is_publicly_recorded() {
        for status in [CastVoteStatus::Valid, CastVoteStatus::InProgress] {
            let setup = cast(&ELECTION, BALLOT_ID, status);
            assert_eq!(
                look_up(&EVENT, enabled(), &setup).await,
                PublicBallotRecord::Recorded
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_ballot_outside_the_ballot_box_of_the_election_is_not_recorded() {
        for setup in [
            String::new(),
            cast(&ELECTION, BALLOT_ID, CastVoteStatus::Discarded),
            cast(&ELECTION, &BALLOT_ID[..63], CastVoteStatus::Valid),
            cast(&OTHER_ELECTION, BALLOT_ID, CastVoteStatus::Valid),
        ] {
            assert_eq!(
                look_up(&EVENT, enabled(), &setup).await,
                PublicBallotRecord::NotRecorded,
                "{setup}"
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_recorded_ballot_is_not_looked_up_when_the_check_is_not_offered() {
        let setup = cast(&ELECTION, BALLOT_ID, CastVoteStatus::Valid);
        for presentation in [
            serde_json::json!({ PUBLIC_BALLOT_LOOKUP_POLICY_KEY: "disabled" }),
            serde_json::json!({}),
            Value::Null,
        ] {
            assert_eq!(
                look_up(&EVENT, presentation.clone(), &setup).await,
                PublicBallotRecord::NotOffered,
                "{presentation}"
            );
        }
        let unknown_event = Uuid::from_u128(5);
        assert_eq!(
            look_up(&unknown_event, enabled(), &setup).await,
            PublicBallotRecord::NotOffered
        );
    }

    /// The statistics don't include the election, as when it has just opened.
    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_lookup_does_not_read_the_other_ballots_of_the_election() {
        let pool = crate::services::database::hasura_test_pool();
        let mut client = pool.get().await.expect("a database connection");
        let transaction = client.transaction().await.expect("a transaction");
        let votes = format!(
            "INSERT INTO sequent_backend.cast_vote
             SELECT '{TENANT}', '{EVENT}', '{ELECTION}', md5(voter::text), 'valid'
             FROM generate_series(1, 1000) AS voter;"
        );
        create_tables(&transaction, enabled(), &votes).await;

        let record = get_public_ballot_record(&transaction, &TENANT, &EVENT, &ELECTION, BALLOT_ID)
            .await
            .expect("an answer");

        let ballots_read: i64 = transaction
            .query_one(
                "SELECT seq_tup_read + idx_tup_fetch FROM pg_stat_xact_user_tables
                 WHERE relid = 'sequent_backend.cast_vote'::regclass",
                &[],
            )
            .await
            .expect("the statistics of the transaction")
            .get(0);
        assert_eq!(record, PublicBallotRecord::NotRecorded);
        assert_eq!(ballots_read, 0);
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

/// What the public "Locate your ballot" check finds for a Ballot ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicBallotRecord {
    Recorded,
    NotRecorded,
    /// The election event does not offer the check, or does not exist.
    NotOffered,
}

/// Answers the public "Locate your ballot" check: whether a ballot with this
/// exact Ballot ID is recorded in the ballot box of the election. <br/>
/// Only `valid` and `in-progress` ballots count: both are in the ballot box,
/// and answering the same for them keeps a re-vote private. A `discarded`
/// ballot is not recorded, and neither is one cast in another election. <br/>
/// The election event's `public_ballot_lookup_policy` is checked in the same
/// query, and the ballot box is read only when the policy allows it. Each
/// connection prepares the query once, so an answer costs one round trip. <br/>
/// `MATERIALIZED` makes PostgreSQL search by Ballot ID first. It takes an
/// election that its statistics don't include yet for empty, and could
/// otherwise read all its ballots instead.
#[instrument(skip(hasura_db_client, ballot_id), err)]
pub async fn get_public_ballot_record(
    hasura_db_client: &impl deadpool_postgres::GenericClient,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    ballot_id: &str,
) -> Result<PublicBallotRecord> {
    let statuses = vec![
        CastVoteStatus::Valid.to_string(),
        CastVoteStatus::InProgress.to_string(),
    ];
    let enabled = PublicBallotLookupPolicy::Enabled.to_string();
    let statement = hasura_db_client
        .prepare_cached(
            r#"
                SELECT CASE
                    WHEN ee.presentation->>$7 = $6 THEN EXISTS (
                        WITH ballots AS MATERIALIZED (
                            SELECT tenant_id, election_event_id, election_id, status
                            FROM sequent_backend.cast_vote
                            WHERE ballot_id = $4
                        )
                        SELECT 1
                        FROM ballots
                        WHERE
                            tenant_id = $1 AND
                            election_event_id = $2 AND
                            election_id = $3 AND
                            status = ANY($5)
                    )
                END AS recorded
                FROM sequent_backend.election_event ee
                WHERE
                    ee.tenant_id = $1 AND
                    ee.id = $2
            "#,
        )
        .await?;

    let row = hasura_db_client
        .query_opt(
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

    let recorded: Option<bool> = match row {
        Some(row) => row.try_get("recorded")?,
        None => None,
    };
    Ok(match recorded {
        Some(true) => PublicBallotRecord::Recorded,
        Some(false) => PublicBallotRecord::NotRecorded,
        None => PublicBallotRecord::NotOffered,
    })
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

/// The number of `in-progress` votes of each (election, area) of an event
/// that has any, as [`count_unresolved_cast_votes`] counts them for one area.
/// An absent key means zero. One query instead of one per area: an event can
/// have tens of thousands of areas, and the tally checks them on every run.
#[instrument(skip(hasura_transaction), err)]
pub async fn count_unresolved_cast_votes_by_area(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<HashMap<(Uuid, Uuid), i64>> {
    let unresolved_status = CastVoteStatus::InProgress.to_string();
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT election_id, area_id, COUNT(*) AS count
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    status = $3 AND
                    election_id IS NOT NULL AND
                    area_id IS NOT NULL
                GROUP BY election_id, area_id
            "#,
        )
        .await?;

    let rows = hasura_transaction
        .query(
            &statement,
            &[tenant_id, election_event_id, &unresolved_status],
        )
        .await
        .map_err(|err| anyhow!("Error counting cast votes by status and area: {}", err))?;

    rows.into_iter()
        .map(|row| {
            Ok((
                (row.try_get("election_id")?, row.try_get("area_id")?),
                row.try_get("count")?,
            ))
        })
        .collect()
}

/// These run against the PostgreSQL server named by `HASURA_DB__*`, with the
/// Hasura migrations applied, inside a transaction that is rolled back.
#[cfg(test)]
mod unresolved_database_tests {
    use super::*;
    use crate::services::database::hasura_test_pool;

    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn grouped_unresolved_counts_match_the_per_area_counts() {
        let pool = hasura_test_pool();
        let mut client = pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        transaction
            .batch_execute("ALTER TABLE sequent_backend.cast_vote DISABLE TRIGGER ALL;")
            .await
            .unwrap();

        let (tenant, event) = (Uuid::new_v4(), Uuid::new_v4());
        let elections: Vec<Uuid> = (0..2).map(|_| Uuid::new_v4()).collect();
        let areas: Vec<Uuid> = (0..4).map(|_| Uuid::new_v4()).collect();
        let statuses = [
            CastVoteStatus::InProgress,
            CastVoteStatus::Valid,
            CastVoteStatus::Discarded,
        ];
        let mut index = 0;
        for election in &elections {
            for (area_index, area) in areas.iter().enumerate() {
                // Area i of each election gets i in-progress votes, plus one
                // vote of every other status.
                let in_progress = (0..area_index).map(|_| &statuses[0]);
                for status in in_progress.chain(&statuses[1..]) {
                    index += 1;
                    transaction
                        .execute(
                            "INSERT INTO sequent_backend.cast_vote
                                (tenant_id, election_event_id, election_id, area_id, status, voter_id_string)
                             VALUES ($1, $2, $3, $4, $5, $6)",
                            &[&tenant, &event, election, area, &status.to_string(), &format!("voter-{index}")],
                        )
                        .await
                        .unwrap();
                }
            }
        }
        // Another event's in-progress vote in the same election and area.
        transaction
            .execute(
                "INSERT INTO sequent_backend.cast_vote
                    (tenant_id, election_event_id, election_id, area_id, status, voter_id_string)
                 VALUES ($1, $2, $3, $4, $5, 'other')",
                &[
                    &tenant,
                    &Uuid::new_v4(),
                    &elections[0],
                    &areas[3],
                    &statuses[0].to_string(),
                ],
            )
            .await
            .unwrap();

        let grouped = count_unresolved_cast_votes_by_area(&transaction, &tenant, &event)
            .await
            .unwrap();
        for election in &elections {
            for area in areas.iter().chain([&Uuid::new_v4()]) {
                let per_area =
                    count_unresolved_cast_votes(&transaction, &tenant, &event, election, area)
                        .await
                        .unwrap();
                assert_eq!(
                    grouped.get(&(*election, *area)).copied().unwrap_or(0),
                    per_area
                );
            }
        }
        assert_eq!(grouped.len(), elections.len() * (areas.len() - 1));
        transaction.rollback().await.unwrap();
    }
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

/// The columns of a vote that vote notifications read (see
/// [`Vote::try_from`]).
const NOTIFICATION_VOTE_COLUMNS: &str = r#"
    id,
    tenant_id,
    election_event_id,
    election_id,
    area_id,
    voter_id_string,
    status,
    created_at,
    annotations,
    notification_status,
    notification_next_attempt_at,
    notification_id
"#;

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
        .prepare(&format!(
            r#"
                SELECT {NOTIFICATION_VOTE_COLUMNS}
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
            "#
        ))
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

/// How many votes of an election event are in each notification status, and
/// when the oldest of them was cast.
#[instrument(skip(hasura_transaction), err)]
pub async fn count_vote_notification_states(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<Vec<(String, i64, Option<DateTime<Utc>>)>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    notification_status,
                    count(*) AS votes,
                    min(created_at) AS oldest
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    notification_status IS NOT NULL
                GROUP BY notification_status
            "#,
        )
        .await
        .context("Error counting the election event's vote notifications")?;

    hasura_transaction
        .query(&statement, &[tenant_id, election_event_id])
        .await
        .context("Error counting the election event's vote notifications")?
        .into_iter()
        .map(|row| {
            Ok((
                row.try_get("notification_status")?,
                row.try_get("votes")?,
                row.try_get("oldest")?,
            ))
        })
        .collect()
}

/// Every vote of a voter in an election event that vote notifications can
/// read, whatever its status, in the order they were cast.
#[instrument(skip(hasura_transaction, voter_id_string), err)]
pub async fn get_voter_votes_for_notification(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    voter_id_string: &str,
) -> Result<Vec<Vote>> {
    let statement = hasura_transaction
        .prepare(&format!(
            r#"
                SELECT {NOTIFICATION_VOTE_COLUMNS}
                FROM sequent_backend.cast_vote
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    voter_id_string = $3 AND
                    election_id IS NOT NULL AND
                    area_id IS NOT NULL AND
                    created_at IS NOT NULL
                ORDER BY created_at, id
            "#
        ))
        .await
        .context("Error reading the voter's votes")?;

    hasura_transaction
        .query(
            &statement,
            &[tenant_id, election_event_id, &voter_id_string],
        )
        .await
        .context("Error reading the voter's votes")?
        .into_iter()
        .map(Vote::try_from)
        .collect()
}

/// Writes `state` as the notification state of a vote, as long as it is still
/// `seen`, the one read with it. Returns whether it was written.
///
/// The vote is found by its ID alone. With the tenant and the election event
/// in the condition, the planner takes an index that starts with them while it
/// has no statistics on the event, as when an election opens, and reads all
/// the votes of the event.
#[instrument(skip(hasura_transaction), err)]
pub async fn set_vote_notification_state(
    hasura_transaction: &Transaction<'_>,
    cast_vote_id: &Uuid,
    seen: &NotificationState,
    state: &NotificationState,
) -> Result<bool> {
    let statement = hasura_transaction
        .prepare(
            r#"
                UPDATE sequent_backend.cast_vote
                SET
                    notification_status = $2,
                    notification_next_attempt_at = $3,
                    notification_id = $4
                WHERE
                    id = $1 AND
                    notification_status IS NOT DISTINCT FROM $5 AND
                    notification_next_attempt_at IS NOT DISTINCT FROM $6 AND
                    notification_id IS NOT DISTINCT FROM $7
            "#,
        )
        .await
        .context("Error writing the vote's notification state")?;

    let written = hasura_transaction
        .execute(
            &statement,
            &[
                cast_vote_id,
                &state.status.map(|status| status.to_string()),
                &state.next_attempt_at,
                &state.id,
                &seen.status.map(|status| status.to_string()),
                &seen.next_attempt_at,
                &seen.id,
            ],
        )
        .await
        .context("Error writing the vote's notification state")?;
    Ok(written == 1)
}

/// A voter with a vote whose notification is due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueVoter {
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub voter_id: String,
}

/// Up to `limit` voters with a pending vote that is due: its next attempt's
/// time has come, or it was never attempted and was cast more than `grace`
/// ago. The tenants take turns, each with the voters whose votes have been
/// due the longest first.
///
/// It reads up to ten votes of a tenant for each of them in each of the two
/// cases, so it can give fewer voters when they have more votes than that.
///
/// The statement names the pending status literally, not as a parameter, so
/// that the planner can match the condition of
/// `idx_cast_vote_notification_due_by_tenant`.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_due_vote_notification_voters(
    hasura_transaction: &Transaction<'_>,
    grace: Duration,
    limit: i64,
) -> Result<Vec<DueVoter>> {
    let statement = hasura_transaction
        .prepare(include_str!("sql/get_due_vote_notification_voters.sql"))
        .await
        .context("Error reading the voters with a due vote notification")?;

    hasura_transaction
        .query(&statement, &[&grace.as_secs_f64(), &limit])
        .await
        .context("Error reading the voters with a due vote notification")?
        .into_iter()
        .map(|row| {
            Ok(DueVoter {
                tenant_id: row.try_get("tenant_id")?,
                election_event_id: row.try_get("election_event_id")?,
                voter_id: row.try_get("voter_id_string")?,
            })
        })
        .collect()
}
