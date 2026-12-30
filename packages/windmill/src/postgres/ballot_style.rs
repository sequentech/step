// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local, Utc};
use deadpool_postgres::Transaction;
use sequent_core::services::date::ISO8601;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::types::hasura::core::BallotStyle;
use serde_json::Value;
use tokio_postgres::row::Row;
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
        .prepare(
            r#"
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
            "#,
        )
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
/// to tell when its election could be voted in.
#[derive(Debug, Clone)]
pub struct AreaElectionRow {
    pub election_id: Uuid,
    pub ballot_eml: Option<String>,
    /// When a ballot style of the election was first published for the area.
    pub first_published_at: DateTime<Utc>,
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
/// the area's presentation. A publication replaces the earlier ones, whose
/// ballot styles stay as deleted: they tell since when the election has had
/// a ballot.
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
                history.first_published_at,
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
            CROSS JOIN LATERAL (
                SELECT
                    min(any_publication.published_at) AS first_published_at
                FROM
                    sequent_backend.ballot_style AS any_style
                JOIN sequent_backend.ballot_publication AS any_publication ON
                    any_publication.id = any_style.ballot_publication_id AND
                    any_publication.tenant_id = any_style.tenant_id AND
                    any_publication.election_event_id = any_style.election_event_id
                WHERE
                    any_style.tenant_id = style.tenant_id AND
                    any_style.election_event_id = style.election_event_id AND
                    any_style.area_id = style.area_id AND
                    any_style.election_id = style.election_id
            ) AS history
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
                first_published_at: row.try_get("first_published_at")?,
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
}
