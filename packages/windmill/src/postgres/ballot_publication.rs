// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::Transaction;
use sequent_core::services::date::ISO8601;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::BallotPublication;
use serde_json::Value;
use tokio::try_join;
use tokio_postgres::row::Row;
use tracing::instrument;
use uuid::Uuid;

pub struct BallotPublicationWrapper(pub BallotPublication);

impl TryFrom<Row> for BallotPublicationWrapper {
    type Error = anyhow::Error;
    fn try_from(item: Row) -> Result<Self> {
        Ok(BallotPublicationWrapper(BallotPublication {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            labels: item.try_get("labels")?,
            annotations: item.try_get("annotations")?,
            created_at: item.get("created_at"),
            deleted_at: item.get("deleted_at"),
            created_by_user_id: item.try_get("created_by_user_id")?,
            is_generated: item.try_get("is_generated")?,
            election_ids: item
                .try_get::<_, Option<Vec<Uuid>>>("election_ids")?
                .map(|uuids| {
                    uuids
                        .clone()
                        .into_iter()
                        .map(|uuid| uuid.to_string())
                        .collect()
                }),
            published_at: item.get("published_at"),
            election_id: item
                .try_get::<_, Option<Uuid>>("election_id")?
                .map(|val| val.to_string()),
        }))
    }
}

/// Serialize generation and final publication for an event until commit or rollback.
/// Unlike the task lease, this lock cannot expire while a worker is still writing.
#[instrument(skip(hasura_transaction), err)]
pub async fn lock_publication_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<()> {
    hasura_transaction
        .query_opt(
            include_str!("sql/lock_publication_event.sql"),
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await?
        .context("Can't find ballot publication election event")?;
    Ok(())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_ballot_publication_by_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> Result<Option<BallotPublication>> {
    let query = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM
                sequent_backend.ballot_publication
            WHERE
                tenant_id = $1 AND
                election_event_id = $2 AND
                id = $3;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(ballot_publication_id)?,
            ],
        )
        .await?;

    let results: Vec<BallotPublication> = rows
        .into_iter()
        .map(|row| -> Result<BallotPublication> {
            row.try_into()
                .map(|res: BallotPublicationWrapper| -> BallotPublication { res.0 })
        })
        .collect::<Result<Vec<BallotPublication>>>()?;

    Ok(results
        .get(0)
        .map(|element: &BallotPublication| element.clone()))
}

pub async fn update_ballot_publication_status(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    is_generated: bool,
    published_at: Option<DateTime<Local>>,
) -> Result<Option<BallotPublication>> {
    super::trusted_write::trusted_write(hasura_transaction).await?;
    let query = hasura_transaction
        .prepare(
            r#"
            UPDATE
                sequent_backend.ballot_publication
            SET
                is_generated = $4,
                published_at = $5
            WHERE
                tenant_id = $1 AND
                election_event_id = $2 AND
                id = $3 AND
                deleted_at IS NULL
            RETURNING
                *;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(ballot_publication_id)?,
                &is_generated,
                &published_at,
            ],
        )
        .await?;

    let results: Vec<BallotPublication> = rows
        .into_iter()
        .map(|row| -> Result<BallotPublication> {
            row.try_into()
                .map(|res: BallotPublicationWrapper| -> BallotPublication { res.0 })
        })
        .collect::<Result<Vec<BallotPublication>>>()?;

    Ok(results
        .get(0)
        .map(|element: &BallotPublication| element.clone()))
}

pub async fn update_ballot_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    is_generated: bool,
    published_at: Option<DateTime<Local>>,
) -> Result<Option<BallotPublication>> {
    super::trusted_write::trusted_write(hasura_transaction).await?;
    let query = hasura_transaction
        .prepare(
            r#"
            UPDATE
                sequent_backend.ballot_publication
            SET
                is_generated = $4,
                published_at = $5
            WHERE
                tenant_id = $1 AND
                election_event_id = $2 AND
                id = $3
            RETURNING
                *;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(ballot_publication_id)?,
                &is_generated,
                &published_at,
            ],
        )
        .await?;

    let results: Vec<BallotPublication> = rows
        .into_iter()
        .map(|row| -> Result<BallotPublication> {
            row.try_into()
                .map(|res: BallotPublicationWrapper| -> BallotPublication { res.0 })
        })
        .collect::<Result<Vec<BallotPublication>>>()?;

    Ok(results
        .get(0)
        .map(|element: &BallotPublication| element.clone()))
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_latest_ballot_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<BallotPublication>> {
    let query = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM
                sequent_backend.ballot_publication
            WHERE
                tenant_id = $1 AND
                election_event_id = $2 AND
                deleted_at IS NULL
            ORDER BY
                published_at DESC
            LIMIT 1;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await?;

    let results: Vec<BallotPublication> = rows
        .into_iter()
        .map(|row| -> Result<BallotPublication> {
            row.try_into()
                .map(|res: BallotPublicationWrapper| -> BallotPublication { res.0 })
        })
        .collect::<Result<Vec<BallotPublication>>>()?;

    Ok(results.first().cloned())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_ballot_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<BallotPublication>> {
    let query = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM
                sequent_backend.ballot_publication
            WHERE
                tenant_id = $1 AND
                election_event_id = $2 AND
                deleted_at IS NULL;
            "#,
        )
        .await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
            ],
        )
        .await?;

    let results: Vec<BallotPublication> = rows
        .into_iter()
        .map(|row| -> Result<BallotPublication> {
            row.try_into()
                .map(|res: BallotPublicationWrapper| -> BallotPublication { res.0 })
        })
        .collect::<Result<Vec<BallotPublication>>>()?;

    Ok(results)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn insert_ballot_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: Vec<String>,
    user_id: String,
    election_id: Option<String>,
    annotations: Option<Value>,
) -> Result<Option<BallotPublication>> {
    let election_id_uuid = election_id
        .map(|id_str| parse_uuid_v4(&id_str))
        .transpose()?;

    let election_ids_uuid: Vec<Uuid> = election_ids
        .iter()
        .map(|s| parse_uuid_v4(s))
        .collect::<Result<Vec<Uuid>, _>>()?;

    let query = hasura_transaction
        .prepare(
            r#"
            INSERT INTO sequent_backend.ballot_publication
                (election_ids, election_event_id, tenant_id, created_by_user_id, election_id,
                 annotations)
            VALUES
                ($1, $2, $3, $4, $5, $6)
            RETURNING
                *;
            "#,
        )
        .await?;

    let rows = hasura_transaction
        .query(
            &query,
            &[
                &election_ids_uuid,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tenant_id)?,
                &user_id,
                &election_id_uuid,
                &annotations,
            ],
        )
        .await?;
    println!("Rows: {:?}", rows);

    let results: Vec<BallotPublication> = rows
        .into_iter()
        .map(|row| -> Result<BallotPublication> {
            row.try_into()
                .map(|res: BallotPublicationWrapper| -> BallotPublication { res.0 })
        })
        .collect::<Result<Vec<BallotPublication>>>()?;

    Ok(results
        .get(0)
        .map(|element: &BallotPublication| element.clone()))
}

#[instrument(skip(transaction, publication), err)]
pub async fn restore_ballot_publication(
    transaction: &Transaction<'_>,
    publication: &BallotPublication,
) -> Result<()> {
    super::trusted_write::trusted_write(transaction).await?;
    let election_ids = publication
        .election_ids
        .as_ref()
        .map(|ids| {
            ids.iter()
                .map(|id| parse_uuid_v4(id))
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let election_id = publication
        .election_id
        .as_deref()
        .map(parse_uuid_v4)
        .transpose()?;
    transaction
        .execute(
            r#"INSERT INTO sequent_backend.ballot_publication
            (id, tenant_id, election_event_id, labels, annotations, created_at, deleted_at,
             created_by_user_id, is_generated, election_ids, published_at, election_id)
           VALUES ($1, $2, $3, $4, $5, COALESCE($6, NOW()), $7, $8, $9, $10, $11, $12)"#,
            &[
                &parse_uuid_v4(&publication.id)?,
                &parse_uuid_v4(&publication.tenant_id)?,
                &parse_uuid_v4(&publication.election_event_id)?,
                &publication.labels,
                &publication.annotations,
                &publication.created_at,
                &publication.deleted_at,
                &publication.created_by_user_id,
                &publication.is_generated,
                &election_ids,
                &publication.published_at,
                &election_id,
            ],
        )
        .await
        .context("restoring archived ballot publication")?;
    Ok(())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_previous_publication_election(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    published_at: Option<DateTime<Local>>,
    election_id: &str,
) -> Result<Option<BallotPublication>> {
    let query = hasura_transaction
        .prepare(
            r#"
            SELECT
                id,
                tenant_id,
                election_event_id,
                labels,
                annotations,
                created_at,
                deleted_at,
                created_by_user_id,
                is_generated,
                election_ids,
                published_at,
                election_id
            FROM sequent_backend.ballot_publication
            WHERE election_event_id = $1
              AND tenant_id = $2
              AND election_ids @> ARRAY[$3]::uuid[]
              AND published_at IS NOT NULL
              AND published_at < $4
            ORDER BY published_at DESC
            LIMIT 1;
            "#,
        )
        .await?;

    let rows = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_id)?,
                &published_at,
            ],
        )
        .await?;

    let results = rows
        .into_iter()
        .map(|row| -> Result<BallotPublication> {
            row.try_into()
                .map(|res: BallotPublicationWrapper| -> BallotPublication { res.0 })
        })
        .collect::<Result<Vec<BallotPublication>>>()?;

    Ok(results.get(0).cloned())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_previous_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    published_at: Option<DateTime<Local>>,
) -> Result<Option<BallotPublication>> {
    let query = hasura_transaction
        .prepare(
            r#"
            SELECT
                id,
                tenant_id,
                election_event_id,
                labels,
                annotations,
                created_at,
                deleted_at,
                created_by_user_id,
                is_generated,
                election_ids,
                published_at,
                election_id
            FROM sequent_backend.ballot_publication
            WHERE election_event_id = $1
              AND tenant_id = $2
              AND election_id IS NULL
              AND published_at IS NOT NULL
              AND published_at < $3
            ORDER BY published_at DESC
            LIMIT 1;
            "#,
        )
        .await?;

    let rows = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tenant_id)?,
                &published_at,
            ],
        )
        .await?;

    let results = rows
        .into_iter()
        .map(|row| -> Result<BallotPublication> {
            row.try_into()
                .map(|res: BallotPublicationWrapper| -> BallotPublication { res.0 })
        })
        .collect::<Result<Vec<BallotPublication>>>()?;

    Ok(results.get(0).cloned())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn soft_delete_other_ballot_publications(
    hasura_transaction: &Transaction<'_>,
    ballot_publication_id: &str,
    election_event_id: &str,
    tenant_id: &str,
    election_id: Option<String>,
) -> Result<(Vec<String>, Vec<String>)> {
    let ballot_pub_uuid = parse_uuid_v4(ballot_publication_id)?;
    let election_event_uuid = parse_uuid_v4(election_event_id)?;
    let tenant_uuid = parse_uuid_v4(tenant_id)?;

    let election_uuid = election_id
        .map(|id_str| parse_uuid_v4(&id_str))
        .transpose()?;

    let election_id_str = match election_uuid {
        Some(_) => "AND election_id = $4".to_string(),
        None => "".to_string(),
    };

    // Retiring old generated styles changes protected publication topology.
    // This server publication workflow owns the update; raw style tombstones
    // remain subject to the publication material guard.
    super::trusted_write::trusted_write(hasura_transaction).await?;

    // Publication update query
    let pub_query_str = format!(
        r#"
        UPDATE sequent_backend.ballot_publication
        SET deleted_at = NOW()
        WHERE id <> $1
          AND election_event_id = $2
          AND tenant_id = $3
          AND deleted_at IS NULL
          {}
        RETURNING id;
        "#,
        election_id_str
    );

    let pub_query = hasura_transaction.prepare(pub_query_str.as_str()).await?;

    let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        vec![&ballot_pub_uuid, &election_event_uuid, &tenant_uuid];
    if let Some(ref election_uuid) = election_uuid {
        params.push(election_uuid);
    }

    // Ballot style update query string.
    let style_query_str = format!(
        r#"
        UPDATE sequent_backend.ballot_style
        SET deleted_at = NOW()
        WHERE ballot_publication_id <> $1
          AND election_event_id = $2
          AND tenant_id = $3
          AND deleted_at IS NULL
          {}
        RETURNING id;
        "#,
        election_id_str
    );

    let style_query = hasura_transaction.prepare(style_query_str.as_str()).await?;

    // Execute both queries in parallel
    let (pub_rows, style_rows) = futures::future::try_join(
        hasura_transaction.query(&pub_query, &params),
        hasura_transaction.query(&style_query, &params),
    )
    .await?;

    let publication_ids: Vec<String> = pub_rows
        .into_iter()
        .map(|row| {
            let id: Uuid = row.try_get("id")?;
            Ok(id.to_string())
        })
        .collect::<Result<Vec<String>>>()?;

    let style_ids: Vec<String> = style_rows
        .into_iter()
        .map(|row| {
            let id: Uuid = row.try_get("id")?;
            Ok(id.to_string())
        })
        .collect::<Result<Vec<String>>>()?;

    Ok((publication_ids, style_ids))
}
