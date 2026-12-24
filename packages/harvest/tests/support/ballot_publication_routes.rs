// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The ballot publication routes on the migrated test database: gold and
//! lockdown checks, and the task row a publish attempt completes or fails.

use crate::adapters::memory::electoral_log::LoggedEntry;
use crate::adapters::memory::task_ledger::MemoryTaskLedger;
use crate::adapters::memory::task_queue::MemoryTaskQueue;
use crate::route_services::rows::{self, Event};
use crate::route_services::{json, post, text, Services};
use crate::test_claims::Claims;
use chrono::Utc;
use electoral_log::messages::newtypes::BallotPublicationStage;
use rocket::http::Status;
use rocket::local::asynchronous::{Client, LocalResponse};
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};

/// Seed one already-authorized server result, then restore the marker before
/// any route or ordinary fixture write can use this pooled connection.
async fn trusted_seed(
    pool: &deadpool_postgres::Pool,
    sql: &str,
    params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) {
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let previous: Option<String> = tx
        .query_one("SELECT current_setting('sequent.trusted_write', true)", &[])
        .await
        .unwrap()
        .get(0);
    windmill::postgres::trusted_write(&tx).await.unwrap();
    tx.execute(sql, params).await.unwrap();
    tx.execute(
        "SELECT set_config('sequent.trusted_write', $1, true)",
        &[&previous.unwrap_or_default()],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// Generated event-level publication with the same target membership and
/// immutable root that the normal server completion workflow records.
async fn generated_publication(
    pool: &deadpool_postgres::Pool,
    event: &Event,
    published: bool,
) -> String {
    let tenant = uuid::Uuid::parse_str(&event.tenant_id).unwrap();
    let election_event =
        uuid::Uuid::parse_str(&event.election_event_id).unwrap();
    let id = uuid::Uuid::new_v4();
    let elections: Vec<uuid::Uuid> = rows::query(pool,
        "SELECT id FROM sequent_backend.election WHERE tenant_id=$1 AND election_event_id=$2 ORDER BY id",
        &[&tenant, &election_event],
    ).await.into_iter().map(|row| row.get(0)).collect();
    let annotations = published.then(|| serde_json::json!({
        windmill::domain::publication_files::FILES_ANNOTATION:
            windmill::domain::publication_files::publication_root(tenant, election_event, id, uuid::Uuid::new_v4())
    }));
    trusted_seed(pool,
        "INSERT INTO sequent_backend.ballot_publication
        (id,tenant_id,election_event_id,is_generated,election_ids,published_at,annotations)
        VALUES ($1,$2,$3,true,$4,CASE WHEN $5 THEN now() END,$6)",
        &[&id,&tenant,&election_event,&elections,&published,&annotations],
    ).await;
    id.to_string()
}

const USER_ID: &str = "publisher";

fn publisher(event: &Event) -> Claims {
    Claims::new(&event.tenant_id, USER_ID).roles([Permissions::PUBLISH_WRITE])
}

fn gold_publisher(event: &Event) -> Claims {
    publisher(event)
        .acr(&Permissions::GOLD.to_string())
        .auth_time(Utc::now().timestamp())
}

fn failure(message: &str) -> (Status, Value) {
    (
        Status::InternalServerError,
        json!({"message": message, "extensions": {"code": "InternalServerError"}}),
    )
}

async fn generate<'c>(client: &'c Client, event: &Event) -> LocalResponse<'c> {
    post(
        client,
        "/generate-ballot-publication",
        &gold_publisher(event),
        &json!({"election_event_id": event.election_event_id}),
    )
    .await
}

async fn publication_rows(
    services: &Services,
    event: &Event,
) -> Vec<tokio_postgres::Row> {
    rows::query(
        &services.hasura,
        "SELECT id, election_ids, election_id, created_by_user_id
         FROM sequent_backend.ballot_publication
         WHERE tenant_id = $1 AND election_event_id = $2",
        &[
            &uuid::Uuid::parse_str(&event.tenant_id).unwrap(),
            &uuid::Uuid::parse_str(&event.election_event_id).unwrap(),
        ],
    )
    .await
}

#[rocket::async_test]
async fn generation_commits_the_selected_elections_and_queues_its_tracked_task()
{
    for single_election in [false, true] {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let first = event.election(&services.hasura).await;
        let second = event.election(&services.hasura).await;
        let other = rows::event(&services.hasura).await;
        other.election(&services.hasura).await;
        let selected = single_election.then_some(first.clone());
        let (status, body) = json(post(
            &client,
            "/generate-ballot-publication",
            &gold_publisher(&event),
            &json!({"election_event_id": event.election_event_id, "election_id": selected}),
        ).await).await;
        assert_eq!(status, Status::Ok, "{body}");
        let publication_id = uuid::Uuid::parse_str(
            body["ballot_publication_id"].as_str().unwrap(),
        )
        .unwrap();
        let persisted = publication_rows(&services, &event).await;
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted[0].get::<_, uuid::Uuid>("id"), publication_id);
        assert_eq!(
            persisted[0].get::<_, String>("created_by_user_id"),
            USER_ID
        );
        assert_eq!(
            persisted[0].get::<_, Option<uuid::Uuid>>("election_id"),
            selected
                .as_deref()
                .map(|id| uuid::Uuid::parse_str(id).unwrap())
        );
        let mut expected = if single_election {
            vec![first]
        } else {
            vec![first, second]
        };
        expected.sort();
        let mut actual: Vec<String> = persisted[0]
            .get::<_, Vec<uuid::Uuid>>("election_ids")
            .iter()
            .map(ToString::to_string)
            .collect();
        actual.sort();
        assert_eq!(actual, expected);
        let tasks = services.ledger.tasks();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].task_type, "GENERATE_BALLOT_PUBLICATION");
        assert_eq!(tasks[0].execution_status, "IN_PROGRESS");
        assert_eq!(tasks[0].executed_by_user, USER_ID);
        assert_eq!(tasks[0].tenant_id, event.tenant_id);
        assert_eq!(
            tasks[0].election_event_id.as_deref(),
            Some(event.election_event_id.as_str())
        );
        assert_eq!(
            body,
            json!({
                "ballot_publication_id": publication_id,
                "task_execution": tasks[0],
                "skipped_elections": [],
            })
        );
        let sent = services.tasks.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].name, "update_election_event_ballot_styles");
        assert_eq!(
            sent[0].kwargs,
            json!({
                "tenant_id": event.tenant_id,
                "election_event_id": event.election_event_id,
                "ballot_publication_id": publication_id,
                "task_execution": tasks[0],
            })
        );
    }
}

#[rocket::async_test]
async fn generation_without_a_task_row_rolls_back_and_queues_nothing() {
    let services = Services::on_test_database()
        .await
        .with_ledger(MemoryTaskLedger::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.election(&services.hasura).await;
    assert_eq!(
        json(generate(&client, &event).await).await,
        failure("Could not generate the ballot publication.")
    );
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
    assert!(publication_rows(&services, &event).await.is_empty());
}

#[rocket::async_test]
async fn generation_rejected_by_the_broker_fails_its_task_and_rolls_back() {
    let services = Services::on_test_database()
        .await
        .with_tasks(MemoryTaskQueue::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.election(&services.hasura).await;
    assert_eq!(
        json(generate(&client, &event).await).await,
        failure("Could not generate the ballot publication.")
    );
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].execution_status, "FAILED");
    assert_eq!(
        tasks[0].logs,
        Some(json!([
            "Error: Failed to enqueue ballot style generation: forced shutdown"
        ]))
    );
    assert!(services.tasks.sent().is_empty());
    assert!(publication_rows(&services, &event).await.is_empty());
}

#[rocket::async_test]
async fn generation_that_cannot_link_its_task_fails_it_and_queues_nothing() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.election(&services.hasura).await;
    // Only this event's publications refuse the annotation with the task.
    let name = format!("refuse_{}", uuid::Uuid::new_v4().simple());
    services
        .hasura
        .get()
        .await
        .unwrap()
        .batch_execute(&format!(
            "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS
             $$ BEGIN RAISE EXCEPTION 'forced link failure'; END $$;
             CREATE TRIGGER {name} BEFORE UPDATE OF annotations
             ON sequent_backend.ballot_publication FOR EACH ROW
             WHEN (NEW.election_event_id = '{}') EXECUTE FUNCTION {name}()",
            event.election_event_id
        ))
        .await
        .unwrap();
    assert_eq!(
        json(generate(&client, &event).await).await,
        failure("Could not generate the ballot publication.")
    );
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].execution_status, "FAILED");
    let logs = tasks[0].logs.as_ref().unwrap().to_string();
    assert!(
        logs.contains("Failed to link the ballot publication to its task"),
        "{logs}"
    );
    assert!(services.tasks.sent().is_empty());
    assert!(publication_rows(&services, &event).await.is_empty());
}

#[rocket::async_test]
async fn generation_stops_before_writing_when_the_task_queues_are_unreachable()
{
    let services = Services::on_test_database()
        .await
        .with_tasks(MemoryTaskQueue::unreachable());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.election(&services.hasura).await;
    assert_eq!(
        json(generate(&client, &event).await).await,
        failure("Could not generate the ballot publication.")
    );
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
    assert!(publication_rows(&services, &event).await.is_empty());
}

#[rocket::async_test]
async fn generation_failure_still_rolls_back_when_the_task_cannot_be_failed() {
    let services = Services::on_test_database()
        .await
        .with_tasks(MemoryTaskQueue::refusing())
        .with_ledger(MemoryTaskLedger::refusing_updates());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.election(&services.hasura).await;
    assert_eq!(
        json(generate(&client, &event).await).await,
        failure("Could not generate the ballot publication.")
    );
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].execution_status, "IN_PROGRESS");
    assert!(services.tasks.sent().is_empty());
    assert!(publication_rows(&services, &event).await.is_empty());
}

#[rocket::async_test]
async fn a_locked_down_election_event_takes_no_new_ballot_publication() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event
        .present(&services.hasura, json!({"locked_down": "locked-down"}))
        .await;

    assert_eq!(
        json(generate(&client, &event).await).await,
        (
            Status::Forbidden,
            json!({"message": "Election event is locked down",
                "extensions": {"code": "Unauthorized"}})
        )
    );
}

#[rocket::async_test]
async fn ballot_publication_generation_hides_server_side_failures() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let unknown = Event {
        tenant_id: uuid::Uuid::new_v4().to_string(),
        election_event_id: uuid::Uuid::new_v4().to_string(),
    };
    let unreadable = rows::event(&services.hasura).await;
    unreadable
        .present(&services.hasura, json!({"locked_down": 7}))
        .await;

    for event in [&unknown, &unreadable] {
        assert_eq!(
            json(generate(&client, event).await).await,
            failure("Could not generate the ballot publication.")
        );
    }
}

async fn publish<'c>(
    client: &'c Client,
    event: &Event,
    ballot_publication_id: &str,
) -> LocalResponse<'c> {
    post(
        client,
        "/publish-ballot",
        &publisher(event),
        &json!({
            "election_event_id": event.election_event_id,
            "ballot_publication_id": ballot_publication_id,
        }),
    )
    .await
}

#[rocket::async_test]
async fn publishing_an_already_published_ballot_completes_its_task() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let publication =
        generated_publication(&services.hasura, &event, true).await;

    assert_eq!(
        json(publish(&client, &event, &publication).await).await,
        (Status::Ok, json!({ "ballot_publication_id": publication }))
    );
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task_type, "PUBLISH_BALLOT");
    assert_eq!(tasks[0].execution_status, "SUCCESS");
}

#[rocket::async_test]
async fn a_publication_that_cannot_be_published_fails_its_task_with_the_reason()
{
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let ungenerated = event
        .ballot_publication(&services.hasura, false, false)
        .await;
    let unknown = uuid::Uuid::new_v4().to_string();

    for (publication, reason) in [
        (unknown, "Can't find ballot publication"),
        (
            ungenerated,
            "Ballot publication not generated yet, can't publish.",
        ),
    ] {
        let tasks_before = services.ledger.tasks().len();
        let response = publish(&client, &event, &publication).await;
        let task = services.ledger.tasks()[tasks_before].clone();
        assert_eq!(
            json(response).await,
            failure(&format!("Publish task {} failed: {reason}", task.id))
        );
        assert_eq!(task.execution_status, "FAILED");
        assert_eq!(task.logs, Some(json!([format!("Error: {reason}")])));
        assert_eq!(
            services.electoral_log.entries().last(),
            Some(&LoggedEntry::BallotPublicationFailure {
                task_id: task.id.clone(),
                publication_id: publication.clone(),
                stage: BallotPublicationStage::Publish,
                message: reason.to_string(),
            })
        );
    }
}

#[rocket::async_test]
async fn a_failed_publish_whose_task_cannot_be_failed_says_so() {
    let services = Services::on_test_database()
        .await
        .with_ledger(MemoryTaskLedger::refusing_updates());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let unknown = uuid::Uuid::new_v4().to_string();

    let (status, body) = json(publish(&client, &event, &unknown).await).await;
    assert_eq!(status, Status::InternalServerError);
    assert_eq!(
        body["message"],
        "Publish task task-1 failed: Can't find ballot publication. The task failure could not be recorded: tasks_execution is unavailable"
    );
}

#[rocket::async_test]
async fn a_publish_whose_task_cannot_be_completed_is_reported_as_published() {
    let services = Services::on_test_database()
        .await
        .with_ledger(MemoryTaskLedger::refusing_updates());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let publication =
        generated_publication(&services.hasura, &event, true).await;

    assert_eq!(
        json(publish(&client, &event, &publication).await).await,
        failure("Ballot was published, but task task-1 could not be marked complete: tasks_execution is unavailable")
    );
}

#[rocket::async_test]
async fn a_publish_without_a_task_row_is_not_attempted() {
    let services = Services::on_test_database()
        .await
        .with_ledger(MemoryTaskLedger::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let publication =
        generated_publication(&services.hasura, &event, false).await;

    let (status, body) =
        json(publish(&client, &event, &publication).await).await;
    assert_eq!(status, Status::InternalServerError);
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .starts_with("tasks_execution is unavailable"),
        "{body}"
    );
    let published = rows::query(
        &services.hasura,
        "SELECT published_at FROM sequent_backend.ballot_publication
         WHERE id = $1 AND published_at IS NOT NULL",
        &[&uuid::Uuid::parse_str(&publication).unwrap()],
    )
    .await;
    assert!(published.is_empty());
}

#[rocket::async_test]
async fn the_changes_of_a_first_publication_have_nothing_to_compare_with() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let publication =
        generated_publication(&services.hasura, &event, false).await;

    let (status, body) = json(
        post(
            &client,
            "/get-ballot-publication-changes",
            &Claims::new(&event.tenant_id, USER_ID)
                .roles([Permissions::PUBLISH_READ]),
            &json!({
                "election_event_id": event.election_event_id,
                "ballot_publication_id": publication,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(
        body["current"]["ballot_publication_id"],
        publication.as_str()
    );
    assert_eq!(body["previous"], Value::Null);
}

#[rocket::async_test]
async fn the_changes_of_an_unknown_publication_are_a_server_error() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;

    let response = post(
        &client,
        "/get-ballot-publication-changes",
        &Claims::new(&event.tenant_id, USER_ID)
            .roles([Permissions::PUBLISH_READ]),
        &json!({
            "election_event_id": event.election_event_id,
            "ballot_publication_id": uuid::Uuid::new_v4().to_string(),
        }),
    )
    .await;
    let (status, message) = text(response).await;
    assert_eq!(status, Status::InternalServerError);
    assert!(
        message.contains("Can't find ballot publication"),
        "{message}"
    );
}

#[rocket::async_test]
async fn ballot_publication_routes_answer_500_when_the_database_is_unreachable()
{
    let services = Services::without_database();
    let client = services.client().await;
    let event = Event {
        tenant_id: uuid::Uuid::new_v4().to_string(),
        election_event_id: uuid::Uuid::new_v4().to_string(),
    };
    assert_eq!(
        json(generate(&client, &event).await).await,
        failure("Could not generate the ballot publication.")
    );
    let (status, body) =
        json(publish(&client, &event, "publication").await).await;
    assert_eq!(status, Status::InternalServerError);
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("Connection refused"),
        "{body}"
    );
    assert!(services.ledger.tasks().is_empty());
    let response = post(
        &client,
        "/get-ballot-publication-changes",
        &Claims::new(&event.tenant_id, USER_ID)
            .roles([Permissions::PUBLISH_READ]),
        &json!({"election_event_id": event.election_event_id,
            "ballot_publication_id": "publication"}),
    )
    .await;
    let (status, message) = text(response).await;
    assert_eq!(status, Status::InternalServerError);
    assert!(message.contains("Connection refused"), "{message}");
}

/// A generated publication of one election only, as publishing that
/// election's own configuration records it.
async fn election_publication(
    pool: &deadpool_postgres::Pool,
    event: &Event,
    election: &str,
) -> String {
    let tenant = uuid::Uuid::parse_str(&event.tenant_id).unwrap();
    let election_event =
        uuid::Uuid::parse_str(&event.election_event_id).unwrap();
    let election = uuid::Uuid::parse_str(election).unwrap();
    let id = uuid::Uuid::new_v4();
    let annotations = serde_json::json!({
        windmill::domain::publication_files::FILES_ANNOTATION:
            windmill::domain::publication_files::publication_root(tenant, election_event, id, uuid::Uuid::new_v4())
    });
    trusted_seed(pool,
        "INSERT INTO sequent_backend.ballot_publication
        (id,tenant_id,election_event_id,is_generated,election_id,election_ids,published_at,annotations)
        VALUES ($1,$2,$3,true,$4,ARRAY[$4]::uuid[],now(),$5)",
        &[&id,&tenant,&election_event,&election,&annotations],
    ).await;
    id.to_string()
}

/// Holds `publish-election-write`, not `publish-write`, and reaches the
/// elections labelled `label`.
fn election_publisher(event: &Event, label: &str) -> Claims {
    Claims::new(&event.tenant_id, USER_ID)
        .roles([Permissions::PUBLISH_ELECTION_WRITE])
        .permission_labels(&[label])
}

async fn publish_as<'c>(
    client: &'c Client,
    claims: &Claims,
    event: &Event,
    ballot_publication_id: &str,
) -> LocalResponse<'c> {
    post(
        client,
        "/publish-ballot",
        claims,
        &json!({
            "election_event_id": event.election_event_id,
            "ballot_publication_id": ballot_publication_id,
        }),
    )
    .await
}

#[rocket::async_test]
async fn an_election_publisher_publishes_its_own_elections_publication() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election = event.labelled_election(&services.hasura, "post-a").await;
    let publication =
        election_publication(&services.hasura, &event, &election).await;

    let claims = election_publisher(&event, "post-a");
    assert_eq!(
        json(publish_as(&client, &claims, &event, &publication).await).await,
        (Status::Ok, json!({ "ballot_publication_id": publication }))
    );
}

#[rocket::async_test]
async fn an_election_publisher_cannot_publish_the_whole_election_event() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.labelled_election(&services.hasura, "post-a").await;
    let publication =
        generated_publication(&services.hasura, &event, true).await;

    let claims = election_publisher(&event, "post-a");
    let response = publish_as(&client, &claims, &event, &publication).await;
    assert_eq!(response.status(), Status::Forbidden);
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn an_election_publisher_cannot_publish_another_posts_publication() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let other = event.labelled_election(&services.hasura, "post-b").await;
    let publication =
        election_publication(&services.hasura, &event, &other).await;

    let claims = election_publisher(&event, "post-a");
    let response = publish_as(&client, &claims, &event, &publication).await;
    assert_ne!(response.status(), Status::Ok);
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn an_election_publisher_cannot_generate_the_whole_election_events_publication(
) {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.labelled_election(&services.hasura, "post-a").await;

    let claims = election_publisher(&event, "post-a")
        .acr(&Permissions::GOLD.to_string())
        .auth_time(Utc::now().timestamp());
    let response = post(
        &client,
        "/generate-ballot-publication",
        &claims,
        &json!({"election_event_id": event.election_event_id}),
    )
    .await;
    assert_eq!(response.status(), Status::Unauthorized);
    assert!(publication_rows(&services, &event).await.is_empty());
}

async fn review_as<'c>(
    client: &'c Client,
    claims: &Claims,
    event: &Event,
    ballot_publication_id: &str,
) -> LocalResponse<'c> {
    post(
        client,
        "/check-ballot-publication-design",
        claims,
        &json!({
            "election_event_id": event.election_event_id,
            "ballot_publication_id": ballot_publication_id,
        }),
    )
    .await
}

/// Whether the publication is still an unpublished draft.
async fn still_a_draft(services: &Services, event: &Event, id: &str) -> bool {
    rows::query(
        &services.hasura,
        "SELECT published_at IS NULL AND deleted_at IS NULL
         FROM sequent_backend.ballot_publication
         WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3",
        &[
            &uuid::Uuid::parse_str(&event.tenant_id).unwrap(),
            &uuid::Uuid::parse_str(&event.election_event_id).unwrap(),
            &uuid::Uuid::parse_str(id).unwrap(),
        ],
    )
    .await[0]
        .get(0)
}

#[rocket::async_test]
async fn reviewing_a_draft_design_changes_nothing_and_is_not_for_voting() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let publication =
        generated_publication(&services.hasura, &event, false).await;
    let reviewer = Claims::new(&event.tenant_id, USER_ID)
        .roles([Permissions::PUBLISH_READ]);

    let first =
        json(review_as(&client, &reviewer, &event, &publication).await).await;
    assert_eq!(first.0, Status::Ok, "{}", first.1);
    assert_eq!(first.1["ballot_publication_id"], publication.as_str());
    assert_eq!(first.1["published"], false);
    // Not imported from a signed package: nothing to compare.
    assert_eq!(first.1["signed"], Value::Null);
    // No ballot with an official key: never for voting.
    assert_eq!(first.1["official_keys"], false);

    // Reviewing again answers the same and still changes nothing.
    let second =
        json(review_as(&client, &reviewer, &event, &publication).await).await;
    assert_eq!(second, first);
    assert!(still_a_draft(&services, &event, &publication).await);
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn a_design_review_stays_within_the_reviewers_posts() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let other = event.labelled_election(&services.hasura, "post-b").await;
    let publication =
        election_publication(&services.hasura, &event, &other).await;

    let reviewer = Claims::new(&event.tenant_id, USER_ID)
        .roles([Permissions::PUBLISH_READ])
        .permission_labels(&["post-a"]);
    let response = review_as(&client, &reviewer, &event, &publication).await;
    assert_ne!(response.status(), Status::Ok);
    assert!(services.ledger.tasks().is_empty());
}

async fn design_publish_as<'c>(
    client: &'c Client,
    claims: &Claims,
    event: &Event,
    ballot_publication_id: &str,
) -> LocalResponse<'c> {
    post(
        client,
        "/design-publish-ballot",
        claims,
        &json!({
            "election_event_id": event.election_event_id,
            "ballot_publication_id": ballot_publication_id,
        }),
    )
    .await
}

/// Whether the publication was design published.
async fn design_published(services: &Services, id: &str) -> bool {
    rows::query(
        &services.hasura,
        "SELECT design_published_at IS NOT NULL
         FROM sequent_backend.ballot_publication WHERE id = $1",
        &[&uuid::Uuid::parse_str(id).unwrap()],
    )
    .await[0]
        .get(0)
}

#[rocket::async_test]
async fn design_publish_needs_a_signed_configuration_and_publishes_nothing() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let publication =
        generated_publication(&services.hasura, &event, false).await;

    let (status, body) = json(
        design_publish_as(&client, &publisher(&event), &event, &publication)
            .await,
    )
    .await;
    assert_eq!(status, Status::BadRequest, "{body}");
    assert!(
        body.to_string().contains("signed"),
        "a newly signed revision is asked for: {body}"
    );
    assert!(!design_published(&services, &publication).await);
    assert!(still_a_draft(&services, &event, &publication).await);
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn an_election_publisher_cannot_design_publish_another_posts_publication()
{
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let other = event.labelled_election(&services.hasura, "post-b").await;
    let publication =
        election_publication(&services.hasura, &event, &other).await;

    let claims = election_publisher(&event, "post-a");
    let response =
        design_publish_as(&client, &claims, &event, &publication).await;
    assert_ne!(response.status(), Status::Ok);
    assert!(!design_published(&services, &publication).await);
    assert!(services.ledger.tasks().is_empty());
}
