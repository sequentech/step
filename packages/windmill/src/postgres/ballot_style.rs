// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::Transaction;
use sequent_core::services::date::ISO8601;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::BallotStyle;
use tokio_postgres::row::Row;
use tokio_postgres::Portal;
use tracing::instrument;
use uuid::Uuid;

pub struct BallotStyleWrapper(pub BallotStyle);

impl TryFrom<Row> for BallotStyleWrapper {
    type Error = anyhow::Error;
    fn try_from(item: Row) -> Result<Self> {
        Ok(BallotStyleWrapper(BallotStyle {
            id: item.try_get::<_, Uuid>("id")?.to_string(),
            tenant_id: item.try_get::<_, Uuid>("tenant_id")?.to_string(),
            election_id: item.try_get::<_, Uuid>("election_id")?.to_string(),
            area_id: item
                .try_get::<_, Option<Uuid>>("area_id")?
                .map(|val| val.to_string()),
            created_at: item.get("created_at"),
            last_updated_at: item.get("last_updated_at"),
            labels: item.try_get("labels")?,
            annotations: item.try_get("annotations")?,
            ballot_eml: item.try_get("ballot_eml")?,
            ballot_signature: item.try_get("ballot_signature")?,
            status: item.get("status"),
            election_event_id: item.try_get::<_, Uuid>("election_event_id")?.to_string(),
            deleted_at: item.get("deleted_at"),
            ballot_publication_id: item
                .try_get::<_, Uuid>("ballot_publication_id")?
                .to_string(),
        }))
    }
}

#[instrument(err, skip(hasura_transaction, ballot_eml))]
pub async fn insert_ballot_style(
    hasura_transaction: &Transaction<'_>,
    ballot_style_id: &str,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    area_id: &str,
    ballot_eml: Option<String>,
    status: Option<String>,
    ballot_publication_id: &str,
) -> Result<BallotStyle> {
    super::trusted_write::trusted_write(hasura_transaction).await?;
    let statement = hasura_transaction
        .prepare(
            r#"
                INSERT INTO
                    sequent_backend.ballot_style
                (id, tenant_id, election_event_id, election_id, area_id, ballot_eml, status, ballot_publication_id, created_at, last_updated_at)
                VALUES(
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    NOW(),
                    NOW()
                )
                RETURNING
                    *;
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing insert statement: {}", err))?;
    let rows: Vec<Row> = hasura_transaction
        .query(
            &statement,
            &[
                &parse_uuid_v4(ballot_style_id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(election_id)?,
                &parse_uuid_v4(area_id)?,
                &ballot_eml,
                &status,
                &parse_uuid_v4(ballot_publication_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error inserting row: {}", err))?;

    let elements: Vec<BallotStyle> = rows
        .into_iter()
        .map(|row| -> Result<BallotStyle> {
            row.try_into()
                .map(|res: BallotStyleWrapper| -> BallotStyle { res.0 })
        })
        .collect::<Result<Vec<BallotStyle>>>()
        .with_context(|| "Error converting rows into documents")?;

    elements
        .get(0)
        .map(|val| val.clone())
        .ok_or(anyhow!("Row not inserted"))
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_all_ballot_styles(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    area_id: &str,
    authorized_election_ids: &Vec<String>,
) -> Result<Vec<BallotStyle>> {
    let tenant_uuid = parse_uuid_v4(tenant_id)?;
    let area_uuid = parse_uuid_v4(area_id)?;
    let authorized_election_uuids: Vec<Uuid> = authorized_election_ids
        .iter()
        .map(|id| parse_uuid_v4(id))
        .collect::<Result<_>>()?;

    let query: tokio_postgres::Statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM
                sequent_backend.ballot_style
            WHERE
                tenant_id = $1 AND
                area_id = $2 AND
                election_id = ANY($3) AND
                deleted_at IS NULL;
            "#,
        )
        .await
        .map_err(|err| anyhow!("Error preparing statement: {}", err))?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[&tenant_uuid, &area_uuid, &authorized_election_uuids],
        )
        .await
        .map_err(|err| anyhow!("Error executing query: {}", err))?;

    let results: Vec<BallotStyle> = rows
        .into_iter()
        .map(|row| -> Result<BallotStyle> {
            row.try_into()
                .map(|res: BallotStyleWrapper| -> BallotStyle { res.0 })
        })
        .collect::<Result<Vec<BallotStyle>>>()
        .map_err(|err| anyhow!("Error collecting ballot styles: {}", err))?;

    Ok(results)
}

#[instrument(skip(hasura_transaction), err)]
pub async fn export_event_ballot_styles(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Vec<BallotStyle>> {
    let query: tokio_postgres::Statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                *
            FROM
                sequent_backend.ballot_style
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

    let results: Vec<BallotStyle> = rows
        .into_iter()
        .map(|row| -> Result<BallotStyle> {
            row.try_into()
                .map(|res: BallotStyleWrapper| -> BallotStyle { res.0 })
        })
        .collect::<Result<Vec<BallotStyle>>>()?;

    Ok(results)
}

/// The published ballot styles of the elections: see
/// [`get_ballot_styles_by_elections`].
const PUBLISHED_BALLOT_STYLES_QUERY: &str = r#"
            SELECT
                style.*
            FROM
                sequent_backend.ballot_style AS style
            JOIN sequent_backend.ballot_publication AS publication ON
                publication.id = style.ballot_publication_id AND
                publication.tenant_id = style.tenant_id AND
                publication.election_event_id = style.election_event_id
            WHERE
                style.tenant_id = $1 AND
                style.election_event_id = $2 AND
                style.election_id = ANY($3) AND
                style.deleted_at IS NULL AND
                publication.is_generated IS TRUE AND
                publication.published_at IS NOT NULL AND
                publication.deleted_at IS NULL;
            "#;

/// The published ballot styles of the elections. A style counts as published
/// when its publication is generated, published and not deleted: generating a
/// publication inserts its styles before it is published, so a style that is
/// only not deleted can belong to a draft.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_ballot_styles_by_elections(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    authorized_election_ids: &Vec<String>,
) -> Result<Vec<BallotStyle>> {
    let authorized_election_ids_uuids: Vec<Uuid> = authorized_election_ids
        .iter()
        .map(|id| parse_uuid_v4(id))
        .collect::<Result<_, _>>()?;

    let query: tokio_postgres::Statement = hasura_transaction
        .prepare(PUBLISHED_BALLOT_STYLES_QUERY)
        .await
        .map_err(|err| anyhow!("Error preparing statement: {}", err))?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &authorized_election_ids_uuids,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error executing query: {}", err))?;

    let results: Vec<BallotStyle> = rows
        .into_iter()
        .map(|row| -> Result<BallotStyle> {
            row.try_into()
                .map(|res: BallotStyleWrapper| -> BallotStyle { res.0 })
        })
        .collect::<Result<Vec<BallotStyle>>>()
        .map_err(|err| anyhow!("Error collecting ballot styles: {}", err))?;

    Ok(results)
}

/// The rows of [`get_ballot_styles_by_elections`], read a page at a time
/// through a portal of the same statement, so they come in the same order
/// and a caller never holds every `ballot_eml` of a large event at once.
pub struct PublishedBallotStylePages {
    portal: Portal,
    page_size: i32,
    done: bool,
}

impl PublishedBallotStylePages {
    #[instrument(skip(hasura_transaction), err)]
    pub async fn open(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        authorized_election_ids: &[String],
        page_size: i32,
    ) -> Result<Self> {
        let authorized_election_ids_uuids: Vec<Uuid> = authorized_election_ids
            .iter()
            .map(|id| parse_uuid_v4(id))
            .collect::<Result<_, _>>()?;

        let query: tokio_postgres::Statement = hasura_transaction
            .prepare(PUBLISHED_BALLOT_STYLES_QUERY)
            .await
            .map_err(|err| anyhow!("Error preparing statement: {}", err))?;

        let portal = hasura_transaction
            .bind(
                &query,
                &[
                    &parse_uuid_v4(tenant_id)?,
                    &parse_uuid_v4(election_event_id)?,
                    &authorized_election_ids_uuids,
                ],
            )
            .await
            .map_err(|err| anyhow!("Error executing query: {}", err))?;

        Ok(PublishedBallotStylePages {
            portal,
            page_size: page_size.max(1),
            done: false,
        })
    }

    /// The next rows, or `None` once every row was returned.
    #[instrument(skip_all, err)]
    pub async fn next_page(
        &mut self,
        hasura_transaction: &Transaction<'_>,
    ) -> Result<Option<Vec<BallotStyle>>> {
        if self.done {
            return Ok(None);
        }
        let rows: Vec<Row> = hasura_transaction
            .query_portal(&self.portal, self.page_size)
            .await
            .map_err(|err| anyhow!("Error executing query: {}", err))?;
        // A page shorter than asked for is the last one.
        self.done = rows.len() < self.page_size as usize;
        if rows.is_empty() {
            return Ok(None);
        }

        let page = rows
            .into_iter()
            .map(|row| -> Result<BallotStyle> {
                row.try_into()
                    .map(|res: BallotStyleWrapper| -> BallotStyle { res.0 })
            })
            .collect::<Result<Vec<BallotStyle>>>()
            .map_err(|err| anyhow!("Error collecting ballot styles: {}", err))?;
        Ok(Some(page))
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_publication_ballot_styles(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    limit: Option<usize>,
) -> Result<Vec<BallotStyle>> {
    let limit_clause = if let Some(limit) = limit {
        format!("LIMIT {}", limit)
    } else {
        String::new()
    };

    let query_str = format!(
        "
        SELECT
            *
        FROM
            sequent_backend.ballot_style
        WHERE
            election_event_id = $1
            AND tenant_id = $2
            AND ballot_publication_id = $3
        ORDER BY election_id ASC, area_id ASC
        {limit_clause}"
    );

    let query = hasura_transaction.prepare(query_str.as_str()).await?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(ballot_publication_id)?,
            ],
        )
        .await?;

    let styles: Vec<BallotStyle> = rows
        .into_iter()
        .map(|row| row.try_into().map(|wrapper: BallotStyleWrapper| wrapper.0))
        .collect::<anyhow::Result<Vec<BallotStyle>>>()?;

    Ok(styles)
}

/// `None` unless the ballot style is the one published for the voter's area
/// and election. Its `ballot_eml` is read only when `with_ballot_eml` asks
/// for it, since it is large.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_published_ballot_eml(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    area_id: &Uuid,
    ballot_style_id: &Uuid,
    with_ballot_eml: bool,
) -> Result<Option<Option<String>>> {
    let statement = hasura_transaction
        .prepare(
            r#"
                SELECT CASE WHEN $6 THEN style.ballot_eml END AS ballot_eml
                FROM sequent_backend.ballot_style style
                JOIN sequent_backend.ballot_publication publication ON
                    publication.id = style.ballot_publication_id AND
                    publication.tenant_id = style.tenant_id AND
                    publication.election_event_id = style.election_event_id
                WHERE
                    style.id = $5 AND
                    style.tenant_id = $1 AND
                    style.election_event_id = $2 AND
                    style.election_id = $3 AND
                    style.area_id = $4 AND
                    style.deleted_at IS NULL AND
                    publication.deleted_at IS NULL AND
                    publication.published_at IS NOT NULL;
            "#,
        )
        .await?;
    let row = hasura_transaction
        .query_opt(
            &statement,
            &[
                &tenant_id,
                &election_event_id,
                &election_id,
                &area_id,
                &ballot_style_id,
                &with_ballot_eml,
            ],
        )
        .await?;

    Ok(row
        .map(|row| row.try_get::<_, Option<String>>("ballot_eml"))
        .transpose()?)
}

/// The content of the ballot styles of the current, published ballot
/// publication for `area_id` and `election_id`.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_published_ballot_emls(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    area_id: &str,
    election_id: &str,
) -> Result<Vec<String>> {
    let rows = hasura_transaction
        .query(
            r#"
            SELECT
                s.ballot_eml
            FROM
                sequent_backend.ballot_style s
            JOIN sequent_backend.ballot_publication p ON p.id = s.ballot_publication_id
                AND p.tenant_id = s.tenant_id
                AND p.election_event_id = s.election_event_id
            WHERE
                s.tenant_id = $1 AND
                s.election_event_id = $2 AND
                s.area_id = $3 AND
                s.election_id = $4 AND
                s.deleted_at IS NULL AND
                s.ballot_eml IS NOT NULL AND
                p.is_generated IS TRUE AND
                p.published_at IS NOT NULL AND
                p.deleted_at IS NULL;
            "#,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(area_id)?,
                &parse_uuid_v4(election_id)?,
            ],
        )
        .await
        .map_err(|err| anyhow!("Error executing query: {}", err))?;

    rows.into_iter()
        .map(|row| {
            row.try_get::<_, String>("ballot_eml")
                .map_err(|err| anyhow!("Error reading ballot style: {}", err))
        })
        .collect()
}
