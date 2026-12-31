// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The contest, area contest and candidate results adapters under
//! `postgres::results_*` against the migrated schema.

#[path = "support/schema.rs"]
mod schema;

use chrono::{DateTime, Local, Utc};
use deadpool_postgres::Transaction;
use ordered_float::NotNan;
use sequent_core::types::results::{
    ResultDocuments, ResultsAreaContest, ResultsAreaContestCandidate, ResultsContest,
    ResultsContestCandidate,
};
use serde_json::{json, Value};
use std::{collections::HashMap, io::Write};
use tempfile::NamedTempFile;
use tokio_postgres::types::WasNull;
use uuid::Uuid;
use windmill::postgres::results_area_contest::{
    get_event_results_area_contest, get_results_area_contest, get_results_area_contest_ids,
    insert_many_results_area_contests, insert_results_area_contests,
    update_results_area_contest_documents, update_results_area_contest_documents_by_id,
    RESULTS_DOCUMENTS_BATCH_ROWS,
};
use windmill::postgres::results_area_contest_candidate::{
    get_event_results_area_contest_candidates, get_results_area_contest_candidates,
    insert_many_results_area_contest_candidates, insert_results_area_contest_candidates,
};
use windmill::postgres::results_contest::{
    get_event_results_contest, get_results_contest, get_results_contest_ids,
    insert_many_results_contests, insert_results_contests, update_results_contest_documents,
    update_results_contest_documents_by_id,
};
use windmill::postgres::results_contest_candidate::{
    get_event_results_contest_candidates, insert_many_results_contest_candidates,
    insert_results_contest_candidates,
};
use windmill::services::export::export_tally::{
    export_results_area_contest, export_results_area_contest_candidate, export_results_contest,
    export_results_contest_candidate,
};
use windmill::services::import::import_tally::process_tally_file;

const TENANT: &str = "10000000-0000-4000-8000-000000000001";
const OTHER_TENANT: &str = "10000000-0000-4000-8000-000000000002";
const EVENT: &str = "20000000-0000-4000-8000-000000000001";
const OTHER_EVENT: &str = "20000000-0000-4000-8000-000000000002";
const ELECTION: &str = "30000000-0000-4000-8000-000000000001";
const OTHER_ELECTION: &str = "30000000-0000-4000-8000-000000000002";
// Both contests belong to ELECTION, both candidates to CONTEST.
const CONTEST: &str = "40000000-0000-4000-8000-000000000001";
const OTHER_CONTEST: &str = "40000000-0000-4000-8000-000000000002";
const AREA: &str = "50000000-0000-4000-8000-000000000001";
const OTHER_AREA: &str = "50000000-0000-4000-8000-000000000002";
const CANDIDATE: &str = "60000000-0000-4000-8000-000000000001";
const OTHER_CANDIDATE: &str = "60000000-0000-4000-8000-000000000002";
const RESULTS: &str = "70000000-0000-4000-8000-000000000001";
const OTHER_RESULTS: &str = "70000000-0000-4000-8000-000000000002";
const ROW_1: &str = "90000000-0000-4000-8000-000000000001";
const ROW_2: &str = "90000000-0000-4000-8000-000000000002";
const ROW_3: &str = "90000000-0000-4000-8000-000000000003";
const ROW_4: &str = "90000000-0000-4000-8000-000000000004";
const ROW_5: &str = "90000000-0000-4000-8000-000000000005";
const ROW_6: &str = "90000000-0000-4000-8000-000000000006";
const ROW_7: &str = "90000000-0000-4000-8000-000000000007";

fn uuid(id: &str) -> Uuid {
    Uuid::parse_str(id).unwrap()
}

fn at(timestamp: &str) -> DateTime<Utc> {
    timestamp.parse().unwrap()
}

fn local(timestamp: &str) -> DateTime<Local> {
    at(timestamp).with_timezone(&Local)
}

fn pct(value: f64) -> Option<NotNan<f64>> {
    Some(NotNan::new(value).unwrap())
}

fn documents() -> ResultDocuments {
    ResultDocuments {
        json: Some("results.json".to_string()),
        pdf: Some("results.pdf".to_string()),
        ..ResultDocuments::default()
    }
}

fn is_null_column_error(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<WasNull>())
}

/// Whether reading back a stored row failed on a column's value.
fn is_unreadable_row_error(error: &anyhow::Error, row_type: &str) -> bool {
    error.to_string().starts_with(&format!(
        "Error converting row to {row_type}: error deserializing column"
    ))
}

/// The transaction's timestamp, which column defaults record.
async fn now(tx: &Transaction<'_>) -> DateTime<Local> {
    tx.query_one("SELECT now()", &[]).await.unwrap().get(0)
}

async fn count(tx: &Transaction<'_>, table: &str) -> i64 {
    tx.query_one(
        &format!("SELECT count(*) FROM sequent_backend.{table}"),
        &[],
    )
    .await
    .unwrap()
    .get(0)
}

/// Every row id of `table` with its documents, by id.
async fn documents_by_row(tx: &Transaction<'_>, table: &str) -> Vec<(String, Option<Value>)> {
    tx.query(
        &format!("SELECT id::text, documents FROM sequent_backend.{table} ORDER BY id"),
        &[],
    )
    .await
    .unwrap()
    .iter()
    .map(|row| (row.get(0), row.get(1)))
    .collect()
}

/// The stored rows of `table` in `results`, as JSON restricted to the columns
/// `expected` names, ordered by contest, area and candidate.
async fn assert_stored(tx: &Transaction<'_>, table: &str, results: &str, expected: Vec<Value>) {
    let rows: Vec<Value> = tx
        .query(
            &format!(
                "SELECT to_jsonb(r) FROM sequent_backend.{table} r
                 WHERE results_event_id = $1 ORDER BY to_jsonb(r) ->> 'contest_id',
                       to_jsonb(r) ->> 'area_id', to_jsonb(r) ->> 'candidate_id'"
            ),
            &[&uuid(results)],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let restricted: Vec<Value> = rows
        .iter()
        .zip(&expected)
        .map(|(row, expected)| {
            expected
                .as_object()
                .unwrap()
                .keys()
                .map(|column| {
                    let value = row.get(column).cloned();
                    (column.clone(), value.unwrap_or(json!("<no such column>")))
                })
                .collect()
        })
        .collect();
    assert_eq!(rows.len(), expected.len(), "{rows:#?}");
    assert_eq!(restricted, expected);
}

async fn tenant(tx: &Transaction<'_>, id: &str) {
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&uuid(id), &format!("tenant-{id}")],
    )
    .await
    .unwrap();
}

async fn election_event(tx: &Transaction<'_>, tenant: &str, id: &str) {
    tx.execute(
        "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol)
         VALUES ($1, $2, 'RSA256')",
        &[&uuid(id), &uuid(tenant)],
    )
    .await
    .unwrap();
}

/// The elections, contests, areas, candidates and results events the
/// constants name, in the given tenant and election event.
async fn world(tx: &Transaction<'_>, tenant: &str, event: &str) {
    let (tenant, event) = (uuid(tenant), uuid(event));
    for id in [ELECTION, OTHER_ELECTION] {
        tx.execute(
            "INSERT INTO sequent_backend.election (id, tenant_id, election_event_id)
             VALUES ($1, $2, $3)",
            &[&uuid(id), &tenant, &event],
        )
        .await
        .unwrap();
    }
    for id in [CONTEST, OTHER_CONTEST] {
        tx.execute(
            "INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
             VALUES ($1, $2, $3, $4)",
            &[&uuid(id), &tenant, &event, &uuid(ELECTION)],
        )
        .await
        .unwrap();
    }
    for id in [AREA, OTHER_AREA] {
        tx.execute(
            "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id)
             VALUES ($1, $2, $3)",
            &[&uuid(id), &tenant, &event],
        )
        .await
        .unwrap();
    }
    for id in [CANDIDATE, OTHER_CANDIDATE] {
        tx.execute(
            "INSERT INTO sequent_backend.candidate (id, tenant_id, election_event_id, contest_id)
             VALUES ($1, $2, $3, $4)",
            &[&uuid(id), &tenant, &event, &uuid(CONTEST)],
        )
        .await
        .unwrap();
    }
    for id in [RESULTS, OTHER_RESULTS] {
        tx.execute(
            "INSERT INTO sequent_backend.results_event (id, tenant_id, election_event_id)
             VALUES ($1, $2, $3)",
            &[&uuid(id), &tenant, &event],
        )
        .await
        .unwrap();
    }
}

/// TENANT's EVENT, which every test builds first.
async fn home(tx: &Transaction<'_>) {
    tenant(tx, TENANT).await;
    election_event(tx, TENANT, EVENT).await;
    world(tx, TENANT, EVENT).await;
}

/// The same identifiers in TENANT's OTHER_EVENT.
async fn away(tx: &Transaction<'_>) {
    election_event(tx, TENANT, OTHER_EVENT).await;
    world(tx, TENANT, OTHER_EVENT).await;
}

/// The same identifiers recorded under OTHER_TENANT for EVENT.
async fn stranger(tx: &Transaction<'_>) {
    tenant(tx, OTHER_TENANT).await;
    world(tx, OTHER_TENANT, EVENT).await;
}

/// A stored result row; each table takes the columns it has, with every
/// percentage the adapters require set to zero.
#[derive(Clone, Copy)]
struct Stored {
    id: &'static str,
    tenant: &'static str,
    event: &'static str,
    results: &'static str,
    election: &'static str,
    contest: &'static str,
    area: &'static str,
    candidate: &'static str,
    created_at: &'static str,
}

const STORED: Stored = Stored {
    id: ROW_1,
    tenant: TENANT,
    event: EVENT,
    results: RESULTS,
    election: ELECTION,
    contest: CONTEST,
    area: AREA,
    candidate: CANDIDATE,
    created_at: "2026-01-01T00:00:00Z",
};

async fn store_contest_result(tx: &Transaction<'_>, row: Stored) {
    tx.execute(
        "INSERT INTO sequent_backend.results_contest (
             id, tenant_id, election_event_id, results_event_id, election_id,
             contest_id, created_at, total_votes_percent, total_auditable_votes_percent,
             total_valid_votes_percent, total_invalid_votes_percent,
             explicit_invalid_votes_percent, implicit_invalid_votes_percent
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, 0, 0, 0, 0, 0, 0)",
        &[
            &uuid(row.id),
            &uuid(row.tenant),
            &uuid(row.event),
            &uuid(row.results),
            &uuid(row.election),
            &uuid(row.contest),
            &at(row.created_at),
        ],
    )
    .await
    .unwrap();
}

async fn store_area_contest_result(tx: &Transaction<'_>, row: Stored) {
    tx.execute(
        "INSERT INTO sequent_backend.results_area_contest (
             id, tenant_id, election_event_id, results_event_id, election_id,
             contest_id, area_id, created_at, total_votes_percent,
             total_auditable_votes_percent, total_valid_votes_percent,
             total_invalid_votes_percent, explicit_invalid_votes_percent,
             implicit_invalid_votes_percent
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 0, 0, 0, 0, 0, 0)",
        &[
            &uuid(row.id),
            &uuid(row.tenant),
            &uuid(row.event),
            &uuid(row.results),
            &uuid(row.election),
            &uuid(row.contest),
            &uuid(row.area),
            &at(row.created_at),
        ],
    )
    .await
    .unwrap();
}

async fn store_candidate_result(tx: &Transaction<'_>, row: Stored) {
    tx.execute(
        "INSERT INTO sequent_backend.results_contest_candidate (
             id, tenant_id, election_event_id, results_event_id, election_id,
             contest_id, candidate_id, created_at, cast_votes_percent
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 0)",
        &[
            &uuid(row.id),
            &uuid(row.tenant),
            &uuid(row.event),
            &uuid(row.results),
            &uuid(row.election),
            &uuid(row.contest),
            &uuid(row.candidate),
            &at(row.created_at),
        ],
    )
    .await
    .unwrap();
}

async fn store_area_candidate_result(tx: &Transaction<'_>, row: Stored) {
    tx.execute(
        "INSERT INTO sequent_backend.results_area_contest_candidate (
             id, tenant_id, election_event_id, results_event_id, election_id,
             contest_id, area_id, candidate_id, created_at, cast_votes_percent
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 0)",
        &[
            &uuid(row.id),
            &uuid(row.tenant),
            &uuid(row.event),
            &uuid(row.results),
            &uuid(row.election),
            &uuid(row.contest),
            &uuid(row.area),
            &uuid(row.candidate),
            &at(row.created_at),
        ],
    )
    .await
    .unwrap();
}

/// A tally's contest result; every count and percentage differs so a
/// swapped column shows. The tenant, event, results event and row id are
/// placeholders the `insert_results_*` adapters replace.
fn contest_result(contest: &str) -> ResultsContest {
    ResultsContest {
        id: "ignored".to_string(),
        tenant_id: "ignored".to_string(),
        election_event_id: "ignored".to_string(),
        election_id: ELECTION.to_string(),
        contest_id: contest.to_string(),
        results_event_id: "ignored".to_string(),
        elegible_census: Some(200),
        total_valid_votes: Some(75),
        explicit_invalid_votes: Some(12),
        implicit_invalid_votes: Some(13),
        total_blank_votes: Some(19),
        explicit_blank_votes: Some(16),
        implicit_blank_votes: Some(3),
        voting_type: Some("online".to_string()),
        counting_algorithm: Some("plurality-at-large".to_string()),
        name: Some("Mayor".to_string()),
        created_at: None,
        last_updated_at: None,
        labels: Some(json!({"origin": "tally"})),
        annotations: Some(json!({"extended_metrics": {"under_votes": 2}})),
        total_invalid_votes: Some(25),
        total_invalid_votes_percent: pct(0.25),
        total_valid_votes_percent: pct(0.75),
        explicit_invalid_votes_percent: pct(0.125),
        implicit_invalid_votes_percent: pct(0.0625),
        total_blank_votes_percent: pct(0.1875),
        explicit_blank_votes_percent: pct(0.15625),
        implicit_blank_votes_percent: pct(0.03125),
        total_votes: Some(100),
        total_votes_percent: pct(0.5),
        documents: Some(documents()),
        total_auditable_votes: Some(87),
        total_auditable_votes_percent: pct(0.4375),
    }
}

fn area_contest_result(area: &str) -> ResultsAreaContest {
    ResultsAreaContest {
        id: "ignored".to_string(),
        tenant_id: "ignored".to_string(),
        election_event_id: "ignored".to_string(),
        election_id: ELECTION.to_string(),
        contest_id: CONTEST.to_string(),
        area_id: area.to_string(),
        results_event_id: "ignored".to_string(),
        elegible_census: Some(200),
        total_valid_votes: Some(75),
        explicit_invalid_votes: Some(12),
        implicit_invalid_votes: Some(13),
        total_blank_votes: Some(19),
        explicit_blank_votes: Some(16),
        implicit_blank_votes: Some(3),
        created_at: None,
        last_updated_at: None,
        labels: Some(json!({"origin": "tally"})),
        annotations: Some(json!({"extended_metrics": {"under_votes": 2}})),
        total_valid_votes_percent: pct(0.75),
        total_invalid_votes: Some(25),
        total_invalid_votes_percent: pct(0.25),
        explicit_invalid_votes_percent: pct(0.125),
        implicit_invalid_votes_percent: pct(0.0625),
        total_blank_votes_percent: pct(0.1875),
        explicit_blank_votes_percent: pct(0.15625),
        implicit_blank_votes_percent: pct(0.03125),
        total_votes: Some(100),
        total_votes_percent: pct(0.5),
        documents: Some(documents()),
        total_auditable_votes: Some(87),
        total_auditable_votes_percent: pct(0.4375),
    }
}

fn candidate_result(candidate: &str) -> ResultsContestCandidate {
    ResultsContestCandidate {
        id: "ignored".to_string(),
        tenant_id: "ignored".to_string(),
        election_event_id: "ignored".to_string(),
        election_id: ELECTION.to_string(),
        contest_id: CONTEST.to_string(),
        candidate_id: candidate.to_string(),
        results_event_id: "ignored".to_string(),
        cast_votes: Some(42),
        winning_position: Some(1),
        points: Some(7),
        created_at: None,
        last_updated_at: None,
        labels: Some(json!({"origin": "tally"})),
        annotations: Some(json!({"tie": false})),
        cast_votes_percent: pct(0.625),
        documents: Some(documents()),
    }
}

fn area_candidate_result(area: &str) -> ResultsAreaContestCandidate {
    ResultsAreaContestCandidate {
        id: "ignored".to_string(),
        tenant_id: "ignored".to_string(),
        election_event_id: "ignored".to_string(),
        election_id: ELECTION.to_string(),
        contest_id: CONTEST.to_string(),
        area_id: area.to_string(),
        candidate_id: CANDIDATE.to_string(),
        results_event_id: "ignored".to_string(),
        cast_votes: Some(42),
        winning_position: Some(1),
        points: Some(7),
        created_at: None,
        last_updated_at: None,
        labels: Some(json!({"origin": "tally"})),
        annotations: Some(json!({"tie": false})),
        cast_votes_percent: pct(0.625),
        documents: Some(documents()),
    }
}

#[tokio::test]
async fn inserted_contest_results_are_stored_under_the_given_results_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let written = insert_results_contests(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![contest_result(CONTEST), contest_result(OTHER_CONTEST)],
    )
    .await
    .unwrap();
    assert_eq!(written, 2);

    let mut inserted = get_event_results_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    inserted.sort_by(|a, b| a.contest_id.cmp(&b.contest_id));
    let now = now(&transaction).await;
    let expected: Vec<ResultsContest> = inserted
        .iter()
        .zip([CONTEST, OTHER_CONTEST])
        .map(|(inserted, contest)| ResultsContest {
            id: inserted.id.clone(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            results_event_id: RESULTS.to_string(),
            created_at: Some(now),
            last_updated_at: Some(now),
            labels: None,
            documents: None,
            ..contest_result(contest)
        })
        .collect();
    assert_eq!(inserted, expected);
    let stored = |contest: &str| {
        json!({
            "tenant_id": TENANT,
            "election_event_id": EVENT,
            "results_event_id": RESULTS,
            "election_id": ELECTION,
            "contest_id": contest,
            "total_votes": 100,
            "total_votes_percent": 0.5,
            "total_auditable_votes": 87,
            "explicit_blank_votes_percent": 0.15625,
            "counting_algorithm": "plurality-at-large",
            "annotations": {"extended_metrics": {"under_votes": 2}},
            "labels": null,
            "documents": null,
        })
    };
    assert_stored(
        &transaction,
        "results_contest",
        RESULTS,
        vec![stored(CONTEST), stored(OTHER_CONTEST)],
    )
    .await;
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn empty_contest_result_batches_are_accepted_without_a_query() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let inserted =
        insert_results_contests(&transaction, "tenant-1", "event-1", "results-1", vec![])
            .await
            .unwrap();
    let copied = insert_many_results_contests(&transaction, vec![])
        .await
        .unwrap();
    assert_eq!((inserted, copied), (0, 0));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_contest_result_with_an_invalid_election_id_is_not_inserted() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = insert_results_contests(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![
            contest_result(CONTEST),
            ResultsContest {
                election_id: "election-1".to_string(),
                ..contest_result(OTHER_CONTEST)
            },
        ],
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(error.starts_with("invalid UUID 'election-1'"), "{error}");
    assert_eq!(count(&transaction, "results_contest").await, 0);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_contest_result_without_percentages_is_stored_but_cannot_be_read_back() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let without_percentages = ResultsContest {
        total_invalid_votes_percent: None,
        total_valid_votes_percent: None,
        explicit_invalid_votes_percent: None,
        implicit_invalid_votes_percent: None,
        total_blank_votes_percent: None,
        explicit_blank_votes_percent: None,
        implicit_blank_votes_percent: None,
        total_votes_percent: None,
        total_auditable_votes_percent: None,
        ..contest_result(CONTEST)
    };

    let inserted = insert_results_contests(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![without_percentages],
    )
    .await
    .unwrap();
    assert_eq!(inserted, 1);

    let error = get_event_results_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap_err();
    assert!(
        is_unreadable_row_error(&error, "ResultsContest"),
        "{error:?}"
    );
    assert_eq!(count(&transaction, "results_contest").await, 1);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn contest_result_documents_are_replaced_on_the_matching_row_only() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_contest_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            results: OTHER_RESULTS,
            ..STORED
        },
        Stored {
            id: ROW_3,
            contest: OTHER_CONTEST,
            ..STORED
        },
        Stored {
            id: ROW_4,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_5,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_contest_result(&transaction, row).await;
    }

    update_results_contest_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        CONTEST,
        &documents(),
    )
    .await
    .unwrap();
    let replaced = serde_json::to_value(documents()).unwrap();
    assert_eq!(
        documents_by_row(&transaction, "results_contest").await,
        [
            (ROW_1.to_string(), Some(replaced)),
            (ROW_2.to_string(), None),
            (ROW_3.to_string(), None),
            (ROW_4.to_string(), None),
            (ROW_5.to_string(), None),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn replacing_the_documents_of_a_missing_contest_result_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = update_results_contest_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        CONTEST,
        &documents(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), "Rows not found in table results_contest");
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn replacing_the_documents_of_a_repeated_contest_result_updates_every_copy_and_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_contest_result(&transaction, STORED).await;
    store_contest_result(
        &transaction,
        Stored {
            id: ROW_2,
            ..STORED
        },
    )
    .await;

    let error = update_results_contest_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        CONTEST,
        &documents(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Too many affected rows in table results_contest: 2"
    );
    let replaced = Some(serde_json::to_value(documents()).unwrap());
    assert_eq!(
        documents_by_row(&transaction, "results_contest").await,
        [
            (ROW_1.to_string(), replaced.clone()),
            (ROW_2.to_string(), replaced),
        ]
    );
    transaction.rollback().await.unwrap();
}

/// ROW_1 and ROW_2 share CONTEST in RESULTS; the other rows are of another
/// contest, results event, election event and tenant.
async fn store_contest_results_around_one_results_event(tx: &Transaction<'_>) {
    home(tx).await;
    away(tx).await;
    stranger(tx).await;
    for row in [
        STORED,
        Stored {
            id: ROW_2,
            ..STORED
        },
        Stored {
            id: ROW_3,
            contest: OTHER_CONTEST,
            ..STORED
        },
        Stored {
            id: ROW_4,
            results: OTHER_RESULTS,
            ..STORED
        },
        Stored {
            id: ROW_5,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_6,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_contest_result(tx, row).await;
    }
}

#[tokio::test]
async fn contest_result_ids_are_those_of_one_results_event_by_contest() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    store_contest_results_around_one_results_event(&transaction).await;

    let mut ids = get_results_contest_ids(&transaction, TENANT, EVENT, RESULTS)
        .await
        .unwrap();

    ids.values_mut().for_each(|rows| rows.sort());
    let key = |contest: &str| (uuid(TENANT), uuid(EVENT), uuid(ELECTION), uuid(contest));
    assert_eq!(
        ids,
        HashMap::from([
            (key(CONTEST), vec![uuid(ROW_1), uuid(ROW_2)]),
            (key(OTHER_CONTEST), vec![uuid(ROW_3)]),
        ])
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn contest_result_documents_are_set_on_the_given_rows_only() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    store_contest_results_around_one_results_event(&transaction).await;
    let html = ResultDocuments {
        html: Some("contest.html".to_string()),
        ..ResultDocuments::default()
    };

    update_results_contest_documents_by_id(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        &[(uuid(ROW_3), &html), (uuid(ROW_1), &documents())],
    )
    .await
    .unwrap();

    let stored = |documents: &ResultDocuments| Some(serde_json::to_value(documents).unwrap());
    assert_eq!(
        documents_by_row(&transaction, "results_contest").await,
        [
            (ROW_1.to_string(), stored(&documents())),
            (ROW_2.to_string(), None),
            (ROW_3.to_string(), stored(&html)),
            (ROW_4.to_string(), None),
            (ROW_5.to_string(), None),
            (ROW_6.to_string(), None),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn setting_documents_on_a_contest_result_outside_the_results_event_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    store_contest_results_around_one_results_event(&transaction).await;

    for outside in [ROW_4, ROW_5, ROW_6] {
        let error = update_results_contest_documents_by_id(
            &transaction,
            TENANT,
            EVENT,
            RESULTS,
            &[(uuid(ROW_1), &documents()), (uuid(outside), &documents())],
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Updated 1 rows in table results_contest instead of 2",
            "{outside}"
        );
    }
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn one_contest_result_is_read_by_its_election_and_contest() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_contest_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            contest: OTHER_CONTEST,
            ..STORED
        },
        Stored {
            id: ROW_3,
            election: OTHER_ELECTION,
            ..STORED
        },
    ] {
        store_contest_result(&transaction, row).await;
    }

    let result = get_results_contest(&transaction, TENANT, EVENT, ELECTION, CONTEST)
        .await
        .unwrap();
    assert_eq!(
        [
            result.id.as_str(),
            result.tenant_id.as_str(),
            result.election_event_id.as_str(),
            result.election_id.as_str(),
            result.contest_id.as_str(),
            result.results_event_id.as_str(),
        ],
        [ROW_1, TENANT, EVENT, ELECTION, CONTEST, RESULTS]
    );
    assert_eq!(result.created_at, Some(local(STORED.created_at)));
    assert_eq!(result.total_votes_percent, pct(0.0));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn reading_one_contest_result_ignores_other_events_and_tenants() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_contest_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_3,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_contest_result(&transaction, row).await;
    }

    let result = get_results_contest(&transaction, TENANT, EVENT, ELECTION, CONTEST)
        .await
        .unwrap();
    assert_eq!(result.id, ROW_1);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_contest_result_missing_from_the_tenant_and_event_is_not_found() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    for row in [
        Stored {
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_2,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_contest_result(&transaction, row).await;
    }

    let error = get_results_contest(&transaction, TENANT, EVENT, ELECTION, CONTEST)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "No results contest found with the provided data"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_contest_with_results_in_several_results_events_cannot_be_read_as_one() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_contest_result(&transaction, STORED).await;
    store_contest_result(
        &transaction,
        Stored {
            id: ROW_2,
            results: OTHER_RESULTS,
            ..STORED
        },
    )
    .await;

    let error = get_results_contest(&transaction, TENANT, EVENT, ELECTION, CONTEST)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Error running the query: query returned an unexpected number of rows"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn event_contest_results_are_those_of_the_tenant_and_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_contest_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            results: OTHER_RESULTS,
            ..STORED
        },
        Stored {
            id: ROW_3,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_4,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_contest_result(&transaction, row).await;
    }

    let results = get_event_results_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    let mut ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, [ROW_1, ROW_2]);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn event_contest_results_need_a_v4_tenant_id() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let error = get_event_results_contest(&transaction, "tenant-1", EVENT)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("Error parsing tenant_id as UUID: invalid UUID 'tenant-1'"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_contest_results_keep_every_given_column() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = ResultsContest {
        id: ROW_1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        results_event_id: RESULTS.to_string(),
        created_at: Some(local("2026-01-01T00:00:00Z")),
        last_updated_at: Some(local("2026-01-02T00:00:00Z")),
        ..contest_result(CONTEST)
    };

    let copied = insert_many_results_contests(&transaction, vec![record.clone()])
        .await
        .unwrap();
    assert_eq!(copied, 1);
    let stored = get_event_results_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    assert_eq!(stored, [record]);
    assert_stored(
        &transaction,
        "results_contest",
        RESULTS,
        vec![json!({
            "id": ROW_1,
            "tenant_id": TENANT,
            "total_invalid_votes_percent": 0.25,
            "implicit_blank_votes": 3,
            "name": "Mayor",
            "labels": {"origin": "tally"},
            "documents": serde_json::to_value(documents()).unwrap(),
        })],
    )
    .await;
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_contest_results_without_timestamps_store_null_timestamps() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = ResultsContest {
        id: ROW_1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        results_event_id: RESULTS.to_string(),
        ..contest_result(CONTEST)
    };

    let copied = insert_many_results_contests(&transaction, vec![record])
        .await
        .unwrap();
    assert_eq!(copied, 1);
    let stored = get_event_results_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    assert_eq!(stored[0].created_at, None);
    assert_eq!(stored[0].last_updated_at, None);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn inserted_area_contest_results_are_stored_under_the_given_results_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let written = insert_results_area_contests(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![area_contest_result(AREA), area_contest_result(OTHER_AREA)],
    )
    .await
    .unwrap();
    assert_eq!(written, 2);

    let mut inserted = get_event_results_area_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    inserted.sort_by(|a, b| a.area_id.cmp(&b.area_id));
    let now = now(&transaction).await;
    let expected: Vec<ResultsAreaContest> = inserted
        .iter()
        .zip([AREA, OTHER_AREA])
        .map(|(inserted, area)| ResultsAreaContest {
            id: inserted.id.clone(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            results_event_id: RESULTS.to_string(),
            created_at: Some(now),
            last_updated_at: Some(now),
            labels: None,
            documents: None,
            ..area_contest_result(area)
        })
        .collect();
    assert_eq!(inserted, expected);
    let stored = |area: &str| {
        json!({
            "tenant_id": TENANT,
            "election_event_id": EVENT,
            "contest_id": CONTEST,
            "area_id": area,
            "total_valid_votes": 75,
            "implicit_invalid_votes_percent": 0.0625,
            "annotations": {"extended_metrics": {"under_votes": 2}},
            "labels": null,
            "documents": null,
        })
    };
    assert_stored(
        &transaction,
        "results_area_contest",
        RESULTS,
        vec![stored(AREA), stored(OTHER_AREA)],
    )
    .await;
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn empty_area_contest_result_batches_are_accepted_without_a_query() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let inserted =
        insert_results_area_contests(&transaction, "tenant-1", "event-1", "results-1", vec![])
            .await
            .unwrap();
    let copied = insert_many_results_area_contests(&transaction, vec![])
        .await
        .unwrap();
    assert_eq!((inserted, copied), (0, 0));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_area_contest_result_without_percentages_is_stored_but_cannot_be_read_back() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let without_percentages = ResultsAreaContest {
        total_valid_votes_percent: None,
        total_invalid_votes_percent: None,
        explicit_invalid_votes_percent: None,
        implicit_invalid_votes_percent: None,
        total_blank_votes_percent: None,
        explicit_blank_votes_percent: None,
        implicit_blank_votes_percent: None,
        total_votes_percent: None,
        total_auditable_votes_percent: None,
        ..area_contest_result(AREA)
    };

    let inserted = insert_results_area_contests(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![without_percentages],
    )
    .await
    .unwrap();
    assert_eq!(inserted, 1);

    let error = get_event_results_area_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap_err();
    assert!(
        is_unreadable_row_error(&error, "ResultsAreaContest"),
        "{error:?}"
    );
    assert_eq!(count(&transaction, "results_area_contest").await, 1);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn area_contest_result_documents_are_replaced_on_the_matching_row_only() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_area_contest_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            area: OTHER_AREA,
            ..STORED
        },
        Stored {
            id: ROW_3,
            results: OTHER_RESULTS,
            ..STORED
        },
        Stored {
            id: ROW_4,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_5,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_area_contest_result(&transaction, row).await;
    }

    update_results_area_contest_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        CONTEST,
        AREA,
        &documents(),
    )
    .await
    .unwrap();
    let replaced = serde_json::to_value(documents()).unwrap();
    assert_eq!(
        documents_by_row(&transaction, "results_area_contest").await,
        [
            (ROW_1.to_string(), Some(replaced)),
            (ROW_2.to_string(), None),
            (ROW_3.to_string(), None),
            (ROW_4.to_string(), None),
            (ROW_5.to_string(), None),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn replacing_the_documents_of_a_missing_area_contest_result_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_area_contest_result(
        &transaction,
        Stored {
            area: OTHER_AREA,
            ..STORED
        },
    )
    .await;

    let error = update_results_area_contest_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        CONTEST,
        AREA,
        &documents(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Rows not found in table results_area_contest"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn replacing_the_documents_of_a_repeated_area_contest_result_updates_every_copy_and_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_area_contest_result(&transaction, STORED).await;
    store_area_contest_result(
        &transaction,
        Stored {
            id: ROW_2,
            ..STORED
        },
    )
    .await;

    let error = update_results_area_contest_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        CONTEST,
        AREA,
        &documents(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Too many affected rows in table results_area_contest: 2"
    );
    let replaced = Some(serde_json::to_value(documents()).unwrap());
    assert_eq!(
        documents_by_row(&transaction, "results_area_contest").await,
        [
            (ROW_1.to_string(), replaced.clone()),
            (ROW_2.to_string(), replaced),
        ]
    );
    transaction.rollback().await.unwrap();
}

/// ROW_1 and ROW_2 share AREA and CONTEST in RESULTS; the other rows are of
/// another area, contest, results event, election event and tenant.
async fn store_area_contest_results_around_one_results_event(tx: &Transaction<'_>) {
    home(tx).await;
    away(tx).await;
    stranger(tx).await;
    for row in [
        STORED,
        Stored {
            id: ROW_2,
            ..STORED
        },
        Stored {
            id: ROW_3,
            area: OTHER_AREA,
            ..STORED
        },
        Stored {
            id: ROW_4,
            contest: OTHER_CONTEST,
            ..STORED
        },
        Stored {
            id: ROW_5,
            results: OTHER_RESULTS,
            ..STORED
        },
        Stored {
            id: ROW_6,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_7,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_area_contest_result(tx, row).await;
    }
}

#[tokio::test]
async fn area_contest_result_ids_are_those_of_one_results_event_by_contest_and_area() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    store_area_contest_results_around_one_results_event(&transaction).await;

    let mut ids = get_results_area_contest_ids(&transaction, TENANT, EVENT, RESULTS)
        .await
        .unwrap();

    ids.values_mut().for_each(|rows| rows.sort());
    let key = |contest: &str, area: &str| {
        (
            uuid(TENANT),
            uuid(EVENT),
            uuid(ELECTION),
            uuid(contest),
            uuid(area),
        )
    };
    assert_eq!(
        ids,
        HashMap::from([
            (key(CONTEST, AREA), vec![uuid(ROW_1), uuid(ROW_2)]),
            (key(CONTEST, OTHER_AREA), vec![uuid(ROW_3)]),
            (key(OTHER_CONTEST, AREA), vec![uuid(ROW_4)]),
        ])
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn area_contest_result_documents_are_set_on_the_given_rows_only() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    store_area_contest_results_around_one_results_event(&transaction).await;
    let html = ResultDocuments {
        html: Some("area.html".to_string()),
        ..ResultDocuments::default()
    };

    update_results_area_contest_documents_by_id(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        &[(uuid(ROW_3), &html), (uuid(ROW_1), &documents())],
    )
    .await
    .unwrap();

    let stored = |documents: &ResultDocuments| Some(serde_json::to_value(documents).unwrap());
    assert_eq!(
        documents_by_row(&transaction, "results_area_contest").await,
        [
            (ROW_1.to_string(), stored(&documents())),
            (ROW_2.to_string(), None),
            (ROW_3.to_string(), stored(&html)),
            (ROW_4.to_string(), None),
            (ROW_5.to_string(), None),
            (ROW_6.to_string(), None),
            (ROW_7.to_string(), None),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn setting_documents_on_an_area_contest_result_outside_the_results_event_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    store_area_contest_results_around_one_results_event(&transaction).await;

    for outside in [ROW_5, ROW_6, ROW_7] {
        let error = update_results_area_contest_documents_by_id(
            &transaction,
            TENANT,
            EVENT,
            RESULTS,
            &[(uuid(ROW_1), &documents()), (uuid(outside), &documents())],
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Updated 1 rows in table results_area_contest instead of 2",
            "{outside}"
        );
    }
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn documents_of_more_rows_than_a_batch_are_each_set_on_their_own_row() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let rows = RESULTS_DOCUMENTS_BATCH_ROWS + 1;
    insert_results_area_contests(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![area_contest_result(AREA); rows],
    )
    .await
    .unwrap();
    let ids: Vec<Uuid> = get_results_area_contest_ids(&transaction, TENANT, EVENT, RESULTS)
        .await
        .unwrap()
        .into_values()
        .flatten()
        .collect();
    assert_eq!(ids.len(), rows);
    let documents: Vec<ResultDocuments> = ids
        .iter()
        .map(|id| ResultDocuments {
            json: Some(format!("{id}.json")),
            ..ResultDocuments::default()
        })
        .collect();
    let updates: Vec<(Uuid, &ResultDocuments)> = ids.iter().copied().zip(&documents).collect();

    update_results_area_contest_documents_by_id(&transaction, TENANT, EVENT, RESULTS, &updates)
        .await
        .unwrap();

    let own_documents: i64 = transaction
        .query_one(
            "SELECT count(*) FROM sequent_backend.results_area_contest
             WHERE documents ->> 'json' = id::text || '.json'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(own_documents, rows as i64);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn the_newest_area_contest_result_is_read_whatever_its_results_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_area_contest_result(&transaction, STORED).await;
    store_area_contest_result(
        &transaction,
        Stored {
            id: ROW_2,
            results: OTHER_RESULTS,
            created_at: "2026-02-01T00:00:00Z",
            ..STORED
        },
    )
    .await;

    let result =
        get_results_area_contest(&transaction, TENANT, EVENT, ELECTION, Some(CONTEST), AREA)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(result.id, ROW_2);
    assert_eq!(result.results_event_id, OTHER_RESULTS);
    assert_eq!(result.created_at, Some(local("2026-02-01T00:00:00Z")));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn without_a_contest_the_newest_result_of_the_election_area_is_read() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_area_contest_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            contest: OTHER_CONTEST,
            created_at: "2026-02-01T00:00:00Z",
            ..STORED
        },
        Stored {
            id: ROW_3,
            area: OTHER_AREA,
            created_at: "2026-03-01T00:00:00Z",
            ..STORED
        },
        Stored {
            id: ROW_4,
            election: OTHER_ELECTION,
            created_at: "2026-04-01T00:00:00Z",
            ..STORED
        },
    ] {
        store_area_contest_result(&transaction, row).await;
    }

    let result = get_results_area_contest(&transaction, TENANT, EVENT, ELECTION, None, AREA)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.id, ROW_2);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn area_contest_results_of_other_events_and_tenants_are_not_read() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_area_contest_result(
        &transaction,
        Stored {
            event: OTHER_EVENT,
            ..STORED
        },
    )
    .await;
    store_area_contest_result(
        &transaction,
        Stored {
            id: ROW_2,
            tenant: OTHER_TENANT,
            ..STORED
        },
    )
    .await;

    let result =
        get_results_area_contest(&transaction, TENANT, EVENT, ELECTION, Some(CONTEST), AREA)
            .await
            .unwrap();
    assert!(result.is_none());
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn reading_an_area_contest_result_needs_a_v4_contest_id() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let error = get_results_area_contest(
        &transaction,
        TENANT,
        EVENT,
        ELECTION,
        Some("contest-1"),
        AREA,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        error.starts_with("Error parsing contest_id as UUID: invalid UUID 'contest-1'"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn event_area_contest_results_are_those_of_the_tenant_and_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_area_contest_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            area: OTHER_AREA,
            ..STORED
        },
        Stored {
            id: ROW_3,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_4,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_area_contest_result(&transaction, row).await;
    }

    let results = get_event_results_area_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    let mut ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, [ROW_1, ROW_2]);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_area_contest_results_keep_every_given_column() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = ResultsAreaContest {
        id: ROW_1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        results_event_id: RESULTS.to_string(),
        created_at: Some(local("2026-01-01T00:00:00Z")),
        last_updated_at: Some(local("2026-01-02T00:00:00Z")),
        ..area_contest_result(AREA)
    };

    let copied = insert_many_results_area_contests(&transaction, vec![record.clone()])
        .await
        .unwrap();
    assert_eq!(copied, 1);
    let stored = get_event_results_area_contest(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    assert_eq!(stored, [record]);
    assert_stored(
        &transaction,
        "results_area_contest",
        RESULTS,
        vec![json!({
            "id": ROW_1,
            "area_id": AREA,
            "explicit_invalid_votes": 12,
            "total_blank_votes_percent": 0.1875,
            "labels": {"origin": "tally"},
            "documents": serde_json::to_value(documents()).unwrap(),
        })],
    )
    .await;
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn inserted_candidate_results_are_stored_under_the_given_results_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let written = insert_results_contest_candidates(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![
            candidate_result(CANDIDATE),
            candidate_result(OTHER_CANDIDATE),
        ],
    )
    .await
    .unwrap();
    assert_eq!(written, 2);

    let mut inserted = get_event_results_contest_candidates(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    inserted.sort_by(|a, b| a.candidate_id.cmp(&b.candidate_id));
    let now = now(&transaction).await;
    let expected: Vec<ResultsContestCandidate> = inserted
        .iter()
        .zip([CANDIDATE, OTHER_CANDIDATE])
        .map(|(inserted, candidate)| ResultsContestCandidate {
            id: inserted.id.clone(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            results_event_id: RESULTS.to_string(),
            created_at: Some(now),
            last_updated_at: Some(now),
            labels: None,
            annotations: None,
            documents: None,
            ..candidate_result(candidate)
        })
        .collect();
    assert_eq!(inserted, expected);
    let stored = |candidate: &str| {
        json!({
            "tenant_id": TENANT,
            "election_event_id": EVENT,
            "contest_id": CONTEST,
            "candidate_id": candidate,
            "cast_votes": 42,
            "winning_position": 1,
            "points": 7,
            "cast_votes_percent": 0.625,
            "annotations": null,
            "documents": null,
        })
    };
    assert_stored(
        &transaction,
        "results_contest_candidate",
        RESULTS,
        vec![stored(CANDIDATE), stored(OTHER_CANDIDATE)],
    )
    .await;
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn empty_candidate_result_batches_are_accepted_without_a_query() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let inserted =
        insert_results_contest_candidates(&transaction, "tenant-1", "event-1", "results-1", vec![])
            .await
            .unwrap();
    let copied = insert_many_results_contest_candidates(&transaction, vec![])
        .await
        .unwrap();
    assert_eq!((inserted, copied), (0, 0));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_candidate_result_without_a_vote_percentage_is_stored_but_cannot_be_read_back() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let inserted = insert_results_contest_candidates(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![ResultsContestCandidate {
            cast_votes_percent: None,
            ..candidate_result(CANDIDATE)
        }],
    )
    .await
    .unwrap();
    assert_eq!(inserted, 1);

    let error = get_event_results_contest_candidates(&transaction, TENANT, EVENT)
        .await
        .unwrap_err();
    assert!(is_null_column_error(&error), "{error:?}");
    assert_eq!(count(&transaction, "results_contest_candidate").await, 1);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn event_candidate_results_are_those_of_the_tenant_and_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_candidate_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            candidate: OTHER_CANDIDATE,
            ..STORED
        },
        Stored {
            id: ROW_3,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_4,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_candidate_result(&transaction, row).await;
    }

    let results = get_event_results_contest_candidates(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    let mut ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, [ROW_1, ROW_2]);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_candidate_results_keep_every_given_column() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = ResultsContestCandidate {
        id: ROW_1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        results_event_id: RESULTS.to_string(),
        created_at: Some(local("2026-01-01T00:00:00Z")),
        last_updated_at: Some(local("2026-01-02T00:00:00Z")),
        ..candidate_result(CANDIDATE)
    };

    let copied = insert_many_results_contest_candidates(&transaction, vec![record.clone()])
        .await
        .unwrap();
    assert_eq!(copied, 1);
    let stored = get_event_results_contest_candidates(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    assert_eq!(stored, [record]);
    assert_stored(
        &transaction,
        "results_contest_candidate",
        RESULTS,
        vec![json!({
            "id": ROW_1,
            "candidate_id": CANDIDATE,
            "cast_votes_percent": 0.625,
            "labels": {"origin": "tally"},
            "annotations": {"tie": false},
            "documents": serde_json::to_value(documents()).unwrap(),
        })],
    )
    .await;
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn the_area_result_of_a_candidate_is_read_by_election_contest_and_candidate() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_area_candidate_result(&transaction, STORED).await;
    store_area_candidate_result(
        &transaction,
        Stored {
            id: ROW_2,
            candidate: OTHER_CANDIDATE,
            ..STORED
        },
    )
    .await;

    let result = get_results_area_contest_candidates(
        &transaction,
        TENANT,
        EVENT,
        ELECTION,
        CONTEST,
        OTHER_CANDIDATE,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result.id, ROW_2);
    assert_eq!(result.area_id, AREA);
    assert_eq!(result.cast_votes_percent, pct(0.0));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_candidate_with_results_in_several_areas_reads_as_one_of_them() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_area_candidate_result(&transaction, STORED).await;
    store_area_candidate_result(
        &transaction,
        Stored {
            id: ROW_2,
            area: OTHER_AREA,
            ..STORED
        },
    )
    .await;

    let result = get_results_area_contest_candidates(
        &transaction,
        TENANT,
        EVENT,
        ELECTION,
        CONTEST,
        CANDIDATE,
    )
    .await
    .unwrap()
    .unwrap();
    assert!([ROW_1, ROW_2].contains(&result.id.as_str()), "{result:?}");
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn area_candidate_results_of_other_events_and_tenants_are_not_read() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_area_candidate_result(
        &transaction,
        Stored {
            event: OTHER_EVENT,
            ..STORED
        },
    )
    .await;
    store_area_candidate_result(
        &transaction,
        Stored {
            id: ROW_2,
            tenant: OTHER_TENANT,
            ..STORED
        },
    )
    .await;

    let result = get_results_area_contest_candidates(
        &transaction,
        TENANT,
        EVENT,
        ELECTION,
        CONTEST,
        CANDIDATE,
    )
    .await
    .unwrap();
    assert!(result.is_none());
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn inserted_area_candidate_results_are_stored_under_the_given_results_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let written = insert_results_area_contest_candidates(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![
            area_candidate_result(AREA),
            area_candidate_result(OTHER_AREA),
        ],
    )
    .await
    .unwrap();
    assert_eq!(written, 2);

    let mut inserted = get_event_results_area_contest_candidates(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    inserted.sort_by(|a, b| a.area_id.cmp(&b.area_id));
    let now = now(&transaction).await;
    let expected: Vec<ResultsAreaContestCandidate> = inserted
        .iter()
        .zip([AREA, OTHER_AREA])
        .map(|(inserted, area)| ResultsAreaContestCandidate {
            id: inserted.id.clone(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            results_event_id: RESULTS.to_string(),
            created_at: Some(now),
            last_updated_at: Some(now),
            labels: None,
            annotations: None,
            documents: None,
            ..area_candidate_result(area)
        })
        .collect();
    assert_eq!(inserted, expected);
    let stored = |area: &str| {
        json!({
            "tenant_id": TENANT,
            "election_event_id": EVENT,
            "area_id": area,
            "candidate_id": CANDIDATE,
            "cast_votes": 42,
            "points": 7,
            "cast_votes_percent": 0.625,
            "annotations": null,
            "documents": null,
        })
    };
    assert_stored(
        &transaction,
        "results_area_contest_candidate",
        RESULTS,
        vec![stored(AREA), stored(OTHER_AREA)],
    )
    .await;
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn empty_area_candidate_result_batches_are_accepted_without_a_query() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let inserted = insert_results_area_contest_candidates(
        &transaction,
        "tenant-1",
        "event-1",
        "results-1",
        vec![],
    )
    .await
    .unwrap();
    let copied = insert_many_results_area_contest_candidates(&transaction, vec![])
        .await
        .unwrap();
    assert_eq!((inserted, copied), (0, 0));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_area_candidate_result_without_a_vote_percentage_is_stored_but_cannot_be_read_back() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let inserted = insert_results_area_contest_candidates(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![ResultsAreaContestCandidate {
            cast_votes_percent: None,
            ..area_candidate_result(AREA)
        }],
    )
    .await
    .unwrap();
    assert_eq!(inserted, 1);

    let error = get_event_results_area_contest_candidates(&transaction, TENANT, EVENT)
        .await
        .unwrap_err();
    assert!(is_null_column_error(&error), "{error:?}");
    assert_eq!(
        count(&transaction, "results_area_contest_candidate").await,
        1
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn event_area_candidate_results_are_those_of_the_tenant_and_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_area_candidate_result(&transaction, STORED).await;
    for row in [
        Stored {
            id: ROW_2,
            area: OTHER_AREA,
            ..STORED
        },
        Stored {
            id: ROW_3,
            event: OTHER_EVENT,
            ..STORED
        },
        Stored {
            id: ROW_4,
            tenant: OTHER_TENANT,
            ..STORED
        },
    ] {
        store_area_candidate_result(&transaction, row).await;
    }

    let results = get_event_results_area_contest_candidates(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    let mut ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, [ROW_1, ROW_2]);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_area_candidate_results_keep_every_given_column() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = ResultsAreaContestCandidate {
        id: ROW_1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        results_event_id: RESULTS.to_string(),
        created_at: Some(local("2026-01-01T00:00:00Z")),
        last_updated_at: Some(local("2026-01-02T00:00:00Z")),
        ..area_candidate_result(AREA)
    };

    let copied = insert_many_results_area_contest_candidates(&transaction, vec![record.clone()])
        .await
        .unwrap();
    assert_eq!(copied, 1);
    let stored = get_event_results_area_contest_candidates(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    assert_eq!(stored, [record]);
    assert_stored(
        &transaction,
        "results_area_contest_candidate",
        RESULTS,
        vec![json!({
            "id": ROW_1,
            "area_id": AREA,
            "winning_position": 1,
            "labels": {"origin": "tally"},
            "annotations": {"tie": false},
            "documents": serde_json::to_value(documents()).unwrap(),
        })],
    )
    .await;
    transaction.rollback().await.unwrap();
}

macro_rules! results_csv_round_trip {
    ($name:ident, $row_type:ident, $fixture:expr, $insert:ident, $export:ident, $read:ident, $expected:expr) => {
        #[tokio::test]
        async fn $name() {
            let mut client = schema::pool().await.get().await.unwrap();
            let transaction = client.transaction().await.unwrap();
            home(&transaction).await;
            away(&transaction).await;
            let original = $row_type {
                id: ROW_1.to_string(),
                tenant_id: TENANT.to_string(),
                election_event_id: EVENT.to_string(),
                results_event_id: RESULTS.to_string(),
                created_at: Some(local("2026-01-01T00:00:00Z")),
                last_updated_at: Some(local("2026-01-02T00:00:00Z")),
                ..$fixture
            };
            $insert(&transaction, vec![original.clone()]).await.unwrap();
            let (name, path) = $export(&transaction, TENANT, EVENT).await.unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let mut reader = csv::Reader::from_reader(bytes.as_slice());
            let header = reader.headers().unwrap().clone();
            let rows = reader.records().collect::<Result<Vec<_>, _>>().unwrap();
            assert_eq!(rows.len(), 1);
            // Literal expected values check the named wire columns independently of import.
            for (name, value) in $expected {
                let column = header.iter().position(|field| field == name).unwrap();
                assert_eq!(rows[0].get(column), Some(value), "column {name}");
            }
            let replacements: HashMap<String, String> =
                [ELECTION, CONTEST, AREA, CANDIDATE, RESULTS]
                    .into_iter()
                    .map(|id| (id.to_string(), id.to_string()))
                    .collect();
            let mut file = NamedTempFile::new().unwrap();
            file.write_all(&bytes).unwrap();
            process_tally_file(&transaction, &file, name, TENANT, OTHER_EVENT, replacements)
                .await
                .unwrap();
            let imported = $read(&transaction, TENANT, OTHER_EVENT).await.unwrap();
            assert_eq!(imported.len(), 1);
            assert_eq!(
                imported[0],
                $row_type {
                    id: imported[0].id.clone(),
                    election_event_id: OTHER_EVENT.to_string(),
                    ..original
                }
            );
            transaction.rollback().await.unwrap();
        }
    };
}

results_csv_round_trip!(
    contest_results_survive_an_export_and_import_round_trip,
    ResultsContest,
    contest_result(CONTEST),
    insert_many_results_contests,
    export_results_contest,
    get_event_results_contest,
    [
        ("name", r#""Mayor""#),
        ("voting_type", r#""online""#),
        ("counting_algorithm", r#""plurality-at-large""#),
        ("elegible_census", "200"),
        ("total_valid_votes", "75"),
        ("total_invalid_votes", "25"),
        ("explicit_invalid_votes", "12"),
        ("implicit_invalid_votes", "13"),
        ("total_blank_votes", "19"),
        ("explicit_blank_votes", "16"),
        ("implicit_blank_votes", "3"),
        ("total_valid_votes_percent", "0.75"),
        ("total_invalid_votes_percent", "0.25"),
        ("explicit_invalid_votes_percent", "0.125"),
        ("implicit_invalid_votes_percent", "0.0625"),
        ("total_blank_votes_percent", "0.1875"),
        ("explicit_blank_votes_percent", "0.15625"),
        ("implicit_blank_votes_percent", "0.03125"),
        ("total_votes", "100"),
        ("total_votes_percent", "0.5"),
        ("total_auditable_votes", "87"),
        ("total_auditable_votes_percent", "0.4375"),
        ("labels", r#"{"origin":"tally"}"#),
        ("annotations", r#"{"extended_metrics":{"under_votes":2}}"#),
    ]
);

results_csv_round_trip!(
    area_contest_results_survive_an_export_and_import_round_trip,
    ResultsAreaContest,
    area_contest_result(AREA),
    insert_many_results_area_contests,
    export_results_area_contest,
    get_event_results_area_contest,
    [
        ("elegible_census", "200"),
        ("total_valid_votes", "75"),
        ("total_invalid_votes", "25"),
        ("explicit_invalid_votes", "12"),
        ("implicit_invalid_votes", "13"),
        ("total_blank_votes", "19"),
        ("explicit_blank_votes", "16"),
        ("implicit_blank_votes", "3"),
        ("total_valid_votes_percent", "0.75"),
        ("total_invalid_votes_percent", "0.25"),
        ("explicit_invalid_votes_percent", "0.125"),
        ("implicit_invalid_votes_percent", "0.0625"),
        ("total_blank_votes_percent", "0.1875"),
        ("explicit_blank_votes_percent", "0.15625"),
        ("implicit_blank_votes_percent", "0.03125"),
        ("total_votes", "100"),
        ("total_votes_percent", "0.5"),
        ("total_auditable_votes", "87"),
        ("total_auditable_votes_percent", "0.4375"),
        ("labels", r#"{"origin":"tally"}"#),
        ("annotations", r#"{"extended_metrics":{"under_votes":2}}"#),
    ]
);

results_csv_round_trip!(
    candidate_results_survive_an_export_and_import_round_trip,
    ResultsContestCandidate,
    candidate_result(CANDIDATE),
    insert_many_results_contest_candidates,
    export_results_contest_candidate,
    get_event_results_contest_candidates,
    [
        ("cast_votes", "42"),
        ("winning_position", "1"),
        ("points", "7"),
        ("cast_votes_percent", "0.625"),
        ("labels", r#"{"origin":"tally"}"#),
        ("annotations", r#"{"tie":false}"#),
    ]
);

results_csv_round_trip!(
    area_candidate_results_survive_an_export_and_import_round_trip,
    ResultsAreaContestCandidate,
    area_candidate_result(AREA),
    insert_many_results_area_contest_candidates,
    export_results_area_contest_candidate,
    get_event_results_area_contest_candidates,
    [
        ("cast_votes", "42"),
        ("winning_position", "1"),
        ("points", "7"),
        ("cast_votes_percent", "0.625"),
        ("labels", r#"{"origin":"tally"}"#),
        ("annotations", r#"{"tie":false}"#),
    ]
);
