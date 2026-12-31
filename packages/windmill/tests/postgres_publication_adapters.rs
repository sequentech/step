// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The ballot publication, publication file and ballot style adapters
//! against the migrated schema. Every test writes its own rows in a
//! transaction, checks them with independent SQL and rolls the transaction back.
//! The publication handoff test removes its committed cross-connection fixtures.

#[path = "support/schema.rs"]
mod schema;

use chrono::{DateTime, Local, TimeZone, Utc};
use deadpool_postgres::{Object, Transaction};
use futures::TryStreamExt;
use sequent_core::types::hasura::core::{BallotPublication, BallotStyle};
use serde_json::{json, Value};
use std::cell::Cell;
use tokio_postgres::error::SqlState;
use tokio_postgres::types::{FromSql, ToSql};
use uuid::Uuid;
use windmill::adapters::tally_ceremony::PgTallyCreationReader;
use windmill::domain::publication_files::{PublishedBallotStyle, FILES_ANNOTATION};
use windmill::ports::tally_ceremony::TallyCreationReader;
use windmill::postgres::ballot_style::PublishedBallotStylePages;
use windmill::postgres::{ballot_publication, ballot_style, publication_files};
use windmill::services::ballot_styles::ballot_publication::prepare_ballot_publication;

const BAD_UUID: &str = "not-a-uuid";

async fn connect() -> Object {
    schema::pool().await.get().await.unwrap()
}

/// Noon (UTC) of the given day of January 2026.
fn at(day: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, day, 12, 0, 0).unwrap()
}

fn local(instant: DateTime<Utc>) -> DateTime<Local> {
    instant.with_timezone(&Local)
}

fn strings(ids: &[Uuid]) -> Vec<String> {
    ids.iter().map(Uuid::to_string).collect()
}

fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
    items.sort();
    items
}

fn assert_invalid_uuid(result: anyhow::Result<impl std::fmt::Debug>) {
    let message = format!("{:#}", result.unwrap_err());
    assert!(message.contains("invalid UUID 'not-a-uuid'"), "{message}");
}

async fn scalar<T: for<'r> FromSql<'r>>(
    tx: &Transaction<'_>,
    sql: &str,
    params: &[&(dyn ToSql + Sync)],
) -> T {
    tx.query_one(sql, params).await.unwrap().get(0)
}

async fn now(tx: &Transaction<'_>) -> DateTime<Utc> {
    scalar(tx, "SELECT now()", &[]).await
}

/// A tenant and one of its election events.
#[derive(Clone, Copy, Debug)]
struct Scope {
    tenant: Uuid,
    event: Uuid,
}

impl Scope {
    fn tenant_id(&self) -> String {
        self.tenant.to_string()
    }

    fn event_id(&self) -> String {
        self.event.to_string()
    }
}

#[derive(Default)]
struct PublicationRow {
    election_ids: Vec<Uuid>,
    election_id: Option<Uuid>,
    is_generated: bool,
    published_at: Option<DateTime<Utc>>,
    deleted_at: Option<DateTime<Utc>>,
    annotations: Option<Value>,
}

fn published(day: u32) -> PublicationRow {
    PublicationRow {
        published_at: Some(at(day)),
        ..Default::default()
    }
}

/// Generated and published: what voters are served from.
fn served(day: u32) -> PublicationRow {
    PublicationRow {
        is_generated: true,
        ..published(day)
    }
}

/// Row builders with fixed identifiers. `seed` keeps the keys of concurrently
/// running tests apart; pass `line!()`, which is unique per test in this file.
struct Fixture<'t, 'c> {
    tx: &'t Transaction<'c>,
    seed: u32,
    next: Cell<u32>,
}

impl<'t, 'c> Fixture<'t, 'c> {
    fn new(tx: &'t Transaction<'c>, seed: u32) -> Self {
        Self {
            tx,
            seed,
            next: Cell::new(0),
        }
    }

    /// The next fixed v4 UUID of this test.
    fn id(&self) -> Uuid {
        let n = self.next.get() + 1;
        self.next.set(n);
        Uuid::parse_str(&format!("{:08x}-0000-4000-8000-{n:012x}", self.seed)).unwrap()
    }

    /// A new tenant with one election event.
    async fn scope(&self) -> Scope {
        let tenant = self.id();
        self.tx
            .execute(
                "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
                &[&tenant, &format!("tenant-{tenant}")],
            )
            .await
            .unwrap();
        self.event_in(tenant).await
    }

    /// Another election event of `tenant`.
    async fn event_in(&self, tenant: Uuid) -> Scope {
        let event = self.id();
        self.tx
            .execute(
                "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
                 VALUES ($1, $2, 'RSA256')",
                &[&event, &tenant],
            )
            .await
            .unwrap();
        Scope { tenant, event }
    }

    async fn election(&self, scope: Scope) -> Uuid {
        let id = self.id();
        self.election_as(scope, id, None).await;
        id
    }

    async fn election_with_revotes(&self, scope: Scope, revotes: i32) -> Uuid {
        let id = self.id();
        self.election_as(scope, id, Some(revotes)).await;
        id
    }

    async fn election_as(&self, scope: Scope, id: Uuid, revotes: Option<i32>) {
        self.tx
            .execute(
                "INSERT INTO sequent_backend.election
                     (id, tenant_id, election_event_id, num_allowed_revotes)
                 VALUES ($1, $2, $3, $4)",
                &[&id, &scope.tenant, &scope.event, &revotes],
            )
            .await
            .unwrap();
    }

    async fn area(&self, scope: Scope) -> Uuid {
        let id = self.id();
        self.area_as(scope, id).await;
        id
    }

    async fn area_as(&self, scope: Scope, id: Uuid) {
        self.tx
            .execute(
                "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
                 VALUES ($1, $2, $3, $4)",
                &[&id, &scope.tenant, &scope.event, &format!("area-{id}")],
            )
            .await
            .unwrap();
    }

    async fn publication(&self, scope: Scope, row: PublicationRow) -> Uuid {
        let id = self.id();
        self.publication_as(scope, id, row).await;
        id
    }

    async fn trusted_seed(&self, sql: &str, params: &[&(dyn ToSql + Sync)]) {
        let previous: Option<String> = scalar(
            self.tx,
            "SELECT current_setting('sequent.trusted_write', true)",
            &[],
        )
        .await;
        windmill::postgres::trusted_write(self.tx).await.unwrap();
        self.tx.execute(sql, params).await.unwrap();
        self.tx
            .execute(
                "SELECT set_config('sequent.trusted_write', $1, true)",
                &[&previous.unwrap_or_default()],
            )
            .await
            .unwrap();
    }

    async fn publication_as(&self, scope: Scope, id: Uuid, row: PublicationRow) {
        self.trusted_seed(
            "INSERT INTO sequent_backend.ballot_publication
                     (id, tenant_id, election_event_id, election_ids, election_id,
                      is_generated, published_at, deleted_at, annotations)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            &[
                &id,
                &scope.tenant,
                &scope.event,
                &row.election_ids,
                &row.election_id,
                &row.is_generated,
                &row.published_at,
                &row.deleted_at,
                &row.annotations,
            ],
        )
        .await;
    }

    async fn style(&self, scope: Scope, publication: Uuid, election: Uuid, area: Uuid) -> Uuid {
        let id = self.id();
        self.style_as(scope, id, [publication, election, area], None)
            .await;
        id
    }

    async fn deleted_style(
        &self,
        scope: Scope,
        publication: Uuid,
        election: Uuid,
        area: Uuid,
    ) -> Uuid {
        let id = self.id();
        self.style_as(scope, id, [publication, election, area], Some(at(20)))
            .await;
        id
    }

    /// `[publication, election, area]` of a ballot style.
    async fn style_as(
        &self,
        scope: Scope,
        id: Uuid,
        [publication, election, area]: [Uuid; 3],
        deleted_at: Option<DateTime<Utc>>,
    ) {
        self.trusted_seed(
            "INSERT INTO sequent_backend.ballot_style
                     (id, tenant_id, election_event_id, election_id, area_id,
                      ballot_publication_id, deleted_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[
                &id,
                &scope.tenant,
                &scope.event,
                &election,
                &area,
                &publication,
                &deleted_at,
            ],
        )
        .await;
    }
}

/// `(is_generated, published_at, deleted_at)` of a publication.
async fn publication_state(
    tx: &Transaction<'_>,
    scope: Scope,
    id: Uuid,
) -> (bool, Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
    let row = tx
        .query_one(
            "SELECT is_generated, published_at, deleted_at
             FROM sequent_backend.ballot_publication
             WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
            &[&scope.tenant, &scope.event, &id],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1), row.get(2))
}

async fn style_deleted_at(tx: &Transaction<'_>, scope: Scope, id: Uuid) -> Option<DateTime<Utc>> {
    scalar(
        tx,
        "SELECT deleted_at FROM sequent_backend.ballot_style
         WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
        &[&scope.tenant, &scope.event, &id],
    )
    .await
}

fn publication_ids(publications: &[BallotPublication]) -> Vec<String> {
    sorted(publications.iter().map(|p| p.id.clone()).collect())
}

fn style_ids(styles: &[BallotStyle]) -> Vec<String> {
    sorted(styles.iter().map(|s| s.id.clone()).collect())
}

// ---------------------------------------------------------------------------
// ballot_publication
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_generation_worker_waits_for_publication_commit_without_blocking_the_task_ledger() {
    let mut producer = connect().await;
    let setup = producer.transaction().await.unwrap();
    let f = Fixture::new(&setup, line!());
    let scope = f.scope().await;
    let first = f.election(scope).await;
    let second = f.election(scope).await;
    let other = f.event_in(scope.tenant).await;
    f.election(other).await;
    setup.commit().await.unwrap();
    let mut worker = connect().await;
    let mut ledger = connect().await;

    for selected in [None, Some(first.to_string())] {
        // A publication already committed before dispatch is a valid control.
        let tx = producer.transaction().await.unwrap();
        let committed = prepare_ballot_publication(
            &tx,
            scope.tenant_id(),
            scope.event_id(),
            selected.clone(),
            "publisher".into(),
        )
        .await
        .unwrap();
        assert_eq!(committed.election_id, selected);
        assert_eq!(
            sorted(committed.election_ids.clone().unwrap()),
            sorted(match &selected {
                Some(id) => vec![id.clone()],
                None => vec![first.to_string(), second.to_string()],
            })
        );
        tx.commit().await.unwrap();
        let tx = worker.transaction().await.unwrap();
        ballot_publication::lock_publication_event(&tx, &scope.tenant_id(), &scope.event_id())
            .await
            .unwrap();
        assert!(ballot_publication::get_ballot_publication_by_id(
            &tx,
            &scope.tenant_id(),
            &scope.event_id(),
            &committed.id,
        )
        .await
        .unwrap()
        .is_some());
        tx.rollback().await.unwrap();

        for commit in [true, false] {
            let pending = producer.transaction().await.unwrap();
            let publication = prepare_ballot_publication(
                &pending,
                scope.tenant_id(),
                scope.event_id(),
                selected.clone(),
                "publisher".into(),
            )
            .await
            .unwrap();

            // The task ledger writes on its own connection before enqueueing.
            // Its event foreign key must remain compatible with the barrier.
            let task_tx = ledger.transaction().await.unwrap();
            task_tx
                .batch_execute("SET LOCAL lock_timeout = '100ms'")
                .await
                .unwrap();
            assert_eq!(task_tx.execute(
                "INSERT INTO sequent_backend.tasks_execution
                 (tenant_id, election_event_id, name, type, execution_status, executed_by_user)
                 VALUES ($1, $2, 'Generate ballots', 'GENERATE_BALLOT_PUBLICATION', 'IN_PROGRESS', 'publisher')",
                &[&scope.tenant, &scope.event],
            ).await.unwrap(), 1);
            task_tx.commit().await.unwrap();

            let reading = worker.transaction().await.unwrap();
            reading
                .batch_execute("SET LOCAL lock_timeout = '100ms'")
                .await
                .unwrap();
            let blocked = ballot_publication::lock_publication_event(
                &reading,
                &scope.tenant_id(),
                &scope.event_id(),
            )
            .await;
            match blocked {
                Ok(()) => {
                    let visible = ballot_publication::get_ballot_publication_by_id(
                        &reading,
                        &scope.tenant_id(),
                        &scope.event_id(),
                        &publication.id,
                    )
                    .await
                    .unwrap()
                    .is_some();
                    panic!("worker passed the producer commit barrier; queued publication visible: {visible}");
                }
                Err(error) => {
                    let code = error
                        .chain()
                        .find_map(|cause| cause.downcast_ref::<tokio_postgres::Error>())
                        .and_then(tokio_postgres::Error::as_db_error)
                        .map(|error| error.code());
                    assert_eq!(code, Some(&SqlState::LOCK_NOT_AVAILABLE), "{error:#}");
                }
            }
            reading.rollback().await.unwrap();
            if commit {
                pending.commit().await.unwrap();
            } else {
                pending.rollback().await.unwrap();
            }

            let reading = worker.transaction().await.unwrap();
            reading
                .batch_execute("SET LOCAL lock_timeout = '100ms'")
                .await
                .unwrap();
            ballot_publication::lock_publication_event(
                &reading,
                &scope.tenant_id(),
                &scope.event_id(),
            )
            .await
            .unwrap();
            let visible = ballot_publication::get_ballot_publication_by_id(
                &reading,
                &scope.tenant_id(),
                &scope.event_id(),
                &publication.id,
            )
            .await
            .unwrap();
            assert_eq!(visible.is_some(), commit);
            reading.rollback().await.unwrap();
        }
    }

    let cleanup = producer.transaction().await.unwrap();
    for table in [
        "tasks_execution",
        "ballot_publication",
        "election",
        "election_event",
    ] {
        cleanup
            .execute(
                &format!("DELETE FROM sequent_backend.{table} WHERE tenant_id = $1"),
                &[&scope.tenant],
            )
            .await
            .unwrap();
    }
    cleanup
        .execute(
            "DELETE FROM sequent_backend.tenant WHERE id = $1",
            &[&scope.tenant],
        )
        .await
        .unwrap();
    cleanup.commit().await.unwrap();
}

#[tokio::test]
async fn lock_publication_event_row_locks_only_the_requested_event() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    f.event_in(a.tenant).await;

    ballot_publication::lock_publication_event(&tx, &a.tenant_id(), &a.event_id())
        .await
        .unwrap();

    // FOR UPDATE stamps the locking transaction into the xmax of each row.
    let locked: Vec<Uuid> = tx
        .query(
            "SELECT id FROM sequent_backend.election_event
             WHERE tenant_id = $1 AND xmax::text = (txid_current() % 4294967296)::text",
            &[&a.tenant],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(locked, vec![a.event]);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn lock_publication_event_fails_when_the_tenant_has_no_such_event() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let b = f.scope().await;

    for (tenant, event) in [(b.tenant, a.event), (a.tenant, f.id())] {
        let error = ballot_publication::lock_publication_event(
            &tx,
            &tenant.to_string(),
            &event.to_string(),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Can't find ballot publication election event"
        );
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn lock_publication_event_rejects_invalid_uuids() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;

    assert_invalid_uuid(
        ballot_publication::lock_publication_event(&tx, BAD_UUID, &a.event_id()).await,
    );
    assert_invalid_uuid(
        ballot_publication::lock_publication_event(&tx, &a.tenant_id(), BAD_UUID).await,
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_ballot_publication_by_id_maps_every_column() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (first, second) = (f.election(a).await, f.election(a).await);
    let id = f.id();
    f.trusted_seed(
        "INSERT INTO sequent_backend.ballot_publication
             (id, tenant_id, election_event_id, labels, annotations, created_at,
              created_by_user_id, is_generated, election_ids, published_at, election_id)
         VALUES ($1, $2, $3, $4, $5, $6, 'admin-user', true, $7, $8, $9)",
        &[
            &id,
            &a.tenant,
            &a.event,
            &json!({"label": 1}),
            &json!({"note": "text"}),
            &at(1),
            &vec![first, second],
            &at(2),
            &first,
        ],
    )
    .await;

    let publication = ballot_publication::get_ballot_publication_by_id(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &id.to_string(),
    )
    .await
    .unwrap();

    assert_eq!(
        publication,
        Some(BallotPublication {
            id: id.to_string(),
            tenant_id: a.tenant_id(),
            election_event_id: a.event_id(),
            labels: Some(json!({"label": 1})),
            annotations: Some(json!({"note": "text"})),
            created_at: Some(local(at(1))),
            deleted_at: None,
            created_by_user_id: Some("admin-user".to_string()),
            is_generated: Some(true),
            election_ids: Some(strings(&[first, second])),
            published_at: Some(local(at(2))),
            election_id: Some(first.to_string()),
        })
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_ballot_publication_by_id_only_finds_publications_of_the_given_tenant_and_event() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let other = f.scope().await;
    // The primary key includes tenant and event, so the same id can recur.
    let id = f.publication(a, published(1)).await;
    f.publication_as(other, id, published(2)).await;
    let get = |scope: Scope, id: Uuid| {
        let tx = &tx;
        async move {
            ballot_publication::get_ballot_publication_by_id(
                tx,
                &scope.tenant_id(),
                &scope.event_id(),
                &id.to_string(),
            )
            .await
            .unwrap()
        }
    };

    assert_eq!(get(a, id).await.unwrap().published_at, Some(local(at(1))));
    assert_eq!(
        get(other, id).await.unwrap().published_at,
        Some(local(at(2)))
    );
    assert_eq!(get(sibling, id).await, None);
    assert_eq!(get(a, f.id()).await, None);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_ballot_publication_by_id_returns_soft_deleted_publications() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let id = f
        .publication(
            a,
            PublicationRow {
                deleted_at: Some(at(3)),
                ..Default::default()
            },
        )
        .await;

    let publication = ballot_publication::get_ballot_publication_by_id(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &id.to_string(),
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(publication.deleted_at, Some(local(at(3))));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_ballot_publication_by_id_rejects_invalid_uuids() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let id = f.publication(a, published(1)).await.to_string();

    assert_invalid_uuid(
        ballot_publication::get_ballot_publication_by_id(&tx, BAD_UUID, &a.event_id(), &id).await,
    );
    assert_invalid_uuid(
        ballot_publication::get_ballot_publication_by_id(&tx, &a.tenant_id(), BAD_UUID, &id).await,
    );
    assert_invalid_uuid(
        ballot_publication::get_ballot_publication_by_id(
            &tx,
            &a.tenant_id(),
            &a.event_id(),
            BAD_UUID,
        )
        .await,
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn update_ballot_publication_status_sets_generation_and_publication_time_of_one_publication()
{
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let target = f.publication(a, PublicationRow::default()).await;
    let neighbour = f.publication(a, PublicationRow::default()).await;

    let updated = ballot_publication::update_ballot_publication_status(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &target.to_string(),
        true,
        Some(local(at(4))),
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(updated.id, target.to_string());
    assert_eq!(updated.is_generated, Some(true));
    assert_eq!(updated.published_at, Some(local(at(4))));
    assert_eq!(
        publication_state(&tx, a, target).await,
        (true, Some(at(4)), None)
    );
    assert_eq!(
        publication_state(&tx, a, neighbour).await,
        (false, None, None)
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn update_ballot_publication_status_leaves_soft_deleted_publications_unchanged() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let deleted = f
        .publication(
            a,
            PublicationRow {
                deleted_at: Some(at(3)),
                ..Default::default()
            },
        )
        .await;

    let updated = ballot_publication::update_ballot_publication_status(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &deleted.to_string(),
        true,
        Some(local(at(4))),
    )
    .await
    .unwrap();

    assert_eq!(updated, None);
    assert_eq!(
        publication_state(&tx, a, deleted).await,
        (false, None, Some(at(3)))
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn update_ballot_publication_status_leaves_other_tenants_publications_unchanged() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let other = f.scope().await;
    let id = f.publication(a, PublicationRow::default()).await;
    f.publication_as(other, id, PublicationRow::default()).await;

    let mismatched = ballot_publication::update_ballot_publication_status(
        &tx,
        &other.tenant_id(),
        &a.event_id(),
        &id.to_string(),
        true,
        Some(local(at(4))),
    )
    .await
    .unwrap();
    ballot_publication::update_ballot_publication_status(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &id.to_string(),
        true,
        Some(local(at(4))),
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(mismatched, None);
    assert_eq!(
        publication_state(&tx, a, id).await,
        (true, Some(at(4)), None)
    );
    assert_eq!(publication_state(&tx, other, id).await, (false, None, None));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn update_ballot_publication_also_updates_soft_deleted_publications() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let deleted = f
        .publication(
            a,
            PublicationRow {
                published_at: Some(at(2)),
                deleted_at: Some(at(3)),
                ..Default::default()
            },
        )
        .await;

    let updated = ballot_publication::update_ballot_publication(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &deleted.to_string(),
        true,
        None,
    )
    .await
    .unwrap()
    .unwrap();

    assert_eq!(updated.is_generated, Some(true));
    assert_eq!(updated.published_at, None);
    assert_eq!(
        publication_state(&tx, a, deleted).await,
        (true, None, Some(at(3)))
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn update_ballot_publication_only_updates_the_publication_of_the_given_scope() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let id = f.publication(a, PublicationRow::default()).await;
    f.publication_as(sibling, id, PublicationRow::default())
        .await;
    let neighbour = f.publication(a, PublicationRow::default()).await;

    let updated = ballot_publication::update_ballot_publication(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &id.to_string(),
        true,
        Some(local(at(5))),
    )
    .await
    .unwrap();
    let missing = ballot_publication::update_ballot_publication(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &f.id().to_string(),
        true,
        None,
    )
    .await
    .unwrap();

    assert_eq!(updated.unwrap().published_at, Some(local(at(5))));
    assert_eq!(missing, None);
    assert_eq!(
        publication_state(&tx, a, id).await,
        (true, Some(at(5)), None)
    );
    assert_eq!(
        publication_state(&tx, sibling, id).await,
        (false, None, None)
    );
    assert_eq!(
        publication_state(&tx, a, neighbour).await,
        (false, None, None)
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_latest_ballot_publication_returns_the_most_recently_published_live_publication() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    f.publication(a, published(1)).await;
    let latest = f.publication(a, published(2)).await;
    f.publication(
        a,
        PublicationRow {
            published_at: Some(at(3)),
            deleted_at: Some(at(4)),
            ..Default::default()
        },
    )
    .await;
    f.publication(sibling, published(5)).await;

    let publication =
        ballot_publication::get_latest_ballot_publication(&tx, &a.tenant_id(), &a.event_id())
            .await
            .unwrap();

    assert_eq!(publication.map(|p| p.id), Some(latest.to_string()));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_latest_ballot_publication_prefers_an_unpublished_draft_over_published_ones() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    f.publication(a, published(2)).await;
    let draft = f.publication(a, PublicationRow::default()).await;

    // `ORDER BY published_at DESC` sorts NULL first in PostgreSQL.
    let publication =
        ballot_publication::get_latest_ballot_publication(&tx, &a.tenant_id(), &a.event_id())
            .await
            .unwrap();

    assert_eq!(publication.map(|p| p.id), Some(draft.to_string()));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_latest_ballot_publication_returns_none_without_live_publications() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    f.publication(
        a,
        PublicationRow {
            published_at: Some(at(1)),
            deleted_at: Some(at(2)),
            ..Default::default()
        },
    )
    .await;

    let publication =
        ballot_publication::get_latest_ballot_publication(&tx, &a.tenant_id(), &a.event_id())
            .await
            .unwrap();

    assert_eq!(publication, None);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_ballot_publication_lists_the_live_publications_of_the_event() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let draft = f.publication(a, PublicationRow::default()).await;
    let live = f.publication(a, published(1)).await;
    f.publication(
        a,
        PublicationRow {
            deleted_at: Some(at(2)),
            ..Default::default()
        },
    )
    .await;
    f.publication(sibling, published(1)).await;

    let publications =
        ballot_publication::get_ballot_publication(&tx, &a.tenant_id(), &a.event_id())
            .await
            .unwrap();

    assert_eq!(publication_ids(&publications), strings(&[draft, live]));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn insert_ballot_publication_writes_an_unpublished_publication() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (first, second) = (f.election(a).await, f.election(a).await);

    let publication = ballot_publication::insert_ballot_publication(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        strings(&[first, second]),
        "admin-user".to_string(),
        Some(second.to_string()),
        None,
    )
    .await
    .unwrap()
    .unwrap();

    let id = Uuid::parse_str(&publication.id).unwrap();
    assert_eq!(
        publication,
        BallotPublication {
            id: id.to_string(),
            tenant_id: a.tenant_id(),
            election_event_id: a.event_id(),
            labels: None,
            annotations: None,
            created_at: Some(local(now(&tx).await)),
            deleted_at: None,
            created_by_user_id: Some("admin-user".to_string()),
            is_generated: Some(false),
            election_ids: Some(strings(&[first, second])),
            published_at: None,
            election_id: Some(second.to_string()),
        }
    );
    let row = tx
        .query_one(
            "SELECT election_ids, election_id, created_by_user_id
             FROM sequent_backend.ballot_publication
             WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
            &[&a.tenant, &a.event, &id],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, Vec<Uuid>>(0), vec![first, second]);
    assert_eq!(row.get::<_, Option<Uuid>>(1), Some(second));
    assert_eq!(row.get::<_, String>(2), "admin-user");
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn insert_ballot_publication_rejects_invalid_election_ids_before_writing() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let election = f.election(a).await.to_string();

    assert_invalid_uuid(
        ballot_publication::insert_ballot_publication(
            &tx,
            &a.tenant_id(),
            &a.event_id(),
            vec![election.clone(), BAD_UUID.to_string()],
            "admin-user".to_string(),
            None,
            None,
        )
        .await,
    );
    assert_invalid_uuid(
        ballot_publication::insert_ballot_publication(
            &tx,
            &a.tenant_id(),
            &a.event_id(),
            vec![election],
            "admin-user".to_string(),
            Some(BAD_UUID.to_string()),
            None,
        )
        .await,
    );

    let count: i64 = scalar(
        &tx,
        "SELECT count(*) FROM sequent_backend.ballot_publication WHERE tenant_id = $1",
        &[&a.tenant],
    )
    .await;
    assert_eq!(count, 0);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_previous_publication_election_returns_the_latest_earlier_publication_of_the_election()
{
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (first, second) = (f.election(a).await, f.election(a).await);
    let only_first = f
        .publication(
            a,
            PublicationRow {
                election_ids: vec![first],
                published_at: Some(at(1)),
                ..Default::default()
            },
        )
        .await;
    let both = f
        .publication(
            a,
            PublicationRow {
                election_ids: vec![first, second],
                published_at: Some(at(2)),
                ..Default::default()
            },
        )
        .await;
    let only_second = f
        .publication(
            a,
            PublicationRow {
                election_ids: vec![second],
                published_at: Some(at(3)),
                ..Default::default()
            },
        )
        .await;
    let previous = |day: u32, election: Uuid| {
        let tx = &tx;
        async move {
            ballot_publication::get_previous_publication_election(
                tx,
                &a.tenant_id(),
                &a.event_id(),
                Some(local(at(day))),
                &election.to_string(),
            )
            .await
            .unwrap()
            .map(|publication| publication.id)
        }
    };

    assert_eq!(previous(4, first).await, Some(both.to_string()));
    assert_eq!(previous(4, second).await, Some(only_second.to_string()));
    assert_eq!(previous(2, first).await, Some(only_first.to_string()));
    assert_eq!(previous(1, first).await, None);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_previous_publication_election_includes_soft_deleted_publications() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let election = f.election(a).await;
    // Publishing soft-deletes every other publication, so the previous one
    // is normally a deleted row.
    let retired = f
        .publication(
            a,
            PublicationRow {
                election_ids: vec![election],
                published_at: Some(at(1)),
                deleted_at: Some(at(2)),
                ..Default::default()
            },
        )
        .await;

    let previous = ballot_publication::get_previous_publication_election(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        Some(local(at(2))),
        &election.to_string(),
    )
    .await
    .unwrap();

    assert_eq!(previous.map(|p| p.id), Some(retired.to_string()));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_previous_publication_election_ignores_drafts_other_events_and_a_missing_time() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let election = f.election(a).await;
    f.election_as(sibling, election, None).await;
    let earlier = f
        .publication(
            a,
            PublicationRow {
                election_ids: vec![election],
                published_at: Some(at(1)),
                ..Default::default()
            },
        )
        .await;
    f.publication(
        a,
        PublicationRow {
            election_ids: vec![election],
            ..Default::default()
        },
    )
    .await;
    f.publication(
        sibling,
        PublicationRow {
            election_ids: vec![election],
            published_at: Some(at(2)),
            ..Default::default()
        },
    )
    .await;
    let previous = |published_at: Option<DateTime<Local>>| {
        let tx = &tx;
        async move {
            ballot_publication::get_previous_publication_election(
                tx,
                &a.tenant_id(),
                &a.event_id(),
                published_at,
                &election.to_string(),
            )
            .await
            .unwrap()
            .map(|publication| publication.id)
        }
    };

    assert_eq!(
        previous(Some(local(at(3)))).await,
        Some(earlier.to_string())
    );
    // `published_at < NULL` matches nothing.
    assert_eq!(previous(None).await, None);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_previous_publication_only_considers_event_wide_publications() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let election = f.election(a).await;
    let event_wide = f.publication(a, published(1)).await;
    f.publication(
        a,
        PublicationRow {
            election_id: Some(election),
            election_ids: vec![election],
            published_at: Some(at(2)),
            ..Default::default()
        },
    )
    .await;
    f.publication(a, PublicationRow::default()).await;
    f.publication(sibling, published(2)).await;

    let previous = ballot_publication::get_previous_publication(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        Some(local(at(3))),
    )
    .await
    .unwrap();

    assert_eq!(previous.map(|p| p.id), Some(event_wide.to_string()));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_previous_publication_returns_none_before_the_first_publication() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    f.publication(a, published(2)).await;
    let previous = |published_at: Option<DateTime<Local>>| {
        let tx = &tx;
        async move {
            ballot_publication::get_previous_publication(
                tx,
                &a.tenant_id(),
                &a.event_id(),
                published_at,
            )
            .await
            .unwrap()
        }
    };

    assert_eq!(previous(Some(local(at(2)))).await, None);
    assert_eq!(previous(None).await, None);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn soft_delete_other_ballot_publications_retires_every_other_live_publication_and_its_styles()
{
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let election = f.election(a).await;
    let area = f.area(a).await;
    let target = f.publication(a, published(3)).await;
    let older = f.publication(a, published(1)).await;
    let draft = f.publication(a, PublicationRow::default()).await;
    let retired = f
        .publication(
            a,
            PublicationRow {
                deleted_at: Some(at(2)),
                ..Default::default()
            },
        )
        .await;
    let target_style = f.style(a, target, election, area).await;
    let older_style = f.style(a, older, election, area).await;
    let retired_style = f.deleted_style(a, retired, election, area).await;
    let sibling_election = f.election(sibling).await;
    let sibling_area = f.area(sibling).await;
    let sibling_publication = f.publication(sibling, published(1)).await;
    let sibling_style = f
        .style(sibling, sibling_publication, sibling_election, sibling_area)
        .await;

    let (publications, styles) = ballot_publication::soft_delete_other_ballot_publications(
        &tx,
        &target.to_string(),
        &a.event_id(),
        &a.tenant_id(),
        None,
    )
    .await
    .unwrap();

    let now = now(&tx).await;
    assert_eq!(sorted(publications), strings(&[older, draft]));
    assert_eq!(styles, strings(&[older_style]));
    assert_eq!(publication_state(&tx, a, target).await.2, None);
    assert_eq!(publication_state(&tx, a, older).await.2, Some(now));
    assert_eq!(publication_state(&tx, a, draft).await.2, Some(now));
    assert_eq!(publication_state(&tx, a, retired).await.2, Some(at(2)));
    assert_eq!(
        publication_state(&tx, sibling, sibling_publication).await.2,
        None
    );
    assert_eq!(style_deleted_at(&tx, a, target_style).await, None);
    assert_eq!(style_deleted_at(&tx, a, older_style).await, Some(now));
    assert_eq!(style_deleted_at(&tx, a, retired_style).await, Some(at(20)));
    assert_eq!(style_deleted_at(&tx, sibling, sibling_style).await, None);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn soft_delete_other_ballot_publications_for_an_election_only_retires_that_elections_rows() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (first, second) = (f.election(a).await, f.election(a).await);
    let area = f.area(a).await;
    let for_election = |election: Uuid, day: u32| PublicationRow {
        election_id: Some(election),
        election_ids: vec![election],
        published_at: Some(at(day)),
        ..Default::default()
    };
    let target = f.publication(a, for_election(first, 3)).await;
    let older_first = f.publication(a, for_election(first, 1)).await;
    let older_second = f.publication(a, for_election(second, 1)).await;
    let event_wide = f.publication(a, published(2)).await;
    let older_first_style = f.style(a, older_first, first, area).await;
    let older_second_style = f.style(a, older_second, second, area).await;
    let event_wide_first_style = f.style(a, event_wide, first, area).await;
    let event_wide_second_style = f.style(a, event_wide, second, area).await;

    let (publications, styles) = ballot_publication::soft_delete_other_ballot_publications(
        &tx,
        &target.to_string(),
        &a.event_id(),
        &a.tenant_id(),
        Some(first.to_string()),
    )
    .await
    .unwrap();

    // The event-wide publication stays live, yet loses its style of the election.
    assert_eq!(publications, strings(&[older_first]));
    assert_eq!(
        sorted(styles),
        strings(&[older_first_style, event_wide_first_style])
    );
    assert_eq!(publication_state(&tx, a, older_second).await.2, None);
    assert_eq!(publication_state(&tx, a, event_wide).await.2, None);
    assert_eq!(style_deleted_at(&tx, a, older_second_style).await, None);
    assert_eq!(
        style_deleted_at(&tx, a, event_wide_second_style).await,
        None
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn soft_delete_other_ballot_publications_rejects_invalid_uuids() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let target = f.publication(a, published(1)).await.to_string();
    let (tenant, event) = (a.tenant_id(), a.event_id());

    for (publication, event, tenant, election) in [
        (BAD_UUID, event.as_str(), tenant.as_str(), None),
        (target.as_str(), BAD_UUID, tenant.as_str(), None),
        (target.as_str(), event.as_str(), BAD_UUID, None),
        (
            target.as_str(),
            event.as_str(),
            tenant.as_str(),
            Some(BAD_UUID),
        ),
    ] {
        assert_invalid_uuid(
            ballot_publication::soft_delete_other_ballot_publications(
                &tx,
                publication,
                event,
                tenant,
                election.map(str::to_string),
            )
            .await,
        );
    }
    tx.rollback().await.unwrap();
}

// ---------------------------------------------------------------------------
// publication_files
// ---------------------------------------------------------------------------

#[tokio::test]
async fn get_publication_annotations_returns_the_annotations_or_none_when_unset() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let annotated = f
        .publication(
            a,
            PublicationRow {
                annotations: Some(json!({FILES_ANNOTATION: "root"})),
                ..Default::default()
            },
        )
        .await;
    let bare = f.publication(a, PublicationRow::default()).await;

    assert_eq!(
        publication_files::get_publication_annotations(&tx, a.tenant, a.event, annotated)
            .await
            .unwrap(),
        Some(json!({FILES_ANNOTATION: "root"}))
    );
    assert_eq!(
        publication_files::get_publication_annotations(&tx, a.tenant, a.event, bare)
            .await
            .unwrap(),
        None
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_publication_annotations_fails_for_a_publication_outside_the_scope() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let publication = f.publication(a, PublicationRow::default()).await;

    for (tenant, event, publication) in [
        (a.tenant, sibling.event, publication),
        (a.tenant, a.event, f.id()),
    ] {
        let error = publication_files::get_publication_annotations(&tx, tenant, event, publication)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "query returned an unexpected number of rows"
        );
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_publication_event_returns_the_id_presentation_and_description_of_the_event() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    tx.execute(
        "UPDATE sequent_backend.election_event
         SET presentation = $2, description = 'Board election', labels = '{\"x\": 1}'
         WHERE id = $1",
        &[&a.event, &json!({"i18n": {"en": {"name": "Board"}}})],
    )
    .await
    .unwrap();

    let event = publication_files::get_publication_event(&tx, a.tenant, a.event)
        .await
        .unwrap();

    assert_eq!(
        event,
        json!({
            "id": a.event_id(),
            "presentation": {"i18n": {"en": {"name": "Board"}}},
            "description": "Board election",
        })
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_publication_event_fails_for_an_event_of_another_tenant() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let other = f.scope().await;

    let error = publication_files::get_publication_event(&tx, other.tenant, a.event)
        .await
        .unwrap_err();

    assert_eq!(
        error.to_string(),
        "query returned an unexpected number of rows"
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_publication_elections_returns_the_elections_listed_by_the_publication() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let listed = f.election(a).await;
    f.election(a).await; // not listed
    f.election_as(sibling, listed, None).await;
    tx.execute(
        "UPDATE sequent_backend.election
         SET presentation = '{\"sort_order\": 1}', description = 'Listed',
             spoil_ballot_option = true, is_consolidated_ballot_encoding = false,
             labels = '{\"l\": 1}', annotations = '{\"a\": 1}', eml = 'not exported',
             external_id = 'listed-post'
         WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
        &[&a.tenant, &a.event, &listed],
    )
    .await
    .unwrap();
    let publication = f
        .publication(
            a,
            PublicationRow {
                election_ids: vec![listed],
                ..Default::default()
            },
        )
        .await;

    let elections =
        publication_files::get_publication_elections(&tx, a.tenant, a.event, publication)
            .await
            .unwrap();

    assert_eq!(elections.len(), 1, "{elections:?}");
    let election = elections[0].as_object().unwrap();
    assert_eq!(
        sorted(election.keys().cloned().collect()),
        vec![
            "annotations",
            "created_at",
            "description",
            "election_event_id",
            "external_id",
            "id",
            "is_consolidated_ballot_encoding",
            "labels",
            "last_updated_at",
            "presentation",
            "spoil_ballot_option",
            "tenant_id",
        ]
    );
    assert_eq!(election["id"], json!(listed.to_string()));
    assert_eq!(election["tenant_id"], json!(a.tenant_id()));
    assert_eq!(election["election_event_id"], json!(a.event_id()));
    assert_eq!(election["presentation"], json!({"sort_order": 1}));
    assert_eq!(election["description"], json!("Listed"));
    assert_eq!(election["spoil_ballot_option"], json!(true));
    assert_eq!(election["is_consolidated_ballot_encoding"], json!(false));
    assert_eq!(election["labels"], json!({"l": 1}));
    assert_eq!(election["annotations"], json!({"a": 1}));
    assert_eq!(election["external_id"], json!("listed-post"));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn stream_publication_styles_streams_every_style_of_the_publication_including_deleted_ones() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    tx.batch_execute("SET LOCAL TimeZone = 'UTC'")
        .await
        .unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let election = f.election(a).await;
    let area = f.area(a).await;
    let publication = f.publication(a, published(1)).await;
    let other_publication = f.publication(a, published(2)).await;
    let live = f.style(a, publication, election, area).await;
    let deleted = f.deleted_style(a, publication, election, area).await;
    f.style(a, other_publication, election, area).await;
    f.election_as(sibling, election, None).await;
    f.area_as(sibling, area).await;
    f.publication_as(sibling, publication, published(1)).await;
    f.style(sibling, publication, election, area).await;
    f.trusted_seed(
        "UPDATE sequent_backend.ballot_style
         SET ballot_eml = '{\"ballot\": 1}', ballot_signature = '\\x0102'::bytea,
             status = 'PUBLISHED', labels = '{\"l\": 1}', annotations = '{\"a\": 1}'
         WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
        &[&a.tenant, &a.event, &live],
    )
    .await;

    let styles: Vec<Value> =
        publication_files::stream_publication_styles(&tx, a.tenant, a.event, publication)
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();

    let mut by_id: Vec<(String, Value)> = styles
        .into_iter()
        .map(|style| (style["id"].as_str().unwrap().to_string(), style))
        .collect();
    by_id.sort_by(|left, right| left.0.cmp(&right.0));
    assert_eq!(
        by_id.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
        strings(&[live, deleted])
    );
    let mut live_style = by_id[0].1.clone();
    let created_at = live_style
        .as_object_mut()
        .unwrap()
        .remove("created_at")
        .unwrap();
    let last_updated_at = live_style
        .as_object_mut()
        .unwrap()
        .remove("last_updated_at")
        .unwrap();
    assert!(created_at.is_string() && last_updated_at.is_string());
    assert_eq!(
        live_style,
        json!({
            "id": live.to_string(),
            "tenant_id": a.tenant_id(),
            "election_event_id": a.event_id(),
            "election_id": election.to_string(),
            "area_id": area.to_string(),
            "annotations": {"a": 1},
            "labels": {"l": 1},
            "ballot_eml": "{\"ballot\": 1}",
            "ballot_signature": "\\x0102",
            "status": "PUBLISHED",
            "deleted_at": null,
        })
    );
    assert_eq!(by_id[1].1["deleted_at"], json!("2026-01-20T12:00:00+00:00"));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_publication_style_page_pages_the_styles_of_the_publication_by_id() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let election = f.election(a).await;
    let area = f.area(a).await;
    let publication = f.publication(a, published(1)).await;
    let other_publication = f.publication(a, published(2)).await;
    let live = f.style(a, publication, election, area).await;
    let deleted = f.deleted_style(a, publication, election, area).await;
    f.style(a, other_publication, election, area).await;
    f.election_as(sibling, election, None).await;
    f.area_as(sibling, area).await;
    f.publication_as(sibling, publication, published(1)).await;
    f.style(sibling, publication, election, area).await;

    let page = |after: Option<Uuid>, limit: i64| {
        let tx = &tx;
        async move {
            publication_files::get_publication_style_page(
                tx,
                a.tenant,
                a.event,
                publication,
                after,
                limit,
            )
            .await
            .unwrap()
        }
    };
    let ids = |page: Vec<(Uuid, Value)>| {
        page.into_iter()
            .map(|(id, style)| {
                assert_eq!(style["id"], json!(id.to_string()));
                id
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(page(None, 10).await), vec![live, deleted]);
    assert_eq!(ids(page(None, 1).await), vec![live]);
    assert_eq!(ids(page(Some(live), 10).await), vec![deleted]);
    assert!(page(Some(deleted), 10).await.is_empty());
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn complete_ballot_publication_files_records_the_root_and_marks_the_publication_generated() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let annotated = f
        .publication(
            a,
            PublicationRow {
                annotations: Some(json!({"kept": {"nested": true}, FILES_ANNOTATION: "old"})),
                ..Default::default()
            },
        )
        .await;
    let bare = f.publication(a, PublicationRow::default()).await;

    for publication in [annotated, bare] {
        assert!(publication_files::complete_ballot_publication_files(
            &tx,
            a.tenant,
            a.event,
            publication,
            FILES_ANNOTATION,
            "new-root",
        )
        .await
        .unwrap());
    }

    let annotations = |id: Uuid| {
        let tx = &tx;
        async move {
            scalar::<Option<Value>>(
                tx,
                "SELECT annotations FROM sequent_backend.ballot_publication
                 WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
                &[&a.tenant, &a.event, &id],
            )
            .await
        }
    };
    assert_eq!(
        annotations(annotated).await,
        Some(json!({"kept": {"nested": true}, FILES_ANNOTATION: "new-root"}))
    );
    assert_eq!(
        annotations(bare).await,
        Some(json!({FILES_ANNOTATION: "new-root"}))
    );
    assert_eq!(publication_state(&tx, a, bare).await, (true, None, None));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn complete_ballot_publication_files_only_completes_a_live_draft_of_the_scope() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let other = f.scope().await;
    let id = f.publication(a, PublicationRow::default()).await;
    f.publication_as(other, id, PublicationRow::default()).await;
    f.publication(a, PublicationRow::default()).await;
    let generated = f
        .publication(
            a,
            PublicationRow {
                is_generated: true,
                ..Default::default()
            },
        )
        .await;
    let public = f.publication(a, published(1)).await;
    let deleted = f
        .publication(
            a,
            PublicationRow {
                deleted_at: Some(at(2)),
                ..Default::default()
            },
        )
        .await;

    for refused in [generated, public, deleted] {
        assert!(!publication_files::complete_ballot_publication_files(
            &tx,
            a.tenant,
            a.event,
            refused,
            FILES_ANNOTATION,
            "root",
        )
        .await
        .unwrap());
    }
    assert!(publication_files::complete_ballot_publication_files(
        &tx,
        a.tenant,
        a.event,
        id,
        FILES_ANNOTATION,
        "root",
    )
    .await
    .unwrap());

    let annotated: Vec<(Uuid, Uuid)> = tx
        .query(
            "SELECT tenant_id, id FROM sequent_backend.ballot_publication
             WHERE annotations IS NOT NULL AND tenant_id = ANY($1)",
            &[&vec![a.tenant, other.tenant]],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1)))
        .collect();
    assert_eq!(annotated, vec![(a.tenant, id)]);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_published_ballot_styles_returns_live_styles_of_published_publications_newest_first() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (first, second, unrequested) = (
        f.election(a).await,
        f.election(a).await,
        f.election(a).await,
    );
    let (voter_area, other_area) = (f.area(a).await, f.area(a).await);
    let older = f.publication(a, served(1)).await;
    let newer = f.publication(a, served(2)).await;
    let ungenerated = f.publication(a, published(5)).await;
    let draft = f.publication(a, PublicationRow::default()).await;
    let retired = f
        .publication(
            a,
            PublicationRow {
                published_at: Some(at(3)),
                deleted_at: Some(at(4)),
                ..Default::default()
            },
        )
        .await;
    let older_first = f.style(a, older, first, voter_area).await;
    f.deleted_style(a, older, second, voter_area).await;
    let newer_second = f.style(a, newer, second, voter_area).await;
    let newer_first = f.style(a, newer, first, voter_area).await;
    f.style(a, newer, first, other_area).await;
    f.style(a, newer, unrequested, voter_area).await;
    f.style(a, ungenerated, first, voter_area).await;
    f.style(a, draft, first, voter_area).await;
    f.style(a, retired, first, voter_area).await;

    let styles = publication_files::get_published_ballot_styles(
        &tx,
        a.tenant,
        a.event,
        voter_area,
        &[first, second],
        FILES_ANNOTATION,
    )
    .await
    .unwrap();

    assert_eq!(
        styles
            .iter()
            .map(|style| (style.id, style.publication_id, style.election_id))
            .collect::<Vec<_>>(),
        vec![
            (newer_first, newer, first),
            (newer_second, newer, second),
            (older_first, older, first),
        ]
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_published_ballot_styles_maps_the_object_root_and_the_live_election_policy() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let election = f.election_with_revotes(a, 3).await;
    let bare_election = f.election(a).await;
    tx.execute(
        "UPDATE sequent_backend.election
         SET status = '{\"voting_status\": \"OPEN\"}', voting_channels = '{\"online\": true}'
         WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3 AND set_config('sequent.trusted_write', 'on', true) = 'on'",
        &[&a.tenant, &a.event, &election],
    )
    .await
    .unwrap();
    let area = f.area(a).await;
    let rooted = f
        .publication(
            a,
            PublicationRow {
                annotations: Some(json!({FILES_ANNOTATION: "tenant-x/root", "other": "y"})),
                ..served(2)
            },
        )
        .await;
    let rootless = f.publication(a, served(1)).await;
    let rooted_style = f.style(a, rooted, election, area).await;
    let rootless_style = f.style(a, rootless, bare_election, area).await;

    let styles = publication_files::get_published_ballot_styles(
        &tx,
        a.tenant,
        a.event,
        area,
        &[election, bare_election],
        FILES_ANNOTATION,
    )
    .await
    .unwrap();

    assert_eq!(
        styles,
        vec![
            PublishedBallotStyle {
                id: rooted_style,
                election_id: election,
                publication_id: rooted,
                root: Some("tenant-x/root".to_string()),
                status: Some(json!({"voting_status": "OPEN"})),
                num_allowed_revotes: Some(3),
                voting_channels: Some(json!({"online": true})),
            },
            PublishedBallotStyle {
                id: rootless_style,
                election_id: bare_election,
                publication_id: rootless,
                root: None,
                status: None,
                num_allowed_revotes: None,
                // An election inserted without channels stores the online-only default.
                voting_channels: Some(json!({
                    "online": true,
                    "kiosk": null,
                    "telephone": null,
                    "paper": null,
                    "early_voting": null,
                })),
            },
        ]
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_published_ballot_styles_never_returns_styles_of_other_tenants_or_events() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let other = f.scope().await;
    let [election, area, publication, style] = [f.id(), f.id(), f.id(), f.id()];
    // Identical ids in three scopes; only the root annotation tells them apart.
    for (scope, root) in [(a, "a"), (sibling, "sibling"), (other, "other")] {
        f.election_as(scope, election, None).await;
        f.area_as(scope, area).await;
        f.publication_as(
            scope,
            publication,
            PublicationRow {
                annotations: Some(json!({FILES_ANNOTATION: root})),
                ..served(1)
            },
        )
        .await;
        f.style_as(scope, style, [publication, election, area], None)
            .await;
    }

    let styles = publication_files::get_published_ballot_styles(
        &tx,
        a.tenant,
        a.event,
        area,
        &[election],
        FILES_ANNOTATION,
    )
    .await
    .unwrap();

    assert_eq!(
        styles
            .iter()
            .map(|style| style.root.clone())
            .collect::<Vec<_>>(),
        vec![Some("a".to_string())]
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_election_event_status_distinguishes_a_missing_event_from_a_missing_status() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let with_status = f.scope().await;
    let without_status = f.event_in(with_status.tenant).await;
    let other = f.scope().await;
    tx.execute(
        "UPDATE sequent_backend.election_event SET status = '{\"voting_status\": \"OPEN\"}'
         WHERE id = $1 AND set_config('sequent.trusted_write', 'on', true) = 'on'",
        &[&with_status.event],
    )
    .await
    .unwrap();
    let status = |tenant: Uuid, event: Uuid| {
        let tx = &tx;
        async move {
            publication_files::get_election_event_status(tx, tenant, event)
                .await
                .unwrap()
        }
    };

    assert_eq!(
        status(with_status.tenant, with_status.event).await,
        Some(Some(json!({"voting_status": "OPEN"})))
    );
    assert_eq!(
        status(without_status.tenant, without_status.event).await,
        Some(None)
    );
    assert_eq!(status(other.tenant, with_status.event).await, None);
    assert_eq!(status(with_status.tenant, f.id()).await, None);
    tx.rollback().await.unwrap();
}

// ---------------------------------------------------------------------------
// ballot_style
// ---------------------------------------------------------------------------

#[tokio::test]
async fn insert_ballot_style_writes_and_returns_the_style() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let election = f.election(a).await;
    let area = f.area(a).await;
    let publication = f.publication(a, PublicationRow::default()).await;
    let id = f.id();

    let style = ballot_style::insert_ballot_style(
        &tx,
        &id.to_string(),
        &a.tenant_id(),
        &a.event_id(),
        &election.to_string(),
        &area.to_string(),
        Some("{\"ballot\": true}".to_string()),
        Some("PENDING".to_string()),
        &publication.to_string(),
    )
    .await
    .unwrap();

    let now = Some(local(now(&tx).await));
    assert_eq!(
        style,
        BallotStyle {
            id: id.to_string(),
            tenant_id: a.tenant_id(),
            election_id: election.to_string(),
            area_id: Some(area.to_string()),
            created_at: now,
            last_updated_at: now,
            labels: None,
            annotations: None,
            ballot_eml: Some("{\"ballot\": true}".to_string()),
            ballot_signature: None,
            status: Some("PENDING".to_string()),
            election_event_id: a.event_id(),
            deleted_at: None,
            ballot_publication_id: publication.to_string(),
        }
    );
    let row = tx
        .query_one(
            "SELECT election_id, area_id, ballot_publication_id, ballot_eml, status
             FROM sequent_backend.ballot_style
             WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
            &[&a.tenant, &a.event, &id],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, Uuid>(0), election);
    assert_eq!(row.get::<_, Uuid>(1), area);
    assert_eq!(row.get::<_, Uuid>(2), publication);
    assert_eq!(row.get::<_, String>(3), "{\"ballot\": true}");
    assert_eq!(row.get::<_, String>(4), "PENDING");
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn insert_ballot_style_reports_a_publication_of_another_event_as_an_opaque_insert_error() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let election = f.election(a).await;
    let area = f.area(a).await;
    let foreign_publication = f.publication(sibling, PublicationRow::default()).await;

    let error = ballot_style::insert_ballot_style(
        &tx,
        &f.id().to_string(),
        &a.tenant_id(),
        &a.event_id(),
        &election.to_string(),
        &area.to_string(),
        None,
        None,
        &foreign_publication.to_string(),
    )
    .await
    .unwrap_err();

    // The foreign key violation is flattened to tokio-postgres' "db error".
    assert_eq!(error.to_string(), "Error inserting row: db error");
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn insert_ballot_style_rejects_invalid_uuids_before_writing() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let election = f.election(a).await.to_string();
    let area = f.area(a).await.to_string();
    let publication = f
        .publication(a, PublicationRow::default())
        .await
        .to_string();
    let id = f.id().to_string();
    let (tenant, event) = (a.tenant_id(), a.event_id());
    let fields = [&id, &tenant, &event, &election, &area, &publication];

    for position in 0..fields.len() {
        let mut values: Vec<&str> = fields.iter().map(|value| value.as_str()).collect();
        values[position] = BAD_UUID;
        assert_invalid_uuid(
            ballot_style::insert_ballot_style(
                &tx, values[0], values[1], values[2], values[3], values[4], None, None, values[5],
            )
            .await,
        );
    }
    let count: i64 = scalar(
        &tx,
        "SELECT count(*) FROM sequent_backend.ballot_style WHERE tenant_id = $1",
        &[&a.tenant],
    )
    .await;
    assert_eq!(count, 0);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_all_ballot_styles_returns_the_live_styles_of_the_area_and_elections() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (requested, unrequested) = (f.election(a).await, f.election(a).await);
    let (area, other_area) = (f.area(a).await, f.area(a).await);
    let publication = f.publication(a, published(1)).await;
    let wanted = f.style(a, publication, requested, area).await;
    f.deleted_style(a, publication, requested, area).await;
    f.style(a, publication, unrequested, area).await;
    f.style(a, publication, requested, other_area).await;

    let styles = ballot_style::get_all_ballot_styles(
        &tx,
        &a.tenant_id(),
        &area.to_string(),
        &strings(&[requested]),
    )
    .await
    .unwrap();

    assert_eq!(style_ids(&styles), strings(&[wanted]));
    assert_eq!(styles[0].area_id, Some(area.to_string()));
    assert_eq!(styles[0].election_id, requested.to_string());
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_all_ballot_styles_never_returns_styles_of_other_tenants() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let other = f.scope().await;
    let [election, area, publication, style] = [f.id(), f.id(), f.id(), f.id()];
    for scope in [a, sibling, other] {
        f.election_as(scope, election, None).await;
        f.area_as(scope, area).await;
        f.publication_as(scope, publication, published(1)).await;
        f.style_as(scope, style, [publication, election, area], None)
            .await;
    }

    let styles = ballot_style::get_all_ballot_styles(
        &tx,
        &a.tenant_id(),
        &area.to_string(),
        &strings(&[election]),
    )
    .await
    .unwrap();

    // Without an event argument, identical ids in another event of the
    // tenant match too.
    let mut scopes: Vec<(String, String)> = styles
        .iter()
        .map(|style| (style.tenant_id.clone(), style.election_event_id.clone()))
        .collect();
    scopes.sort();
    assert_eq!(
        scopes,
        sorted(vec![
            (a.tenant_id(), a.event_id()),
            (a.tenant_id(), sibling.event_id()),
        ])
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_all_ballot_styles_returns_nothing_without_a_matching_style() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let election = f.election(a).await;
    let (area, empty_area) = (f.area(a).await, f.area(a).await);
    let publication = f.publication(a, published(1)).await;
    f.style(a, publication, election, area).await;
    let styles = |area: Uuid, elections: Vec<String>| {
        let tx = &tx;
        async move {
            ballot_style::get_all_ballot_styles(tx, &a.tenant_id(), &area.to_string(), &elections)
                .await
                .unwrap()
        }
    };

    assert!(styles(empty_area, strings(&[election])).await.is_empty());
    assert!(styles(area, vec![]).await.is_empty());
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_all_ballot_styles_rejects_invalid_uuids() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (tenant, area, election) = (a.tenant_id(), f.id().to_string(), f.id().to_string());

    for (tenant, area, election) in [
        (BAD_UUID, area.as_str(), election.as_str()),
        (tenant.as_str(), BAD_UUID, election.as_str()),
        (tenant.as_str(), area.as_str(), BAD_UUID),
    ] {
        assert_invalid_uuid(
            ballot_style::get_all_ballot_styles(&tx, tenant, area, &vec![election.to_string()])
                .await,
        );
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn export_event_ballot_styles_returns_the_live_styles_of_the_event() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let sibling = f.event_in(a.tenant).await;
    let (first, second) = (f.election(a).await, f.election(a).await);
    let area = f.area(a).await;
    let publication = f.publication(a, published(1)).await;
    let first_style = f.style(a, publication, first, area).await;
    let second_style = f.style(a, publication, second, area).await;
    f.deleted_style(a, publication, first, area).await;
    let sibling_election = f.election(sibling).await;
    let sibling_area = f.area(sibling).await;
    let sibling_publication = f.publication(sibling, published(1)).await;
    f.style(sibling, sibling_publication, sibling_election, sibling_area)
        .await;

    let styles = ballot_style::export_event_ballot_styles(&tx, &a.tenant_id(), &a.event_id())
        .await
        .unwrap();

    assert_eq!(style_ids(&styles), strings(&[first_style, second_style]));
    assert!(styles
        .iter()
        .all(|style| style.ballot_publication_id == publication.to_string()));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_ballot_styles_by_elections_returns_live_styles_of_the_requested_elections() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let other = f.scope().await;
    let (requested, unrequested) = (f.election(a).await, f.election(a).await);
    let area = f.area(a).await;
    let publication = f.publication(a, served(1)).await;
    let wanted = f.style(a, publication, requested, area).await;
    f.style(a, publication, unrequested, area).await;
    f.deleted_style(a, publication, requested, area).await;
    f.election_as(other, requested, None).await;
    f.area_as(other, area).await;
    f.publication_as(other, publication, served(1)).await;
    f.style(other, publication, requested, area).await;

    let styles = ballot_style::get_ballot_styles_by_elections(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &strings(&[requested]),
    )
    .await
    .unwrap();

    assert_eq!(style_ids(&styles), strings(&[wanted]));
    assert_invalid_uuid(
        ballot_style::get_ballot_styles_by_elections(
            &tx,
            &a.tenant_id(),
            &a.event_id(),
            &vec![BAD_UUID.to_string()],
        )
        .await,
    );
    tx.rollback().await.unwrap();
}

/// Generating a publication inserts its styles before it is published, so a
/// draft's styles are live too. The tally reads only those of the served
/// publication.
#[tokio::test]
async fn get_ballot_styles_by_elections_leaves_out_unpublished_and_deleted_publications() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let election = f.election(a).await;
    let area = f.area(a).await;
    let live = f.publication(a, served(1)).await;
    let generated_draft = f
        .publication(
            a,
            PublicationRow {
                is_generated: true,
                ..Default::default()
            },
        )
        .await;
    let draft = f.publication(a, PublicationRow::default()).await;
    let deleted = f
        .publication(
            a,
            PublicationRow {
                deleted_at: Some(at(2)),
                ..served(1)
            },
        )
        .await;
    let live_style = f.style(a, live, election, area).await;
    for publication in [generated_draft, draft, deleted] {
        f.style(a, publication, election, area).await;
    }

    let styles = ballot_style::get_ballot_styles_by_elections(
        &tx,
        &a.tenant_id(),
        &a.event_id(),
        &strings(&[election]),
    )
    .await
    .unwrap();

    assert_eq!(style_ids(&styles), strings(&[live_style]));
    tx.rollback().await.unwrap();
}

/// A tally reads its styles page by page, and must see the rows, in the order,
/// that a read of all of them gives.
#[tokio::test]
async fn published_ballot_style_pages_are_the_rows_read_at_once() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (first, second) = (f.election(a).await, f.election(a).await);
    let unrequested = f.election(a).await;
    let live = f.publication(a, served(1)).await;
    let draft = f.publication(a, PublicationRow::default()).await;
    let mut wanted = vec![];
    for _ in 0..7 {
        let area = f.area(a).await;
        wanted.push(f.style(a, live, second, area).await);
        wanted.push(f.style(a, live, first, area).await);
        f.style(a, live, unrequested, area).await;
        f.style(a, draft, first, area).await;
        f.deleted_style(a, live, second, area).await;
    }
    let (tenant, event) = (a.tenant_id(), a.event_id());
    let elections = strings(&[first, second]);
    let at_once = ballot_style::get_ballot_styles_by_elections(&tx, &tenant, &event, &elections)
        .await
        .unwrap();
    assert_eq!(style_ids(&at_once), sorted(strings(&wanted)));

    let every_row = i32::try_from(wanted.len()).unwrap();
    for page_size in [1, 3, every_row, every_row + 1] {
        let mut pages =
            PublishedBallotStylePages::open(&tx, &tenant, &event, &elections, page_size)
                .await
                .unwrap();
        let mut read = vec![];
        while let Some(page) = pages.next_page(&tx).await.unwrap() {
            assert!(!page.is_empty() && page.len() <= page_size as usize);
            read.extend(page);
        }
        assert_eq!(read, at_once, "pages of {page_size}");
        assert_eq!(pages.next_page(&tx).await.unwrap(), None);
    }

    let mut pages = PublishedBallotStylePages::open(&tx, &tenant, &event, &[], 3)
        .await
        .unwrap();
    assert_eq!(pages.next_page(&tx).await.unwrap(), None);
    for (tenant, event, election) in [
        (BAD_UUID, event.as_str(), elections[0].as_str()),
        (tenant.as_str(), BAD_UUID, elections[0].as_str()),
        (tenant.as_str(), event.as_str(), BAD_UUID),
    ] {
        assert_invalid_uuid(
            PublishedBallotStylePages::open(&tx, tenant, event, &[election.to_string()], 3)
                .await
                .map(|_| ()),
        );
    }
    tx.rollback().await.unwrap();
}

/// The port hands over one style at a time, in the same order whatever page it
/// was read with.
#[tokio::test]
async fn a_tally_ceremony_reads_every_published_ballot_style() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let election = f.election(a).await;
    let live = f.publication(a, served(1)).await;
    // More than two pages of the adapter.
    for _ in 0..130 {
        let area = f.area(a).await;
        f.style(a, live, election, area).await;
    }
    let (tenant, event, elections) = (a.tenant_id(), a.event_id(), strings(&[election]));
    let at_once = ballot_style::get_ballot_styles_by_elections(&tx, &tenant, &event, &elections)
        .await
        .unwrap();
    assert_eq!(at_once.len(), 130);

    let reader = PgTallyCreationReader::new(&tx);
    let read: Vec<_> = reader
        .published_ballot_styles(&tenant, &event, &elections)
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(read, at_once);
    assert_invalid_uuid(
        reader
            .published_ballot_styles(&tenant, &event, &[BAD_UUID.to_string()])
            .await
            .map(|_| ()),
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn get_publication_ballot_styles_orders_by_election_and_area_and_honours_the_limit() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let a = f.scope().await;
    let (first, second) = (f.election(a).await, f.election(a).await);
    let (low_area, high_area) = (f.area(a).await, f.area(a).await);
    let publication = f.publication(a, published(1)).await;
    let other_publication = f.publication(a, published(2)).await;
    let second_low = f.style(a, publication, second, low_area).await;
    let first_high = f.deleted_style(a, publication, first, high_area).await;
    let first_low = f.style(a, publication, first, low_area).await;
    f.style(a, other_publication, first, low_area).await;
    let styles = |limit: Option<usize>| {
        let tx = &tx;
        async move {
            ballot_style::get_publication_ballot_styles(
                tx,
                &a.tenant_id(),
                &a.event_id(),
                &publication.to_string(),
                limit,
            )
            .await
            .unwrap()
            .into_iter()
            .map(|style| style.id)
            .collect::<Vec<_>>()
        }
    };

    // Soft-deleted styles are included.
    assert_eq!(
        styles(None).await,
        strings(&[first_low, first_high, second_low])
    );
    assert_eq!(styles(Some(2)).await, strings(&[first_low, first_high]));
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn raw_publication_writes_cannot_forge_publication_authority() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let scope = f.scope().await;
    let publication = f.publication(scope, PublicationRow::default()).await;
    tx.batch_execute("SAVEPOINT untrusted_publication")
        .await
        .unwrap();
    let error = tx
        .execute(
            "UPDATE sequent_backend.ballot_publication SET published_at = NOW() WHERE id = $1",
            &[&publication],
        )
        .await
        .expect_err("an operator cannot forge a publication's completed state");
    assert_eq!(error.code(), Some(&SqlState::INSUFFICIENT_PRIVILEGE));
    tx.batch_execute("ROLLBACK TO SAVEPOINT untrusted_publication")
        .await
        .unwrap();
    assert_eq!(
        publication_state(&tx, scope, publication).await,
        (false, None, None)
    );
    tx.rollback().await.unwrap();
}

async fn authority_write_is_refused(
    tx: &Transaction<'_>,
    statement: &str,
    params: &[&(dyn ToSql + Sync)],
) {
    tx.batch_execute("SAVEPOINT publication_authority_check")
        .await
        .unwrap();
    let error = tx
        .execute(statement, params)
        .await
        .expect_err("raw authority change must be refused");
    assert_eq!(
        error.code(),
        Some(&SqlState::INSUFFICIENT_PRIVILEGE),
        "{error}"
    );
    tx.batch_execute("ROLLBACK TO SAVEPOINT publication_authority_check")
        .await
        .unwrap();
}

#[tokio::test]
async fn published_file_roots_and_scope_cannot_be_removed_replaced_or_restamped() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let scope = f.scope().await;
    let publication = f
        .publication(
            scope,
            PublicationRow {
                published_at: Some(at(4)),
                annotations: Some(json!({FILES_ANNOTATION: "original", "kept": true})),
                ..Default::default()
            },
        )
        .await;
    for change in [
        "published_at = NULL",
        "published_at = NOW()",
        "is_generated = true",
        "annotations = '{}'::jsonb",
        r#"annotations = '{"ballot_files_v1":"replacement"}'::jsonb"#,
        "id = gen_random_uuid()",
        "tenant_id = gen_random_uuid()",
        "election_event_id = gen_random_uuid()",
        "election_id = gen_random_uuid()",
        "election_ids = ARRAY[gen_random_uuid()]",
    ] {
        authority_write_is_refused(
            &tx,
            &format!("UPDATE sequent_backend.ballot_publication SET {change} WHERE id = $1"),
            &[&publication],
        )
        .await;
    }
    tx.execute(r#"UPDATE sequent_backend.ballot_publication SET published_at=published_at, annotations=annotations || '{"unrelated":true}'::jsonb, labels='{"label":true}'::jsonb WHERE id=$1"#, &[&publication]).await.unwrap();
    assert_eq!(
        publication_state(&tx, scope, publication).await,
        (false, Some(at(4)), None)
    );
    let root: String = scalar(&tx, "SELECT annotations->>'ballot_files_v1' FROM sequent_backend.ballot_publication WHERE id=$1", &[&publication]).await;
    assert_eq!(root, "original");
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn generated_style_material_cannot_be_tampered_or_reparented_but_metadata_can_change() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let scope = f.scope().await;
    let election = f.election(scope).await;
    let area = f.area(scope).await;
    let generated = f.publication(scope, PublicationRow::default()).await;
    let draft = f.publication(scope, PublicationRow::default()).await;
    let style = f.style(scope, generated, election, area).await;
    let draft_style = f.style(scope, draft, election, area).await;
    f.trusted_seed(
        "UPDATE sequent_backend.ballot_publication SET is_generated=true WHERE id=$1",
        &[&generated],
    )
    .await;
    for change in [
        "ballot_eml = 'tampered'",
        "ballot_signature = decode('ab','hex')",
        "id = gen_random_uuid()",
        "tenant_id = gen_random_uuid()",
        "election_event_id = gen_random_uuid()",
        "election_id = gen_random_uuid()",
        "area_id = gen_random_uuid()",
    ] {
        authority_write_is_refused(
            &tx,
            &format!("UPDATE sequent_backend.ballot_style SET {change} WHERE id=$1"),
            &[&style],
        )
        .await;
    }
    authority_write_is_refused(
        &tx,
        "UPDATE sequent_backend.ballot_style SET ballot_publication_id=$2 WHERE id=$1",
        &[&style, &draft],
    )
    .await;
    authority_write_is_refused(
        &tx,
        "UPDATE sequent_backend.ballot_style SET ballot_publication_id=$2 WHERE id=$1",
        &[&draft_style, &generated],
    )
    .await;
    authority_write_is_refused(
        &tx,
        "DELETE FROM sequent_backend.ballot_style WHERE id=$1",
        &[&style],
    )
    .await;
    authority_write_is_refused(&tx, "INSERT INTO sequent_backend.ballot_style (id,tenant_id,election_event_id,election_id,area_id,ballot_publication_id) SELECT gen_random_uuid(),tenant_id,election_event_id,election_id,area_id,ballot_publication_id FROM sequent_backend.ballot_style WHERE id=$1", &[&style]).await;
    tx.execute(r#"UPDATE sequent_backend.ballot_style SET ballot_eml=ballot_eml, labels='{"label":true}'::jsonb, annotations='{"other":true}'::jsonb, deleted_at=deleted_at WHERE id=$1"#, &[&style]).await.unwrap();
    tx.execute(
        "UPDATE sequent_backend.ballot_style SET ballot_eml='draft edited' WHERE id=$1",
        &[&draft_style],
    )
    .await
    .unwrap();
    let eml: String = scalar(
        &tx,
        "SELECT ballot_eml FROM sequent_backend.ballot_style WHERE id=$1",
        &[&draft_style],
    )
    .await;
    assert_eq!(eml, "draft edited");
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn protected_styles_cannot_be_tombstoned_or_resurrected_through_raw_writes() {
    let mut client = connect().await;
    let tx = client.transaction().await.unwrap();
    let f = Fixture::new(&tx, line!());
    let scope = f.scope().await;
    let election = f.election(scope).await;
    let area = f.area(scope).await;
    for protection in 0..3 {
        let protected = match protection {
            0 => PublicationRow::default(),
            1 => published(4),
            _ => PublicationRow {
                annotations: Some(json!({FILES_ANNOTATION: "root"})),
                ..Default::default()
            },
        };
        let publication = f.publication(scope, protected).await;
        if protection == 0 {
            f.trusted_seed(
                "UPDATE sequent_backend.ballot_publication SET is_generated=true WHERE id=$1",
                &[&publication],
            )
            .await;
        }
        let live = f.style(scope, publication, election, area).await;
        let retired = f.deleted_style(scope, publication, election, area).await;
        authority_write_is_refused(
            &tx,
            "UPDATE sequent_backend.ballot_style SET deleted_at=NOW() WHERE id=$1",
            &[&live],
        )
        .await;
        authority_write_is_refused(
            &tx,
            "UPDATE sequent_backend.ballot_style SET deleted_at=NULL WHERE id=$1",
            &[&retired],
        )
        .await;
        assert_eq!(style_deleted_at(&tx, scope, live).await, None);
        assert_eq!(style_deleted_at(&tx, scope, retired).await, Some(at(20)));
        tx.execute("UPDATE sequent_backend.ballot_style SET deleted_at=deleted_at, labels='{}'::jsonb WHERE id=$1", &[&live]).await.unwrap();
    }
    // Draft availability remains editable before any material is protected.
    let draft = f.publication(scope, PublicationRow::default()).await;
    let style = f.style(scope, draft, election, area).await;
    tx.execute(
        "UPDATE sequent_backend.ballot_style SET deleted_at=NOW() WHERE id=$1",
        &[&style],
    )
    .await
    .unwrap();
    assert_eq!(
        style_deleted_at(&tx, scope, style).await,
        Some(now(&tx).await)
    );
    tx.execute(
        "UPDATE sequent_backend.ballot_style SET deleted_at=NULL WHERE id=$1",
        &[&style],
    )
    .await
    .unwrap();
    assert_eq!(style_deleted_at(&tx, scope, style).await, None);
    tx.rollback().await.unwrap();
}
