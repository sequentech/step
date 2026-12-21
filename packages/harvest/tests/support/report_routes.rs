// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The report routes: the documents and reports they read on the migrated
//! test database, the task rows they write, the tasks they send and the
//! secret-attribute reads they log.

use crate::adapters::memory::electoral_log::{
    LoggedEntry, MemoryElectoralLogs,
};
use crate::adapters::memory::task_ledger::MemoryTaskLedger;
use crate::adapters::memory::task_queue::MemoryTaskQueue;
use crate::adapters::memory::vault::MemoryVault;
use crate::route_services::rows::{self, Event};
use crate::route_services::{json, post, text, Services};
use crate::test_claims::Claims;
use rocket::http::Status;
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};
use windmill::postgres::tally_provenance::{
    self, ListedResultsEvent, TallyBinding,
};
use windmill::services::electoral_log::VoterSecretAttributeAction;

const USER_ID: &str = "report-admin";
const USERNAME: &str = "report.admin";
const TEMPLATE_ALIAS: &str = "voter-credentials";

fn reader(event: &Event, permissions: &[Permissions]) -> Claims {
    Claims::new(&event.tenant_id, USER_ID)
        .username(USERNAME)
        .roles(permissions)
}

async fn html_document(services: &Services, event: &Event) -> String {
    event
        .document(&services.hasura, "report.html", "text/html", Some(10))
        .await
}

fn render_request(event: &Event, document_id: &str) -> Value {
    json!({
        "document_id": document_id,
        "election_event_id": event.election_event_id,
    })
}

/// A render of `document_id` with the PDF options of `tally_session_id`.
fn render_request_in(
    event: &Event,
    document_id: &str,
    tally_session_id: &str,
) -> Value {
    json!({
        "document_id": document_id,
        "election_event_id": event.election_event_id,
        "tally_session_id": tally_session_id,
    })
}

fn uuid_of(id: &str) -> uuid::Uuid {
    uuid::Uuid::parse_str(id).expect("fixture ids are UUIDs")
}

/// An HTML report of a tally of `election_id`, as the tally stores it: the
/// Post's results list it, and the tally worker records the results event
/// as its tally session's. Returns the report, the tally session and the
/// results event.
async fn tally_results_html(
    services: &Services,
    event: &Event,
    election_id: &str,
) -> (String, String, String) {
    let session = event
        .tally_session(&services.hasura, &[election_id.to_string()], "SUCCESS")
        .await;
    let html = html_document(services, event).await;
    let results = event.results_event(&services.hasura, json!({})).await;
    event
        .results_election(
            &services.hasura,
            &results,
            election_id,
            json!({"html": html}),
        )
        .await;
    event
        .tally_results(
            &services.hasura,
            &results,
            &session,
            &[election_id.to_string()],
        )
        .await;
    (html, session, results)
}

/// [`tally_results_html`] without its results event.
async fn tally_html(
    services: &Services,
    event: &Event,
    election_id: &str,
) -> (String, String) {
    let (html, session, _) =
        tally_results_html(services, event, election_id).await;
    (html, session)
}

#[rocket::async_test]
async fn rendering_an_html_document_queues_its_pdf_behind_a_task_row() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election = event.election(&services.hasura).await;
    let (document_id, session) = tally_html(&services, &event, &election).await;

    let (status, body) = json(
        post(
            &client,
            "/render-document-pdf",
            &reader(&event, &[Permissions::REPORT_READ]),
            &render_request_in(&event, &document_id, &session),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");

    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task_type, "RENDER_DOCUMENT_PDF");
    assert_eq!(tasks[0].tenant_id, event.tenant_id);
    assert_eq!(
        tasks[0].election_event_id.as_deref(),
        Some(event.election_event_id.as_str())
    );
    assert_eq!(tasks[0].executed_by_user, USER_ID);
    assert_eq!(body["task_execution"]["id"], tasks[0].id.as_str());

    let sent = services.tasks.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].name, "render_document_pdf");
    let kwargs = &sent[0].kwargs;
    // The PDF is written to a new document named in the response.
    assert_eq!(kwargs["document_id"], document_id.as_str());
    assert_eq!(kwargs["output_document_id"], body["document_id"]);
    assert_ne!(body["document_id"], document_id.as_str());
    assert_eq!(kwargs["task_execution"]["id"], tasks[0].id.as_str());
    assert_eq!(kwargs["executer_username"], USERNAME);
    // The PDF uses the options of its report's own tally, in its event.
    assert_eq!(kwargs["tally_session_id"], session.as_str());
    assert_eq!(
        kwargs["election_event_id"],
        event.election_event_id.as_str()
    );
}

// A render uses a tally's PDF options only when that tally is the report's
// own, read from the rows the tally wrote, never from the request: any
// other tally session is refused before a task row is written or a task is
// sent, as /generate-transmission-report refuses a tally session that does
// not count its election.

#[rocket::async_test]
async fn a_render_with_a_tally_session_that_is_not_the_reports_is_refused() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let first = event.election(&services.hasura).await;
    let second = event.election(&services.hasura).await;
    let (html, _) = tally_html(&services, &event, &first).await;
    let (_, other_session) = tally_html(&services, &event, &second).await;
    let unlisted = html_document(&services, &event).await;

    for (body, expected) in [
        (
            render_request_in(&event, &html, &other_session),
            format!("Tally session {other_session} is not the document's"),
        ),
        (
            render_request_in(&event, &html, "tally-session"),
            "Invalid tally session id".to_string(),
        ),
        (
            render_request_in(&event, &unlisted, "tally-session"),
            "Invalid tally session id".to_string(),
        ),
    ] {
        let response = post(
            &client,
            "/render-document-pdf",
            &reader(&event, &[Permissions::REPORT_READ]),
            &body,
        )
        .await;
        assert_eq!(text(response).await, (Status::BadRequest, expected));
    }
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());

    // A report no recorded tally lists is rendered without a tally's
    // options, also when the request names a tally session
    // (LegacyTallyPolicy::DefaultPdfOptions): the session is not sent.
    for body in [
        render_request(&event, &unlisted),
        render_request_in(&event, &unlisted, &other_session),
        json!({"document_id": unlisted, "tally_session_id": other_session}),
    ] {
        let (status, answer) = json(
            post(
                &client,
                "/render-document-pdf",
                &reader(&event, &[Permissions::REPORT_READ]),
                &body,
            )
            .await,
        )
        .await;
        assert_eq!(status, Status::Ok, "{answer}");
    }
    let sent = services.tasks.sent();
    assert_eq!(sent.len(), 3);
    for task in &sent {
        assert!(task.kwargs["tally_session_id"].is_null(), "{}", task.kwargs);
    }
}

// The tally session and execution rows are editable by admin-user: what
// they say never binds a report to a tally session, nor unbinds one. Only
// the results event the tally worker recorded for its session does.

/// A report keeps its own tally when its session's elections and its
/// execution's results and files are cleared, and a session whose execution
/// is made to list the report (or its results) is refused; a report that no
/// recorded tally lists gets no tally from such an execution either.
#[rocket::async_test]
async fn edited_or_fabricated_tally_rows_neither_bind_nor_unbind_a_report() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let first = event.election(&services.hasura).await;
    let second = event.election(&services.hasura).await;
    let (html, session, results) =
        tally_results_html(&services, &event, &first).await;
    let (_, other_session) = tally_html(&services, &event, &second).await;
    let unlisted = html_document(&services, &event).await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session SET election_ids = '{}'
         WHERE id = $1",
        &[&uuid_of(&session)],
    )
    .await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution
         SET results_event_id = NULL, documents = '{}'
         WHERE tally_session_id = $1",
        &[&uuid_of(&session)],
    )
    .await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution
         SET results_event_id = $2, documents = $3
         WHERE tally_session_id = $1",
        &[
            &uuid_of(&other_session),
            &uuid_of(&results),
            &json!({"html": html, "sqlite": unlisted}),
        ],
    )
    .await;

    let response = post(
        &client,
        "/render-document-pdf",
        &reader(&event, &[Permissions::REPORT_READ]),
        &render_request_in(&event, &html, &other_session),
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::BadRequest,
            format!("Tally session {other_session} is not the document's"),
        )
    );
    assert!(services.tasks.sent().is_empty());

    for (document, requested, queued) in [
        (&unlisted, &other_session, Value::Null),
        (&html, &session, json!(session)),
    ] {
        let (status, body) = json(
            post(
                &client,
                "/render-document-pdf",
                &reader(&event, &[Permissions::REPORT_READ]),
                &render_request_in(&event, document, requested),
            )
            .await,
        )
        .await;
        assert_eq!(status, Status::Ok, "{body}");
        let sent = services.tasks.sent();
        let kwargs = &sent.last().expect("a queued render").kwargs;
        assert_eq!(kwargs["document_id"], document.as_str());
        assert_eq!(kwargs["tally_session_id"], queued);
    }
}

/// The archive a render takes its PDF options from is the results event that
/// lists the report, as the tally worker recorded it for the report's
/// session: not a newer results event of that session, nor the one a newer
/// or fabricated execution of it names. A regression guard: the newer results
/// event here does not list the report, so this also held before; a second
/// results event that lists it is refused, as
/// a_report_two_results_events_list_is_not_rendered checks.
#[rocket::async_test]
async fn a_newer_execution_does_not_change_the_results_a_render_uses() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let election = event.election(&services.hasura).await;
    let (html, session, results) =
        tally_results_html(&services, &event, &election).await;
    let other_results = event.results_event(&services.hasura, json!({})).await;
    event
        .tally_results(
            &services.hasura,
            &other_results,
            &session,
            &[election.clone()],
        )
        .await;
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.tally_session_execution
            (tenant_id, election_event_id, tally_session_id,
             current_message_id, status, results_event_id, documents,
             created_at)
         VALUES ($1, $2, $3, 1,
            '{\"logs\": [], \"trustees\": [], \"elections_status\": []}',
            $4, $5, now() + interval '1 day')",
        &[
            &uuid_of(&event.tenant_id),
            &uuid_of(&event.election_event_id),
            &uuid_of(&session),
            &uuid_of(&other_results),
            &json!({"html": html}),
        ],
    )
    .await;

    let mut db = services.hasura.get().await.expect("a connection");
    let tx = db.transaction().await.expect("a transaction");
    let listed = tally_provenance::get_document_tally_bindings(
        &tx,
        &event.tenant_id,
        &html,
    )
    .await
    .expect("the report's tallies");
    assert_eq!(
        listed,
        vec![ListedResultsEvent {
            election_event_id: uuid_of(&event.election_event_id),
            results_event_id: uuid_of(&results),
            tally_session_id: Some(uuid_of(&session)),
        }]
    );
    assert_eq!(
        tally_provenance::bound_tally(
            Some(session.as_str()),
            Some(event.election_event_id.as_str()),
            &listed,
            tally_provenance::LEGACY_TALLY_POLICY,
        ),
        Ok(Some(TallyBinding {
            tally_session_id: session.clone(),
            results_event_id: results,
        }))
    );
    drop(tx);

    // The route queues the report's own session; the worker binds it to the
    // same results event again.
    let client = services.client().await;
    let (status, body) = json(
        post(
            &client,
            "/render-document-pdf",
            &reader(&event, &[Permissions::REPORT_READ]),
            &render_request_in(&event, &html, &session),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    let sent = services.tasks.sent();
    assert_eq!(sent[0].kwargs["tally_session_id"], session.as_str());
}

// The rows that list a report are read by tenant and document id, in every
// event, and must place it in one event, its row's, and under at most one
// results event; otherwise the render is refused (403) before a task row is
// written or a task is sent.

/// Asserts that rendering `body` is refused with 403 and `message`, and
/// that no task row is written and no task is sent.
async fn assert_render_refused(
    services: &Services,
    event: &Event,
    body: &Value,
    message: &str,
) {
    let client = services.client().await;
    for labels in [&[][..], &["north"][..]] {
        let response = post(
            &client,
            "/render-document-pdf",
            &reader(event, &[Permissions::REPORT_READ])
                .permission_labels(labels),
            body,
        )
        .await;
        assert_eq!(
            text(response).await,
            (Status::Forbidden, message.to_string()),
            "{labels:?}"
        );
    }
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
}

const OUTSIDE_ITS_EVENT: &str =
    "The document is not of the election event that lists it";

/// A report that two results events of its event list is refused, with or
/// without a tally session: which tally's options it takes is not known.
#[rocket::async_test]
async fn a_report_two_results_events_list_is_not_rendered() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let election = event.election(&services.hasura).await;
    let (html, session) = tally_html(&services, &event, &election).await;
    let second = event.results_event(&services.hasura, json!({})).await;
    event
        .results_election(
            &services.hasura,
            &second,
            &election,
            json!({"html": html}),
        )
        .await;
    event
        .tally_results(&services.hasura, &second, &session, &[election])
        .await;

    for body in [
        render_request(&event, &html),
        render_request_in(&event, &html, &session),
    ] {
        assert_render_refused(
            &services,
            &event,
            &body,
            "The document is listed by more than one results event",
        )
        .await;
    }
}

/// A report whose row is moved to no event, or to another event, and a
/// report that the rows of two events list, are not rendered.
#[rocket::async_test]
async fn a_report_outside_the_event_that_lists_it_is_not_rendered() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let other = rows::event_of(&services.hasura, &event.tenant_id).await;
    let election = event.election(&services.hasura).await;
    let other_election = other.election(&services.hasura).await;
    let (moved, session) = tally_html(&services, &event, &election).await;
    let elsewhere = Some(uuid_of(&other.election_event_id));
    for (moved_to, body) in [
        (
            None,
            json!({"document_id": moved, "tally_session_id": session}),
        ),
        (elsewhere, json!({"document_id": moved})),
        (elsewhere, render_request_in(&other, &moved, &session)),
    ] {
        rows::execute(
            &services.hasura,
            "UPDATE sequent_backend.document SET election_event_id = $2
             WHERE id = $1",
            &[&uuid_of(&moved), &moved_to],
        )
        .await;
        assert_render_refused(&services, &event, &body, OUTSIDE_ITS_EVENT)
            .await;
    }

    let (twice, _) = tally_html(&services, &event, &election).await;
    let results = other.results_event(&services.hasura, json!({})).await;
    other
        .results_election(
            &services.hasura,
            &results,
            &other_election,
            json!({"html": twice}),
        )
        .await;
    assert_render_refused(
        &services,
        &event,
        &render_request(&event, &twice),
        OUTSIDE_ITS_EVENT,
    )
    .await;
}

/// A request that leaves the event out queues the PDF in the report's own
/// event, so the PDF is stored there and keeps the report's Posts.
#[rocket::async_test]
async fn a_render_without_its_event_is_queued_in_the_reports_event() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election = event.election(&services.hasura).await;
    let (html, session) = tally_html(&services, &event, &election).await;

    let (status, body) = json(
        post(
            &client,
            "/render-document-pdf",
            &reader(&event, &[Permissions::REPORT_READ]),
            &json!({"document_id": html, "tally_session_id": session}),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        tasks[0].election_event_id.as_deref(),
        Some(event.election_event_id.as_str())
    );
    let sent = services.tasks.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].kwargs["election_event_id"],
        event.election_event_id.as_str()
    );
    assert_eq!(sent[0].kwargs["tally_session_id"], session.as_str());
}

#[rocket::async_test]
async fn only_html_documents_with_a_media_type_are_rendered() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let csv = event
        .document(&services.hasura, "report.csv", "text/csv", Some(10))
        .await;
    let untyped = uuid::Uuid::new_v4();
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.document (id, tenant_id, election_event_id, name)
         VALUES ($1, $2, $3, 'untyped')",
        &[
            &untyped,
            &uuid::Uuid::parse_str(&event.tenant_id).unwrap(),
            &uuid::Uuid::parse_str(&event.election_event_id).unwrap(),
        ],
    )
    .await;
    let missing = uuid::Uuid::new_v4().to_string();

    for (document_id, expected) in [
        (
            csv.clone(),
            (
                Status::InternalServerError,
                "Invalid document type: text/csv".to_string(),
            ),
        ),
        (
            untyped.to_string(),
            (
                Status::InternalServerError,
                format!("Document {untyped}: missing media type"),
            ),
        ),
        (
            missing.clone(),
            (Status::NotFound, format!("Document not found: {missing}")),
        ),
    ] {
        let response = post(
            &client,
            "/render-document-pdf",
            &reader(&event, &[Permissions::REPORT_READ]),
            &render_request(&event, &document_id),
        )
        .await;
        assert_eq!(text(response).await, expected);
    }
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
}

#[rocket::async_test]
async fn a_render_that_cannot_be_enqueued_leaves_its_task_row_in_progress() {
    // Unlike the user tasks, this route does not fail the row it wrote.
    let services = Services::on_test_database()
        .await
        .with_tasks(MemoryTaskQueue::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let document_id = html_document(&services, &event).await;

    let response = post(
        &client,
        "/render-document-pdf",
        &reader(&event, &[Permissions::REPORT_READ]),
        &render_request(&event, &document_id),
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::InternalServerError,
            "Error publishing task render_document_pdf ForcedShutdown".into()
        )
    );
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].execution_status, "IN_PROGRESS");
}

#[rocket::async_test]
async fn a_render_the_task_queues_cannot_take_writes_no_task_row() {
    let services = Services::on_test_database()
        .await
        .with_tasks(MemoryTaskQueue::unreachable());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let document_id = html_document(&services, &event).await;

    let response = post(
        &client,
        "/render-document-pdf",
        &reader(&event, &[Permissions::REPORT_READ]),
        &render_request(&event, &document_id),
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::InternalServerError,
            "The task queues are not available: Timed out connecting to the task-queue database"
                .into()
        )
    );
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn a_render_whose_task_row_cannot_be_written_is_not_queued() {
    let services = Services::on_test_database()
        .await
        .with_ledger(MemoryTaskLedger::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let document_id = html_document(&services, &event).await;

    let response = post(
        &client,
        "/render-document-pdf",
        &reader(&event, &[Permissions::REPORT_READ]),
        &render_request(&event, &document_id),
    )
    .await;
    let (status, message) = text(response).await;
    assert_eq!(status, Status::InternalServerError);
    assert!(
        message.starts_with(
            "Failed to insert task execution record: tasks_execution is unavailable"
        ),
        "{message}"
    );
    assert!(services.tasks.sent().is_empty());
}

fn ballot_images(event: &Event) -> Value {
    json!({
        "type": "BallotImages",
        "election_event_id": event.election_event_id,
        "election_id": "election",
        "tally_session_id": "tally-session",
    })
}

#[rocket::async_test]
async fn ballot_images_are_generated_by_a_task_for_their_event() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;

    let (status, body) = json(
        post(
            &client,
            "/generate-template",
            &reader(&event, &[Permissions::REPORT_READ]),
            &ballot_images(&event),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task_type, "GENERATE_REPORT");
    assert_eq!(
        tasks[0].election_event_id.as_deref(),
        Some(event.election_event_id.as_str())
    );
    let sent = services.tasks.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].name, "generate_template");
    assert_eq!(sent[0].kwargs["document_id"], body["document_id"]);
    assert_eq!(sent[0].kwargs["input"], ballot_images(&event));
}

/// VVPAT, the second type of ballot images (sequentech/meta#15669), goes
/// through the same route and task.
#[rocket::async_test]
async fn vvpat_is_generated_by_the_ballot_images_task_for_its_event() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let mut vvpat = ballot_images(&event);
    vvpat["type"] = json!("Vvpat");

    let (status, body) = json(
        post(
            &client,
            "/generate-template",
            &reader(&event, &[Permissions::REPORT_READ]),
            &vvpat,
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(
        tasks[0].election_event_id.as_deref(),
        Some(event.election_event_id.as_str())
    );
    let sent = services.tasks.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].name, "generate_template");
    assert_eq!(sent[0].kwargs["input"], vvpat);
}

#[rocket::async_test]
async fn ballot_images_that_cannot_be_enqueued_are_a_server_error() {
    let services = Services::on_test_database()
        .await
        .with_tasks(MemoryTaskQueue::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;

    let response = post(
        &client,
        "/generate-template",
        &reader(&event, &[Permissions::REPORT_READ]),
        &ballot_images(&event),
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::InternalServerError,
            "Error generating template: ForcedShutdown".into()
        )
    );
}

fn report_request(tenant_id: &str, report_id: &str) -> Value {
    json!({"report_id": report_id, "tenant_id": tenant_id, "report_mode": "REAL"})
}

/// What generating a real report needs: reading reports and generating them.
const GENERATOR: [Permissions; 2] =
    [Permissions::REPORT_READ, Permissions::REPORT_GENERATE];
/// A generator who may also read voters, as the list of voters who voted
/// names them.
const VOTER_LIST_GENERATOR: [Permissions; 3] = [
    Permissions::REPORT_READ,
    Permissions::REPORT_GENERATE,
    Permissions::VOTER_READ,
];

#[rocket::async_test]
async fn a_report_of_another_tenant_is_refused_before_it_is_read() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let caller = rows::event(&services.hasura).await;
    let other = rows::event(&services.hasura).await;
    let report_id = other
        .report(&services.hasura, "OV_WHO_VOTED", TEMPLATE_ALIAS)
        .await;

    let (status, _) = text(
        post(
            &client,
            "/generate-report",
            &reader(&caller, &GENERATOR),
            &report_request(&other.tenant_id, &report_id),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Unauthorized);
    // Naming the caller's own tenant does not reach the other tenant's report.
    let response = post(
        &client,
        "/generate-report",
        &reader(&caller, &GENERATOR),
        &report_request(&caller.tenant_id, &report_id),
    )
    .await;
    assert_eq!(
        text(response).await,
        (Status::NotFound, "Report not found".into())
    );
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
}

#[rocket::async_test]
async fn a_report_requested_for_another_event_is_refused() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let report_id = event
        .report(&services.hasura, "OV_WHO_VOTED", TEMPLATE_ALIAS)
        .await;
    let mut request = report_request(&event.tenant_id, &report_id);
    request["election_event_id"] = json!(uuid::Uuid::new_v4().to_string());

    let response = post(
        &client,
        "/generate-report",
        &reader(&event, &GENERATOR),
        &request,
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::BadRequest,
            "The report belongs to another election event".into()
        )
    );
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn generating_a_report_needs_generate_and_previewing_it_needs_preview() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let report_id = event
        .report(&services.hasura, "OV_WHO_VOTED", TEMPLATE_ALIAS)
        .await;
    let mut preview = report_request(&event.tenant_id, &report_id);
    preview["report_mode"] = json!("PREVIEW");

    for (permissions, request) in [
        (
            vec![Permissions::REPORT_READ],
            report_request(&event.tenant_id, &report_id),
        ),
        (
            vec![Permissions::REPORT_READ, Permissions::REPORT_PREVIEW],
            report_request(&event.tenant_id, &report_id),
        ),
        (
            vec![Permissions::REPORT_READ, Permissions::REPORT_GENERATE],
            preview.clone(),
        ),
    ] {
        let response = post(
            &client,
            "/generate-report",
            &reader(&event, &permissions),
            &request,
        )
        .await;
        assert_eq!(response.status(), Status::Unauthorized, "{permissions:?}");
    }
    assert!(services.ledger.tasks().is_empty());

    let response = post(
        &client,
        "/generate-report",
        &reader(
            &event,
            &[Permissions::REPORT_READ, Permissions::REPORT_PREVIEW],
        ),
        &preview,
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
    assert_eq!(services.tasks.sent()[0].kwargs["report_mode"], "PREVIEW");
}

#[rocket::async_test]
async fn the_list_of_voters_who_voted_is_generated_for_all_posts_by_a_task() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let report_id = event
        .report(&services.hasura, "OV_WHO_VOTED", TEMPLATE_ALIAS)
        .await;

    let (status, body) = json(
        post(
            &client,
            "/generate-report",
            &reader(&event, &VOTER_LIST_GENERATOR),
            &report_request(&event.tenant_id, &report_id),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task_type, "GENERATE_REPORT");
    assert_eq!(tasks[0].tenant_id, event.tenant_id);
    let sent = services.tasks.sent();
    assert_eq!(sent[0].name, "generate_report");
    assert_eq!(sent[0].kwargs["report"]["report_type"], "OV_WHO_VOTED");
    assert_eq!(sent[0].kwargs["report"]["election_id"], Value::Null);
    assert_eq!(sent[0].kwargs["report"]["tenant_id"], event.tenant_id);
    assert_eq!(sent[0].kwargs["document_id"], body["document_id"]);
}

#[rocket::async_test]
async fn the_list_of_voters_who_voted_names_voters_so_it_needs_voter_read() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let report_id = event
        .report(&services.hasura, "OV_WHO_VOTED", TEMPLATE_ALIAS)
        .await;

    let (status, message) = text(
        post(
            &client,
            "/generate-report",
            &reader(&event, &GENERATOR),
            &report_request(&event.tenant_id, &report_id),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Unauthorized);
    assert!(message.contains("voter-read"), "{message}");
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());

    // Its preview draws sample voters: the report permissions suffice.
    let mut preview = report_request(&event.tenant_id, &report_id);
    preview["report_mode"] = json!("PREVIEW");
    let response = post(
        &client,
        "/generate-report",
        &reader(
            &event,
            &[Permissions::REPORT_READ, Permissions::REPORT_PREVIEW],
        ),
        &preview,
    )
    .await;
    assert_eq!(response.status(), Status::Ok);
}

#[rocket::async_test]
async fn an_all_posts_list_needs_every_posts_label() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.labelled_election(&services.hasura, "madrid").await;
    let report_id = event
        .report(&services.hasura, "OV_WHO_VOTED", TEMPLATE_ALIAS)
        .await;

    let response = post(
        &client,
        "/generate-report",
        &reader(&event, &VOTER_LIST_GENERATOR),
        &report_request(&event.tenant_id, &report_id),
    )
    .await;
    assert_eq!(response.status(), Status::Forbidden);
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
}

#[rocket::async_test]
async fn unknown_reports_and_report_types_are_refused() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let untyped = event
        .report(&services.hasura, "NOT_A_REPORT_TYPE", TEMPLATE_ALIAS)
        .await;

    let claims = reader(&event, &GENERATOR);
    let unknown = uuid::Uuid::new_v4().to_string();
    let response = post(
        &client,
        "/generate-report",
        &claims,
        &report_request(&event.tenant_id, &unknown),
    )
    .await;
    assert_eq!(
        text(response).await,
        (Status::NotFound, "Report not found".into())
    );
    let response = post(
        &client,
        "/generate-report",
        &claims,
        &report_request(&event.tenant_id, &untyped),
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::BadRequest,
            "Invalid report type: Matching variant not found".into()
        )
    );
    assert!(services.ledger.tasks().is_empty());
}

async fn secret_report(services: &Services, event: &Event) -> String {
    event
        .template(
            &services.hasura,
            TEMPLATE_ALIAS,
            json!({"secret_attribute_names": ["national-id"]}),
        )
        .await;
    event
        .report(&services.hasura, "CREDENTIALS", TEMPLATE_ALIAS)
        .await
}

#[rocket::async_test]
async fn a_report_declaring_secret_attributes_is_logged_before_it_is_generated()
{
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let report_id = secret_report(&services, &event).await;

    let (status, body) = json(
        post(
            &client,
            "/generate-report",
            &reader(
                &event,
                &[
                    Permissions::REPORT_READ,
                    Permissions::REPORT_GENERATE,
                    Permissions::VOTER_SECRET_ATTRIBUTE_READ,
                ],
            ),
            &report_request(&event.tenant_id, &report_id),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(
        services.electoral_log.entries(),
        vec![LoggedEntry::VoterSecretAttributes {
            election_event_id: event.election_event_id.clone(),
            admin_id: USER_ID.into(),
            action: VoterSecretAttributeAction::Report,
            voter_id: None,
            attribute_names: vec!["national-id".into()],
            document_id: None,
        }]
    );
    assert_eq!(
        services.tasks.sent()[0].kwargs["may_read_secret_attributes"],
        true
    );
}

#[rocket::async_test]
async fn a_report_declaring_secret_attributes_needs_their_read_permission() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let report_id = secret_report(&services, &event).await;

    let response = post(
        &client,
        "/generate-report",
        &reader(&event, &GENERATOR),
        &report_request(&event.tenant_id, &report_id),
    )
    .await;
    let (status, _) = text(response).await;
    assert_eq!(status, Status::Unauthorized);
    assert!(services.electoral_log.entries().is_empty());
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn a_secret_attribute_report_that_cannot_be_logged_is_not_generated() {
    let services = Services::on_test_database()
        .await
        .with_electoral_log(MemoryElectoralLogs::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let report_id = secret_report(&services, &event).await;

    let response = post(
        &client,
        "/generate-report",
        &reader(
            &event,
            &[
                Permissions::REPORT_READ,
                Permissions::REPORT_GENERATE,
                Permissions::VOTER_SECRET_ATTRIBUTE_READ,
            ],
        ),
        &report_request(&event.tenant_id, &report_id),
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::InternalServerError,
            "Failed to record the secret-attribute electoral-log entry: the bulletin board is unreachable".into()
        )
    );
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
}

fn encrypt_request(event: &Event) -> Value {
    json!({"election_event_id": event.election_event_id, "password": "correct horse"})
}

#[rocket::async_test]
async fn a_report_password_the_vault_accepts_answers_a_new_document_id() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;

    let (status, body) = json(
        post(
            &client,
            "/encrypt-report",
            &reader(&event, &[Permissions::REPORT_WRITE]),
            &encrypt_request(&event),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok);
    assert!(
        uuid::Uuid::parse_str(body["document_id"].as_str().unwrap()).is_ok()
    );
    assert_eq!(body["error_msg"], Value::Null);
}

#[rocket::async_test]
async fn a_report_password_the_vault_refuses_is_a_server_error() {
    let services = Services::on_test_database()
        .await
        .with_vault(MemoryVault::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;

    let response = post(
        &client,
        "/encrypt-report",
        &reader(&event, &[Permissions::REPORT_WRITE]),
        &encrypt_request(&event),
    )
    .await;
    assert_eq!(
        text(response).await,
        (Status::InternalServerError, "the vault is sealed".into())
    );
}

#[rocket::async_test]
async fn report_routes_answer_500_when_the_database_is_unreachable() {
    let services = Services::without_database();
    let client = services.client().await;
    let event = Event {
        tenant_id: uuid::Uuid::new_v4().to_string(),
        election_event_id: uuid::Uuid::new_v4().to_string(),
    };
    for (path, permissions, body) in [
        (
            "/render-document-pdf",
            &[Permissions::REPORT_READ][..],
            render_request(&event, "document"),
        ),
        (
            "/generate-template",
            &[Permissions::REPORT_READ][..],
            ballot_images(&event),
        ),
        (
            "/generate-report",
            &GENERATOR[..],
            report_request(&event.tenant_id, "report"),
        ),
        (
            "/encrypt-report",
            &[Permissions::REPORT_WRITE][..],
            encrypt_request(&event),
        ),
        (
            "/generate-transmission-report",
            &[Permissions::TRANSMISSION_REPORT_GENERATE][..],
            transmission_request(
                &event,
                Some(&uuid::Uuid::new_v4().to_string()),
                Some(&uuid::Uuid::new_v4().to_string()),
            ),
        ),
    ] {
        let response =
            post(&client, path, &reader(&event, permissions), &body).await;
        let (status, message) = text(response).await;
        assert_eq!(status, Status::InternalServerError, "{path}");
        assert!(message.contains("Connection refused"), "{path}: {message}");
    }
    assert!(services.ledger.tasks().is_empty());
}

/// Saves a `Required` rule of two signatures for `action` in `event`.
async fn signing_rule(
    services: &Services,
    event: &Event,
    action: sequent_core::signing::SigningAction,
) {
    use sequent_core::signing::{
        RequesterSigning, SigningRequirement, SigningRule,
    };
    let mut client = services.hasura.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    windmill::postgres::signing::upsert_signing_rule(
        &tx,
        uuid::Uuid::parse_str(&event.tenant_id).unwrap(),
        uuid::Uuid::parse_str(&event.election_event_id).unwrap(),
        &SigningRule {
            action,
            requirement: SigningRequirement::Required,
            signatures: 2,
            requester_signing: RequesterSigning::NotAllowed,
            expires_minutes: Some(60),
            revision: 0,
        },
        0,
        "manager",
        Some("Configuration Manager"),
    )
    .await
    .unwrap()
    .unwrap();
    tx.commit().await.unwrap();
}

/// While its action needs signatures, a real report is not generated here,
/// and nothing is queued: the election returns are the tally's, produced
/// and signed per Post (409), and a participation report must be a Post's
/// (400). Without the rule the same reports are generated as before.
#[rocket::async_test]
async fn a_report_whose_action_needs_signatures_is_not_generated_here() {
    use sequent_core::signing::SigningAction;
    for (report_type, action, status, message) in [
        (
            "ELECTORAL_RESULTS",
            SigningAction::GenerateElectionReturns,
            Status::Conflict,
            "This report needs signatures: the tally produces it for each Post, to be signed there.",
        ),
        (
            "PARTICIPATION_REPORT",
            SigningAction::GenerateReports,
            Status::BadRequest,
            "This report needs signatures: generate it for a Post.",
        ),
    ] {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let report_id = event
            .report(&services.hasura, report_type, TEMPLATE_ALIAS)
            .await;
        let claims = reader(&event, &GENERATOR);
        let request = report_request(&event.tenant_id, &report_id);

        let (generated, body) =
            json(post(&client, "/generate-report", &claims, &request).await)
                .await;
        assert_eq!(generated, Status::Ok, "{report_type}: {body}");
        assert_eq!(services.ledger.tasks().len(), 1, "{report_type}");

        signing_rule(&services, &event, action).await;
        let response =
            post(&client, "/generate-report", &claims, &request).await;
        assert_eq!(
            text(response).await,
            (status, message.to_string()),
            "{report_type}"
        );
        assert_eq!(services.ledger.tasks().len(), 1, "{report_type}");
    }
}

// The Transmission Report of a Post (an election), downloaded from the tally.

fn transmission_request(
    event: &Event,
    election_id: Option<&str>,
    tally_session_id: Option<&str>,
) -> Value {
    json!({
        "tenant_id": event.tenant_id,
        "election_event_id": event.election_event_id,
        "election_id": election_id,
        "tally_session_id": tally_session_id,
    })
}

fn transmission_officer(event: &Event) -> Claims {
    reader(event, &[Permissions::TRANSMISSION_REPORT_GENERATE])
}

#[rocket::async_test]
async fn a_transmission_report_is_generated_for_a_tally_sessions_election() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election_id = event.election(&services.hasura).await;
    let session_id = event
        .tally_session(
            &services.hasura,
            std::slice::from_ref(&election_id),
            "SUCCESS",
        )
        .await;

    let (status, body) = json(
        post(
            &client,
            "/generate-transmission-report",
            &transmission_officer(&event),
            &transmission_request(
                &event,
                Some(&election_id),
                Some(&session_id),
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");

    let tasks = services.ledger.tasks();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].task_type, "GENERATE_TRANSMISSION_REPORT");
    assert_eq!(tasks[0].tenant_id, event.tenant_id);
    assert_eq!(
        tasks[0].election_event_id.as_deref(),
        Some(event.election_event_id.as_str())
    );
    assert_eq!(body["task_execution"]["id"], tasks[0].id.as_str());
    assert_eq!(body["encryption_policy"], "unencrypted");

    let sent = services.tasks.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].name, "generate_report");
    let kwargs = &sent[0].kwargs;
    assert_eq!(kwargs["report"]["report_type"], "TRANSMISSION_REPORT");
    assert_eq!(kwargs["report"]["tenant_id"], event.tenant_id);
    assert_eq!(
        kwargs["report"]["election_event_id"],
        event.election_event_id
    );
    assert_eq!(kwargs["report"]["election_id"], election_id.as_str());
    assert_eq!(kwargs["report"]["template_alias"], Value::Null);
    assert_eq!(kwargs["report_mode"], "REAL");
    assert_eq!(kwargs["document_id"], body["document_id"]);
    assert_eq!(kwargs["tally_session_id"], session_id.as_str());
    assert_eq!(kwargs["executer_username"], USERNAME);
    assert_eq!(kwargs["may_read_secret_attributes"], false);
}

#[rocket::async_test]
async fn a_transmission_report_uses_the_template_its_election_saved() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election_id = event.election(&services.hasura).await;
    let session_id = event
        .tally_session(
            &services.hasura,
            std::slice::from_ref(&election_id),
            "SUCCESS",
        )
        .await;
    let report_id = event
        .report(&services.hasura, "TRANSMISSION_REPORT", "post-transmission")
        .await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.report SET election_id = $2 WHERE id = $1",
        &[
            &uuid::Uuid::parse_str(&report_id).unwrap(),
            &uuid::Uuid::parse_str(&election_id).unwrap(),
        ],
    )
    .await;

    let (status, body) = json(
        post(
            &client,
            "/generate-transmission-report",
            &transmission_officer(&event),
            &transmission_request(
                &event,
                Some(&election_id),
                Some(&session_id),
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    let report = &services.tasks.sent()[0].kwargs["report"];
    assert_eq!(report["id"], report_id.as_str());
    assert_eq!(report["template_alias"], "post-transmission");
}

#[rocket::async_test]
async fn a_transmission_report_needs_an_election_and_a_tally_session_of_it() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election_id = event.election(&services.hasura).await;
    let other_election = event.election(&services.hasura).await;
    let session_id = event
        .tally_session(
            &services.hasura,
            std::slice::from_ref(&other_election),
            "SUCCESS",
        )
        .await;
    let unknown = uuid::Uuid::new_v4().to_string();
    let claims = transmission_officer(&event);

    for (request, expected) in [
        (
            transmission_request(&event, None, Some(&session_id)),
            (
                Status::BadRequest,
                "The transmission report is generated for one election".to_string(),
            ),
        ),
        (
            transmission_request(&event, Some(&election_id), None),
            (
                Status::BadRequest,
                "Tally session id is required to generate transmission report"
                    .to_string(),
            ),
        ),
        (
            transmission_request(&event, Some("not-a-uuid"), Some(&session_id)),
            (Status::BadRequest, "Invalid election id".to_string()),
        ),
        (
            transmission_request(&event, Some(&election_id), Some("not-a-uuid")),
            (Status::BadRequest, "Invalid tally session id".to_string()),
        ),
        (
            transmission_request(&event, Some(&election_id), Some(&unknown)),
            (Status::NotFound, format!("Tally session {unknown} not found")),
        ),
        (
            transmission_request(&event, Some(&election_id), Some(&session_id)),
            (
                Status::BadRequest,
                format!(
                    "Tally session {session_id} does not count election {election_id}"
                ),
            ),
        ),
    ] {
        let response = post(
            &client,
            "/generate-transmission-report",
            &claims,
            &request,
        )
        .await;
        assert_eq!(text(response).await, expected, "{request}");
    }
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
}

#[rocket::async_test]
async fn a_transmission_report_of_another_tenant_or_without_the_role_is_refused(
) {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let other = rows::event(&services.hasura).await;
    let election_id = other.election(&services.hasura).await;
    let session_id = other
        .tally_session(
            &services.hasura,
            std::slice::from_ref(&election_id),
            "SUCCESS",
        )
        .await;
    let request =
        transmission_request(&other, Some(&election_id), Some(&session_id));

    for claims in [
        transmission_officer(&event),
        reader(&other, &[Permissions::REPORT_READ]),
    ] {
        let response =
            post(&client, "/generate-transmission-report", &claims, &request)
                .await;
        assert_eq!(response.status(), Status::Unauthorized);
    }
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());
}

#[rocket::async_test]
async fn a_transmission_report_of_a_labelled_election_needs_the_label() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election_id = event.labelled_election(&services.hasura, "madrid").await;
    let session_id = event
        .tally_session(
            &services.hasura,
            std::slice::from_ref(&election_id),
            "SUCCESS",
        )
        .await;

    let response = post(
        &client,
        "/generate-transmission-report",
        &transmission_officer(&event),
        &transmission_request(&event, Some(&election_id), Some(&session_id)),
    )
    .await;
    assert_eq!(response.status(), Status::Forbidden);
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn a_transmission_report_is_generated_for_the_callers_post_only() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let madrid = event.labelled_election(&services.hasura, "madrid").await;
    event.labelled_election(&services.hasura, "cebu").await;
    let session_id = event
        .tally_session(
            &services.hasura,
            std::slice::from_ref(&madrid),
            "SUCCESS",
        )
        .await;
    let request =
        transmission_request(&event, Some(&madrid), Some(&session_id));

    // The same officer holding another Post's label, or none, is refused
    // before any task row is written or any task is sent.
    let other_post = transmission_officer(&event).permission_labels(&["cebu"]);
    for claims in [other_post, transmission_officer(&event)] {
        let response =
            post(&client, "/generate-transmission-report", &claims, &request)
                .await;
        assert_eq!(response.status(), Status::Forbidden);
    }
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());

    // Holding the election's own label, the report is generated for it.
    let own_post = transmission_officer(&event).permission_labels(&["madrid"]);
    let (status, body) = json(
        post(
            &client,
            "/generate-transmission-report",
            &own_post,
            &request,
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(services.ledger.tasks().len(), 1);
    let sent = services.tasks.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].kwargs["report"]["election_id"], madrid.as_str());
}

#[rocket::async_test]
async fn a_transmission_report_the_task_queues_cannot_take_is_a_server_error() {
    let services = Services::on_test_database()
        .await
        .with_tasks(MemoryTaskQueue::refusing());
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election_id = event.election(&services.hasura).await;
    let session_id = event
        .tally_session(
            &services.hasura,
            std::slice::from_ref(&election_id),
            "SUCCESS",
        )
        .await;

    let response = post(
        &client,
        "/generate-transmission-report",
        &transmission_officer(&event),
        &transmission_request(&event, Some(&election_id), Some(&session_id)),
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::InternalServerError,
            "Error generating report: ForcedShutdown".into()
        )
    );
}

/// An event with an election and a finished tally session that counts it.
async fn tallied_election(services: &Services) -> (Event, String, String) {
    let event = rows::event(&services.hasura).await;
    let election_id = event.election(&services.hasura).await;
    let session_id = event
        .tally_session(
            &services.hasura,
            std::slice::from_ref(&election_id),
            "SUCCESS",
        )
        .await;
    (event, election_id, session_id)
}

#[rocket::async_test]
async fn a_transmission_report_without_task_queues_writes_no_task_row() {
    let services = Services::on_test_database()
        .await
        .with_tasks(MemoryTaskQueue::unreachable());
    let client = services.client().await;
    let (event, election_id, session_id) = tallied_election(&services).await;

    let response = post(
        &client,
        "/generate-transmission-report",
        &transmission_officer(&event),
        &transmission_request(&event, Some(&election_id), Some(&session_id)),
    )
    .await;
    assert_eq!(
        text(response).await,
        (
            Status::InternalServerError,
            "The task queues are not available: Timed out connecting to the task-queue database"
                .into()
        )
    );
    assert!(services.ledger.tasks().is_empty());
}

#[rocket::async_test]
async fn a_transmission_report_whose_task_row_cannot_be_written_is_not_queued()
{
    let services = Services::on_test_database()
        .await
        .with_ledger(MemoryTaskLedger::refusing());
    let client = services.client().await;
    let (event, election_id, session_id) = tallied_election(&services).await;

    let (status, message) = text(
        post(
            &client,
            "/generate-transmission-report",
            &transmission_officer(&event),
            &transmission_request(
                &event,
                Some(&election_id),
                Some(&session_id),
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::InternalServerError);
    assert!(
        message.starts_with(
            "Failed to insert task execution record: tasks_execution is unavailable"
        ),
        "{message}"
    );
    assert!(services.tasks.sent().is_empty());
}

#[rocket::async_test]
async fn a_transmission_report_names_a_caller_without_a_username_by_their_id() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let (event, election_id, session_id) = tallied_election(&services).await;

    let (status, body) = json(
        post(
            &client,
            "/generate-transmission-report",
            &Claims::new(&event.tenant_id, USER_ID)
                .roles([Permissions::TRANSMISSION_REPORT_GENERATE]),
            &transmission_request(
                &event,
                Some(&election_id),
                Some(&session_id),
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(
        services.tasks.sent()[0].kwargs["executer_username"],
        USER_ID
    );
    assert_eq!(services.ledger.tasks()[0].executed_by_user, USER_ID);
}

#[rocket::async_test]
async fn a_tally_session_id_the_database_cannot_read_is_a_server_error() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let (event, election_id, _) = tallied_election(&services).await;
    // A UUID, but not a version 4 one: tally sessions are looked up by those.
    let not_v4 = "00000000-0000-0000-0000-000000000001";

    let (status, message) = text(
        post(
            &client,
            "/generate-transmission-report",
            &transmission_officer(&event),
            &transmission_request(&event, Some(&election_id), Some(not_v4)),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::InternalServerError, "{message}");
    assert!(services.ledger.tasks().is_empty());
}

// A Post's report (an election with a permission label) is rendered only by
// admins whose permission labels reach that Post, as it is downloaded. Its
// Post is read from the rows that list the document, never from the request.

const POST_DENIED: &str = "Election outside the user's permission labels";

/// An HTML report that the results of `election_id` list.
async fn post_html(
    services: &Services,
    event: &Event,
    election_id: &str,
) -> String {
    let id = html_document(services, event).await;
    let results = event.results_event(&services.hasura, json!({})).await;
    event
        .results_election(
            &services.hasura,
            &results,
            election_id,
            json!({"html": id}),
        )
        .await;
    id
}

#[rocket::async_test]
async fn a_posts_report_is_rendered_only_within_the_callers_posts() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let html = post_html(&services, &event, &north).await;

    for (labels, body) in [
        (&["south"][..], render_request(&event, &html)),
        (&[][..], render_request(&event, &html)),
        // Leaving the event out does not leave the Post out.
        (&["south"][..], json!({"document_id": html})),
    ] {
        let response = post(
            &client,
            "/render-document-pdf",
            &reader(&event, &[Permissions::REPORT_READ])
                .permission_labels(labels),
            &body,
        )
        .await;
        let (status, message) = text(response).await;
        assert_eq!(status, Status::Forbidden, "{labels:?}");
        // The message may go on to name the unreachable elections.
        assert!(message.starts_with(POST_DENIED), "{labels:?}: {message}");
    }
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());

    let own: &[&str] = &["north"];
    let both: &[&str] = &["north", "south"];
    for (queued, labels) in [(1, own), (2, both)] {
        let (status, body) = json(
            post(
                &client,
                "/render-document-pdf",
                &reader(&event, &[Permissions::REPORT_READ])
                    .permission_labels(labels),
                &render_request(&event, &html),
            )
            .await,
        )
        .await;
        assert_eq!(status, Status::Ok, "{labels:?}: {body}");
        assert_eq!(services.ledger.tasks().len(), queued);
        assert_eq!(services.tasks.sent().len(), queued);
    }
}

/// A tenant admin without labels keeps rendering an unlabelled Post's report
/// and a report no Post's rows list, also in an event with labelled Posts.
#[rocket::async_test]
async fn an_admin_without_labels_renders_unlabelled_and_event_reports() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let open = event.election(&services.hasura).await;
    event.labelled_election(&services.hasura, "north").await;
    let open_html = post_html(&services, &event, &open).await;
    let event_html = html_document(&services, &event).await;

    for (queued, html) in [(1, &open_html), (2, &event_html)] {
        let (status, body) = json(
            post(
                &client,
                "/render-document-pdf",
                &reader(&event, &[Permissions::REPORT_READ]),
                &render_request(&event, html),
            )
            .await,
        )
        .await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(services.ledger.tasks().len(), queued);
        assert_eq!(services.tasks.sent().len(), queued);
    }
}

/// A legacy report that only a results event with no provenance lists, and
/// no results row gives a Post, is rendered only by admins whose labels
/// reach every election of the event (`LegacyTallyFilePolicy::Restrict`).
#[rocket::async_test]
async fn a_legacy_report_without_a_post_is_rendered_only_event_wide() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let html = html_document(&services, &event).await;
    event
        .results_event(&services.hasura, json!({"html": html}))
        .await;

    for labels in [&[][..], &["north"][..], &["south"][..]] {
        let response = post(
            &client,
            "/render-document-pdf",
            &reader(&event, &[Permissions::REPORT_READ])
                .permission_labels(labels),
            &render_request(&event, &html),
        )
        .await;
        let (status, message) = text(response).await;
        assert_eq!(status, Status::Forbidden, "{labels:?}");
        // The message may go on to name the unreachable elections.
        assert!(message.starts_with(POST_DENIED), "{labels:?}: {message}");
    }
    assert!(services.ledger.tasks().is_empty());
    assert!(services.tasks.sent().is_empty());

    let (status, body) = json(
        post(
            &client,
            "/render-document-pdf",
            &reader(&event, &[Permissions::REPORT_READ])
                .permission_labels(&["north", "south"]),
            &render_request(&event, &html),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(services.tasks.sent().len(), 1);
}
