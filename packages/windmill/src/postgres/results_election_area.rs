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
use sequent_core::types::results::{ResultDocuments, ResultsElectionArea};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::row::Row;
use tokio_postgres::types::ToSql;
use tracing::instrument;
use uuid::Uuid;

pub struct ResultsElectionAreaWrapper(pub ResultsElectionArea);

impl TryFrom<Row> for ResultsElectionAreaWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        let documents_value: Option<Value> = item.try_get("documents")?;
        let documents: Option<ResultDocuments> = documents_value
            .map(|value| deserialize_value(value))
            .transpose()?;

        Ok(ResultsElectionAreaWrapper(ResultsElectionArea {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            election_id: item.try_get::<_, Uuid>("election_id")?.to_string(),
            results_event_id: item.try_get::<_, Uuid>("results_event_id")?.to_string(),
            area_id: item.try_get::<_, Uuid>("area_id")?.to_string(),
            name: item.try_get("name")?,
            created_at: item.get("created_at"),
            last_updated_at: item.get("last_updated_at"),
            documents,
            blank_ballots: item.try_get::<_, Option<i64>>("blank_ballots")?,
            blank_ballots_percent: item
                .try_get::<&str, Option<Decimal>>("blank_ballots_percent")?
                .map(|d| d.to_f64().map(NotNan::new).transpose())
                .transpose()?
                .flatten(),
        }))
    }
}

#[instrument(skip(hasura_transaction, documents), err)]
pub async fn insert_results_election_area_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    results_event_id: &str,
    election_event_id: &str,
    election_id: &str,
    area_id: &str,
    area_name: &str,
    documents: &ResultDocuments,
    blank_ballots: Option<i64>,
    blank_ballots_percent: Option<f64>,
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
    let area_uuid: uuid::Uuid =
        parse_uuid_v4(&area_id).map_err(|err| anyhow!("Error parsing area_id as UUID: {}", err))?;
    // blank_ballots_percent is a Postgres `numeric` column; tokio-postgres
    // only maps f64 to `float8`, so bind the value as the same Decimal type
    // the read path (ResultsElectionAreaWrapper) already uses.
    let blank_ballots_percent_decimal: Option<Decimal> =
        blank_ballots_percent.and_then(Decimal::from_f64_retain);

    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO sequent_backend.results_election_area (
                    documents,
                    tenant_id,
                    results_event_id,
                    election_event_id,
                    election_id,
                    area_id,
                    name,
                    blank_ballots,
                    blank_ballots_percent
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                RETURNING id;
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
                &area_uuid,
                &area_name,
                &blank_ballots,
                &blank_ballots_percent_decimal,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error at inser into results_election_area {} ", err))?;
    Ok(())
}

/// One results_election_area row to insert with
/// [`insert_results_election_areas_documents`].
#[derive(Debug, Clone)]
pub struct ResultsElectionAreaDocuments {
    pub tenant_id: Uuid,
    pub results_event_id: Uuid,
    pub election_event_id: Uuid,
    pub election_id: Uuid,
    pub area_id: Uuid,
    pub area_name: String,
    /// None stores SQL NULL: the tally rendered no report for the area.
    pub documents: Option<ResultDocuments>,
    pub blank_ballots: Option<i64>,
    pub blank_ballots_percent: Option<f64>,
}

/// Inserts results_election_area rows in batches, as
/// [`insert_results_election_area_documents`] does for each one.
#[instrument(err, skip_all, fields(count = rows.len()))]
pub async fn insert_results_election_areas_documents(
    hasura_transaction: &Transaction<'_>,
    rows: &[ResultsElectionAreaDocuments],
) -> Result<()> {
    for chunk in rows.chunks(crate::postgres::results_area_contest::RESULTS_DOCUMENTS_BATCH_ROWS) {
        let documents = chunk
            .iter()
            .map(|row| row.documents.as_ref().map(serde_json::to_value).transpose())
            .collect::<std::result::Result<Vec<Option<Value>>, _>>()?;
        let tenant_ids: Vec<Uuid> = chunk.iter().map(|row| row.tenant_id).collect();
        let results_event_ids: Vec<Uuid> = chunk.iter().map(|row| row.results_event_id).collect();
        let election_event_ids: Vec<Uuid> = chunk.iter().map(|row| row.election_event_id).collect();
        let election_ids: Vec<Uuid> = chunk.iter().map(|row| row.election_id).collect();
        let area_ids: Vec<Uuid> = chunk.iter().map(|row| row.area_id).collect();
        let names: Vec<&str> = chunk.iter().map(|row| row.area_name.as_str()).collect();
        let blank_ballots: Vec<Option<i64>> = chunk.iter().map(|row| row.blank_ballots).collect();
        // numeric column: bind Decimal, as insert_results_election_area_documents does.
        let blank_ballots_percent: Vec<Option<Decimal>> = chunk
            .iter()
            .map(|row| row.blank_ballots_percent.and_then(Decimal::from_f64_retain))
            .collect();

        let inserted = hasura_transaction
            .execute(
                r#"
                    INSERT INTO sequent_backend.results_election_area (
                        documents,
                        tenant_id,
                        results_event_id,
                        election_event_id,
                        election_id,
                        area_id,
                        name,
                        blank_ballots,
                        blank_ballots_percent
                    )
                    SELECT * FROM UNNEST(
                        $1::jsonb[],
                        $2::uuid[],
                        $3::uuid[],
                        $4::uuid[],
                        $5::uuid[],
                        $6::uuid[],
                        $7::text[],
                        $8::int8[],
                        $9::numeric[]
                    );
                "#,
                &[
                    &documents,
                    &tenant_ids,
                    &results_event_ids,
                    &election_event_ids,
                    &election_ids,
                    &area_ids,
                    &names,
                    &blank_ballots,
                    &blank_ballots_percent,
                ],
            )
            .await
            .map_err(|err| anyhow!("Error at insert into results_election_area {} ", err))?;
        if inserted != chunk.len() as u64 {
            return Err(anyhow!(
                "Inserted {inserted} rows in results_election_area instead of {}",
                chunk.len()
            ));
        }
    }
    Ok(())
}

#[instrument(err)]
pub async fn get_event_results_election_area(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<ResultsElectionArea>> {
    let tenant_uuid: uuid::Uuid = parse_uuid_v4(tenant_id)
        .map_err(|err| anyhow!("Error parsing tenant_id as UUID: {}", err))?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(election_event_id)
        .map_err(|err| anyhow!("Error parsing election_event_id as UUID: {}", err))?;

    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM 
                    sequent_backend.results_election_area
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2;
            "#,
        )
        .await?;

    let rows = hasura_transaction
        .query(&statement, &[&tenant_uuid, &election_event_uuid])
        .await
        .map_err(|err| anyhow!("Error running the query: {}", err))?;

    // Convert rows into ResultsElectionArea objects
    let results = rows
        .into_iter()
        .map(|row| {
            row.try_into()
                .map(|res: ResultsElectionAreaWrapper| res.0)
                .map_err(|err| anyhow!("Error converting row to ResultsElectionArea: {}", err))
        })
        .collect::<Result<Vec<ResultsElectionArea>>>()?;

    Ok(results)
}

#[derive(Debug, Serialize)]
struct InsertableResultsElectionArea {
    id: Uuid,
    tenant_id: Uuid,
    election_event_id: Uuid,
    election_id: Uuid,
    area_id: Uuid,
    results_event_id: Uuid,
    created_at: Option<DateTime<Local>>,
    last_updated_at: Option<DateTime<Local>>,
    documents: Option<Value>,
    name: Option<String>,
    blank_ballots: Option<i64>,
    blank_ballots_percent: Option<f64>,
}

#[instrument(err, skip(hasura_transaction, areas))]
pub async fn insert_many_results_elections_areas(
    hasura_transaction: &Transaction<'_>,
    areas: Vec<ResultsElectionArea>,
) -> Result<Vec<ResultsElectionArea>> {
    if areas.is_empty() {
        return Ok(vec![]);
    }

    let insertable: Vec<InsertableResultsElectionArea> = areas
        .into_iter()
        .map(|a| {
            let documents_json = a.documents.map(|v| serde_json::to_value(&v)).transpose()?;

            Ok(InsertableResultsElectionArea {
                id: parse_uuid_v4(&a.id)?,
                tenant_id: parse_uuid_v4(&a.tenant_id)?,
                election_event_id: parse_uuid_v4(&a.election_event_id)?,
                election_id: parse_uuid_v4(&a.election_id)?,
                area_id: parse_uuid_v4(&a.area_id)?,
                results_event_id: parse_uuid_v4(&a.results_event_id)?,
                created_at: a.created_at,
                last_updated_at: a.last_updated_at,
                documents: documents_json,
                name: a.name.clone(),
                blank_ballots: a.blank_ballots,
                blank_ballots_percent: a.blank_ballots_percent.map(|n| n.into_inner()),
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
                area_id UUID,
                results_event_id UUID,
                created_at TIMESTAMPTZ,
                last_updated_at TIMESTAMPTZ,
                documents JSONB,
                name TEXT,
                blank_ballots BIGINT,
                blank_ballots_percent FLOAT8
            )
        )
        INSERT INTO sequent_backend.results_election_area (
            id, tenant_id, election_event_id, election_id,
            area_id, results_event_id, created_at, last_updated_at,
            documents, name, blank_ballots, blank_ballots_percent
        )
        SELECT
            id, tenant_id, election_event_id, election_id,
            area_id, results_event_id, created_at, last_updated_at,
            documents, name, blank_ballots, blank_ballots_percent
        FROM data
        RETURNING *;
    "#;

    let statement = hasura_transaction.prepare(sql).await?;
    let rows = hasura_transaction.query(&statement, &[&json_data]).await?;

    let inserted = rows
        .into_iter()
        .map(|row| {
            let wrapper: ResultsElectionAreaWrapper = row.try_into()?;
            Ok(wrapper.0)
        })
        .collect::<Result<Vec<ResultsElectionArea>>>()?;

    Ok(inserted)
}
