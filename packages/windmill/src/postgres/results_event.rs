// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::Transaction;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::results::*;
use serde::Serialize;
use serde_json::Value;
use tokio_postgres::row::Row;
use tracing::instrument;
use uuid::Uuid;

pub struct ResultsEventWrapper(pub ResultsEvent);

impl TryFrom<Row> for ResultsEventWrapper {
    type Error = anyhow::Error;

    fn try_from(item: Row) -> Result<Self> {
        let documents_value: Option<Value> = item.try_get("documents")?;
        let documents: Option<ResultDocuments> = documents_value
            .map(|value| deserialize_value(value))
            .transpose()?;

        Ok(ResultsEventWrapper(ResultsEvent {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            name: item.try_get("name")?,
            labels: item.try_get("labels")?,
            annotations: item.try_get("annotations")?,
            created_at: item.get("created_at"),
            last_updated_at: item.get("last_updated_at"),
            documents,
        }))
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn update_results_event_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    results_event_id: &str,
    election_event_id: &str,
    documents: &ResultDocuments,
) -> Result<()> {
    let documents_value = serde_json::to_value(documents.clone())?;
    let tenant_uuid: uuid::Uuid = parse_uuid_v4(&tenant_id)
        .map_err(|err| anyhow!("Error parsing tenant_id as UUID: {}", err))?;
    let results_event_uuid: uuid::Uuid = parse_uuid_v4(&results_event_id)
        .map_err(|err| anyhow!("Error parsing results_event_id as UUID: {}", err))?;
    let election_event_uuid: uuid::Uuid = parse_uuid_v4(&election_event_id)
        .map_err(|err| anyhow!("Error parsing election_event_id as UUID: {}", err))?;
    let statement = hasura_transaction
        .prepare(
            r#"
                UPDATE
                    sequent_backend.results_event
                SET
                    documents = $1
                WHERE
                    tenant_id = $2 AND
                    id = $3 AND
                    election_event_id = $4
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
            ],
        )
        .await
        .map_err(|err| anyhow!("Error running the areas query: {}", err))?;

    if 1 == rows.len() {
        Ok(())
    } else if rows.len() > 1 {
        Err(anyhow!(
            "Too many affected rows in table results_event: {}",
            rows.len()
        ))
    } else {
        Err(anyhow!("Rows not found in table results_event"))
    }
}

/// Sets only the `tar_gz_pdfs` link of the results event's own row, the
/// authoritative list of its files: every other link stays as the row has
/// it, whatever a copy of the list (such as the one inside a tally's SQLite)
/// says. Fails unless exactly that results event of the tenant and event is
/// updated.
#[instrument(err, skip(hasura_transaction))]
pub async fn set_results_event_tar_gz_pdfs(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    tar_gz_pdfs_document_id: &str,
) -> Result<()> {
    let tenant = parse_uuid_v4(tenant_id)
        .map_err(|err| anyhow!("Error parsing tenant_id as UUID: {}", err))?;
    let event = parse_uuid_v4(election_event_id)
        .map_err(|err| anyhow!("Error parsing election_event_id as UUID: {}", err))?;
    let results = parse_uuid_v4(results_event_id)
        .map_err(|err| anyhow!("Error parsing results_event_id as UUID: {}", err))?;
    let document = parse_uuid_v4(tar_gz_pdfs_document_id)
        .map_err(|err| anyhow!("Error parsing the archive's document id as UUID: {}", err))?;
    let updated = hasura_transaction
        .execute(
            r#"
                UPDATE sequent_backend.results_event
                SET documents = CASE
                        WHEN jsonb_typeof(documents) = 'object' THEN documents
                        ELSE '{}'::jsonb
                    END
                    || jsonb_build_object('tar_gz_pdfs', $4::text)
                WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3
            "#,
            &[&tenant, &event, &results, &document.to_string()],
        )
        .await
        .map_err(|err| anyhow!("Error setting the results event's PDF archive: {err}"))?;
    if updated == 1 {
        Ok(())
    } else {
        Err(anyhow!(
            "Expected one results event {results_event_id} to update, found {updated}"
        ))
    }
}

/// The key of a results event's annotations that holds the lots of the
/// tally that produced it: velvet's `lot.json` (`LotSeedRecord`), whose
/// `ties` a later run of the same tally session carries.
pub const RESULTS_EVENT_LOT: &str = "lot";

/// Records `lot`, the lots of the tally that produced `results_event_id`,
/// in its annotations ([`RESULTS_EVENT_LOT`]), keeping the rest. Fails
/// unless exactly that results event of the tenant and event is updated.
#[instrument(err, skip(hasura_transaction, lot))]
pub async fn set_results_event_lot(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    lot: &Value,
) -> Result<()> {
    let tenant = parse_uuid_v4(tenant_id)
        .map_err(|err| anyhow!("Error parsing tenant_id as UUID: {}", err))?;
    let event = parse_uuid_v4(election_event_id)
        .map_err(|err| anyhow!("Error parsing election_event_id as UUID: {}", err))?;
    let results = parse_uuid_v4(results_event_id)
        .map_err(|err| anyhow!("Error parsing results_event_id as UUID: {}", err))?;
    let updated = hasura_transaction
        .execute(
            r#"
                UPDATE sequent_backend.results_event
                SET annotations = CASE
                        WHEN jsonb_typeof(annotations) = 'object' THEN annotations
                        ELSE '{}'::jsonb
                    END
                    || jsonb_build_object($4::text, $5::jsonb)
                WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3
            "#,
            &[&tenant, &event, &results, &RESULTS_EVENT_LOT, lot],
        )
        .await
        .map_err(|err| anyhow!("Error recording the results event's lots: {err}"))?;
    if updated == 1 {
        Ok(())
    } else {
        Err(anyhow!(
            "Expected one results event {results_event_id} to update, found {updated}"
        ))
    }
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_results_event_by_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<ResultsEvent> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.results_event
                WHERE
                    tenant_id = $1 AND
                    election_event_id = $2 AND
                    id = $3;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(results_event_id)?,
            ],
        )
        .await?;

    let results_events: Vec<ResultsEvent> = rows
        .into_iter()
        .map(|row| -> Result<ResultsEvent> {
            row.try_into()
                .map(|res: ResultsEventWrapper| -> ResultsEvent { res.0 })
        })
        .collect::<Result<Vec<ResultsEvent>>>()?;

    results_events
        .get(0)
        .map(|results_event| results_event.clone())
        .ok_or(anyhow!("Results event {results_event_id} not found"))
}

/// Inserts the results event `results_id`, to which a tally's results
/// belong.
#[instrument(err, skip(hasura_transaction), ret)]
pub async fn insert_results_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_id: &str,
) -> Result<ResultsEvent> {
    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.results_event
                (id, tenant_id, election_event_id)
                VALUES(
                    $1,
                    $2,
                    $3
                )
                RETURNING
                    *;
            "#,
        )
        .await?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(results_id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await
        .context("Error inserting the results_event row")?;

    let values: Vec<ResultsEvent> = rows
        .into_iter()
        .map(|row| -> Result<ResultsEvent> {
            row.try_into()
                .map(|res: ResultsEventWrapper| -> ResultsEvent { res.0 })
        })
        .collect::<Result<Vec<ResultsEvent>>>()?;

    let Some(value) = values.first() else {
        return Err(anyhow!("Error inserting row"));
    };
    Ok(value.clone())
}

#[instrument(err, skip(hasura_transaction))]
pub async fn get_results_event_by_event_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<ResultsEvent>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT
                    *
                FROM
                    sequent_backend.results_event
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
        .await?;

    let results_events: Vec<ResultsEvent> = rows
        .into_iter()
        .map(|row| -> Result<ResultsEvent> {
            row.try_into()
                .map(|res: ResultsEventWrapper| -> ResultsEvent { res.0 })
        })
        .collect::<Result<Vec<ResultsEvent>>>()?;

    Ok(results_events)
}

#[derive(Debug, Serialize)]
struct InsertableResultsEvent {
    id: Uuid,
    tenant_id: Uuid,
    election_event_id: Uuid,
    name: Option<String>,
    created_at: Option<DateTime<Local>>,
    last_updated_at: Option<DateTime<Local>>,
    annotations: Option<Value>,
    labels: Option<Value>,
    documents: Option<Value>,
}

#[instrument(err, skip(hasura_transaction, results_events))]
pub async fn insert_many_results_events(
    hasura_transaction: &Transaction<'_>,
    results_events: Vec<ResultsEvent>,
) -> Result<Vec<ResultsEvent>> {
    if results_events.is_empty() {
        return Ok(vec![]);
    }

    let insertable: Vec<InsertableResultsEvent> = results_events
        .into_iter()
        .map(|results_event| {
            let documents_json = results_event
                .documents
                .map(|v| serde_json::to_value(&v))
                .transpose()?;

            Ok(InsertableResultsEvent {
                id: parse_uuid_v4(&results_event.id)?,
                tenant_id: parse_uuid_v4(&results_event.tenant_id)?,
                election_event_id: parse_uuid_v4(&results_event.election_event_id)?,
                name: results_event.name.clone(),
                created_at: results_event.created_at,
                last_updated_at: results_event.last_updated_at,
                annotations: results_event.annotations.clone(),
                labels: results_event.labels.clone(),
                documents: documents_json,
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
                name TEXT,
                created_at TIMESTAMPTZ,
                last_updated_at TIMESTAMPTZ,
                annotations JSONB,
                labels JSONB,
                documents JSONB
            )
        )
        INSERT INTO sequent_backend.results_event (
            id, tenant_id, election_event_id, name,
            created_at, last_updated_at, annotations, labels, documents
        )
        SELECT
            id, tenant_id, election_event_id, name,
            created_at, last_updated_at, annotations, labels, documents
        FROM data
        RETURNING *;
    "#;

    let statement = hasura_transaction.prepare(sql).await?;
    let rows = hasura_transaction.query(&statement, &[&json_data]).await?;

    let values: Vec<ResultsEvent> = rows
        .into_iter()
        .map(|row| {
            let wrapper: ResultsEventWrapper = row.try_into()?;
            Ok(wrapper.0)
        })
        .collect::<Result<_>>()?;

    Ok(values)
}
