// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{ensure, Context, Result};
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

/// Merge `annotations` into the ones the publication has.
#[instrument(skip(hasura_transaction), err)]
pub async fn merge_ballot_publication_annotations(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    annotations: &Value,
) -> Result<()> {
    let updated_rows = hasura_transaction
        .execute(
            r#"
            UPDATE sequent_backend.ballot_publication
            SET annotations = COALESCE(annotations, '{}'::jsonb) || $4::jsonb
            WHERE
                tenant_id = $1 AND
                election_event_id = $2 AND
                id = $3;
            "#,
            &[
                &parse_uuid_v4(tenant_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(ballot_publication_id)?,
                annotations,
            ],
        )
        .await?;
    ensure!(updated_rows == 1, "Can't find ballot publication");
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

/// Retire what publishing `ballot_publication_id` replaces, and return the ids
/// of the retired publications and ballot styles. `election_id` is the single
/// election it covers, if any. Publications created later stay waiting, with
/// their ballot styles, so they can still be published.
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

    // Retiring old generated styles changes protected publication topology.
    // This server publication workflow owns the update; raw style tombstones
    // remain subject to the publication material guard.
    super::trusted_write::trusted_write(hasura_transaction).await?;

    let ids = |rows: Vec<Row>| -> Result<Vec<Uuid>> {
        rows.into_iter()
            .map(|row| Ok(row.try_get::<_, Uuid>("id")?))
            .collect()
    };
    let publication_ids = ids(hasura_transaction
        .query(
            include_str!("sql/retire_ballot_publications.sql"),
            &[
                &ballot_pub_uuid,
                &election_event_uuid,
                &tenant_uuid,
                &election_uuid,
            ],
        )
        .await?)?;
    // After the publications: styles follow the ones that were just retired.
    let style_ids = ids(hasura_transaction
        .query(
            include_str!("sql/retire_ballot_styles.sql"),
            &[
                &ballot_pub_uuid,
                &election_event_uuid,
                &tenant_uuid,
                &election_uuid,
                &publication_ids,
            ],
        )
        .await?)?;

    let to_strings = |ids: Vec<Uuid>| ids.iter().map(Uuid::to_string).collect();
    Ok((to_strings(publication_ids), to_strings(style_ids)))
}

/// Id of the latest publication created after this one that rules out publishing
/// it: published for one of the same elections or, if this one is for the whole
/// event, still published for any.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_newer_published_ballot_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> Result<Option<String>> {
    hasura_transaction
        .query_opt(
            include_str!("sql/newer_published_ballot_publication.sql"),
            &[
                &parse_uuid_v4(ballot_publication_id)?,
                &parse_uuid_v4(election_event_id)?,
                &parse_uuid_v4(tenant_id)?,
            ],
        )
        .await?
        .map(|row| Ok(row.try_get::<_, Uuid>("id")?.to_string()))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::ballot_styles::ballot_publication::{
        ensure_no_newer_publication_is_published, get_ballot_publication_diff,
        BallotPublicationValidationError,
    };
    use crate::services::database::ThrowawayDatabase;
    use serde_json::json;
    use std::collections::{BTreeSet, HashMap};

    struct Fixture {
        database: ThrowawayDatabase,
        tenant: Uuid,
        event: Uuid,
        elections: [Uuid; 3],
        publications: HashMap<&'static str, Uuid>,
    }

    impl Fixture {
        async fn new() -> Result<Self> {
            let database = ThrowawayDatabase::create().await?;
            database
                .pool
                .get()
                .await?
                .batch_execute(
                    "CREATE SCHEMA sequent_backend;
                    CREATE TABLE sequent_backend.ballot_publication(id uuid PRIMARY KEY, tenant_id uuid NOT NULL, election_event_id uuid NOT NULL, labels jsonb, annotations jsonb, created_at timestamptz NOT NULL DEFAULT now(), deleted_at timestamptz, created_by_user_id text, is_generated boolean, election_ids uuid[], published_at timestamptz, election_id uuid);
                    CREATE TABLE sequent_backend.ballot_style(id uuid PRIMARY KEY DEFAULT gen_random_uuid(), tenant_id uuid NOT NULL, election_event_id uuid NOT NULL, election_id uuid NOT NULL, area_id uuid, ballot_publication_id uuid NOT NULL, deleted_at timestamptz, created_at timestamptz, last_updated_at timestamptz, labels jsonb, annotations jsonb, ballot_eml text, ballot_signature bytea, status text);",
                )
                .await?;
            Ok(Self {
                database,
                tenant: Uuid::new_v4(),
                event: Uuid::new_v4(),
                elections: [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()],
                publications: HashMap::new(),
            })
        }

        /// Generate a publication, `minute` minutes after the first one, with
        /// one ballot style for each of its elections.
        async fn generate(
            &mut self,
            name: &'static str,
            minute: i32,
            election: Option<usize>,
            elections: &[usize],
        ) -> Result<()> {
            let id = Uuid::new_v4();
            let election_id = election.map(|index| self.elections[index]);
            let election_ids: Vec<Uuid> = elections
                .iter()
                .map(|index| self.elections[*index])
                .collect();
            let db = self.database.pool.get().await?;
            db.execute(
                "INSERT INTO sequent_backend.ballot_publication(id,tenant_id,election_event_id,election_id,election_ids,is_generated,created_at)
                 VALUES ($1,$2,$3,$4,$5,true,'2026-12-01T00:00:00Z'::timestamptz + make_interval(mins => $6))",
                &[&id, &self.tenant, &self.event, &election_id, &election_ids, &minute],
            )
            .await?;
            for election in &election_ids {
                db.execute(
                    "INSERT INTO sequent_backend.ballot_style(tenant_id,election_event_id,election_id,ballot_publication_id) VALUES ($1,$2,$3,$4)",
                    &[&self.tenant, &self.event, election, &id],
                )
                .await?;
            }
            self.publications.insert(name, id);
            Ok(())
        }

        /// Publish as `update_publish_ballot` does, without the parts that
        /// need the electoral log.
        async fn publish(&self, name: &str) -> Result<()> {
            let id = self.publications[name].to_string();
            let (tenant, event) = (self.tenant.to_string(), self.event.to_string());
            let mut db = self.database.pool.get().await?;
            let tx = db.transaction().await?;
            let publication = get_ballot_publication_by_id(&tx, &tenant, &event, &id)
                .await?
                .context("publication")?;
            ensure!(publication.deleted_at.is_none(), "deleted");
            ensure_no_newer_publication_is_published(&tx, &publication).await?;
            soft_delete_other_ballot_publications(
                &tx,
                &id,
                &event,
                &tenant,
                publication.election_id,
            )
            .await?;
            tx.execute(
                "UPDATE sequent_backend.ballot_publication SET published_at = now() WHERE id = $1",
                &[&self.publications[name]],
            )
            .await?;
            tx.commit().await?;
            Ok(())
        }

        /// Whether publishing is refused because of a newer publication.
        async fn refused(&self, name: &str) -> bool {
            self.publish(name).await.is_err_and(|error| {
                error
                    .downcast_ref::<BallotPublicationValidationError>()
                    .is_some_and(|error| error.to_string().contains("created later"))
            })
        }

        /// As left by servers that didn't retire older waiting publications.
        async fn restore_retired(&self) -> Result<()> {
            let db = self.database.pool.get().await?;
            db.batch_execute("UPDATE sequent_backend.ballot_publication SET deleted_at = NULL")
                .await?;
            Ok(())
        }

        /// The publication that the review compares this one with.
        async fn compared_with(&self, name: &str) -> Result<Option<&'static str>> {
            let mut db = self.database.pool.get().await?;
            let tx = db.transaction().await?;
            let diff = get_ballot_publication_diff(
                &tx,
                self.tenant.to_string(),
                self.event.to_string(),
                self.publications[name].to_string(),
                None,
            )
            .await?;
            let diff = serde_json::to_value(diff)?;
            let previous = diff["previous"]["ballot_publication_id"].as_str();
            Ok(self
                .publications
                .iter()
                .find(|(_, id)| Some(id.to_string().as_str()) == previous)
                .map(|(name, _)| *name))
        }

        async fn retired(&self, name: &str) -> Result<bool> {
            Ok(self
                .database
                .pool
                .get()
                .await?
                .query_one(
                    "SELECT deleted_at IS NOT NULL FROM sequent_backend.ballot_publication WHERE id = $1",
                    &[&self.publications[name]],
                )
                .await?
                .get(0))
        }

        /// Elections with an available ballot style in this publication.
        async fn styles(&self, name: &str) -> Result<BTreeSet<usize>> {
            Ok(self
                .database
                .pool
                .get()
                .await?
                .query(
                    "SELECT election_id FROM sequent_backend.ballot_style WHERE ballot_publication_id = $1 AND deleted_at IS NULL",
                    &[&self.publications[name]],
                )
                .await?
                .iter()
                .map(|row| self.elections.iter().position(|id| *id == row.get::<_, Uuid>(0)).unwrap())
                .collect())
        }

        /// How many ballot styles a voter of each election gets.
        async fn voter_ballots(&self) -> Result<Vec<i64>> {
            let db = self.database.pool.get().await?;
            let mut ballots = Vec::new();
            for election in &self.elections {
                ballots.push(
                    db.query_one(
                        "SELECT count(*) FROM sequent_backend.ballot_style style
                         JOIN sequent_backend.ballot_publication publication ON publication.id = style.ballot_publication_id
                         WHERE style.election_id = $1 AND style.deleted_at IS NULL AND publication.published_at IS NOT NULL AND publication.deleted_at IS NULL",
                        &[election],
                    )
                    .await?
                    .get(0),
                );
            }
            Ok(ballots)
        }
    }

    #[tokio::test]
    #[ignore = "requires a PostgreSQL server at HASURA_DB__*, for a throwaway database"]
    async fn publishing_keeps_newer_waiting_publications() -> Result<()> {
        let mut event = Fixture::new().await?;
        event.generate("published", 0, None, &[0, 1, 2]).await?;
        event.publish("published").await?;
        event.generate("older draft", 1, None, &[0, 1, 2]).await?;
        event.generate("chosen", 2, None, &[0, 1, 2]).await?;
        event.generate("newer", 3, None, &[0, 1, 2]).await?;
        event.generate("newer single", 4, Some(1), &[1]).await?;
        event.publish("chosen").await?;

        assert!(event.retired("published").await?);
        assert!(event.retired("older draft").await?);
        assert!(event.styles("older draft").await?.is_empty());
        assert!(!event.retired("newer").await?);
        assert_eq!(event.styles("newer").await?, BTreeSet::from([0, 1, 2]));
        assert!(!event.retired("newer single").await?);
        assert_eq!(event.styles("newer single").await?, BTreeSet::from([1]));
        assert_eq!(event.voter_ballots().await?, [1, 1, 1]);

        // The waiting changes can still be published, in order.
        event.publish("newer").await?;
        assert!(event.retired("chosen").await?);
        assert_eq!(event.voter_ballots().await?, [1, 1, 1]);
        event.publish("newer single").await?;
        assert_eq!(event.styles("newer").await?, BTreeSet::from([0, 2]));
        assert_eq!(event.voter_ballots().await?, [1, 1, 1]);
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a PostgreSQL server at HASURA_DB__*, for a throwaway database"]
    async fn publishing_one_election_never_leaves_it_without_ballots() -> Result<()> {
        let mut event = Fixture::new().await?;
        event.generate("event draft", 0, None, &[0, 1, 2]).await?;
        event.generate("other election", 1, Some(1), &[1]).await?;
        event.generate("one election", 2, Some(0), &[0]).await?;
        event.generate("newer event", 3, None, &[0, 1, 2]).await?;
        event.publish("one election").await?;

        // The older event draft would replace the election's newer ballots.
        assert!(event.retired("event draft").await?);
        assert!(event.styles("event draft").await?.is_empty());
        assert!(event.publish("event draft").await.is_err());
        // Another election's draft and newer changes are left alone.
        assert!(!event.retired("other election").await?);
        assert_eq!(event.styles("other election").await?, BTreeSet::from([1]));
        assert!(!event.retired("newer event").await?);
        assert_eq!(
            event.styles("newer event").await?,
            BTreeSet::from([0, 1, 2])
        );
        assert_eq!(event.voter_ballots().await?, [1, 0, 0]);

        event.publish("newer event").await?;
        assert_eq!(event.voter_ballots().await?, [1, 1, 1]);
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a PostgreSQL server at HASURA_DB__*, for a throwaway database"]
    async fn a_publication_older_than_a_published_one_is_refused() -> Result<()> {
        let mut event = Fixture::new().await?;
        event.generate("event draft", 0, None, &[0, 1]).await?;
        event.generate("other election", 1, Some(2), &[2]).await?;
        event.generate("one election", 2, Some(0), &[0]).await?;
        event.publish("one election").await?;
        event.restore_retired().await?;

        assert!(event.refused("event draft").await);
        // Even when the newer one was replaced since.
        event.generate("latest", 3, Some(0), &[0]).await?;
        event.publish("latest").await?;
        assert!(event.retired("one election").await?);
        event.restore_retired().await?;
        assert!(event.refused("event draft").await);
        // A publication that shares no election is not affected.
        event.publish("other election").await?;
        assert_eq!(event.voter_ballots().await?, [1, 0, 1]);

        // Without a list of elections, the newer one covers the whole event.
        event.generate("waiting", 4, Some(1), &[1]).await?;
        event.generate("legacy", 5, None, &[]).await?;
        assert!(event.publish("waiting").await.is_ok());
        event.generate("too old", 4, Some(1), &[1]).await?;
        event.publish("legacy").await?;
        event.restore_retired().await?;
        assert!(event.refused("too old").await);
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a PostgreSQL server at HASURA_DB__*, for a throwaway database"]
    async fn an_older_publication_without_a_list_of_elections_is_refused() -> Result<()> {
        for missing in ["'{}'", "NULL"] {
            let mut event = Fixture::new().await?;
            event.generate("whole event", 0, None, &[]).await?;
            event.generate("same election", 1, Some(0), &[]).await?;
            event.generate("other election", 2, Some(1), &[]).await?;
            event.generate("newer", 3, Some(0), &[0]).await?;
            let db = event.database.pool.get().await?;
            db.batch_execute(&format!(
                "UPDATE sequent_backend.ballot_publication SET election_ids = {missing} WHERE cardinality(election_ids) = 0"
            ))
            .await?;
            drop(db);
            event.publish("newer").await?;
            event.restore_retired().await?;

            assert!(event.refused("whole event").await, "{missing}");
            assert!(event.refused("same election").await, "{missing}");
            event.publish("other election").await?;
            assert_eq!(event.voter_ballots().await?, [1, 0, 0]);
        }
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a PostgreSQL server at HASURA_DB__*, for a throwaway database"]
    async fn an_older_event_publication_keeps_the_ballots_of_a_later_election() -> Result<()> {
        let mut event = Fixture::new().await?;
        event.generate("event", 0, None, &[0, 1]).await?;
        event.generate("one election", 1, Some(0), &[0]).await?;
        event.generate("added election", 2, Some(2), &[2]).await?;
        event.publish("added election").await?;
        assert!(!event.retired("event").await?);

        // It shares no election, but publishing it would retire the other one.
        assert!(event.refused("event").await);
        assert_eq!(event.voter_ballots().await?, [0, 0, 1]);
        // Publishing a single election leaves the others alone.
        event.publish("one election").await?;
        assert_eq!(event.voter_ballots().await?, [1, 0, 1]);

        event.generate("regenerated", 3, None, &[0, 1, 2]).await?;
        event.publish("regenerated").await?;
        assert_eq!(event.voter_ballots().await?, [1, 1, 1]);
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a PostgreSQL server at HASURA_DB__*, for a throwaway database"]
    async fn the_review_compares_with_what_voters_have() -> Result<()> {
        for election in [None, Some(0)] {
            let mut event = Fixture::new().await?;
            event.generate("live", 0, election, &[0]).await?;
            assert_eq!(event.compared_with("live").await?, None);
            event.publish("live").await?;
            // Before the next ones were created, as in a real event.
            let db = event.database.pool.get().await?;
            db.batch_execute(
                "UPDATE sequent_backend.ballot_publication SET published_at = created_at",
            )
            .await?;
            drop(db);
            event.generate("A", 1, election, &[0]).await?;
            event.generate("B", 2, election, &[0]).await?;
            assert_eq!(event.compared_with("B").await?, Some("live"));

            event.publish("A").await?;
            assert_eq!(event.compared_with("B").await?, Some("A"));
            // A published one, with what it replaced.
            assert_eq!(event.compared_with("A").await?, Some("live"));
            event.publish("B").await?;
            assert_eq!(event.compared_with("B").await?, Some("A"));
            assert_eq!(event.compared_with("A").await?, Some("live"));
            assert_eq!(event.compared_with("live").await?, None);
        }
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a PostgreSQL server at HASURA_DB__*, for a throwaway database"]
    async fn annotations_are_merged() -> Result<()> {
        let mut event = Fixture::new().await?;
        event.generate("publication", 0, None, &[0]).await?;
        let id = event.publications["publication"].to_string();
        let (tenant, event_id) = (event.tenant.to_string(), event.event.to_string());
        let mut db = event.database.pool.get().await?;
        let tx = db.transaction().await?;
        for annotations in [
            json!({"task_execution_id": "first", "kept": 1}),
            json!({"task_execution_id": "second"}),
        ] {
            merge_ballot_publication_annotations(&tx, &tenant, &event_id, &id, &annotations)
                .await?;
        }
        let publication = get_ballot_publication_by_id(&tx, &tenant, &event_id, &id).await?;
        assert_eq!(
            publication.and_then(|publication| publication.annotations),
            Some(json!({"task_execution_id": "second", "kept": 1}))
        );
        let other = Uuid::new_v4().to_string();
        assert!(
            merge_ballot_publication_annotations(&tx, &other, &event_id, &id, &json!({}))
                .await
                .is_err()
        );
        Ok(())
    }
}
