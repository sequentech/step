// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{anyhow, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::Transaction;
use ordered_float::NotNan;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::results::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use tokio_postgres::row::Row;
use tokio_postgres::types::ToSql;
use tracing::{info, instrument};
use uuid::Uuid;

pub struct ResultsAreaContestWrapper(pub ResultsAreaContest);
impl TryFrom<Row> for ResultsAreaContestWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        let documents_value: Option<Value> = item.try_get("documents")?;
        let documents: Option<ResultDocuments> = documents_value
            .map(|value| deserialize_value(value))
            .transpose()?;

        Ok(ResultsAreaContestWrapper(ResultsAreaContest {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            election_id: item.try_get::<_, Uuid>("election_id")?.to_string(),
            contest_id: item.try_get::<_, Uuid>("contest_id")?.to_string(),
            area_id: item.try_get::<_, Uuid>("area_id")?.to_string(),
            results_event_id: item.try_get::<_, Uuid>("results_event_id")?.to_string(),
            elegible_census: item
                .try_get::<_, Option<i32>>("elegible_census")?
                .map(|val| val as i64),
            total_valid_votes: item.try_get::<_, Option<i64>>("total_valid_votes")?,
            explicit_invalid_votes: item.try_get::<_, Option<i64>>("explicit_invalid_votes")?,
            implicit_invalid_votes: item.try_get::<_, Option<i64>>("implicit_invalid_votes")?,
            total_blank_votes: item.try_get::<_, Option<i64>>("total_blank_votes")?,
            explicit_blank_votes: item.try_get::<_, Option<i64>>("explicit_blank_votes")?,
            implicit_blank_votes: item.try_get::<_, Option<i64>>("implicit_blank_votes")?,
            created_at: item.get("created_at"),
            last_updated_at: item.get("last_updated_at"),
            labels: item.try_get("labels")?,
            annotations: item.try_get("annotations")?,
            total_valid_votes_percent: item
                .try_get::<_, Decimal>("total_valid_votes_percent")?
                .to_f64()
                .map(NotNan::new)
                .transpose()?,
            total_invalid_votes: item.try_get::<_, Option<i64>>("total_invalid_votes")?,
            total_invalid_votes_percent: item
                .try_get::<_, Decimal>("total_invalid_votes_percent")?
                .to_f64()
                .map(NotNan::new)
                .transpose()?,
            explicit_invalid_votes_percent: item
                .try_get::<_, Decimal>("explicit_invalid_votes_percent")?
                .to_f64()
                .map(NotNan::new)
                .transpose()?,
            implicit_invalid_votes_percent: item
                .try_get::<_, Decimal>("implicit_invalid_votes_percent")?
                .to_f64()
                .map(NotNan::new)
                .transpose()?,
            total_blank_votes_percent: item
                .try_get::<_, Option<Decimal>>("total_blank_votes_percent")?
                .and_then(|val| val.to_f64())
                .map(NotNan::new)
                .transpose()?,
            explicit_blank_votes_percent: item
                .try_get::<_, Option<Decimal>>("explicit_blank_votes_percent")?
                .and_then(|val| val.to_f64())
                .map(NotNan::new)
                .transpose()?,
            implicit_blank_votes_percent: item
                .try_get::<_, Option<Decimal>>("implicit_blank_votes_percent")?
                .and_then(|val| val.to_f64())
                .map(NotNan::new)
                .transpose()?,
            total_votes: item.try_get::<_, Option<i64>>("total_votes")?,
            total_votes_percent: item
                .try_get::<_, Decimal>("total_votes_percent")?
                .to_f64()
                .map(NotNan::new)
                .transpose()?,
            documents,
            total_auditable_votes: item
                .try_get::<_, Option<i32>>("total_auditable_votes")?
                .map(|val| val as i64),
            total_auditable_votes_percent: item
                .try_get::<_, Decimal>("total_auditable_votes_percent")?
                .to_f64()
                .map(NotNan::new)
                .transpose()?,
        }))
    }
}

/// Identifies a results_area_contest row within a results event: tenant,
/// election event, election, contest and area ids.
pub type AreaContestKey = (Uuid, Uuid, Uuid, Uuid, Uuid);

/// Largest number of rows one batched statement writes.
pub const RESULTS_DOCUMENTS_BATCH_ROWS: usize = 1000;

/// The ids of a results event's results_area_contest rows, by key. The
/// table has no index on these columns (its primary key starts with id), so
/// updating rows one by one through them scans the table for each row; this
/// reads it once.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_results_area_contest_ids(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<HashMap<AreaContestKey, Vec<Uuid>>> {
    let rows = hasura_transaction
        .query(
            r#"
                SELECT id, tenant_id, election_event_id, election_id, contest_id, area_id
                FROM sequent_backend.results_area_contest
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    results_event_id = $3;
            "#,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(results_event_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error reading results_area_contest ids: {}", err))?;
    let mut ids: HashMap<AreaContestKey, Vec<Uuid>> = HashMap::new();
    for row in rows {
        let key = (
            row.try_get("tenant_id")?,
            row.try_get("election_event_id")?,
            row.try_get("election_id")?,
            row.try_get("contest_id")?,
            row.try_get("area_id")?,
        );
        ids.entry(key).or_default().push(row.try_get("id")?);
    }
    Ok(ids)
}

/// Sets the documents of results_area_contest rows of one results event,
/// given by primary key, in batches.
#[instrument(err, skip(hasura_transaction, updates), fields(count = updates.len()))]
pub async fn update_results_area_contest_documents_by_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    updates: &[(Uuid, &ResultDocuments)],
) -> Result<()> {
    let tenant_uuid = parse_uuid_v4(tenant_id)?;
    let election_event_uuid = parse_uuid_v4(election_event_id)?;
    let results_event_uuid = parse_uuid_v4(results_event_id)?;
    for chunk in updates.chunks(RESULTS_DOCUMENTS_BATCH_ROWS) {
        let ids: Vec<Uuid> = chunk.iter().map(|(id, _)| *id).collect();
        let documents = chunk
            .iter()
            .map(|(_, documents)| serde_json::to_value(documents))
            .collect::<std::result::Result<Vec<Value>, _>>()?;
        let updated = hasura_transaction
            .execute(
                r#"
                    UPDATE sequent_backend.results_area_contest AS results
                    SET documents = updates.documents
                    FROM UNNEST($1::uuid[], $2::jsonb[]) AS updates(id, documents)
                    WHERE
                        results.id = updates.id AND
                        results.tenant_id = $3 AND
                        results.election_event_id = $4 AND
                        results.results_event_id = $5;
                "#,
                &[
                    &ids,
                    &documents,
                    &tenant_uuid,
                    &election_event_uuid,
                    &results_event_uuid,
                ],
            )
            .await
            .map_err(|err| anyhow!("Error updating results_area_contest documents: {}", err))?;
        if updated != chunk.len() as u64 {
            return Err(anyhow!(
                "Updated {updated} rows in table results_area_contest instead of {}",
                chunk.len()
            ));
        }
    }
    Ok(())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn update_results_area_contest_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    results_event_id: &str,
    election_event_id: &str,
    election_id: &str,
    contest_id: &str,
    area_id: &str,
    documents: &ResultDocuments,
) -> Result<()> {
    let documents_value = serde_json::to_value(documents.clone())?;
    let tenant_uuid: uuid::Uuid = parse_uuid_v4(&tenant_id)
        .map_err(|err| anyhow!("Error parsing tenant_id as UUID: {}", err))?;
    let results_event_uuid: uuid::Uuid = parse_uuid_v4(&results_event_id)
        .map_err(|err| anyhow!("Error parsing results_event_id as UUID: {}", err))?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(&election_event_id)
        .map_err(|err| anyhow!("Error parsing election_event_id as UUID: {}", err))?;
    let election_uuid: uuid::Uuid = parse_uuid_v4(&election_id)
        .map_err(|err| anyhow!("Error parsing election_id as UUID: {}", err))?;
    let contest_uuid: uuid::Uuid = parse_uuid_v4(&contest_id)
        .map_err(|err| anyhow!("Error parsing contest_id as UUID: {}", err))?;
    let area_uuid: uuid::Uuid =
        parse_uuid_v4(&area_id).map_err(|err| anyhow!("Error parsing area_id as UUID: {}", err))?;

    let statement = hasura_transaction
        .prepare(
            r#"
                UPDATE
                    sequent_backend.results_area_contest
                SET
                    documents = $1
                WHERE
                    tenant_id = $2 AND
                    results_event_id = $3 AND
                    election_event_id = $4 AND
                    election_id = $5 AND
                    contest_id = $6 AND
                    area_id = $7
                RETURNING
                    id;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &documents_value,
                &tenant_uuid,
                &results_event_uuid,
                &election_event_uuid,
                &election_uuid,
                &contest_uuid,
                &area_uuid,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error running the areas query: {}", err))?;

    if 1 == rows.len() {
        Ok(())
    } else if rows.len() > 1 {
        Err(anyhow!(
            "Too many affected rows in table results_area_contest: {}",
            rows.len()
        ))
    } else {
        Err(anyhow!("Rows not found in table results_area_contest"))
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_results_area_contest(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    contest_id: Option<&str>,
    area_id: &str,
) -> Result<Option<ResultsAreaContest>> {
    let tenant_uuid: uuid::Uuid = parse_uuid_v4(&tenant_id)
        .map_err(|err| anyhow!("Error parsing tenant_id as UUID: {err:?}"))?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(&election_event_id)
        .map_err(|err| anyhow!("Error parsing election_event_id as UUID: {err:?}"))?;
    let election_uuid: uuid::Uuid = parse_uuid_v4(&election_id)
        .map_err(|err| anyhow!("Error parsing election_id as UUID: {err:?}"))?;
    let area_uuid: uuid::Uuid =
        parse_uuid_v4(&area_id).map_err(|err| anyhow!("Error parsing area_id as UUID: {err:?}"))?;

    let (contest_uuid, contest_clause): (Option<uuid::Uuid>, &str) = match contest_id {
        Some(contest_id) => {
            let c_uuid = parse_uuid_v4(&contest_id)
                .map_err(|err| anyhow!("Error parsing contest_id as UUID: {err:?}"))?;
            let clause = " AND contest_id = $5";
            (Some(c_uuid), clause)
        }
        None => (None, ""),
    };

    let statement_str = format!(
        r#"
                SELECT
                    *
                FROM
                    sequent_backend.results_area_contest
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    election_id = $3 AND
                    area_id = $4
                    {contest_clause}
                ORDER BY created_at DESC
            "#
    );

    let statement = hasura_transaction.prepare(statement_str.as_str()).await?;

    let mut params: Vec<&(dyn ToSql + Sync)> = vec![
        &tenant_uuid,
        &election_event_uuid,
        &election_uuid,
        &area_uuid,
    ];

    if contest_uuid.is_some() {
        params.push(&contest_uuid);
    }

    let rows = hasura_transaction
        .query(&statement, &params.as_slice())
        .await
        .map_err(|err| anyhow!("Error running the query: {:?}", err))?;

    match rows.into_iter().next() {
        Some(row) => row
            .try_into()
            .map(|res: ResultsAreaContestWrapper| Some(res.0))
            .map_err(|err| anyhow!("Error converting row into ResultsAreaContest: {:?}", err)),
        None => Ok(None),
    }
}

#[instrument(err, skip(hasura_transaction, area_contests))]
pub async fn insert_results_area_contests(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    area_contests: Vec<ResultsAreaContest>,
) -> Result<Vec<ResultsAreaContest>> {
    if area_contests.is_empty() {
        return Ok(Vec::new());
    }

    #[derive(Serialize)]
    struct InsertAreaContestData {
        tenant_id: Uuid,
        election_event_id: Uuid,
        election_id: Uuid,
        contest_id: Uuid,
        area_id: Uuid,
        results_event_id: Uuid,
        elegible_census: Option<i64>,
        total_votes: Option<i64>,
        total_votes_percent: Option<f64>,
        total_auditable_votes: Option<i64>,
        total_auditable_votes_percent: Option<f64>,
        total_valid_votes: Option<i64>,
        total_valid_votes_percent: Option<f64>,
        total_invalid_votes: Option<i64>,
        total_invalid_votes_percent: Option<f64>,
        explicit_invalid_votes: Option<i64>,
        explicit_invalid_votes_percent: Option<f64>,
        implicit_invalid_votes: Option<i64>,
        implicit_invalid_votes_percent: Option<f64>,
        total_blank_votes: Option<i64>,
        explicit_blank_votes: Option<i64>,
        implicit_blank_votes: Option<i64>,
        total_blank_votes_percent: Option<f64>,
        explicit_blank_votes_percent: Option<f64>,
        implicit_blank_votes_percent: Option<f64>,
        annotations: Option<serde_json::Value>,
    }

    let tenant_uuid = parse_uuid_v4(tenant_id)?;
    let election_event_uuid = parse_uuid_v4(election_event_id)?;
    let results_event_uuid = parse_uuid_v4(results_event_id)?;

    let insert_data: Vec<InsertAreaContestData> = area_contests
        .iter()
        .map(|area_contest| {
            Ok(InsertAreaContestData {
                tenant_id: tenant_uuid,
                election_event_id: election_event_uuid,
                election_id: parse_uuid_v4(&area_contest.election_id)?,
                contest_id: parse_uuid_v4(&area_contest.contest_id)?,
                area_id: parse_uuid_v4(&area_contest.area_id)?,
                results_event_id: results_event_uuid,
                elegible_census: area_contest.elegible_census,
                total_votes: area_contest.total_votes,
                total_votes_percent: area_contest.total_votes_percent.clone().map(|n| n.into()),
                total_auditable_votes: area_contest.total_auditable_votes,
                total_auditable_votes_percent: area_contest
                    .total_auditable_votes_percent
                    .clone()
                    .map(|n| n.into()),
                total_valid_votes: area_contest.total_valid_votes,
                total_valid_votes_percent: area_contest
                    .total_valid_votes_percent
                    .clone()
                    .map(|n| n.into()),
                total_invalid_votes: area_contest.total_invalid_votes,
                total_invalid_votes_percent: area_contest
                    .total_invalid_votes_percent
                    .clone()
                    .map(|n| n.into()),
                explicit_invalid_votes: area_contest.explicit_invalid_votes,
                explicit_invalid_votes_percent: area_contest
                    .explicit_invalid_votes_percent
                    .clone()
                    .map(|n| n.into()),
                implicit_invalid_votes: area_contest.implicit_invalid_votes,
                implicit_invalid_votes_percent: area_contest
                    .implicit_invalid_votes_percent
                    .clone()
                    .map(|n| n.into()),
                total_blank_votes: area_contest.total_blank_votes,
                explicit_blank_votes: area_contest.explicit_blank_votes,
                implicit_blank_votes: area_contest.implicit_blank_votes,
                total_blank_votes_percent: area_contest
                    .total_blank_votes_percent
                    .clone()
                    .map(|n| n.into()),
                explicit_blank_votes_percent: area_contest
                    .explicit_blank_votes_percent
                    .clone()
                    .map(|n| n.into()),
                implicit_blank_votes_percent: area_contest
                    .implicit_blank_votes_percent
                    .clone()
                    .map(|n| n.into()),
                annotations: area_contest.annotations.clone(),
            })
        })
        .collect::<Result<Vec<InsertAreaContestData>>>()?;

    let json_data = serde_json::to_value(&insert_data)?;

    // Construct the SQL query using jsonb_to_recordset
    let sql = r#"
        WITH data AS (
            SELECT * FROM jsonb_to_recordset($1::jsonb) AS t(
                tenant_id UUID,
                election_event_id UUID,
                election_id UUID,
                contest_id UUID,
                area_id UUID,
                results_event_id UUID,
                elegible_census BIGINT,
                total_votes BIGINT,
                total_votes_percent FLOAT8,
                total_auditable_votes BIGINT,
                total_auditable_votes_percent FLOAT8,
                total_valid_votes BIGINT,
                total_valid_votes_percent FLOAT8,
                total_invalid_votes BIGINT,
                total_invalid_votes_percent FLOAT8,
                explicit_invalid_votes BIGINT,
                explicit_invalid_votes_percent FLOAT8,
                implicit_invalid_votes BIGINT,
                implicit_invalid_votes_percent FLOAT8,
                total_blank_votes BIGINT,
                explicit_blank_votes BIGINT,
                implicit_blank_votes BIGINT,
                total_blank_votes_percent FLOAT8,
                explicit_blank_votes_percent FLOAT8,
                implicit_blank_votes_percent FLOAT8,
                annotations JSONB
            )
        )
        INSERT INTO sequent_backend.results_area_contest (
            tenant_id,
            election_event_id,
            election_id,
            contest_id,
            area_id,
            results_event_id,
            elegible_census,
            total_votes,
            total_votes_percent,
            total_auditable_votes,
            total_auditable_votes_percent,
            total_valid_votes,
            total_valid_votes_percent,
            total_invalid_votes,
            total_invalid_votes_percent,
            explicit_invalid_votes,
            explicit_invalid_votes_percent,
            implicit_invalid_votes,
            implicit_invalid_votes_percent,
            total_blank_votes,
            explicit_blank_votes,
            implicit_blank_votes,
            total_blank_votes_percent,
            explicit_blank_votes_percent,
            implicit_blank_votes_percent,
            annotations
        )
        SELECT
            tenant_id,
            election_event_id,
            election_id,
            contest_id,
            area_id,
            results_event_id,
            elegible_census,
            total_votes,
            total_votes_percent,
            total_auditable_votes,
            total_auditable_votes_percent,
            total_valid_votes,
            total_valid_votes_percent,
            total_invalid_votes,
            total_invalid_votes_percent,
            explicit_invalid_votes,
            explicit_invalid_votes_percent,
            implicit_invalid_votes,
            implicit_invalid_votes_percent,
            total_blank_votes,
            explicit_blank_votes,
            implicit_blank_votes,
            total_blank_votes_percent,
            explicit_blank_votes_percent,
            implicit_blank_votes_percent,
            annotations
        FROM data
        RETURNING *;
    "#;

    info!("SQL statement: {}", sql);

    let statement = hasura_transaction.prepare(sql).await?;
    let rows: Vec<Row> = hasura_transaction
        .query(&statement, &[&json_data])
        .await
        .map_err(|err| anyhow!("Error inserting rows: {}", err))?;

    let values: Vec<ResultsAreaContest> = rows
        .into_iter()
        .map(|row| row.try_into().map(|res: ResultsAreaContestWrapper| res.0))
        .collect::<Result<Vec<ResultsAreaContest>>>()?;

    Ok(values)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_event_results_area_contest(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<ResultsAreaContest>> {
    let tenant_uuid: uuid::Uuid = parse_uuid_v4(&tenant_id)
        .map_err(|err| anyhow!("Error parsing tenant_id as UUID: {err:?}"))?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(&election_event_id)
        .map_err(|err| anyhow!("Error parsing election_event_id as UUID: {err:?}"))?;

    let statement_str = format!(
        r#"
                SELECT
                    *
                FROM
                    sequent_backend.results_area_contest
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2;
            "#
    );

    let statement = hasura_transaction.prepare(statement_str.as_str()).await?;

    let rows = hasura_transaction
        .query(&statement, &[&tenant_uuid, &election_event_uuid])
        .await
        .map_err(|err| anyhow!("Error running the query: {:?}", err))?;

    let results = rows
        .into_iter()
        .map(|row| {
            row.try_into()
                .map(|res: ResultsAreaContestWrapper| res.0)
                .map_err(|err| anyhow!("Error converting row to ResultsAreaContest: {}", err))
        })
        .collect::<Result<Vec<ResultsAreaContest>>>()?;

    Ok(results)
}

#[derive(Debug, Serialize)]
struct InsertableResultsAreaContest {
    id: Uuid,
    tenant_id: Uuid,
    election_event_id: Uuid,
    election_id: Uuid,
    contest_id: Uuid,
    area_id: Uuid,
    results_event_id: Uuid,
    elegible_census: Option<i64>,
    total_valid_votes: Option<i64>,
    explicit_invalid_votes: Option<i64>,
    implicit_invalid_votes: Option<i64>,
    total_blank_votes: Option<i64>,
    explicit_blank_votes: Option<i64>,
    implicit_blank_votes: Option<i64>,
    created_at: Option<DateTime<Local>>,
    last_updated_at: Option<DateTime<Local>>,
    labels: Option<Value>,
    annotations: Option<Value>,
    total_valid_votes_percent: Option<f64>,
    total_invalid_votes: Option<i64>,
    total_invalid_votes_percent: Option<f64>,
    explicit_invalid_votes_percent: Option<f64>,
    implicit_invalid_votes_percent: Option<f64>,
    total_blank_votes_percent: Option<f64>,
    explicit_blank_votes_percent: Option<f64>,
    implicit_blank_votes_percent: Option<f64>,
    total_votes: Option<i64>,
    total_votes_percent: Option<f64>,
    documents: Option<Value>,
    total_auditable_votes: Option<i64>,
    total_auditable_votes_percent: Option<f64>,
}

#[instrument(err, skip(hasura_transaction, records))]
pub async fn insert_many_results_area_contests(
    hasura_transaction: &Transaction<'_>,
    records: Vec<ResultsAreaContest>,
) -> Result<Vec<ResultsAreaContest>> {
    if records.is_empty() {
        return Ok(vec![]);
    }

    let insertable: Vec<InsertableResultsAreaContest> = records
        .into_iter()
        .map(|r| {
            let documents_json = r.documents.map(|d| serde_json::to_value(&d)).transpose()?;

            Ok(InsertableResultsAreaContest {
                id: parse_uuid_v4(&r.id)?,
                tenant_id: parse_uuid_v4(&r.tenant_id)?,
                election_event_id: parse_uuid_v4(&r.election_event_id)?,
                election_id: parse_uuid_v4(&r.election_id)?,
                contest_id: parse_uuid_v4(&r.contest_id)?,
                area_id: parse_uuid_v4(&r.area_id)?,
                results_event_id: parse_uuid_v4(&r.results_event_id)?,
                elegible_census: r.elegible_census,
                total_valid_votes: r.total_valid_votes,
                explicit_invalid_votes: r.explicit_invalid_votes,
                implicit_invalid_votes: r.implicit_invalid_votes,
                total_blank_votes: r.total_blank_votes,
                explicit_blank_votes: r.explicit_blank_votes,
                implicit_blank_votes: r.implicit_blank_votes,
                created_at: r.created_at,
                last_updated_at: r.last_updated_at,
                labels: r.labels.clone(),
                annotations: r.annotations.clone(),
                total_valid_votes_percent: r.total_valid_votes_percent.map(|v| v.into_inner()),
                total_invalid_votes: r.total_invalid_votes,
                total_invalid_votes_percent: r.total_invalid_votes_percent.map(|v| v.into_inner()),
                explicit_invalid_votes_percent: r
                    .explicit_invalid_votes_percent
                    .map(|v| v.into_inner()),
                implicit_invalid_votes_percent: r
                    .implicit_invalid_votes_percent
                    .map(|v| v.into_inner()),
                total_blank_votes_percent: r.total_blank_votes_percent.map(|v| v.into_inner()),
                explicit_blank_votes_percent: r
                    .explicit_blank_votes_percent
                    .map(|v| v.into_inner()),
                implicit_blank_votes_percent: r
                    .implicit_blank_votes_percent
                    .map(|v| v.into_inner()),
                total_votes: r.total_votes,
                total_votes_percent: r.total_votes_percent.map(|v| v.into_inner()),
                documents: documents_json,
                total_auditable_votes: r.total_auditable_votes,
                total_auditable_votes_percent: r
                    .total_auditable_votes_percent
                    .map(|v| v.into_inner()),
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
                election_id UUID,
                contest_id UUID,
                area_id UUID,
                results_event_id UUID,
                elegible_census BIGINT,
                total_valid_votes BIGINT,
                explicit_invalid_votes BIGINT,
                implicit_invalid_votes BIGINT,
                total_blank_votes BIGINT,
                explicit_blank_votes BIGINT,
                implicit_blank_votes BIGINT,
                created_at TIMESTAMPTZ,
                last_updated_at TIMESTAMPTZ,
                labels JSONB,
                annotations JSONB,
                total_valid_votes_percent FLOAT8,
                total_invalid_votes BIGINT,
                total_invalid_votes_percent FLOAT8,
                explicit_invalid_votes_percent FLOAT8,
                implicit_invalid_votes_percent FLOAT8,
                total_blank_votes_percent FLOAT8,
                explicit_blank_votes_percent FLOAT8,
                implicit_blank_votes_percent FLOAT8,
                total_votes BIGINT,
                total_votes_percent FLOAT8,
                documents JSONB,
                total_auditable_votes BIGINT,
                total_auditable_votes_percent FLOAT8
            )
        )
        INSERT INTO sequent_backend.results_area_contest (
            id, tenant_id, election_event_id, election_id, contest_id, area_id,
            results_event_id, elegible_census, total_valid_votes, explicit_invalid_votes,
            implicit_invalid_votes, total_blank_votes, explicit_blank_votes,
            implicit_blank_votes, created_at, last_updated_at,
            labels, annotations, total_valid_votes_percent, total_invalid_votes,
            total_invalid_votes_percent, explicit_invalid_votes_percent,
            implicit_invalid_votes_percent, total_blank_votes_percent,
            explicit_blank_votes_percent, implicit_blank_votes_percent, total_votes, total_votes_percent,
            documents, total_auditable_votes, total_auditable_votes_percent
        )
        SELECT
            id, tenant_id, election_event_id, election_id, contest_id, area_id,
            results_event_id, elegible_census, total_valid_votes, explicit_invalid_votes,
            implicit_invalid_votes, total_blank_votes, explicit_blank_votes,
            implicit_blank_votes, created_at, last_updated_at,
            labels, annotations, total_valid_votes_percent, total_invalid_votes,
            total_invalid_votes_percent, explicit_invalid_votes_percent,
            implicit_invalid_votes_percent, total_blank_votes_percent,
            explicit_blank_votes_percent, implicit_blank_votes_percent, total_votes, total_votes_percent,
            documents, total_auditable_votes, total_auditable_votes_percent
        FROM data
        RETURNING *;
    "#;

    let statement = hasura_transaction.prepare(sql).await?;
    let rows = hasura_transaction.query(&statement, &[&json_data]).await?;

    let inserted = rows
        .into_iter()
        .map(|row| {
            let wrapper: ResultsAreaContestWrapper = row.try_into()?;
            Ok(wrapper.0)
        })
        .collect::<Result<Vec<ResultsAreaContest>>>()?;

    Ok(inserted)
}
