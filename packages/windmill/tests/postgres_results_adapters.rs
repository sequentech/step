// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The results event, election and election area adapters, the provenance of
//! the files they list and the tally session resolution adapter under
//! `postgres::*` against the migrated schema, and the tally export and import
//! round trip through their CSV files.

#[path = "support/schema.rs"]
mod schema;

use chrono::{DateTime, Local, Utc};
use deadpool_postgres::Transaction;
use ordered_float::NotNan;
use sequent_core::types::ceremonies::{
    TallySessionResolutionData, TallySessionResolutionStatus, TallySessionResolutionType,
    TieBreakingMethod,
};
use sequent_core::types::hasura::core::{DocumentAnnotations, TallySessionExecution};
use sequent_core::types::results::{
    ResultDocuments, ResultsElection, ResultsElectionArea, ResultsEvent,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use tempfile::{NamedTempFile, TempPath};
use tokio_postgres::error::SqlState;
use uuid::Uuid;
use windmill::postgres::document::{
    get_document, insert_document_with_annotations, insert_documents, NewDocument,
};
use windmill::postgres::results_area_contest::RESULTS_DOCUMENTS_BATCH_ROWS;
use windmill::postgres::results_election::{
    get_election_results, get_event_results_election, get_results_election_by_results_event_id,
    insert_many_results_elections, insert_results_elections, update_results_election_documents,
};
use windmill::postgres::results_election_area::{
    get_event_results_election_area, insert_many_results_elections_areas,
    insert_results_election_area_documents, insert_results_election_areas_documents,
    ResultsElectionAreaDocuments,
};
use windmill::postgres::results_event::{
    get_results_event_by_event_id, get_results_event_by_id, insert_many_results_events,
    insert_results_event, update_results_event_documents,
};
use windmill::postgres::tally_provenance::{
    record_results_documents_provenance, record_tally_results_provenance,
};
use windmill::postgres::tally_session_execution::get_event_tally_session_executions;
use windmill::postgres::tally_session_resolution::{
    create_tally_session_resolution, get_pending_resolutions, get_resolution_by_tally_session,
    submit_resolution, update_resolution,
};
use windmill::services::export::export_tally::{
    export_results_election, export_results_election_area, export_results_event,
    export_tally_session_execution,
};
use windmill::services::import::import_tally::process_tally_file;
use windmill::types::documents::ETallyDocuments;

const TENANT: &str = "10000000-0000-4000-8000-000000000001";
const OTHER_TENANT: &str = "10000000-0000-4000-8000-000000000002";
const EVENT: &str = "20000000-0000-4000-8000-000000000001";
const OTHER_EVENT: &str = "20000000-0000-4000-8000-000000000002";
const ELECTION: &str = "30000000-0000-4000-8000-000000000001";
const OTHER_ELECTION: &str = "30000000-0000-4000-8000-000000000002";
const CONTEST: &str = "40000000-0000-4000-8000-000000000001";
const AREA: &str = "50000000-0000-4000-8000-000000000001";
const OTHER_AREA: &str = "50000000-0000-4000-8000-000000000002";
const KEYS_CEREMONY: &str = "60000000-0000-4000-8000-000000000001";
const SESSION: &str = "60000000-0000-4000-8000-000000000011";
const OTHER_SESSION: &str = "60000000-0000-4000-8000-000000000012";
const RESULTS: &str = "70000000-0000-4000-8000-000000000001";
const OTHER_RESULTS: &str = "70000000-0000-4000-8000-000000000002";
// Not created by `world`.
const NEW_RESULTS: &str = "70000000-0000-4000-8000-000000000003";
const NEW_OTHER_RESULTS: &str = "70000000-0000-4000-8000-000000000004";
const USER: &str = "80000000-0000-4000-8000-000000000001";
const OTHER_USER: &str = "80000000-0000-4000-8000-000000000002";
const CANDIDATE_A: &str = "a0000000-0000-4000-8000-000000000001";
const CANDIDATE_B: &str = "a0000000-0000-4000-8000-000000000002";
const ROW_1: &str = "90000000-0000-4000-8000-000000000001";
const ROW_2: &str = "90000000-0000-4000-8000-000000000002";
const ROW_3: &str = "90000000-0000-4000-8000-000000000003";
const ROW_4: &str = "90000000-0000-4000-8000-000000000004";
const ROW_5: &str = "90000000-0000-4000-8000-000000000005";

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
        html: Some("results.html".to_string()),
        ..ResultDocuments::default()
    }
}

fn documents_json() -> Value {
    serde_json::to_value(documents()).unwrap()
}

fn db_state(error: &anyhow::Error) -> Option<&SqlState> {
    error
        .chain()
        .find_map(|cause| cause.downcast_ref::<tokio_postgres::Error>())
        .and_then(tokio_postgres::Error::code)
}

async fn now<T: tokio_postgres::types::FromSqlOwned>(tx: &Transaction<'_>) -> T {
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

async fn results_event(tx: &Transaction<'_>, tenant: &str, event: &str, id: &str) {
    tx.execute(
        "INSERT INTO sequent_backend.results_event (id, tenant_id, election_event_id)
         VALUES ($1, $2, $3)",
        &[&uuid(id), &uuid(tenant), &uuid(event)],
    )
    .await
    .unwrap();
}

/// The elections, contest, areas, tally sessions and results events the
/// constants name, in the given tenant and election event.
async fn world(tx: &Transaction<'_>, tenant: &str, event: &str) {
    let (tenant_id, event_id) = (uuid(tenant), uuid(event));
    for id in [ELECTION, OTHER_ELECTION] {
        tx.execute(
            "INSERT INTO sequent_backend.election (id, tenant_id, election_event_id)
             VALUES ($1, $2, $3)",
            &[&uuid(id), &tenant_id, &event_id],
        )
        .await
        .unwrap();
    }
    tx.execute(
        "INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
         VALUES ($1, $2, $3, $4)",
        &[&uuid(CONTEST), &tenant_id, &event_id, &uuid(ELECTION)],
    )
    .await
    .unwrap();
    for id in [AREA, OTHER_AREA] {
        tx.execute(
            "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id)
             VALUES ($1, $2, $3)",
            &[&uuid(id), &tenant_id, &event_id],
        )
        .await
        .unwrap();
    }
    tx.execute(
        "INSERT INTO sequent_backend.keys_ceremony
             (id, tenant_id, election_event_id, trustee_ids, threshold)
         VALUES ($1, $2, $3, '{}', 1)",
        &[&uuid(KEYS_CEREMONY), &tenant_id, &event_id],
    )
    .await
    .unwrap();
    for id in [SESSION, OTHER_SESSION] {
        tx.execute(
            "INSERT INTO sequent_backend.tally_session
                 (id, tenant_id, election_event_id, keys_ceremony_id, threshold, election_ids)
             VALUES ($1, $2, $3, $4, 1, $5)",
            &[
                &uuid(id),
                &tenant_id,
                &event_id,
                &uuid(KEYS_CEREMONY),
                &vec![uuid(ELECTION)],
            ],
        )
        .await
        .unwrap();
    }
    for id in [RESULTS, OTHER_RESULTS] {
        results_event(tx, tenant, event, id).await;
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

/// A stored election or election area result row.
#[derive(Clone, Copy)]
struct Stored {
    id: &'static str,
    tenant: &'static str,
    event: &'static str,
    results: &'static str,
    election: &'static str,
    area: &'static str,
    created_at: &'static str,
}

const STORED: Stored = Stored {
    id: ROW_1,
    tenant: TENANT,
    event: EVENT,
    results: RESULTS,
    election: ELECTION,
    area: AREA,
    created_at: "2026-01-01T00:00:00Z",
};

async fn store_election_result(tx: &Transaction<'_>, row: Stored, annotations: Option<Value>) {
    tx.execute(
        "INSERT INTO sequent_backend.results_election (
             id, tenant_id, election_event_id, results_event_id, election_id,
             created_at, total_voters_percent, annotations
         )
         VALUES ($1, $2, $3, $4, $5, $6, 0, $7)",
        &[
            &uuid(row.id),
            &uuid(row.tenant),
            &uuid(row.event),
            &uuid(row.results),
            &uuid(row.election),
            &at(row.created_at),
            &annotations,
        ],
    )
    .await
    .unwrap();
}

async fn store_election_area_result(tx: &Transaction<'_>, row: Stored) {
    tx.execute(
        "INSERT INTO sequent_backend.results_election_area (
             id, tenant_id, election_event_id, results_event_id, election_id,
             area_id, created_at, last_updated_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $7)",
        &[
            &uuid(row.id),
            &uuid(row.tenant),
            &uuid(row.event),
            &uuid(row.results),
            &uuid(row.election),
            &uuid(row.area),
            &at(row.created_at),
        ],
    )
    .await
    .unwrap();
}

/// Documents and annotations of every results_election row, by id.
async fn election_documents(tx: &Transaction<'_>) -> Vec<(String, Option<Value>, Option<Value>)> {
    tx.query(
        "SELECT id::text, documents, annotations FROM sequent_backend.results_election
         ORDER BY id",
        &[],
    )
    .await
    .unwrap()
    .iter()
    .map(|row| (row.get(0), row.get(1), row.get(2)))
    .collect()
}

/// A tally's election result. The tenant, event, results event and row id
/// are placeholders `insert_results_elections` replaces.
fn election_result(election: &str) -> ResultsElection {
    ResultsElection {
        id: "ignored".to_string(),
        tenant_id: "ignored".to_string(),
        election_event_id: "ignored".to_string(),
        election_id: election.to_string(),
        results_event_id: "ignored".to_string(),
        name: Some("General".to_string()),
        elegible_census: Some(200),
        total_voters: Some(150),
        created_at: None,
        last_updated_at: None,
        labels: Some(json!({"origin": "tally"})),
        annotations: Some(json!({"results_hash": "hash-0"})),
        total_voters_percent: pct(0.75),
        documents: Some(documents()),
        blank_ballots: Some(12),
        blank_ballots_percent: pct(0.0625),
    }
}

fn election_area_result(area: &str) -> ResultsElectionArea {
    ResultsElectionArea {
        id: ROW_1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        election_id: ELECTION.to_string(),
        area_id: area.to_string(),
        results_event_id: RESULTS.to_string(),
        created_at: Some(local("2026-01-01T00:00:00Z")),
        last_updated_at: Some(local("2026-01-02T00:00:00Z")),
        documents: Some(documents()),
        name: Some("North".to_string()),
        blank_ballots: Some(12),
        blank_ballots_percent: pct(0.375),
    }
}

#[tokio::test]
async fn a_new_results_event_is_stored_unnamed_and_without_documents() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let inserted = insert_results_event(&transaction, TENANT, EVENT, NEW_RESULTS)
        .await
        .unwrap();

    let now: DateTime<Local> = now(&transaction).await;
    assert_eq!(
        inserted,
        ResultsEvent {
            id: NEW_RESULTS.to_string(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            name: None,
            created_at: Some(now),
            last_updated_at: Some(now),
            labels: None,
            annotations: None,
            documents: None,
        }
    );
    let stored: i64 = transaction
        .query_one(
            "SELECT count(*) FROM sequent_backend.results_event
             WHERE id = $1 AND tenant_id = $2 AND election_event_id = $3",
            &[&uuid(NEW_RESULTS), &uuid(TENANT), &uuid(EVENT)],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(stored, 1);
    transaction.rollback().await.unwrap();
}

/// The insert's own message, with PostgreSQL's unique violation kept as its
/// cause rather than flattened to "db error".
#[tokio::test]
async fn a_results_event_already_in_the_event_fails_with_a_generic_insert_error() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = insert_results_event(&transaction, TENANT, EVENT, RESULTS)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Error inserting the results_event row");
    assert_eq!(
        db_state(&error),
        Some(&SqlState::UNIQUE_VIOLATION),
        "{error:?}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_new_results_event_needs_a_v4_id() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let error = insert_results_event(&transaction, TENANT, EVENT, "results-1")
        .await
        .unwrap_err()
        .to_string();
    assert!(error.starts_with("invalid UUID 'results-1'"), "{error}");
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_results_event_is_read_by_id_with_its_documents() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    transaction
        .execute(
            "INSERT INTO sequent_backend.results_event (
                 id, tenant_id, election_event_id, name, created_at, last_updated_at,
                 labels, annotations, documents
             )
             VALUES ($1, $2, $3, 'First count', $4, $5, $6, $7, $8)",
            &[
                &uuid(NEW_RESULTS),
                &uuid(TENANT),
                &uuid(EVENT),
                &at("2026-01-01T00:00:00Z"),
                &at("2026-01-02T00:00:00Z"),
                &json!({"origin": "tally"}),
                &json!({"note": "recount"}),
                &documents_json(),
            ],
        )
        .await
        .unwrap();

    let results_event = get_results_event_by_id(&transaction, TENANT, EVENT, NEW_RESULTS)
        .await
        .unwrap();
    assert_eq!(
        results_event,
        ResultsEvent {
            id: NEW_RESULTS.to_string(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            name: Some("First count".to_string()),
            created_at: Some(local("2026-01-01T00:00:00Z")),
            last_updated_at: Some(local("2026-01-02T00:00:00Z")),
            labels: Some(json!({"origin": "tally"})),
            annotations: Some(json!({"note": "recount"})),
            documents: Some(documents()),
        }
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_results_event_of_another_event_or_tenant_is_not_found() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    results_event(&transaction, TENANT, OTHER_EVENT, NEW_RESULTS).await;
    results_event(&transaction, OTHER_TENANT, EVENT, NEW_RESULTS).await;

    let error = get_results_event_by_id(&transaction, TENANT, EVENT, NEW_RESULTS)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("Results event {NEW_RESULTS} not found")
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn results_event_documents_that_are_not_result_documents_cannot_be_read() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    transaction
        .execute(
            "UPDATE sequent_backend.results_event SET documents = $1 WHERE id = $2",
            &[&json!({"json": 5}), &uuid(RESULTS)],
        )
        .await
        .unwrap();

    let error = get_results_event_by_id(&transaction, TENANT, EVENT, RESULTS)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("json: invalid type: integer `5`"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn the_results_events_of_an_event_are_those_of_the_tenant_and_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;

    let results_events = get_results_event_by_event_id(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    let mut listed: Vec<(&str, &str, &str)> = results_events
        .iter()
        .map(|r| {
            (
                r.id.as_str(),
                r.tenant_id.as_str(),
                r.election_event_id.as_str(),
            )
        })
        .collect();
    listed.sort();
    assert_eq!(
        listed,
        [(RESULTS, TENANT, EVENT), (OTHER_RESULTS, TENANT, EVENT)]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn results_event_documents_are_replaced_on_that_results_event_only() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;

    update_results_event_documents(&transaction, TENANT, RESULTS, EVENT, &documents())
        .await
        .unwrap();
    let stored: Vec<(String, String, String, Option<Value>)> = transaction
        .query(
            "SELECT tenant_id::text, election_event_id::text, id::text, documents
             FROM sequent_backend.results_event ORDER BY tenant_id, election_event_id, id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get(0), row.get(1), row.get(2), row.get(3)))
        .collect();
    let row = |tenant: &str, event: &str, id: &str, documents: Option<Value>| {
        (
            tenant.to_string(),
            event.to_string(),
            id.to_string(),
            documents,
        )
    };
    assert_eq!(
        stored,
        [
            row(TENANT, EVENT, RESULTS, Some(documents_json())),
            row(TENANT, EVENT, OTHER_RESULTS, None),
            row(TENANT, OTHER_EVENT, RESULTS, None),
            row(TENANT, OTHER_EVENT, OTHER_RESULTS, None),
            row(OTHER_TENANT, EVENT, RESULTS, None),
            row(OTHER_TENANT, EVENT, OTHER_RESULTS, None),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn replacing_the_documents_of_an_unknown_results_event_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error =
        update_results_event_documents(&transaction, TENANT, NEW_RESULTS, EVENT, &documents())
            .await
            .unwrap_err();
    assert_eq!(error.to_string(), "Rows not found in table results_event");
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_results_events_keep_every_given_column() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = ResultsEvent {
        id: NEW_RESULTS.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        name: Some("First count".to_string()),
        created_at: Some(local("2026-01-01T00:00:00Z")),
        last_updated_at: Some(local("2026-01-02T00:00:00Z")),
        labels: Some(json!({"origin": "import"})),
        annotations: Some(json!({"note": "recount"})),
        documents: Some(documents()),
    };

    let copied = insert_many_results_events(&transaction, vec![record.clone()])
        .await
        .unwrap();
    assert_eq!(copied, 1);
    let stored = get_results_event_by_id(&transaction, TENANT, EVENT, NEW_RESULTS)
        .await
        .unwrap();
    assert_eq!(stored, record);
    let row = transaction
        .query_one(
            "SELECT name, labels, documents, created_at FROM sequent_backend.results_event
             WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
            &[&uuid(TENANT), &uuid(EVENT), &uuid(NEW_RESULTS)],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "First count");
    assert_eq!(row.get::<_, Value>(1), json!({"origin": "import"}));
    assert_eq!(row.get::<_, Value>(2), documents_json());
    assert_eq!(row.get::<_, DateTime<Utc>>(3), at("2026-01-01T00:00:00Z"));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_empty_results_event_batch_is_accepted_without_a_query() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let copied = insert_many_results_events(&transaction, vec![])
        .await
        .unwrap();
    assert_eq!(copied, 0);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn inserted_election_results_are_stored_under_the_given_results_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let undetermined_blank_ballots = ResultsElection {
        blank_ballots: None,
        blank_ballots_percent: None,
        ..election_result(OTHER_ELECTION)
    };

    let written = insert_results_elections(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![
            election_result(ELECTION),
            undetermined_blank_ballots.clone(),
        ],
    )
    .await
    .unwrap();
    assert_eq!(written, 2);

    let mut inserted = get_event_results_election(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    inserted.sort_by(|a, b| a.election_id.cmp(&b.election_id));
    let now: DateTime<Local> = now(&transaction).await;
    let expected: Vec<ResultsElection> = inserted
        .iter()
        .zip([election_result(ELECTION), undetermined_blank_ballots])
        .map(|(inserted, input)| ResultsElection {
            id: inserted.id.clone(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            results_event_id: RESULTS.to_string(),
            created_at: Some(now),
            last_updated_at: Some(now),
            labels: None,
            annotations: None,
            documents: None,
            ..input
        })
        .collect();
    assert_eq!(inserted, expected);
    let stored: Vec<Value> = transaction
        .query(
            "SELECT jsonb_build_object(
                        'tenant_id', tenant_id, 'election_id', election_id,
                        'blank_ballots', blank_ballots,
                        'blank_ballots_percent', blank_ballots_percent,
                        'documents', documents, 'labels', labels, 'annotations', annotations)
             FROM sequent_backend.results_election WHERE results_event_id = $1
             ORDER BY election_id",
            &[&uuid(RESULTS)],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let row = |election: &str, blank_ballots: Value, blank_ballots_percent: Value| {
        json!({
            "tenant_id": TENANT,
            "election_id": election,
            "blank_ballots": blank_ballots,
            "blank_ballots_percent": blank_ballots_percent,
            "documents": null,
            "labels": null,
            "annotations": null,
        })
    };
    assert_eq!(
        stored,
        [
            row(ELECTION, json!(12), json!(0.0625)),
            row(OTHER_ELECTION, Value::Null, Value::Null),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_election_result_without_a_voter_percentage_is_stored_but_cannot_be_read_back() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let inserted = insert_results_elections(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        vec![ResultsElection {
            total_voters_percent: None,
            ..election_result(ELECTION)
        }],
    )
    .await
    .unwrap();
    assert_eq!(inserted, 1);

    let error = get_event_results_election(&transaction, TENANT, EVENT)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("Error converting row to ResultsElection: error deserializing column"),
        "{error:?}"
    );
    assert_eq!(count(&transaction, "results_election").await, 1);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn empty_election_result_batches_are_accepted_without_a_query() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let inserted =
        insert_results_elections(&transaction, "tenant-1", "event-1", "results-1", vec![])
            .await
            .unwrap();
    let copied = insert_many_results_elections(&transaction, vec![])
        .await
        .unwrap();
    assert_eq!((inserted, copied), (0, 0));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn election_result_documents_and_hash_are_recorded_keeping_other_annotations() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    let origin = Some(json!({"origin": "tally"}));
    store_election_result(&transaction, STORED, origin.clone()).await;
    for row in [
        Stored {
            id: ROW_2,
            results: OTHER_RESULTS,
            ..STORED
        },
        Stored {
            id: ROW_3,
            election: OTHER_ELECTION,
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
        store_election_result(&transaction, row, origin.clone()).await;
    }

    update_results_election_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        &documents(),
        "hash-1",
    )
    .await
    .unwrap();
    let hashed = Some(json!({"origin": "tally", "results_hash": "hash-1"}));
    let untouched = |id: &str| (id.to_string(), None, origin.clone());
    assert_eq!(
        election_documents(&transaction).await,
        [
            (ROW_1.to_string(), Some(documents_json()), hashed),
            untouched(ROW_2),
            untouched(ROW_3),
            untouched(ROW_4),
            untouched(ROW_5),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_election_result_without_annotations_gets_just_the_results_hash() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_election_result(&transaction, STORED, None).await;

    update_results_election_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        &documents(),
        "hash-1",
    )
    .await
    .unwrap();
    assert_eq!(
        election_documents(&transaction).await,
        [(
            ROW_1.to_string(),
            Some(documents_json()),
            Some(json!({"results_hash": "hash-1"}))
        )]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn recording_documents_of_a_missing_election_result_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = update_results_election_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        &documents(),
        "hash-1",
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Rows not found in table results_election"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn recording_documents_of_a_repeated_election_result_updates_every_copy_and_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_election_result(&transaction, STORED, None).await;
    store_election_result(
        &transaction,
        Stored {
            id: ROW_2,
            ..STORED
        },
        None,
    )
    .await;

    let error = update_results_election_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        &documents(),
        "hash-1",
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Too many affected rows in table results_election: 2"
    );
    let hashed = |id: &str| {
        (
            id.to_string(),
            Some(documents_json()),
            Some(json!({"results_hash": "hash-1"})),
        )
    };
    assert_eq!(
        election_documents(&transaction).await,
        [hashed(ROW_1), hashed(ROW_2)]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn recording_election_result_documents_needs_a_v4_results_event_id() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let error = update_results_election_documents(
        &transaction,
        TENANT,
        "results-1",
        EVENT,
        ELECTION,
        &documents(),
        "hash-1",
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        error.starts_with("Error parsing results_event_id as UUID: invalid UUID 'results-1'"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn the_results_of_an_election_are_listed_newest_first() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_election_result(&transaction, STORED, None).await;
    for row in [
        Stored {
            id: ROW_2,
            results: OTHER_RESULTS,
            created_at: "2026-02-01T00:00:00Z",
            ..STORED
        },
        Stored {
            id: ROW_3,
            election: OTHER_ELECTION,
            created_at: "2026-03-01T00:00:00Z",
            ..STORED
        },
        Stored {
            id: ROW_4,
            event: OTHER_EVENT,
            created_at: "2026-04-01T00:00:00Z",
            ..STORED
        },
        Stored {
            id: ROW_5,
            tenant: OTHER_TENANT,
            created_at: "2026-05-01T00:00:00Z",
            ..STORED
        },
    ] {
        store_election_result(&transaction, row, None).await;
    }

    let results = get_election_results(&transaction, TENANT, EVENT, ELECTION)
        .await
        .unwrap();
    let ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, [ROW_2, ROW_1]);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn the_newest_election_result_of_a_results_event_is_read() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_election_result(&transaction, STORED, None).await;
    store_election_result(
        &transaction,
        Stored {
            id: ROW_2,
            created_at: "2026-02-01T00:00:00Z",
            ..STORED
        },
        None,
    )
    .await;
    store_election_result(
        &transaction,
        Stored {
            id: ROW_3,
            results: OTHER_RESULTS,
            created_at: "2026-03-01T00:00:00Z",
            ..STORED
        },
        None,
    )
    .await;

    let result = get_results_election_by_results_event_id(&transaction, TENANT, ELECTION, RESULTS)
        .await
        .unwrap();
    assert_eq!(result.id, ROW_2);
    assert_eq!(result.total_voters_percent, pct(0.0));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_election_result_is_read_by_results_event_whatever_its_election_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    store_election_result(
        &transaction,
        Stored {
            event: OTHER_EVENT,
            ..STORED
        },
        None,
    )
    .await;

    let result = get_results_election_by_results_event_id(&transaction, TENANT, ELECTION, RESULTS)
        .await
        .unwrap();
    assert_eq!(result.id, ROW_1);
    assert_eq!(result.election_event_id, OTHER_EVENT);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_election_result_of_another_tenant_is_not_found() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    stranger(&transaction).await;
    store_election_result(
        &transaction,
        Stored {
            tenant: OTHER_TENANT,
            ..STORED
        },
        None,
    )
    .await;

    let error = get_results_election_by_results_event_id(&transaction, TENANT, ELECTION, RESULTS)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Results election not found");
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn reading_an_election_result_needs_a_v4_results_event_id() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let error =
        get_results_election_by_results_event_id(&transaction, TENANT, ELECTION, "results-1")
            .await
            .unwrap_err()
            .to_string();
    assert!(
        error.starts_with("Error parsing results_event_id as UUID: invalid UUID 'results-1'"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn event_election_results_are_those_of_the_tenant_and_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_election_result(&transaction, STORED, None).await;
    for row in [
        Stored {
            id: ROW_2,
            election: OTHER_ELECTION,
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
        store_election_result(&transaction, row, None).await;
    }

    let results = get_event_results_election(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    let mut ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, [ROW_1, ROW_2]);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_election_results_keep_every_given_column() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = ResultsElection {
        id: ROW_1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        results_event_id: RESULTS.to_string(),
        created_at: Some(local("2026-01-01T00:00:00Z")),
        last_updated_at: Some(local("2026-01-02T00:00:00Z")),
        ..election_result(ELECTION)
    };

    let copied = insert_many_results_elections(&transaction, vec![record.clone()])
        .await
        .unwrap();
    assert_eq!(copied, 1);
    let stored = get_event_results_election(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    assert_eq!(stored, [record]);
    let row = transaction
        .query_one(
            "SELECT total_voters, total_voters_percent::text, annotations, documents
             FROM sequent_backend.results_election WHERE id = $1",
            &[&uuid(ROW_1)],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, Option<i32>>(0), Some(150));
    assert_eq!(row.get::<_, String>(1), "0.75");
    assert_eq!(row.get::<_, Value>(2), json!({"results_hash": "hash-0"}));
    assert_eq!(row.get::<_, Value>(3), documents_json());
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn election_area_documents_are_stored_as_a_new_named_area_result() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    insert_results_election_area_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        AREA,
        "North",
        &documents(),
        Some(12),
        Some(0.375),
    )
    .await
    .unwrap();
    let rows = transaction
        .query(
            "SELECT tenant_id, election_event_id, results_event_id, election_id, area_id,
                    name, documents, blank_ballots, blank_ballots_percent::text,
                    created_at = now()
             FROM sequent_backend.results_election_area",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    for (column, id) in [TENANT, EVENT, RESULTS, ELECTION, AREA].iter().enumerate() {
        assert_eq!(row.get::<_, Uuid>(column), uuid(id), "column {column}");
    }
    assert_eq!(row.get::<_, String>(5), "North");
    assert_eq!(row.get::<_, Value>(6), documents_json());
    assert_eq!(row.get::<_, Option<i32>>(7), Some(12));
    assert_eq!(row.get::<_, Option<String>>(8).as_deref(), Some("0.375"));
    assert!(row.get::<_, bool>(9));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_blank_ballots_percentage_is_stored_with_its_binary_expansion() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    insert_results_election_area_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        AREA,
        "North",
        &documents(),
        Some(1),
        Some(0.1),
    )
    .await
    .unwrap();
    let stored: String = transaction
        .query_one(
            "SELECT blank_ballots_percent::text FROM sequent_backend.results_election_area",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(stored, "0.1000000000000000055511151231");
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_blank_ballots_percentage_that_is_not_a_number_is_stored_as_null() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    insert_results_election_area_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        AREA,
        "North",
        &documents(),
        Some(0),
        Some(f64::NAN),
    )
    .await
    .unwrap();
    let stored: Option<String> = transaction
        .query_one(
            "SELECT blank_ballots_percent::text FROM sequent_backend.results_election_area",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(stored, None);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn storing_election_area_documents_again_adds_another_area_result() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    for _ in 0..2 {
        insert_results_election_area_documents(
            &transaction,
            TENANT,
            RESULTS,
            EVENT,
            ELECTION,
            AREA,
            "North",
            &documents(),
            None,
            None,
        )
        .await
        .unwrap();
    }
    assert_eq!(count(&transaction, "results_election_area").await, 2);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn election_area_documents_for_an_area_outside_the_event_fail_with_the_database_cause() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = insert_results_election_area_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        "50000000-0000-4000-8000-000000000009",
        "North",
        &documents(),
        None,
        None,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        error.starts_with("Error inserting into results_election_area: "),
        "{error}"
    );
    assert!(
        error.contains("results_election_area_tenant_id_election_event_id_area_id_fkey"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn election_area_documents_need_a_v4_area_id() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let error = insert_results_election_area_documents(
        &transaction,
        TENANT,
        RESULTS,
        EVENT,
        ELECTION,
        "area-1",
        "North",
        &documents(),
        None,
        None,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        error.starts_with("Error parsing area_id as UUID: invalid UUID 'area-1'"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

/// AREA's row in RESULTS, with a report and its blank ballots.
fn area_documents() -> ResultsElectionAreaDocuments {
    ResultsElectionAreaDocuments {
        tenant_id: uuid(TENANT),
        results_event_id: uuid(RESULTS),
        election_event_id: uuid(EVENT),
        election_id: uuid(ELECTION),
        area_id: uuid(AREA),
        area_name: "North".to_string(),
        documents: Some(documents()),
        blank_ballots: Some(12),
        blank_ballots_percent: Some(0.375),
    }
}

#[tokio::test]
async fn a_batch_of_area_rows_stores_each_area_with_or_without_a_report() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    insert_results_election_areas_documents(
        &transaction,
        &[
            area_documents(),
            ResultsElectionAreaDocuments {
                election_id: uuid(OTHER_ELECTION),
                area_id: uuid(OTHER_AREA),
                area_name: "South".to_string(),
                documents: None,
                blank_ballots: None,
                blank_ballots_percent: None,
                ..area_documents()
            },
        ],
    )
    .await
    .unwrap();

    let rows: Vec<Value> = transaction
        .query(
            "SELECT to_jsonb(r) - 'id' - 'created_at' - 'last_updated_at' ||
                    jsonb_build_object(
                        'blank_ballots_percent', blank_ballots_percent::text,
                        'stored_at_now', created_at = now() AND last_updated_at = now())
             FROM sequent_backend.results_election_area AS r ORDER BY area_id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let stored = |election: &str, area: &str, name: &str, results: Value| {
        let mut row = json!({
            "tenant_id": TENANT,
            "election_event_id": EVENT,
            "results_event_id": RESULTS,
            "election_id": election,
            "area_id": area,
            "name": name,
            "stored_at_now": true,
        });
        row.as_object_mut()
            .unwrap()
            .extend(results.as_object().unwrap().clone());
        row
    };
    assert_eq!(
        rows,
        [
            stored(
                ELECTION,
                AREA,
                "North",
                json!({
                    "documents": documents_json(),
                    "blank_ballots": 12,
                    "blank_ballots_percent": "0.375",
                }),
            ),
            stored(
                OTHER_ELECTION,
                OTHER_AREA,
                "South",
                json!({
                    "documents": null,
                    "blank_ballots": null,
                    "blank_ballots_percent": null,
                }),
            ),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn area_percentages_are_stored_with_their_binary_expansion_and_not_a_number_as_null() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    insert_results_election_areas_documents(
        &transaction,
        &[
            ResultsElectionAreaDocuments {
                blank_ballots_percent: Some(0.1),
                ..area_documents()
            },
            ResultsElectionAreaDocuments {
                area_id: uuid(OTHER_AREA),
                blank_ballots_percent: Some(f64::NAN),
                ..area_documents()
            },
        ],
    )
    .await
    .unwrap();

    let stored: Vec<Option<String>> = transaction
        .query(
            "SELECT blank_ballots_percent::text
             FROM sequent_backend.results_election_area ORDER BY area_id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        stored,
        [Some("0.1000000000000000055511151231".to_string()), None]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn more_area_rows_than_a_batch_are_each_stored_once() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let rows: Vec<ResultsElectionAreaDocuments> = (0..=RESULTS_DOCUMENTS_BATCH_ROWS)
        .map(|index| ResultsElectionAreaDocuments {
            area_name: format!("Area {index}"),
            ..area_documents()
        })
        .collect();

    insert_results_election_areas_documents(&transaction, &rows)
        .await
        .unwrap();

    let stored = transaction
        .query_one(
            "SELECT count(*), count(DISTINCT name) FROM sequent_backend.results_election_area",
            &[],
        )
        .await
        .unwrap();
    let expected = i64::try_from(rows.len()).unwrap();
    assert_eq!(
        (stored.get::<_, i64>(0), stored.get::<_, i64>(1)),
        (expected, expected)
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_batch_with_an_area_outside_the_event_fails_with_the_database_cause() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = insert_results_election_areas_documents(
        &transaction,
        &[
            area_documents(),
            ResultsElectionAreaDocuments {
                area_id: uuid("50000000-0000-4000-8000-000000000009"),
                ..area_documents()
            },
        ],
    )
    .await
    .unwrap_err();

    assert_eq!(
        error.to_string(),
        "Error inserting the results_election_area rows"
    );
    assert_eq!(
        db_state(&error),
        Some(&SqlState::FOREIGN_KEY_VIOLATION),
        "{error:?}"
    );
    transaction.rollback().await.unwrap();
}

const DOCUMENT_1: &str = "b0000000-0000-4000-8000-000000000001";
const DOCUMENT_2: &str = "b0000000-0000-4000-8000-000000000002";
const DOCUMENT_3: &str = "b0000000-0000-4000-8000-000000000003";

fn new_document(id: &str, annotations: Option<DocumentAnnotations>) -> NewDocument {
    NewDocument {
        id: uuid(id),
        tenant_id: uuid(TENANT),
        election_event_id: Some(uuid(EVENT)),
        name: format!("{id}.json"),
        media_type: "application/json".to_string(),
        size: 42,
        annotations,
    }
}

#[tokio::test]
async fn a_batch_of_documents_is_stored_as_one_insert_per_document_does() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let manifest = DocumentAnnotations {
        report_manifest: Some(json!({"report_type": "ELECTORAL_RESULTS"})),
        ..DocumentAnnotations::default()
    };
    let batch = [
        new_document(DOCUMENT_1, Some(manifest)),
        new_document(DOCUMENT_2, Some(DocumentAnnotations::default())),
        NewDocument {
            election_event_id: None,
            ..new_document(DOCUMENT_3, None)
        },
    ];

    insert_documents(&transaction, &batch).await.unwrap();
    let mut batched = Vec::new();
    for document in &batch {
        batched.push(
            get_document(
                &transaction,
                TENANT,
                document.election_event_id.map(|id| id.to_string()),
                &document.id.to_string(),
            )
            .await
            .unwrap()
            .unwrap(),
        );
    }
    let annotations: Vec<Option<Value>> = batched
        .iter()
        .map(|document| document.annotations.clone())
        .collect();
    assert_eq!(
        annotations,
        [
            Some(json!({"report_manifest": {"report_type": "ELECTORAL_RESULTS"}})),
            Some(json!({})),
            None,
        ]
    );

    transaction
        .execute("DELETE FROM sequent_backend.document", &[])
        .await
        .unwrap();
    let mut one_by_one = Vec::new();
    for document in batch {
        one_by_one.push(
            insert_document_with_annotations(
                &transaction,
                TENANT,
                document.election_event_id.map(|id| id.to_string()),
                &document.name,
                &document.media_type,
                document.size,
                false,
                Some(document.id.to_string()),
                document.annotations.as_ref(),
            )
            .await
            .unwrap(),
        );
    }
    assert_eq!(batched, one_by_one);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_batch_with_a_document_already_stored_fails_with_the_database_cause() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = insert_documents(
        &transaction,
        &[
            new_document(DOCUMENT_1, None),
            new_document(DOCUMENT_1, None),
        ],
    )
    .await
    .unwrap_err();

    assert_eq!(error.to_string(), "Error inserting the documents");
    assert_eq!(
        db_state(&error),
        Some(&SqlState::UNIQUE_VIOLATION),
        "{error:?}"
    );
    transaction.rollback().await.unwrap();
}

const DOCUMENT_4: &str = "b0000000-0000-4000-8000-000000000004";
const DOCUMENT_5: &str = "b0000000-0000-4000-8000-000000000005";
const DOCUMENT_6: &str = "b0000000-0000-4000-8000-000000000006";
const DOCUMENT_7: &str = "b0000000-0000-4000-8000-000000000007";

/// Adds a row that lists `documents` to one of the results tables, whose
/// other columns are `columns`.
async fn list_documents(
    tx: &Transaction<'_>,
    table: &str,
    columns: &[(&str, &str)],
    documents: Value,
) {
    let names: String = columns
        .iter()
        .map(|(column, _)| format!(", {column}"))
        .collect();
    let values: String = columns
        .iter()
        .map(|(_, id)| format!(", '{id}'::uuid"))
        .collect();
    tx.execute(
        &format!(
            "INSERT INTO sequent_backend.{table}
                 (tenant_id, election_event_id, results_event_id, documents{names})
             VALUES ('{TENANT}', '{EVENT}', '{RESULTS}', $1{values})"
        ),
        &[&documents],
    )
    .await
    .unwrap();
}

/// The files recorded for RESULTS: document, kind and Post, by document.
async fn recorded_files(tx: &Transaction<'_>) -> Vec<(String, Option<String>, Option<String>)> {
    tx.query(
        "SELECT document_id::text, kind, election_id::text
         FROM sequent_backend.tally_document_provenance
         WHERE tenant_id = $1 AND election_event_id = $2 AND results_event_id = $3
         ORDER BY document_id",
        &[&uuid(TENANT), &uuid(EVENT), &uuid(RESULTS)],
    )
    .await
    .unwrap()
    .iter()
    .map(|row| (row.get(0), row.get(1), row.get(2)))
    .collect()
}

#[tokio::test]
async fn every_stored_file_a_results_row_lists_is_recorded_once_with_its_post() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    record_tally_results_provenance(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        SESSION,
        &[ELECTION.to_string(), OTHER_ELECTION.to_string()],
    )
    .await
    .unwrap();
    insert_documents(
        &transaction,
        &[
            new_document(DOCUMENT_1, None),
            new_document(DOCUMENT_2, None),
            new_document(DOCUMENT_3, None),
            new_document(DOCUMENT_4, None),
            new_document(DOCUMENT_5, None),
            NewDocument {
                election_event_id: Some(uuid(OTHER_EVENT)),
                ..new_document(DOCUMENT_6, None)
            },
        ],
    )
    .await
    .unwrap();
    transaction
        .execute(
            "UPDATE sequent_backend.results_event SET documents = $1
             WHERE id = $2 AND election_event_id = $3",
            &[&json!({"tar_gz": DOCUMENT_1}), &uuid(RESULTS), &uuid(EVENT)],
        )
        .await
        .unwrap();
    list_documents(
        &transaction,
        "results_election",
        &[("election_id", ELECTION)],
        json!({"html": DOCUMENT_2, "json": null, "pdf": "not-a-document-id"}),
    )
    .await;
    // One file that rows of both Posts list.
    for election in [ELECTION, OTHER_ELECTION] {
        list_documents(
            &transaction,
            "results_election_area",
            &[("election_id", election), ("area_id", AREA)],
            json!({"html": DOCUMENT_3}),
        )
        .await;
    }
    list_documents(
        &transaction,
        "results_election_area",
        &[("election_id", ELECTION), ("area_id", OTHER_AREA)],
        Value::Null,
    )
    .await;
    list_documents(
        &transaction,
        "results_contest",
        &[("election_id", ELECTION), ("contest_id", CONTEST)],
        json!({"json": DOCUMENT_4}),
    )
    .await;
    // Another event's document and one with no row are listed but not stored
    // for this event.
    list_documents(
        &transaction,
        "results_area_contest",
        &[
            ("election_id", ELECTION),
            ("contest_id", CONTEST),
            ("area_id", AREA),
        ],
        json!({"json": DOCUMENT_5, "html": DOCUMENT_6, "pdf": DOCUMENT_7}),
    )
    .await;

    let recorded =
        record_results_documents_provenance(&transaction, TENANT, EVENT, RESULTS, SESSION)
            .await
            .unwrap();

    assert_eq!(recorded, 5);
    let file = |document: &str, kind: &str, post: Option<&str>| {
        (
            document.to_string(),
            Some(kind.to_string()),
            post.map(str::to_string),
        )
    };
    let mut files = vec![
        file(DOCUMENT_1, "tar_gz", None),
        file(DOCUMENT_2, "html", Some(ELECTION)),
        file(DOCUMENT_3, "html", None),
        file(DOCUMENT_4, "json", Some(ELECTION)),
        file(DOCUMENT_5, "json", Some(ELECTION)),
    ];
    assert_eq!(recorded_files(&transaction).await, files);

    // A later run records only its new file.
    insert_documents(&transaction, &[new_document(DOCUMENT_7, None)])
        .await
        .unwrap();
    let recorded =
        record_results_documents_provenance(&transaction, TENANT, EVENT, RESULTS, SESSION)
            .await
            .unwrap();
    assert_eq!(recorded, 1);
    files.push(file(DOCUMENT_7, "pdf", Some(ELECTION)));
    assert_eq!(recorded_files(&transaction).await, files);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn files_of_results_not_recorded_for_the_tally_session_are_refused() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    record_tally_results_provenance(
        &transaction,
        TENANT,
        EVENT,
        RESULTS,
        SESSION,
        &[ELECTION.to_string()],
    )
    .await
    .unwrap();
    insert_documents(&transaction, &[new_document(DOCUMENT_1, None)])
        .await
        .unwrap();
    list_documents(
        &transaction,
        "results_election",
        &[("election_id", ELECTION)],
        json!({"html": DOCUMENT_1}),
    )
    .await;

    for (results, session) in [(RESULTS, OTHER_SESSION), (OTHER_RESULTS, SESSION)] {
        let error =
            record_results_documents_provenance(&transaction, TENANT, EVENT, results, session)
                .await
                .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Results event {results} is not recorded for tally session {session}")
        );
    }
    assert_eq!(recorded_files(&transaction).await, []);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn event_election_area_results_are_those_of_the_tenant_and_event() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    store_election_area_result(&transaction, STORED).await;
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
        store_election_area_result(&transaction, row).await;
    }

    let results = get_event_results_election_area(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    let mut ids: Vec<&str> = results.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, [ROW_1, ROW_2]);
    let first = results.iter().find(|r| r.id == ROW_1).unwrap();
    assert_eq!(first.created_at, Some(local("2026-01-01T00:00:00Z")));
    assert_eq!(
        (first.blank_ballots, first.blank_ballots_percent),
        (None, None)
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_election_area_results_keep_every_given_column() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = election_area_result(AREA);

    let copied = insert_many_results_elections_areas(&transaction, vec![record.clone()])
        .await
        .unwrap();
    assert_eq!(copied, 1);
    let stored = get_event_results_election_area(&transaction, TENANT, EVENT)
        .await
        .unwrap();
    assert_eq!(stored, [record]);
    let row = transaction
        .query_one(
            "SELECT name, blank_ballots_percent::text, documents
             FROM sequent_backend.results_election_area WHERE id = $1",
            &[&uuid(ROW_1)],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, Option<String>>(0).as_deref(), Some("North"));
    assert_eq!(row.get::<_, String>(1), "0.375");
    assert_eq!(row.get::<_, Value>(2), documents_json());
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn copied_election_area_results_without_timestamps_are_refused() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    let record = ResultsElectionArea {
        created_at: None,
        ..election_area_result(AREA)
    };

    let error = insert_many_results_elections_areas(&transaction, vec![record])
        .await
        .unwrap_err();
    assert_eq!(
        db_state(&error),
        Some(&SqlState::NOT_NULL_VIOLATION),
        "{error:?}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_empty_election_area_batch_is_accepted_without_a_query() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();

    let copied = insert_many_results_elections_areas(&transaction, vec![])
        .await
        .unwrap();
    assert_eq!(copied, 0);
    transaction.rollback().await.unwrap();
}

fn tie_break(resolved_by_candidate: Option<&str>) -> TallySessionResolutionData {
    TallySessionResolutionData {
        round_number: Some(2),
        tied_candidate_ids: vec![CANDIDATE_A.to_string(), CANDIDATE_B.to_string()],
        vote_count: 10,
        method_used: TieBreakingMethod::ExternalProcedure,
        resolved_by_candidate_id: resolved_by_candidate.map(str::to_string),
    }
}

/// A stored resolution of CONTEST.
#[derive(Clone, Copy)]
struct Resolution {
    id: &'static str,
    tenant: &'static str,
    event: &'static str,
    session: &'static str,
    resolution_type: &'static str,
    status: &'static str,
    created_at: &'static str,
}

const PENDING: Resolution = Resolution {
    id: ROW_1,
    tenant: TENANT,
    event: EVENT,
    session: SESSION,
    resolution_type: "irv_tie_break",
    status: "pending",
    created_at: "2026-01-01T00:00:00Z",
};

async fn store_resolution(tx: &Transaction<'_>, resolution: Resolution) {
    tx.execute(
        "INSERT INTO sequent_backend.tally_session_resolution (
             id, tenant_id, election_event_id, tally_session_id, contest_id,
             resolution_type, status, resolution_data, created_at, last_updated_at
         )
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)",
        &[
            &uuid(resolution.id),
            &uuid(resolution.tenant),
            &uuid(resolution.event),
            &uuid(resolution.session),
            &uuid(CONTEST),
            &resolution.resolution_type,
            &resolution.status,
            &serde_json::to_value(tie_break(None)).unwrap(),
            &at(resolution.created_at),
        ],
    )
    .await
    .unwrap();
}

/// Status, decision, resolver, whether this transaction set the resolution
/// time, and the last update time of a stored resolution.
async fn decision(
    tx: &Transaction<'_>,
    id: &str,
) -> (String, Value, Option<Uuid>, Option<bool>, DateTime<Utc>) {
    let row = tx
        .query_one(
            "SELECT status, resolution_data, resolved_by_user, resolved_at = now(),
                    last_updated_at
             FROM sequent_backend.tally_session_resolution WHERE id = $1",
            &[&uuid(id)],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4))
}

fn undecided(status: &str) -> (String, Value, Option<Uuid>, Option<bool>, DateTime<Utc>) {
    (
        status.to_string(),
        serde_json::to_value(tie_break(None)).unwrap(),
        None,
        None,
        at(PENDING.created_at),
    )
}

#[tokio::test]
async fn a_created_resolution_is_pending_with_its_tie_break_data() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let id = create_tally_session_resolution(
        &transaction,
        TENANT,
        EVENT,
        SESSION,
        CONTEST,
        TallySessionResolutionType::IrvTieBreak,
        tie_break(None),
    )
    .await
    .unwrap();
    let row = transaction
        .query_one(
            "SELECT tenant_id, election_event_id, tally_session_id, contest_id,
                    resolution_type, status, resolution_data,
                    resolved_by_user IS NULL AND resolved_at IS NULL
             FROM sequent_backend.tally_session_resolution WHERE id = $1",
            &[&uuid(&id)],
        )
        .await
        .unwrap();
    for (column, expected) in [TENANT, EVENT, SESSION, CONTEST].iter().enumerate() {
        assert_eq!(
            row.get::<_, Uuid>(column),
            uuid(expected),
            "column {column}"
        );
    }
    assert_eq!(row.get::<_, String>(4), "irv_tie_break");
    assert_eq!(row.get::<_, String>(5), "pending");
    assert_eq!(
        row.get::<_, Value>(6),
        json!({
            "round_number": 2,
            "tied_candidate_ids": [CANDIDATE_A, CANDIDATE_B],
            "vote_count": 10,
            "method_used": "ExternalProcedure",
            "resolved_by_candidate_id": null,
        })
    );
    assert!(row.get::<_, bool>(7));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_resolution_for_a_contest_outside_the_event_is_refused() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = create_tally_session_resolution(
        &transaction,
        TENANT,
        EVENT,
        SESSION,
        "40000000-0000-4000-8000-000000000009",
        TallySessionResolutionType::IrvTieBreak,
        tie_break(None),
    )
    .await
    .unwrap_err();
    let violation = error
        .downcast_ref::<tokio_postgres::Error>()
        .and_then(tokio_postgres::Error::as_db_error)
        .unwrap();
    assert_eq!(violation.code(), &SqlState::FOREIGN_KEY_VIOLATION);
    assert_eq!(
        violation.constraint(),
        Some("fk_tally_session_resolution_contest")
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn the_pending_resolutions_of_a_session_are_listed_oldest_first() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    stranger(&transaction).await;
    for resolution in [
        Resolution {
            created_at: "2026-01-02T00:00:00Z",
            ..PENDING
        },
        Resolution {
            id: ROW_2,
            ..PENDING
        },
        Resolution {
            id: ROW_3,
            status: "resolved",
            ..PENDING
        },
        Resolution {
            id: ROW_4,
            session: OTHER_SESSION,
            ..PENDING
        },
        Resolution {
            id: ROW_5,
            event: OTHER_EVENT,
            ..PENDING
        },
        Resolution {
            id: "90000000-0000-4000-8000-000000000006",
            tenant: OTHER_TENANT,
            ..PENDING
        },
    ] {
        store_resolution(&transaction, resolution).await;
    }

    let pending = get_pending_resolutions(&transaction, TENANT, EVENT, SESSION)
        .await
        .unwrap();
    let ids: Vec<&str> = pending.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, [ROW_2, ROW_1]);
    assert!(pending
        .iter()
        .all(|r| r.status == TallySessionResolutionStatus::Pending));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn every_resolution_of_a_session_is_listed_oldest_first() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    for resolution in [
        Resolution {
            created_at: "2026-01-03T00:00:00Z",
            ..PENDING
        },
        Resolution {
            id: ROW_2,
            status: "resolved",
            ..PENDING
        },
        Resolution {
            id: ROW_3,
            created_at: "2026-01-02T00:00:00Z",
            ..PENDING
        },
        Resolution {
            id: ROW_4,
            session: OTHER_SESSION,
            ..PENDING
        },
    ] {
        store_resolution(&transaction, resolution).await;
    }

    let resolutions = get_resolution_by_tally_session(&transaction, TENANT, EVENT, SESSION)
        .await
        .unwrap();
    let listed: Vec<(&str, TallySessionResolutionStatus)> = resolutions
        .iter()
        .map(|r| (r.id.as_str(), r.status.clone()))
        .collect();
    assert_eq!(
        listed,
        [
            (ROW_2, TallySessionResolutionStatus::Resolved),
            (ROW_3, TallySessionResolutionStatus::Pending),
            (ROW_1, TallySessionResolutionStatus::Pending),
        ]
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_listed_resolution_maps_every_column() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(
        &transaction,
        Resolution {
            status: "resolved",
            ..PENDING
        },
    )
    .await;
    transaction
        .execute(
            "UPDATE sequent_backend.tally_session_resolution
             SET resolution_data = $1, resolved_by_user = $2, resolved_at = $3,
                 last_updated_at = $3, labels = $4, annotations = $5
             WHERE id = $6",
            &[
                &serde_json::to_value(tie_break(Some(CANDIDATE_B))).unwrap(),
                &uuid(USER),
                &at("2026-01-05T00:00:00Z"),
                &json!({"origin": "tally"}),
                &json!({"note": "drawn by lot"}),
                &uuid(ROW_1),
            ],
        )
        .await
        .unwrap();

    let resolutions = get_resolution_by_tally_session(&transaction, TENANT, EVENT, SESSION)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&resolutions).unwrap(),
        json!([{
            "id": ROW_1,
            "tenant_id": TENANT,
            "election_event_id": EVENT,
            "tally_session_id": SESSION,
            "contest_id": CONTEST,
            "created_at": "2026-01-01T00:00:00Z",
            "last_updated_at": "2026-01-05T00:00:00Z",
            "resolution_type": "irv_tie_break",
            "status": "resolved",
            "resolution_data": serde_json::to_value(tie_break(Some(CANDIDATE_B))).unwrap(),
            "resolved_by_user": USER,
            "resolved_at": "2026-01-05T00:00:00Z",
            "labels": {"origin": "tally"},
            "annotations": {"note": "drawn by lot"},
        }])
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_cancelled_resolution_makes_the_session_resolutions_unreadable() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(&transaction, PENDING).await;
    store_resolution(
        &transaction,
        Resolution {
            id: ROW_2,
            status: "cancelled",
            ..PENDING
        },
    )
    .await;

    let error = get_resolution_by_tally_session(&transaction, TENANT, EVENT, SESSION)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("unknown variant `cancelled`"), "{error}");
    let pending = get_pending_resolutions(&transaction, TENANT, EVENT, SESSION)
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_resolution_type_without_a_variant_makes_the_pending_resolutions_unreadable() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(
        &transaction,
        Resolution {
            resolution_type: "manual_recount",
            ..PENDING
        },
    )
    .await;

    let error = get_pending_resolutions(&transaction, TENANT, EVENT, SESSION)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unknown variant `manual_recount`"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_resolution_with_the_default_empty_data_cannot_be_read() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(&transaction, PENDING).await;
    transaction
        .execute(
            "UPDATE sequent_backend.tally_session_resolution
             SET resolution_data = DEFAULT WHERE id = $1",
            &[&uuid(ROW_1)],
        )
        .await
        .unwrap();

    let error = get_pending_resolutions(&transaction, TENANT, EVENT, SESSION)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("missing field `tied_candidate_ids`"),
        "{error}"
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn submitting_a_pending_resolution_resolves_it_with_the_decision() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(&transaction, PENDING).await;

    submit_resolution(
        &transaction,
        TENANT,
        EVENT,
        ROW_1,
        tie_break(Some(CANDIDATE_A)),
        USER,
    )
    .await
    .unwrap();
    // last_updated_at keeps the value it had before the decision.
    assert_eq!(
        decision(&transaction, ROW_1).await,
        (
            "resolved".to_string(),
            serde_json::to_value(tie_break(Some(CANDIDATE_A))).unwrap(),
            Some(uuid(USER)),
            Some(true),
            at(PENDING.created_at),
        )
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_resolved_resolution_cannot_be_submitted_again() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(
        &transaction,
        Resolution {
            status: "resolved",
            ..PENDING
        },
    )
    .await;

    let error = submit_resolution(
        &transaction,
        TENANT,
        EVENT,
        ROW_1,
        tie_break(Some(CANDIDATE_A)),
        USER,
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("Resolution not found or already resolved: {ROW_1}")
    );
    assert_eq!(decision(&transaction, ROW_1).await, undecided("resolved"));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_resolution_of_another_event_cannot_be_submitted() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    store_resolution(
        &transaction,
        Resolution {
            event: OTHER_EVENT,
            ..PENDING
        },
    )
    .await;

    let error = submit_resolution(
        &transaction,
        TENANT,
        EVENT,
        ROW_1,
        tie_break(Some(CANDIDATE_A)),
        USER,
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("Resolution not found or already resolved: {ROW_1}")
    );
    assert_eq!(decision(&transaction, ROW_1).await, undecided("pending"));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_resolver_id_of_any_uuid_version_is_accepted() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(&transaction, PENDING).await;
    let version_one = "80000000-0000-1000-8000-000000000001";

    submit_resolution(
        &transaction,
        TENANT,
        EVENT,
        ROW_1,
        tie_break(Some(CANDIDATE_A)),
        version_one,
    )
    .await
    .unwrap();
    assert_eq!(
        decision(&transaction, ROW_1).await.2,
        Some(uuid(version_one))
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn updating_a_resolved_resolution_replaces_its_decision() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(
        &transaction,
        Resolution {
            status: "resolved",
            ..PENDING
        },
    )
    .await;
    transaction
        .execute(
            "UPDATE sequent_backend.tally_session_resolution
             SET resolved_by_user = $1, resolved_at = $2 WHERE id = $3",
            &[&uuid(OTHER_USER), &at("2026-01-05T00:00:00Z"), &uuid(ROW_1)],
        )
        .await
        .unwrap();

    update_resolution(
        &transaction,
        TENANT,
        EVENT,
        ROW_1,
        tie_break(Some(CANDIDATE_B)),
        USER,
    )
    .await
    .unwrap();
    assert_eq!(
        decision(&transaction, ROW_1).await,
        (
            "resolved".to_string(),
            serde_json::to_value(tie_break(Some(CANDIDATE_B))).unwrap(),
            Some(uuid(USER)),
            Some(true),
            at(PENDING.created_at),
        )
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn updating_a_pending_resolution_records_a_decision_but_leaves_it_pending() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    store_resolution(&transaction, PENDING).await;

    update_resolution(
        &transaction,
        TENANT,
        EVENT,
        ROW_1,
        tie_break(Some(CANDIDATE_B)),
        USER,
    )
    .await
    .unwrap();
    assert_eq!(
        decision(&transaction, ROW_1).await,
        (
            "pending".to_string(),
            serde_json::to_value(tie_break(Some(CANDIDATE_B))).unwrap(),
            Some(uuid(USER)),
            Some(true),
            at(PENDING.created_at),
        )
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn updating_an_unknown_resolution_fails() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;

    let error = update_resolution(
        &transaction,
        TENANT,
        EVENT,
        ROW_1,
        tie_break(Some(CANDIDATE_B)),
        USER,
    )
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), format!("Resolution not found: {ROW_1}"));
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn a_resolution_of_another_tenant_cannot_be_updated() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    stranger(&transaction).await;
    store_resolution(
        &transaction,
        Resolution {
            tenant: OTHER_TENANT,
            ..PENDING
        },
    )
    .await;

    let error = update_resolution(
        &transaction,
        TENANT,
        EVENT,
        ROW_1,
        tie_break(Some(CANDIDATE_B)),
        USER,
    )
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), format!("Resolution not found: {ROW_1}"));
    assert_eq!(decision(&transaction, ROW_1).await, undecided("pending"));
    transaction.rollback().await.unwrap();
}

/// Every identifier `world` creates, mapped to itself: `away` holds the same
/// ones in OTHER_EVENT, so an export of EVENT imports there unchanged.
fn same_ids() -> HashMap<String, String> {
    [
        ELECTION,
        OTHER_ELECTION,
        AREA,
        OTHER_AREA,
        SESSION,
        OTHER_SESSION,
        RESULTS,
        OTHER_RESULTS,
    ]
    .iter()
    .map(|id| (id.to_string(), id.to_string()))
    .collect()
}

/// The file name and contents of an exported tally file.
fn exported(export: anyhow::Result<(String, TempPath)>) -> (String, Vec<u8>) {
    let (file_name, path) = export.unwrap();
    (file_name, std::fs::read(&path).unwrap())
}

/// Imports a tally file into TENANT's OTHER_EVENT.
async fn import_into_away(
    tx: &Transaction<'_>,
    (file_name, csv): (String, Vec<u8>),
    replacements: HashMap<String, String>,
) -> anyhow::Result<()> {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(&csv).unwrap();
    process_tally_file(tx, &file, file_name, TENANT, OTHER_EVENT, replacements).await
}

/// Legacy CSV records are explicit wire values, independent of model serialization.
fn legacy_csv(header: &[&str], values: &[&str]) -> Vec<u8> {
    let mut writer = csv::Writer::from_writer(vec![]);
    writer.write_record(header).unwrap();
    writer.write_record(values).unwrap();
    writer.into_inner().unwrap()
}

fn assert_csv_fields(csv: &[u8], expected: &[(&str, &str)]) {
    let mut reader = csv::Reader::from_reader(csv);
    let header = reader.headers().unwrap().clone();
    let rows = reader.records().collect::<Result<Vec<_>, _>>().unwrap();
    let row = rows
        .iter()
        .find(|row| row.get(0) == Some(&format!("\"{ROW_1}\"")))
        .unwrap();
    for (name, value) in expected {
        let column = header.iter().position(|field| field == *name).unwrap();
        assert_eq!(row.get(column), Some(*value), "column {name}");
    }
}

fn tallied_election_result(id: &str, election: &str) -> ResultsElection {
    ResultsElection {
        id: id.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        results_event_id: RESULTS.to_string(),
        created_at: Some(local("2026-01-01T00:00:00Z")),
        last_updated_at: Some(local("2026-01-02T00:00:00Z")),
        ..election_result(election)
    }
}

#[tokio::test]
async fn election_results_survive_an_export_and_import_round_trip() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    let originals = vec![
        tallied_election_result(ROW_1, ELECTION),
        ResultsElection {
            blank_ballots: None,
            blank_ballots_percent: None,
            ..tallied_election_result(ROW_2, OTHER_ELECTION)
        },
    ];
    insert_many_results_elections(&transaction, originals.clone())
        .await
        .unwrap();

    let export = exported(export_results_election(&transaction, TENANT, EVENT).await);
    assert_csv_fields(
        &export.1,
        &[
            ("name", "\"General\""),
            ("elegible_census", "200"),
            ("total_voters", "150"),
            ("blank_ballots", "12"),
            ("blank_ballots_percent", "0.0625"),
            ("labels", r#"{"origin":"tally"}"#),
            ("annotations", r#"{"results_hash":"hash-0"}"#),
        ],
    );
    import_into_away(&transaction, export, same_ids())
        .await
        .unwrap();

    let mut imported = get_event_results_election(&transaction, TENANT, OTHER_EVENT)
        .await
        .unwrap();
    imported.sort_by(|a, b| a.election_id.cmp(&b.election_id));
    assert_eq!(imported.len(), originals.len(), "{imported:#?}");
    let expected: Vec<ResultsElection> = imported
        .iter()
        .zip(originals)
        .map(|(imported, original)| ResultsElection {
            id: imported.id.clone(),
            election_event_id: OTHER_EVENT.to_string(),
            ..original
        })
        .collect();
    assert_eq!(imported, expected);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn election_area_results_survive_an_export_and_import_round_trip() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    let originals = vec![
        election_area_result(AREA),
        ResultsElectionArea {
            id: ROW_2.to_string(),
            blank_ballots: None,
            blank_ballots_percent: None,
            ..election_area_result(OTHER_AREA)
        },
    ];
    insert_many_results_elections_areas(&transaction, originals.clone())
        .await
        .unwrap();

    let export = exported(export_results_election_area(&transaction, TENANT, EVENT).await);
    assert_csv_fields(
        &export.1,
        &[
            ("name", "\"North\""),
            ("blank_ballots", "12"),
            ("blank_ballots_percent", "0.375"),
        ],
    );
    import_into_away(&transaction, export, same_ids())
        .await
        .unwrap();

    let mut imported = get_event_results_election_area(&transaction, TENANT, OTHER_EVENT)
        .await
        .unwrap();
    imported.sort_by(|a, b| a.area_id.cmp(&b.area_id));
    assert_eq!(imported.len(), originals.len(), "{imported:#?}");
    let expected: Vec<ResultsElectionArea> = imported
        .iter()
        .zip(originals)
        .map(|(imported, original)| ResultsElectionArea {
            id: imported.id.clone(),
            election_event_id: OTHER_EVENT.to_string(),
            ..original
        })
        .collect();
    assert_eq!(imported, expected);
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_election_results_export_from_before_blank_ballots_still_imports() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    let original = tallied_election_result(ROW_1, ELECTION);
    let csv = legacy_csv(
        &[
            "id",
            "tenant_id",
            "election_event_id",
            "election_id",
            "results_event_id",
            "name",
            "elegible_census",
            "total_voters",
            "created_at",
            "last_updated_at",
            "labels",
            "annotations",
            "total_voters_percent",
            "documents",
        ],
        &[
            r#""90000000-0000-4000-8000-000000000001""#,
            r#""10000000-0000-4000-8000-000000000001""#,
            r#""20000000-0000-4000-8000-000000000001""#,
            r#""30000000-0000-4000-8000-000000000001""#,
            r#""70000000-0000-4000-8000-000000000001""#,
            r#""General""#,
            "200",
            "150",
            r#""2026-01-01T00:00:00Z""#,
            r#""2026-01-02T00:00:00Z""#,
            r#"{"origin":"tally"}"#,
            r#"{"results_hash":"hash-0"}"#,
            "0.75",
            r#"{"json":"results.json","html":"results.html"}"#,
        ],
    );

    let file_name = ETallyDocuments::RESULTS_ELECTION.to_file_name().to_string();
    import_into_away(&transaction, (file_name, csv), same_ids())
        .await
        .unwrap();
    let imported = get_event_results_election(&transaction, TENANT, OTHER_EVENT)
        .await
        .unwrap();
    assert_eq!(imported.len(), 1, "{imported:#?}");
    assert_eq!(
        imported[0],
        ResultsElection {
            id: imported[0].id.clone(),
            election_event_id: OTHER_EVENT.to_string(),
            blank_ballots: None,
            blank_ballots_percent: None,
            ..original
        }
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn an_election_area_results_export_from_before_blank_ballots_still_imports() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    let original = election_area_result(AREA);
    let csv = legacy_csv(
        &[
            "id",
            "tenant_id",
            "election_event_id",
            "election_id",
            "area_id",
            "results_event_id",
            "created_at",
            "last_updated_at",
            "documents",
            "name",
        ],
        &[
            r#""90000000-0000-4000-8000-000000000001""#,
            r#""10000000-0000-4000-8000-000000000001""#,
            r#""20000000-0000-4000-8000-000000000001""#,
            r#""30000000-0000-4000-8000-000000000001""#,
            r#""50000000-0000-4000-8000-000000000001""#,
            r#""70000000-0000-4000-8000-000000000001""#,
            r#""2026-01-01T00:00:00Z""#,
            r#""2026-01-02T00:00:00Z""#,
            r#"{"json":"results.json","html":"results.html"}"#,
            r#""North""#,
        ],
    );

    let file_name = ETallyDocuments::RESULTS_ELECTION_AREA
        .to_file_name()
        .to_string();
    import_into_away(&transaction, (file_name, csv), same_ids())
        .await
        .unwrap();
    let imported = get_event_results_election_area(&transaction, TENANT, OTHER_EVENT)
        .await
        .unwrap();
    assert_eq!(imported.len(), 1, "{imported:#?}");
    assert_eq!(
        imported[0],
        ResultsElectionArea {
            id: imported[0].id.clone(),
            election_event_id: OTHER_EVENT.to_string(),
            blank_ballots: None,
            blank_ballots_percent: None,
            ..original
        }
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn tally_executions_survive_an_export_and_import_round_trip() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    transaction
        .execute(
            "INSERT INTO sequent_backend.tally_session_execution (
                 id, tenant_id, election_event_id, created_at, last_updated_at, labels,
                 annotations, current_message_id, tally_session_id, session_ids, status,
                 results_event_id, documents, run_reason
             )
             VALUES ($1, $2, $3, $4, $5, $6, $7, 5, $8, '{1,2}', $9, $10, $11, 'RECOUNT')",
            &[
                &uuid(ROW_1),
                &uuid(TENANT),
                &uuid(EVENT),
                &at("2026-01-01T00:00:00Z"),
                &at("2026-01-02T00:00:00Z"),
                &json!({"origin": "tally"}),
                &json!({"note": "first run"}),
                &uuid(SESSION),
                &json!({"stage": "done"}),
                &uuid(RESULTS),
                &json!({"json": "execution.json"}),
            ],
        )
        .await
        .unwrap();
    let original = get_event_tally_session_executions(&transaction, TENANT, EVENT)
        .await
        .unwrap()
        .remove(0);

    let export = exported(export_tally_session_execution(&transaction, TENANT, EVENT).await);
    import_into_away(&transaction, export, same_ids())
        .await
        .unwrap();

    let imported = get_event_tally_session_executions(&transaction, TENANT, OTHER_EVENT)
        .await
        .unwrap();
    assert_eq!(imported.len(), 1, "{imported:#?}");
    // The import leaves documents and run_reason out on purpose.
    assert_eq!(
        imported[0],
        TallySessionExecution {
            id: imported[0].id.clone(),
            election_event_id: OTHER_EVENT.to_string(),
            documents: None,
            run_reason: None,
            ..original
        }
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn results_events_survive_an_export_and_import_round_trip() {
    let mut client = schema::pool().await.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    home(&transaction).await;
    away(&transaction).await;
    transaction
        .execute(
            "UPDATE sequent_backend.results_event
             SET name = 'First count', labels = $1, annotations = $2, documents = $3,
                 created_at = $4, last_updated_at = $5
             WHERE tenant_id = $6 AND election_event_id = $7 AND id = $8",
            &[
                &json!({"origin": "tally"}),
                &json!({"note": "recount"}),
                &documents_json(),
                &at("2026-01-01T00:00:00Z"),
                &at("2026-01-02T00:00:00Z"),
                &uuid(TENANT),
                &uuid(EVENT),
                &uuid(RESULTS),
            ],
        )
        .await
        .unwrap();
    let original = get_results_event_by_id(&transaction, TENANT, EVENT, RESULTS)
        .await
        .unwrap();

    let export = exported(export_results_event(&transaction, TENANT, EVENT).await);
    let mut reader = csv::Reader::from_reader(export.1.as_slice());
    assert_eq!(
        reader.headers().unwrap(),
        &csv::StringRecord::from(vec![
            "id",
            "tenant_id",
            "election_event_id",
            "name",
            "created_at",
            "last_updated_at",
            "labels",
            "annotations",
            "documents",
        ]),
    );
    let row = reader
        .records()
        .map(Result::unwrap)
        .find(|row| row.get(0) == Some(&format!("\"{RESULTS}\"")))
        .unwrap();
    assert_eq!(row.get(3), Some("\"First count\""));
    assert_eq!(row.get(6), Some(r#"{"origin":"tally"}"#));
    assert_eq!(row.get(7), Some(r#"{"note":"recount"}"#));
    let new_ids = HashMap::from([
        (RESULTS.to_string(), NEW_RESULTS.to_string()),
        (OTHER_RESULTS.to_string(), NEW_OTHER_RESULTS.to_string()),
    ]);
    import_into_away(&transaction, export, new_ids)
        .await
        .unwrap();

    let imported = get_results_event_by_id(&transaction, TENANT, OTHER_EVENT, NEW_RESULTS)
        .await
        .unwrap();
    assert_eq!(
        imported,
        ResultsEvent {
            id: NEW_RESULTS.to_string(),
            election_event_id: OTHER_EVENT.to_string(),
            ..original
        }
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn partial_blank_ballot_metrics_survive_election_and_area_csv_imports() {
    for (count, percent) in [(Some(12), None), (None, pct(0.375))] {
        let mut client = schema::pool().await.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        home(&transaction).await;
        away(&transaction).await;
        insert_many_results_elections(
            &transaction,
            vec![ResultsElection {
                blank_ballots: count,
                blank_ballots_percent: percent,
                ..tallied_election_result(ROW_1, ELECTION)
            }],
        )
        .await
        .unwrap();
        insert_many_results_elections_areas(
            &transaction,
            vec![ResultsElectionArea {
                blank_ballots: count,
                blank_ballots_percent: percent,
                ..election_area_result(AREA)
            }],
        )
        .await
        .unwrap();
        for export in [
            exported(export_results_election(&transaction, TENANT, EVENT).await),
            exported(export_results_election_area(&transaction, TENANT, EVENT).await),
        ] {
            import_into_away(&transaction, export, same_ids())
                .await
                .unwrap();
        }
        let elections = get_event_results_election(&transaction, TENANT, OTHER_EVENT)
            .await
            .unwrap();
        let areas = get_event_results_election_area(&transaction, TENANT, OTHER_EVENT)
            .await
            .unwrap();
        assert_eq!(elections.len(), 1);
        assert_eq!(areas.len(), 1);
        assert_eq!(
            (
                elections[0].blank_ballots,
                elections[0].blank_ballots_percent
            ),
            (count, percent)
        );
        assert_eq!(
            (areas[0].blank_ballots, areas[0].blank_ballots_percent),
            (count, percent)
        );
        transaction.rollback().await.unwrap();
    }
}
