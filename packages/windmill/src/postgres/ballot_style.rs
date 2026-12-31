// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};
use deadpool_postgres::Transaction;
use sequent_core::services::date::ISO8601;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::BallotStyle;
use serde_json::Value;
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

/// A generated ballot style, before it is stored.
#[derive(Debug, Clone)]
pub struct NewBallotStyle {
    pub id: Uuid,
    pub election_id: String,
    pub area_id: String,
    pub ballot_eml: String,
}

/// Inserts the ballot styles of one publication with a single statement.
#[instrument(err, skip(hasura_transaction, styles), fields(styles = styles.len()))]
pub async fn insert_ballot_styles(
    hasura_transaction: &Transaction<'_>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    ballot_publication_id: Uuid,
    styles: &[NewBallotStyle],
) -> Result<()> {
    let ids: Vec<Uuid> = styles.iter().map(|style| style.id).collect();
    let election_ids: Vec<&str> = styles
        .iter()
        .map(|style| style.election_id.as_str())
        .collect();
    let area_ids: Vec<&str> = styles.iter().map(|style| style.area_id.as_str()).collect();
    let emls: Vec<&str> = styles
        .iter()
        .map(|style| style.ballot_eml.as_str())
        .collect();
    let inserted = hasura_transaction
        .execute(
            r#"
                INSERT INTO
                    sequent_backend.ballot_style
                (id, tenant_id, election_event_id, election_id, area_id, ballot_eml, ballot_publication_id, created_at, last_updated_at)
                SELECT
                    style.id, $1, $2, style.election_id::uuid, style.area_id::uuid, style.ballot_eml, $3, NOW(), NOW()
                FROM
                    UNNEST($4::uuid[], $5::text[], $6::text[], $7::text[])
                    AS style(id, election_id, area_id, ballot_eml);
            "#,
            &[
                &tenant_id,
                &election_event_id,
                &ballot_publication_id,
                &ids,
                &election_ids,
                &area_ids,
                &emls,
            ],
        )
        .await
        .context("Error inserting ballot styles")?;
    if inserted != styles.len() as u64 {
        return Err(anyhow!(
            "Inserted {inserted} of {} ballot styles",
            styles.len()
        ));
    }
    Ok(())
}

/// Collects the ballot styles of one publication and inserts them
/// `batch_size` at a time.
pub struct BallotStyleWriter {
    tenant_id: Uuid,
    election_event_id: Uuid,
    ballot_publication_id: Uuid,
    batch_size: usize,
    pending: Vec<NewBallotStyle>,
}

impl BallotStyleWriter {
    pub fn new(
        tenant_id: Uuid,
        election_event_id: Uuid,
        ballot_publication_id: Uuid,
        batch_size: usize,
    ) -> Self {
        let batch_size = batch_size.max(1);
        BallotStyleWriter {
            tenant_id,
            election_event_id,
            ballot_publication_id,
            batch_size,
            pending: Vec::with_capacity(batch_size),
        }
    }

    /// Queues `styles` and inserts every full batch.
    pub async fn write(
        &mut self,
        hasura_transaction: &Transaction<'_>,
        styles: Vec<NewBallotStyle>,
    ) -> Result<()> {
        self.pending.extend(styles);
        while self.pending.len() >= self.batch_size {
            let rest = self.pending.split_off(self.batch_size);
            let batch = std::mem::replace(&mut self.pending, rest);
            self.insert(hasura_transaction, &batch).await?;
        }
        Ok(())
    }

    /// Inserts the styles left over from the last full batch.
    pub async fn finish(self, hasura_transaction: &Transaction<'_>) -> Result<()> {
        if !self.pending.is_empty() {
            self.insert(hasura_transaction, &self.pending).await?;
        }
        Ok(())
    }

    async fn insert(
        &self,
        hasura_transaction: &Transaction<'_>,
        styles: &[NewBallotStyle],
    ) -> Result<()> {
        insert_ballot_styles(
            hasura_transaction,
            self.tenant_id,
            self.election_event_id,
            self.ballot_publication_id,
            styles,
        )
        .await
    }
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

/// The published ballot styles of the elections, only those of an area when
/// `$4` is not null: see [`get_ballot_styles_by_elections`].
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
                ($4::uuid IS NULL OR style.area_id = $4::uuid) AND
                style.deleted_at IS NULL AND
                publication.is_generated IS TRUE AND
                publication.published_at IS NOT NULL AND
                publication.deleted_at IS NULL;
            "#;

/// The published ballot styles of the elections, only those of `area_id` when
/// given. A style counts as published when its publication is generated,
/// published and not deleted: generating a publication inserts its styles
/// before it is published, so a style that is only not deleted can belong to a
/// draft.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_ballot_styles_by_elections(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    authorized_election_ids: &Vec<String>,
    area_id: Option<&str>,
) -> Result<Vec<BallotStyle>> {
    let authorized_election_ids_uuids: Vec<Uuid> = authorized_election_ids
        .iter()
        .map(|id| parse_uuid_v4(id))
        .collect::<Result<_, _>>()?;
    let area_uuid = area_id.map(parse_uuid_v4).transpose()?;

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
                &area_uuid,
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
        authorized_election_ids: &Vec<String>,
        area_id: Option<&str>,
        page_size: i32,
    ) -> Result<Self> {
        let authorized_election_ids_uuids: Vec<Uuid> = authorized_election_ids
            .iter()
            .map(|id| parse_uuid_v4(id))
            .collect::<Result<_, _>>()?;
        let area_uuid = area_id.map(parse_uuid_v4).transpose()?;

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
                    &area_uuid,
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

/// One page of the published ballot styles of the elections in id order,
/// starting after `after_id`: each style's id and stored `ballot_eml`. The
/// styles are the ones `get_ballot_styles_by_elections` returns, read a page at
/// a time so that a caller never holds every `ballot_eml` of a large event.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_published_ballot_eml_page(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_ids: &[String],
    after_id: Option<Uuid>,
    page_size: i64,
) -> Result<Vec<(Uuid, Option<String>)>> {
    let election_uuids: Vec<Uuid> = election_ids
        .iter()
        .map(|id| parse_uuid_v4(id))
        .collect::<Result<_, _>>()?;
    let rows = hasura_transaction
        .query(
            include_str!("sql/published_ballot_eml_page.sql"),
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &election_uuids,
                &after_id,
                &page_size,
            ],
        )
        .await?;

    rows.into_iter()
        .map(|row| Ok((row.try_get("id")?, row.try_get("ballot_eml")?)))
        .collect()
}

/// One page of a publication's ballot styles in id order, starting after
/// `after_id`: each style's id and stored `ballot_eml`.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_publication_ballot_eml_page(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    election_id: Option<&str>,
    after_id: Option<Uuid>,
    page_size: i64,
) -> Result<Vec<(Uuid, Option<String>)>> {
    let election_uuid = election_id.map(parse_uuid_v4).transpose()?;
    let rows = hasura_transaction
        .query(
            include_str!("sql/publication_ballot_eml_page.sql"),
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(ballot_publication_id)?,
                &election_uuid,
                &after_id,
                &page_size,
            ],
        )
        .await?;

    rows.into_iter()
        .map(|row| Ok((row.try_get("id")?, row.try_get("ballot_eml")?)))
        .collect()
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_publication_ballot_styles(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    area_id: Option<&str>,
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
            AND ($4::uuid IS NULL OR area_id = $4)
        ORDER BY election_id ASC, area_id ASC
        {limit_clause}"
    );

    let query = hasura_transaction.prepare(query_str.as_str()).await?;
    let area_uuid = area_id.map(parse_uuid_v4).transpose()?;

    let rows: Vec<Row> = hasura_transaction
        .query(
            &query,
            &[
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(ballot_publication_id)?,
                &area_uuid,
            ],
        )
        .await?;

    let styles: Vec<BallotStyle> = rows
        .into_iter()
        .map(|row| row.try_into().map(|wrapper: BallotStyleWrapper| wrapper.0))
        .collect::<anyhow::Result<Vec<BallotStyle>>>()?;

    Ok(styles)
}

/// A published ballot style of an area, with what vote notifications read
/// to tell when its election was open.
#[derive(Debug, Clone)]
pub struct AreaElectionRow {
    pub election_id: Uuid,
    pub ballot_eml: Option<String>,
    /// The election's `status`.
    pub election_status: Option<Value>,
    pub voting_channels: Option<Value>,
    /// The `status` of the election event.
    pub event_status: Option<Value>,
    /// The `presentation` of the area.
    pub area_presentation: Option<Value>,
}

/// Each published ballot style of an area, as the voting portal lists them,
/// with its election's status and channels, its election event's status and
/// the area's presentation.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_area_elections_for_notification(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    area_id: &Uuid,
) -> Result<Vec<AreaElectionRow>> {
    let statement = hasura_transaction
        .prepare(
            r#"
            SELECT
                style.election_id,
                style.ballot_eml,
                election.status AS election_status,
                election.voting_channels,
                event.status AS event_status,
                area.presentation AS area_presentation
            FROM
                sequent_backend.ballot_style AS style
            JOIN sequent_backend.ballot_publication AS publication ON
                publication.id = style.ballot_publication_id AND
                publication.tenant_id = style.tenant_id AND
                publication.election_event_id = style.election_event_id
            LEFT JOIN sequent_backend.election AS election ON
                election.id = style.election_id AND
                election.tenant_id = style.tenant_id AND
                election.election_event_id = style.election_event_id
            LEFT JOIN sequent_backend.election_event AS event ON
                event.id = style.election_event_id AND
                event.tenant_id = style.tenant_id
            LEFT JOIN sequent_backend.area AS area ON
                area.id = style.area_id AND
                area.tenant_id = style.tenant_id AND
                area.election_event_id = style.election_event_id
            WHERE
                style.tenant_id = $1 AND
                style.election_event_id = $2 AND
                style.area_id = $3 AND
                style.deleted_at IS NULL AND
                publication.is_generated IS TRUE AND
                publication.published_at IS NOT NULL AND
                publication.deleted_at IS NULL
            "#,
        )
        .await
        .context("Error reading the area's published ballot styles")?;

    hasura_transaction
        .query(&statement, &[tenant_id, election_event_id, area_id])
        .await
        .context("Error reading the area's published ballot styles")?
        .into_iter()
        .map(|row| {
            Ok(AreaElectionRow {
                election_id: row.try_get("election_id")?,
                ballot_eml: row.try_get("ballot_eml")?,
                election_status: row.try_get("election_status")?,
                voting_channels: row.try_get("voting_channels")?,
                event_status: row.try_get("event_status")?,
                area_presentation: row.try_get("area_presentation")?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::database::generate_hasura_pool;

    const BALLOT_STYLE_TABLE: &str = r#"
        CREATE SCHEMA IF NOT EXISTS sequent_backend;
        CREATE TABLE IF NOT EXISTS sequent_backend.ballot_style (
            id UUID PRIMARY KEY,
            tenant_id UUID NOT NULL,
            election_event_id UUID NOT NULL,
            election_id UUID NOT NULL,
            area_id UUID,
            ballot_eml TEXT,
            ballot_publication_id UUID NOT NULL,
            status TEXT,
            created_at TIMESTAMPTZ,
            last_updated_at TIMESTAMPTZ
        );
    "#;

    fn style(election_id: Uuid) -> NewBallotStyle {
        let id = Uuid::new_v4();
        NewBallotStyle {
            id,
            election_id: election_id.to_string(),
            area_id: Uuid::new_v4().to_string(),
            ballot_eml: format!(r#"{{"id":"{id}"}}"#),
        }
    }

    async fn stored(
        transaction: &Transaction<'_>,
    ) -> Result<Vec<(Uuid, Uuid, Uuid, Uuid, String, Option<String>)>> {
        Ok(transaction
            .query(
                "SELECT id, ballot_publication_id, election_id, area_id, ballot_eml, status
                 FROM sequent_backend.ballot_style ORDER BY id",
                &[],
            )
            .await?
            .iter()
            .map(|row| {
                (
                    row.get(0),
                    row.get(1),
                    row.get(2),
                    row.get(3),
                    row.get(4),
                    row.get(5),
                )
            })
            .collect())
    }

    /// Styles are written in full batches as they come and the rest when the
    /// writer finishes, each row with its publication and no status.
    #[tokio::test]
    #[ignore = "requires an empty PostgreSQL configured through HASURA_DB__*; exercised by the dedicated CI job"]
    async fn styles_are_written_in_batches_and_the_rest_on_finish() -> Result<()> {
        let pool = generate_hasura_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction.batch_execute(BALLOT_STYLE_TABLE).await?;
        let (tenant, event, publication) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let election = Uuid::new_v4();
        let styles: Vec<NewBallotStyle> = (0..5).map(|_| style(election)).collect();
        let mut writer = BallotStyleWriter::new(tenant, event, publication, 2);

        writer.write(&transaction, styles[..3].to_vec()).await?;
        assert_eq!(stored(&transaction).await?.len(), 2);
        writer.write(&transaction, styles[3..].to_vec()).await?;
        assert_eq!(stored(&transaction).await?.len(), 4);
        writer.finish(&transaction).await?;

        let mut expected: Vec<_> = styles
            .iter()
            .map(|style| {
                (
                    style.id,
                    publication,
                    election,
                    Uuid::parse_str(&style.area_id).unwrap(),
                    style.ballot_eml.clone(),
                    None,
                )
            })
            .collect();
        expected.sort();
        assert_eq!(stored(&transaction).await?, expected);
        let other_scope: i64 = transaction
            .query_one(
                "SELECT count(*) FROM sequent_backend.ballot_style
                 WHERE tenant_id <> $1 OR election_event_id <> $2",
                &[&tenant, &event],
            )
            .await?
            .get(0);
        assert_eq!(other_scope, 0);

        transaction.rollback().await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires an empty PostgreSQL configured through HASURA_DB__*; exercised by the dedicated CI job"]
    async fn a_style_with_an_invalid_id_fails_the_insert() -> Result<()> {
        let pool = generate_hasura_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        transaction.batch_execute(BALLOT_STYLE_TABLE).await?;
        let mut invalid = style(Uuid::new_v4());
        invalid.area_id = "not-a-uuid".to_string();
        let mut writer = BallotStyleWriter::new(Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), 2);

        writer.write(&transaction, vec![invalid]).await?;
        let error = writer.finish(&transaction).await.unwrap_err();
        assert_eq!(error.to_string(), "Error inserting ballot styles");

        transaction.rollback().await?;
        Ok(())
    }

    const PUBLISHED_TABLES: &str = r#"
        CREATE SCHEMA IF NOT EXISTS sequent_backend;
        CREATE TABLE IF NOT EXISTS sequent_backend.ballot_publication (
            id UUID PRIMARY KEY,
            tenant_id UUID NOT NULL,
            election_event_id UUID NOT NULL,
            is_generated BOOLEAN,
            published_at TIMESTAMPTZ,
            deleted_at TIMESTAMPTZ
        );
        CREATE TABLE IF NOT EXISTS sequent_backend.ballot_style (
            id UUID PRIMARY KEY,
            tenant_id UUID NOT NULL,
            election_event_id UUID NOT NULL,
            election_id UUID NOT NULL,
            area_id UUID,
            created_at TIMESTAMPTZ,
            last_updated_at TIMESTAMPTZ,
            labels JSONB,
            annotations JSONB,
            ballot_eml TEXT,
            ballot_signature BYTEA,
            status TEXT,
            deleted_at TIMESTAMPTZ,
            ballot_publication_id UUID NOT NULL
        );
    "#;

    /// The published styles of two elections, some shared, one different,
    /// among styles that are not published, deleted or of another election.
    /// Returns the tenant, event, the two elections and one area.
    async fn insert_published_styles(
        transaction: &Transaction<'_>,
    ) -> Result<(Uuid, Uuid, Vec<String>, Uuid)> {
        use crate::services::ceremonies::tally_ballot_styles::tests::styles_sharing_contests;

        transaction.batch_execute(PUBLISHED_TABLES).await?;
        let (tenant, event) = (Uuid::new_v4(), Uuid::new_v4());
        let elections = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
        let (published, draft) = (Uuid::new_v4(), Uuid::new_v4());
        for (publication, published_at) in [(published, "now()"), (draft, "NULL")] {
            transaction
                .execute(
                    &format!(
                        "INSERT INTO sequent_backend.ballot_publication
                         (id, tenant_id, election_event_id, is_generated, published_at)
                         VALUES ($1, $2, $3, TRUE, {published_at})"
                    ),
                    &[&publication, &tenant, &event],
                )
                .await?;
        }
        let mut styles = styles_sharing_contests(23, 3);
        styles[4].contests[1].name = Some("different in one area".to_string());
        styles[9].description = Some("another description".to_string());
        let area = Uuid::new_v4();
        for (index, mut style) in styles.into_iter().enumerate() {
            let id = Uuid::new_v4();
            let election = elections[index % 3];
            let area_id = if index % 4 == 0 { area } else { Uuid::new_v4() };
            style.id = id.to_string();
            style.tenant_id = tenant.to_string();
            style.election_event_id = event.to_string();
            style.election_id = election.to_string();
            style.area_id = area_id.to_string();
            let publication = if index == 7 { draft } else { published };
            let deleted = index == 10;
            let eml = serde_json::to_string(&style)?;
            transaction
                .execute(
                    "INSERT INTO sequent_backend.ballot_style
                     (id, tenant_id, election_event_id, election_id, area_id, created_at,
                      ballot_eml, ballot_publication_id, deleted_at)
                     VALUES ($1, $2, $3, $4, $5, now(), $6, $7,
                             CASE WHEN $8 THEN now() END)",
                    &[
                        &id,
                        &tenant,
                        &event,
                        &election,
                        &area_id,
                        &eml,
                        &publication,
                        &deleted,
                    ],
                )
                .await?;
        }
        let elections = elections[..2].iter().map(Uuid::to_string).collect();
        Ok((tenant, event, elections, area))
    }

    /// Paging the published styles returns the rows of the query read at
    /// once, in the same order, whatever the page size and area filter.
    #[tokio::test]
    #[ignore = "requires an empty PostgreSQL configured through HASURA_DB__*; exercised by the dedicated CI job"]
    async fn published_styles_read_in_pages_are_the_rows_read_at_once() -> Result<()> {
        let pool = generate_hasura_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        let (tenant, event, elections, area) = insert_published_styles(&transaction).await?;
        let (tenant, event, area) = (tenant.to_string(), event.to_string(), area.to_string());

        for area_id in [None, Some(area.as_str())] {
            let at_once =
                get_ballot_styles_by_elections(&transaction, &tenant, &event, &elections, area_id)
                    .await?;
            assert!(!at_once.is_empty());
            for page_size in [1, 2, 3, at_once.len() as i32, 100] {
                let mut pages = PublishedBallotStylePages::open(
                    &transaction,
                    &tenant,
                    &event,
                    &elections,
                    area_id,
                    page_size,
                )
                .await?;
                let mut paged = Vec::new();
                while let Some(page) = pages.next_page(&transaction).await? {
                    assert!(page.len() <= page_size as usize);
                    paged.extend(page);
                }
                assert_eq!(pages.next_page(&transaction).await?, None);
                assert_eq!(paged, at_once, "page size {page_size}, area {area_id:?}");
            }
        }
        // 23 styles: a third in the unrequested election, one draft, one deleted
        let all =
            get_ballot_styles_by_elections(&transaction, &tenant, &event, &elections, None).await?;
        assert_eq!(all.len(), 14);

        transaction.rollback().await?;
        Ok(())
    }

    /// The tally's ballot styles, read a page at a time, are the full parse
    /// of the rows read at once, in order; the rows it reads for the
    /// electorates are those rows without their text.
    #[tokio::test]
    #[ignore = "requires an empty PostgreSQL configured through HASURA_DB__*; exercised by the dedicated CI job"]
    async fn tally_ballot_styles_are_the_parsed_published_rows() -> Result<()> {
        use crate::services::ceremonies::tally_ballot_styles::{
            load_ballot_style_rows_without_eml, load_tally_ballot_styles, parse_ballot_style_row,
        };

        let pool = generate_hasura_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        let (tenant, event, elections, _) = insert_published_styles(&transaction).await?;
        let (tenant, event) = (tenant.to_string(), event.to_string());

        let rows =
            get_ballot_styles_by_elections(&transaction, &tenant, &event, &elections, None).await?;
        let expected: Vec<sequent_core::ballot::BallotStyle> = rows
            .iter()
            .map(|row| parse_ballot_style_row(row).map_err(|error| anyhow!("{error:?}")))
            .collect::<Result<_>>()?;
        let tally = load_tally_ballot_styles(&transaction, &tenant, &event, &elections)
            .await
            .map_err(|error| anyhow!("{error:?}"))?;
        let actual: Vec<_> = tally.iter().map(|style| style.to_ballot_style()).collect();
        assert_eq!(actual, expected);
        let shared = &tally[0].contests[0];
        assert!(tally
            .iter()
            .filter(|style| style.contests[0] == *shared)
            .all(|style| std::sync::Arc::ptr_eq(&style.contests[0], shared)));

        let without_eml =
            load_ballot_style_rows_without_eml(&transaction, &tenant, &event, &elections)
                .await
                .map_err(|error| anyhow!("{error:?}"))?;
        let expected_rows: Vec<BallotStyle> = rows
            .into_iter()
            .map(|row| BallotStyle {
                ballot_eml: None,
                ..row
            })
            .collect();
        assert_eq!(without_eml, expected_rows);

        transaction.rollback().await?;
        Ok(())
    }
}
