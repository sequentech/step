// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{anyhow, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::TallySessionContest;
use sequent_core::types::keycloak::VOTE_WEIGHT_BATCHES;
use serde::Serialize;
use serde_json::value::Value;
use std::collections::HashSet;
use tokio_postgres::row::Row;
use tracing::{event, instrument, warn, Level};
use uuid::Uuid;

pub struct TallySessionContestWrapper(pub TallySessionContest);

impl TryFrom<Row> for TallySessionContestWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        Ok(TallySessionContestWrapper(TallySessionContest {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            area_id: item.try_get::<_, Uuid>("area_id")?.to_string(),
            contest_id: item
                .try_get::<_, Option<Uuid>>("contest_id")?
                .map(|val| val.to_string()),
            session_id: item.try_get("session_id")?,
            created_at: item.get("created_at"),
            last_updated_at: item.get("last_updated_at"),
            labels: item.try_get("labels")?,
            annotations: item.try_get("annotations")?,
            tally_session_id: item.try_get::<_, Uuid>("tally_session_id")?.to_string(),
            election_id: item.try_get::<_, Uuid>("election_id")?.to_string(),
        }))
    }
}

/// How many contests' annotations one statement replaces.
const MAX_ANNOTATED_CONTESTS: usize = 1_000;

/// Replaces the annotations of each of `contests` with the ones it has.
#[instrument(skip_all, fields(contests = contests.len()), err)]
pub async fn update_tally_session_contests_annotations(
    hasura_transaction: &Transaction<'_>,
    contests: &[TallySessionContest],
) -> Result<()> {
    let statement = hasura_transaction
        .prepare(
            "UPDATE sequent_backend.tally_session_contest AS contest
         SET
             annotations = annotated.annotations,
             last_updated_at = NOW()
         FROM
             unnest($1::uuid[], $2::uuid[], $3::uuid[], $4::jsonb[])
             AS annotated (id, tenant_id, election_event_id, annotations)
         WHERE
             contest.id = annotated.id AND
             contest.tenant_id = annotated.tenant_id AND
             contest.election_event_id = annotated.election_event_id
         RETURNING
             contest.id;",
        )
        .await?;

    for contests in contests.chunks(MAX_ANNOTATED_CONTESTS) {
        let column = |id: fn(&TallySessionContest) -> &str| {
            contests
                .iter()
                .map(|contest| parse_uuid_v4(id(contest)))
                .collect::<Result<Vec<Uuid>>>()
        };
        let ids = column(|contest| &contest.id)?;
        let annotations: Vec<&Option<Value>> = contests
            .iter()
            .map(|contest| &contest.annotations)
            .collect();
        let updated: HashSet<Uuid> = hasura_transaction
            .query(
                &statement,
                &[
                    &ids,
                    &column(|contest| &contest.tenant_id)?,
                    &column(|contest| &contest.election_event_id)?,
                    &annotations,
                ],
            )
            .await?
            .iter()
            .map(|row| row.try_get(0))
            .collect::<Result<_, _>>()?;

        for id in ids.iter().filter(|id| !updated.contains(id)) {
            warn!("Warning: No row found to update for TallySessionContest with ID: {id}. It might not exist.");
        }
    }

    Ok(())
}

/// How many contest areas one statement inserts.
const MAX_INSERTED_CONTESTS: usize = 5_000;

/// A contest area to insert in a tally session.
pub struct NewTallySessionContest<'a> {
    pub election_id: &'a str,
    pub area_id: &'a str,
    pub contest_id: Option<&'a str>,
    /// The first of its board batches.
    pub session_id: i64,
}

/// Inserts the contest areas of a tally session. Every value is checked
/// before the first is inserted.
#[instrument(skip_all, fields(%tally_session_id, contests = contests.len()), err)]
pub async fn insert_tally_session_contests(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    contests: &[NewTallySessionContest<'_>],
) -> Result<()> {
    let tenant_id = parse_uuid_v4(tenant_id)?;
    let election_event_id = parse_uuid_v4(election_event_id)?;
    let tally_session_id = parse_uuid_v4(tally_session_id)?;
    let rows = contests
        .iter()
        .map(|contest| {
            let session_id = i32::try_from(contest.session_id).map_err(|_| {
                anyhow!("Tally session batch number exceeds the database integer range")
            })?;
            Ok((
                parse_uuid_v4(contest.election_id)?,
                parse_uuid_v4(contest.area_id)?,
                contest.contest_id.map(parse_uuid_v4).transpose()?,
                session_id,
            ))
        })
        .collect::<Result<Vec<(Uuid, Uuid, Option<Uuid>, i32)>>>()?;

    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.tally_session_contest
                (tenant_id, election_event_id, tally_session_id, election_id, area_id, contest_id, session_id)
                SELECT
                    $1, $2, $3, contest.*
                FROM
                    unnest($4::uuid[], $5::uuid[], $6::uuid[], $7::int4[])
                    AS contest (election_id, area_id, contest_id, session_id);
            "#,
        )
        .await?;
    for rows in rows.chunks(MAX_INSERTED_CONTESTS) {
        let election_ids: Vec<Uuid> = rows.iter().map(|row| row.0).collect();
        let area_ids: Vec<Uuid> = rows.iter().map(|row| row.1).collect();
        let contest_ids: Vec<Option<Uuid>> = rows.iter().map(|row| row.2).collect();
        let session_ids: Vec<i32> = rows.iter().map(|row| row.3).collect();
        hasura_transaction
            .execute(
                &statement,
                &[
                    &tenant_id,
                    &election_event_id,
                    &tally_session_id,
                    &election_ids,
                    &area_ids,
                    &contest_ids,
                    &session_ids,
                ],
            )
            .await
            .map_err(|err| anyhow!("Error inserting rows: {}", err))?;
    }
    Ok(())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_tally_session_highest_batch(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<i64> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    id, session_id
                FROM
                    sequent_backend.tally_session_contest
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2
                ORDER BY session_id DESC
                LIMIT 1;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting row: {}", err))?;

    let values: Vec<i64> = rows
        .into_iter()
        .map(|row| -> Result<i64> {
            let session_id: i32 = row.try_get("session_id")?;
            Ok(i64::from(session_id))
        })
        .collect::<Result<Vec<i64>>>()?;

    let Some(value) = values.first() else {
        return Ok(0);
    };
    // Skip a whole run rather than a single number. Under
    // `VOTERS_WEIGHTED_VOTING` a contest area owns `VOTE_WEIGHT_BATCHES`
    // consecutive batches starting at its `session_id`, so the highest stored
    // `session_id` is the *first* batch of the last run, not the last one.
    // Striding unconditionally means a later session cannot land inside an
    // earlier run whatever policy either was created under; the gaps this
    // leaves in unweighted elections are harmless, as batch numbers are only
    // ever looked up exactly.
    Ok(value + i64::from(VOTE_WEIGHT_BATCHES))
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_tally_session_contests(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<TallySessionContest>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    id,
                    tenant_id,
                    election_event_id,
                    election_id,
                    area_id,
                    contest_id,
                    session_id,
                    created_at,
                    last_updated_at,
                    labels,
                    annotations,
                    tally_session_id
                FROM
                    sequent_backend.tally_session_contest
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    tally_session_id = $3;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tally_session_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error getting tally session contests rows: {}", err))?;

    let values: Vec<TallySessionContest> = rows
        .into_iter()
        .map(|row| -> Result<TallySessionContest> {
            row.try_into()
                .map(|res: TallySessionContestWrapper| -> TallySessionContest { res.0 })
        })
        .collect::<Result<Vec<TallySessionContest>>>()?;

    Ok(values)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_event_tally_session_contest(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<TallySessionContest>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT *
                FROM
                    sequent_backend.tally_session_contest
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting row: {}", err))?;

    let values: Vec<TallySessionContest> = rows
        .into_iter()
        .map(|row| -> Result<TallySessionContest> {
            row.try_into()
                .map(|res: TallySessionContestWrapper| -> TallySessionContest { res.0 })
        })
        .collect::<Result<Vec<TallySessionContest>>>()?;

    Ok(values)
}
#[derive(Debug, Serialize)]
struct InsertableTallySessionContest {
    id: Uuid,
    tenant_id: Uuid,
    election_event_id: Uuid,
    area_id: Uuid,
    contest_id: Option<Uuid>,
    session_id: i32,
    created_at: Option<DateTime<Local>>,
    last_updated_at: Option<DateTime<Local>>,
    labels: Option<Value>,
    annotations: Option<Value>,
    tally_session_id: Uuid,
    election_id: Uuid,
}

#[instrument(skip(hasura_transaction, contests), err)]
pub async fn insert_many_tally_session_contests(
    hasura_transaction: &Transaction<'_>,
    contests: Vec<TallySessionContest>,
) -> Result<Vec<TallySessionContest>> {
    if contests.is_empty() {
        return Ok(vec![]);
    }

    let insertable: Vec<InsertableTallySessionContest> = contests
        .into_iter()
        .map(|c| {
            Ok(InsertableTallySessionContest {
                id: parse_uuid_v4(&c.id)?,
                tenant_id: parse_uuid_v4(&c.tenant_id)?,
                election_event_id: parse_uuid_v4(&c.election_event_id)?,
                area_id: parse_uuid_v4(&c.area_id)?,
                contest_id: c.contest_id.map(|s| parse_uuid_v4(&s)).transpose()?,
                session_id: c.session_id.clone(),
                created_at: c.created_at,
                last_updated_at: c.last_updated_at,
                labels: c.labels.clone(),
                annotations: c.annotations.clone(),
                tally_session_id: parse_uuid_v4(&c.tally_session_id)?,
                election_id: parse_uuid_v4(&c.election_id)?,
            })
        })
        .collect::<Result<_>>()?;

    let json_data = serde_json::to_value(&insertable)?;

    let sql = r#"
        WITH data AS (
            SELECT * FROM jsonb_to_recordset($1::jsonb) AS t(
                id UUID,
                tenant_id UUID,
                election_event_id UUID,
                area_id UUID,
                contest_id UUID,
                session_id INT,
                created_at TIMESTAMPTZ,
                last_updated_at TIMESTAMPTZ,
                labels JSONB,
                annotations JSONB,
                tally_session_id UUID,
                election_id UUID
            )
        )
        INSERT INTO sequent_backend.tally_session_contest (
            id, tenant_id, election_event_id, area_id,
            contest_id, session_id, created_at, last_updated_at,
            labels, annotations, tally_session_id, election_id
        )
        SELECT
            id, tenant_id, election_event_id, area_id,
            contest_id, session_id, created_at, last_updated_at,
            labels, annotations, tally_session_id, election_id
        FROM data
        RETURNING *;
    "#;

    let statement = hasura_transaction.prepare(sql).await?;
    let rows = hasura_transaction.query(&statement, &[&json_data]).await?;

    let result = rows
        .into_iter()
        .map(|row| {
            let wrapper: TallySessionContestWrapper = row.try_into()?;
            Ok(wrapper.0)
        })
        .collect::<Result<Vec<TallySessionContest>>>()?;

    Ok(result)
}
