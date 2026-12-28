// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! fetchDocument on the migrated test database: the document's access
//! policy decides who may read it, and the caller gets the storage's URL or
//! a JSON error with a code.

use crate::route_services::rows::{self, Event};
use crate::route_services::{json, post, Services};
use crate::test_claims::Claims;
use rocket::http::Status;
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};
use tokio_postgres::error::SqlState;
use windmill::postgres::document::{
    self as documents, DocumentPostScope, DocumentScopeError,
};
use windmill::postgres::rendered_document_source;
use windmill::postgres::results_event;
use windmill::postgres::tally_provenance::{
    self, PostTallyRefusal, PostTallyRun, TallyDocumentProvenance,
    TallyFileKind,
};

fn reader(event: &Event, permissions: &[Permissions]) -> Claims {
    Claims::new(&event.tenant_id, "document-reader").roles(permissions)
}

fn request(event: &Event, document_id: &str) -> Value {
    json!({
        "election_event_id": event.election_event_id,
        "document_id": document_id,
    })
}

/// A document row of `event` with these annotations.
async fn document(
    services: &Services,
    event: &Event,
    annotations: Option<Value>,
) -> String {
    let id = event
        .document(&services.hasura, "record.json", "application/json", None)
        .await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.document SET annotations = $2 WHERE id = $1",
        &[&uuid::Uuid::parse_str(&id).unwrap(), &annotations],
    )
    .await;
    id
}

async fn fetch(
    services: &Services,
    claims: &Claims,
    body: &Value,
) -> (Status, Value) {
    let client = services.client().await;
    json(post(&client, "/fetch-document", claims, body).await).await
}

#[rocket::async_test]
async fn privacy_export_download_rechecks_current_election_labels() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let south = event.labelled_election(&services.hasura, "south").await;
    let id = document(&services, &event, Some(json!({"participation_scope": {
        "election_event_id": event.election_event_id, "election_ids": [north]
    }}))).await;
    for (labels, expected) in [
        (&["north"][..], Status::Ok),
        (&["south"][..], Status::Forbidden),
        (&[][..], Status::Forbidden),
    ] {
        let (status, body) = fetch(
            &services,
            &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD])
                .permission_labels(labels),
            &request(&event, &id),
        )
        .await;
        assert_eq!(status, expected, "{body}");
    }
    let legacy = event
        .document(&services.hasura, "users-export-old.csv", "text/csv", None)
        .await;
    let (status, _) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD])
            .permission_labels(&["north", "south"]),
        &request(&event, &legacy),
    )
    .await;
    assert_eq!(
        status,
        Status::Forbidden,
        "old exports require a fresh scoped export"
    );
    let unknown = document(&services, &event, Some(json!({"participation_scope": {
        "election_event_id": event.election_event_id, "election_ids": [uuid::Uuid::new_v4().to_string()]
    }}))).await;
    assert_eq!(
        fetch(
            &services,
            &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD])
                .permission_labels(&["north", "south"]),
            &request(&event, &unknown)
        )
        .await
        .0,
        Status::Forbidden
    );
    let empty = document(
        &services,
        &event,
        Some(json!({"participation_scope": {
            "election_event_id": event.election_event_id, "election_ids": []
        }})),
    )
    .await;
    assert_eq!(
        fetch(
            &services,
            &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
            &request(&event, &empty)
        )
        .await
        .0,
        Status::Ok
    );
    assert_ne!(north, south);
}

#[rocket::async_test]
async fn a_document_is_answered_with_its_storage_url() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let id = document(&services, &event, None).await;

    let (status, body) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
        &request(&event, &id),
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(body, json!({"url": format!("https://documents.test/{id}")}));
}

#[rocket::async_test]
async fn a_missing_document_is_not_found_with_its_code() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;

    let (status, body) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
        &request(&event, &uuid::Uuid::new_v4().to_string()),
    )
    .await;
    assert_eq!(status, Status::NotFound);
    assert_eq!(
        body,
        json!({"message": "Document not found", "extensions": {"code": "DocumentNotFound"}})
    );
}

#[rocket::async_test]
async fn a_document_with_voter_secrets_needs_the_secret_read_permission() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let id = document(
        &services,
        &event,
        Some(json!({"access": {"voter_secret_attributes": true}})),
    )
    .await;

    let (status, body) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
        &request(&event, &id),
    )
    .await;
    assert_eq!(status, Status::Unauthorized, "{body}");
    assert_eq!(body["extensions"]["code"], "Unauthorized");

    let (status, body) = fetch(
        &services,
        &reader(
            &event,
            &[
                Permissions::DOCUMENT_DOWNLOAD,
                Permissions::VOTER_SECRET_ATTRIBUTE_READ,
            ],
        ),
        &request(&event, &id),
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(body["url"], format!("https://documents.test/{id}"));
}

#[rocket::async_test]
async fn an_unreadable_access_policy_is_an_error_without_its_details() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let id = document(&services, &event, Some(json!({"access": "unreadable"})))
        .await;

    let (status, body) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
        &request(&event, &id),
    )
    .await;
    assert_eq!(status, Status::InternalServerError);
    assert_eq!(
        body,
        json!({"message": "Could not fetch the document.", "extensions": {"code": "InternalServerError"}})
    );
}

#[rocket::async_test]
async fn an_unreachable_database_is_an_error_without_its_details() {
    let services = Services::without_database();
    let tenant_id = uuid::Uuid::new_v4().to_string();
    let claims = Claims::new(&tenant_id, "document-reader")
        .roles([Permissions::DOCUMENT_DOWNLOAD]);

    let (status, body) = fetch(
        &services,
        &claims,
        &json!({"document_id": uuid::Uuid::new_v4().to_string()}),
    )
    .await;
    assert_eq!(status, Status::InternalServerError);
    assert_eq!(body["extensions"]["code"], "InternalServerError");
    assert_eq!(body["message"], "Could not fetch the document.");
}

/// Metadata and a legacy receipt name independently prevent administrative downloads.
#[rocket::async_test]
async fn ballot_receipts_are_unavailable_through_the_admin_document_route() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let marked = document(
        &services,
        &event,
        Some(json!({"purpose": "ballot-receipt"})),
    )
    .await;
    let legacy = event
        .document(
            &services.hasura,
            "ballot_receipt_event.pdf",
            "application/pdf",
            None,
        )
        .await;
    for id in [marked, legacy] {
        let (status, body) = fetch(
            &services,
            &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
            &request(&event, &id),
        )
        .await;
        assert_eq!(status, Status::NotFound, "{body}");
        assert_eq!(body["message"], "Document not found");
    }
}

/// A generated sample receipt contains no voter ballot and remains a private
/// administrative report. Real receipts still use the separate ownership route.
#[rocket::async_test]
async fn a_receipt_preview_is_available_through_the_admin_document_route() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let id = event
        .document(
            &services.hasura,
            "preview_ballot_receipt_event.pdf",
            "application/pdf",
            None,
        )
        .await;
    let (status, body) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
        &request(&event, &id),
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(body["url"], format!("https://documents.test/{id}"));
}

// A document of one Post (an election with a permission label) is downloaded
// only by admins whose permission labels reach that Post, as Hasura shows its
// results rows. Its Post is read from the server-written rows that list it,
// never from the request.

const POST_DENIED: &str = "Election outside the user's permission labels";

fn uuid_of(id: &str) -> uuid::Uuid {
    uuid::Uuid::parse_str(id).expect("fixture ids are UUIDs")
}

/// A document that the results of `election_id` list under `key`.
async fn results_file(
    services: &Services,
    event: &Event,
    election_id: &str,
    key: &str,
) -> String {
    let id = document(services, event, None).await;
    let mut documents = serde_json::Map::new();
    documents.insert(key.to_string(), json!(id));
    let results = event.results_event(&services.hasura, json!({})).await;
    event
        .results_election(
            &services.hasura,
            &results,
            election_id,
            Value::Object(documents),
        )
        .await;
    id
}

/// Asserts what each set of `labels` gets when it fetches `id`: its URL, or
/// the Post denial with no URL.
async fn assert_fetches(
    services: &Services,
    event: &Event,
    id: &str,
    cases: &[(&[&str], Status)],
) {
    for (labels, expected) in cases {
        let (status, body) = fetch(
            services,
            &reader(event, &[Permissions::DOCUMENT_DOWNLOAD])
                .permission_labels(labels),
            &request(event, id),
        )
        .await;
        assert_eq!(status, *expected, "{labels:?}: {body}");
        if *expected == Status::Ok {
            assert_eq!(body["url"], format!("https://documents.test/{id}"));
        } else {
            assert!(
                body["message"]
                    .as_str()
                    .is_some_and(|m| m.starts_with(POST_DENIED)),
                "{labels:?}: {body}"
            );
            assert_eq!(body["extensions"]["code"], "Unauthorized");
            assert!(body.get("url").is_none(), "{labels:?}: {body}");
        }
    }
}

/// Asserts that only admins holding "north" fetch `id`, a document of the
/// Post labelled "north" in an event that has a Post labelled "south" too.
async fn assert_north_only(services: &Services, event: &Event, id: &str) {
    assert_fetches(
        services,
        event,
        id,
        &[
            (&["north"][..], Status::Ok),
            (&["north", "south"][..], Status::Ok),
            (&["south"][..], Status::Forbidden),
            (&[][..], Status::Forbidden),
        ],
    )
    .await;
}

/// Asserts that every admin fetches `id`, whatever their labels.
async fn assert_open_to_all(services: &Services, event: &Event, id: &str) {
    assert_fetches(
        services,
        event,
        id,
        &[
            (&[][..], Status::Ok),
            (&["south"][..], Status::Ok),
            (&["north"][..], Status::Ok),
        ],
    )
    .await;
}

#[rocket::async_test]
async fn a_released_post_pdf_is_fetched_only_within_the_callers_posts() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let pdf = results_file(&services, &event, &north, "pdf").await;

    assert_north_only(&services, &event, &pdf).await;
    // A token with no labels claim at all is a token with no labels.
    let (status, body) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
        &request(&event, &pdf),
    )
    .await;
    assert_eq!(status, Status::Forbidden, "{body}");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|m| m.starts_with(POST_DENIED)),
        "{body}"
    );
}

#[rocket::async_test]
async fn every_file_a_posts_results_list_is_fetched_only_within_its_post() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;

    for key in ["json", "html", "tar_gz", "all_areas_html"] {
        let id = results_file(&services, &event, &north, key).await;
        assert_north_only(&services, &event, &id).await;
    }
}

#[rocket::async_test]
async fn a_post_and_country_pdf_is_fetched_only_within_the_callers_posts() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let country = event.area(&services.hasura, "Country").await;
    let pdf = document(&services, &event, None).await;
    let results = event.results_event(&services.hasura, json!({})).await;
    event
        .results_election_area(
            &services.hasura,
            &results,
            &north,
            &country,
            json!({"pdf": pdf}),
        )
        .await;

    assert_north_only(&services, &event, &pdf).await;
}

/// A tenant admin keeps every document of a Post without a label, with or
/// without labels of their own.
#[rocket::async_test]
async fn an_unlabelled_posts_pdf_stays_available_to_every_admin() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let open = event.election(&services.hasura).await;
    event.labelled_election(&services.hasura, "north").await;
    let pdf = results_file(&services, &event, &open, "pdf").await;

    assert_open_to_all(&services, &event, &pdf).await;
    let (status, body) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
        &request(&event, &pdf),
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
}

/// The request may leave out the event: the Post is still the one of the
/// document's own event.
#[rocket::async_test]
async fn a_request_without_its_event_gets_the_same_post_check() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let pdf = results_file(&services, &event, &north, "pdf").await;

    for (labels, expected) in [
        (&["south"][..], Status::Forbidden),
        (&[][..], Status::Forbidden),
        (&["north"][..], Status::Ok),
    ] {
        let (status, body) = fetch(
            &services,
            &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD])
                .permission_labels(labels),
            &json!({"document_id": pdf}),
        )
        .await;
        assert_eq!(status, expected, "{labels:?}: {body}");
    }
}

/// A report of the Reports tab held for its signatures and released: its
/// Post is its signing request's, as its release row names none.
#[rocket::async_test]
async fn a_signed_report_is_fetched_only_within_its_requests_post() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let to_sign = document(&services, &event, None).await;
    let report = document(&services, &event, None).await;
    let released = document(&services, &event, None).await;
    let request_id = uuid::Uuid::new_v4();
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.signing_request
             (id, tenant_id, election_event_id, action, election_id,
              scope_key, subject, canonical_payload, payload_sha256, code,
              rule_revision, rule_snapshot, required, requested_by,
              requested_by_username, permission_label, document_id)
         VALUES ($1, $2, $3, 'generate-reports', $4, $5, '{}', '{}', $6,
                 '7F3A-91C2', 1, '{}', 1, 'requester', 'requester', 'north',
                 $7)",
        &[
            &request_id,
            &uuid_of(&event.tenant_id),
            &uuid_of(&event.election_event_id),
            &uuid_of(&north),
            &request_id.to_string(),
            &"0".repeat(64),
            &uuid_of(&to_sign),
        ],
    )
    .await;
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.signing_report_release
             (request_id, tenant_id, election_event_id, target, document_id,
              file_name, released_document_id)
         VALUES ($1, $2, $3, 'report', $4, 'participation.pdf', $5)",
        &[
            &request_id,
            &uuid_of(&event.tenant_id),
            &uuid_of(&event.election_event_id),
            &uuid_of(&report),
            &uuid_of(&released),
        ],
    )
    .await;

    for document_id in [&to_sign, &report, &released] {
        assert_north_only(&services, &event, document_id).await;
    }
}

/// The released Election Return of `post`: a signed generate-election-returns
/// request of that Post, its release row and the task its release runs
/// under, annotated with the released document as the release annotates it.
/// Answers the task id.
async fn released_return_task(
    services: &Services,
    event: &Event,
    post: &str,
) -> uuid::Uuid {
    let released = document(services, event, None).await;
    let results = event.results_event(&services.hasura, json!({})).await;
    let request_id = uuid::Uuid::new_v4();
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.signing_request
             (id, tenant_id, election_event_id, action, election_id,
              scope_key, subject, canonical_payload, payload_sha256, code,
              rule_revision, rule_snapshot, required, requested_by,
              requested_by_username)
         VALUES ($1, $2, $3, 'generate-election-returns', $4, $5, '{}', '{}',
                 $6, $7, 1, '{}', 1, 'requester', 'requester')",
        &[
            &request_id,
            &uuid_of(&event.tenant_id),
            &uuid_of(&event.election_event_id),
            &uuid_of(post),
            &request_id.to_string(),
            &"0".repeat(64),
            &request_id.to_string()[..9].to_uppercase(),
        ],
    )
    .await;
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.signing_report_release
             (request_id, tenant_id, election_event_id, target,
              results_event_id, election_id, report_type, file_name,
              released_document_id, released_at)
         VALUES ($1, $2, $3, 'tally-result', $4, $5, 'ELECTORAL_RESULTS',
                 'election-return.pdf', $6, now())",
        &[
            &request_id,
            &uuid_of(&event.tenant_id),
            &uuid_of(&event.election_event_id),
            &uuid_of(&results),
            &uuid_of(post),
            &uuid_of(&released),
        ],
    )
    .await;
    let mut client = services.hasura.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let task = windmill::postgres::signing_actions::insert_signed_action_task(
        &tx,
        uuid_of(&event.tenant_id),
        uuid_of(&event.election_event_id),
        "requester",
        &json!({
            "signing_request_id": request_id,
            "action": "generate-election-returns",
        }),
        Some("Release signed Election Results (Election Return)"),
        Some(uuid_of(post)),
    )
    .await
    .unwrap();
    windmill::postgres::signing_actions::annotate_signed_action_task(
        &tx,
        uuid_of(&event.tenant_id),
        task,
        &json!({"document_id": released, "protected": false}),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    task
}

/// The task's Post and the document it offers to download.
async fn task_post_and_document(
    services: &Services,
    task: uuid::Uuid,
) -> (Option<uuid::Uuid>, String) {
    let rows = rows::query(
        &services.hasura,
        "SELECT election_id, annotations->>'document_id' AS document_id
         FROM sequent_backend.tasks_execution WHERE id = $1",
        &[&task],
    )
    .await;
    (rows[0].get("election_id"), rows[0].get("document_id"))
}

/// meta#15628: a released Election Return is a task's document. An SBEI of
/// one Post downloads their own Post's signed results from its task and gets
/// 403 on another Post's; the task records its Post, which Hasura's task
/// list filters by the same labels.
#[rocket::async_test]
async fn a_signed_return_task_document_is_fetched_only_within_its_post() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let south = event.labelled_election(&services.hasura, "south").await;
    let north_task = released_return_task(&services, &event, &north).await;
    let south_task = released_return_task(&services, &event, &south).await;

    let (north_post, north_return) =
        task_post_and_document(&services, north_task).await;
    let (south_post, south_return) =
        task_post_and_document(&services, south_task).await;
    assert_eq!(north_post, Some(uuid_of(&north)));
    assert_eq!(south_post, Some(uuid_of(&south)));

    let sbei = reader(&event, &[Permissions::DOCUMENT_DOWNLOAD])
        .permission_labels(&["north"]);
    let (status, body) =
        fetch(&services, &sbei, &request(&event, &north_return)).await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(
        body["url"],
        format!("https://documents.test/{north_return}")
    );
    let (status, body) =
        fetch(&services, &sbei, &request(&event, &south_return)).await;
    assert_eq!(status, Status::Forbidden, "{body}");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|m| m.starts_with(POST_DENIED)),
        "{body}"
    );
    assert!(body.get("url").is_none(), "{body}");

    // An admin holding both Posts' labels downloads either.
    assert_north_only(&services, &event, &north_return).await;
    let both = reader(&event, &[Permissions::DOCUMENT_DOWNLOAD])
        .permission_labels(&["north", "south"]);
    let (status, body) =
        fetch(&services, &both, &request(&event, &south_return)).await;
    assert_eq!(status, Status::Ok, "{body}");
}

/// A tally's archive (`tar_gz_pdfs` holds every Post's election-returns PDF)
/// is a document of each Post its results list: only admins whose labels
/// reach all of them fetch it, whatever older tally it belongs to.
#[rocket::async_test]
async fn a_tally_archive_of_a_labelled_post_needs_the_posts_label() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;

    for key in ["tar_gz_pdfs", "tar_gz", "tar_gz_original", "all_areas_html"] {
        let archive = document(&services, &event, None).await;
        let mut documents = serde_json::Map::new();
        documents.insert(key.to_string(), json!(archive));
        let results = event
            .results_event(&services.hasura, Value::Object(documents))
            .await;
        event
            .results_election(&services.hasura, &results, &north, json!({}))
            .await;
        assert_north_only(&services, &event, &archive).await;
    }
}

/// A tenant admin keeps a tally's archive when every Post of it is
/// unlabelled, with or without labels of their own.
#[rocket::async_test]
async fn a_tally_archive_of_unlabelled_posts_stays_available_to_every_admin() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let open = event.election(&services.hasura).await;
    event.labelled_election(&services.hasura, "north").await;
    let archive = document(&services, &event, None).await;
    let results = event
        .results_event(&services.hasura, json!({"tar_gz_pdfs": archive}))
        .await;
    event
        .results_election(&services.hasura, &results, &open, json!({}))
        .await;

    assert_open_to_all(&services, &event, &archive).await;
}

/// A tally of the Post labelled "north", as the tally worker records it: its
/// results event lists its archive, and its SQLite (a file no results row
/// lists) is recorded as a file of that results event. Returns the tally
/// session, the results event, the archive and the SQLite.
async fn north_tally_files(
    services: &Services,
    event: &Event,
    north: &str,
) -> (String, String, String, String) {
    let session = event
        .tally_session(&services.hasura, &[north.to_string()], "SUCCESS")
        .await;
    let archive = document(services, event, None).await;
    let sqlite = document(services, event, None).await;
    let results = event
        .results_event(&services.hasura, json!({"tar_gz_pdfs": archive}))
        .await;
    event
        .tally_results(
            &services.hasura,
            &results,
            &session,
            &[north.to_string()],
        )
        .await;
    assert_eq!(
        event
            .tally_file(&services.hasura, &sqlite, &results, &session)
            .await,
        TallyDocumentProvenance::Recorded
    );
    (session, results, archive, sqlite)
}

/// The scope of `id`, whose row is of `event`, as the access check reads
/// it: from the rows that list it, by tenant and id.
async fn scope_of(
    services: &Services,
    event: &Event,
    id: &str,
) -> Result<DocumentPostScope, DocumentScopeError> {
    let mut db = services.hasura.get().await.expect("a connection");
    let tx = db.transaction().await.expect("a transaction");
    documents::get_document_post_scope(
        &tx,
        &event.tenant_id,
        id,
        Some(event.election_event_id.as_str()),
    )
    .await
    .expect("the document's scope is read")
}

/// Asserts that each of `files` is a document of the Post `north` (labelled
/// "north") only.
async fn assert_files_of(
    services: &Services,
    event: &Event,
    files: &[&str],
    north: &str,
) {
    for id in files {
        assert_eq!(
            scope_of(services, event, id).await,
            Ok(DocumentPostScope::Posts(vec![north.to_string()]))
        );
        assert_north_only(services, event, id).await;
    }
}

/// Asserts that `id`, a legacy tally file no server-written row gives a
/// Post (`LegacyTallyFilePolicy::Restrict`), is fetched only by admins whose
/// labels reach every election of the event ("north" and "south").
async fn assert_event_wide_only(services: &Services, event: &Event, id: &str) {
    assert_eq!(
        scope_of(services, event, id).await,
        Ok(DocumentPostScope::EventWide)
    );
    assert_fetches(
        services,
        event,
        id,
        &[
            (&["north", "south"][..], Status::Ok),
            (&["north"][..], Status::Forbidden),
            (&["south"][..], Status::Forbidden),
            (&[][..], Status::Forbidden),
        ],
    )
    .await;
}

/// A tally's archive whose Post has no results row, and the tally
/// execution's own files (its SQLite and XLSX), are documents of the Posts
/// the tally worker recorded the tally counted.
#[rocket::async_test]
async fn a_tally_executions_files_need_the_labels_of_its_sessions_posts() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (_, _, archive, sqlite) =
        north_tally_files(&services, &event, &north).await;

    for id in [&archive, &sqlite] {
        assert_north_only(&services, &event, id).await;
    }
}

// The tally session and execution rows are editable by admin-user, so what
// they say about a tally's files neither grants access to them nor changes
// their Posts.

/// Clearing the tally session's elections, or the execution's results
/// event and files, or making another session's execution list the files,
/// leaves a recorded tally's files with their Post.
#[rocket::async_test]
async fn edited_tally_rows_neither_open_nor_change_a_tally_files_posts() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let south = event.labelled_election(&services.hasura, "south").await;
    let (session, results, archive, sqlite) =
        north_tally_files(&services, &event, &north).await;
    let other_session = event
        .tally_session(&services.hasura, &[south.clone()], "SUCCESS")
        .await;
    let files = [archive.as_str(), sqlite.as_str()];

    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session SET election_ids = '{}'
         WHERE id = $1",
        &[&uuid_of(&session)],
    )
    .await;
    assert_files_of(&services, &event, &files, &north).await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution
         SET results_event_id = NULL, documents = '{}'
         WHERE tally_session_id = $1",
        &[&uuid_of(&session)],
    )
    .await;
    assert_files_of(&services, &event, &files, &north).await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution
         SET results_event_id = $2, documents = $3
         WHERE tally_session_id = $1",
        &[
            &uuid_of(&other_session),
            &uuid_of(&results),
            &json!({"sqlite": sqlite, "tar_gz_pdfs": archive}),
        ],
    )
    .await;
    assert_files_of(&services, &event, &files, &north).await;
}

/// A legacy tally file (its tally recorded no provenance) is a document of
/// the Posts that the server-written rows give it, never of those its
/// session or execution rows name: an archive its results event lists
/// keeps its results' Post, and a SQLite that only an execution lists has
/// no Post, so it is for event-wide admins only (`LegacyTallyFilePolicy`;
/// `LegacyTallyPolicy` changes only a render's PDF options).
#[rocket::async_test]
async fn a_legacy_tally_file_gets_its_posts_only_from_server_rows() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let session = event
        .tally_session(&services.hasura, &[north.clone()], "SUCCESS")
        .await;
    let archive = document(&services, &event, None).await;
    let sqlite = document(&services, &event, None).await;
    let results = event
        .results_event(&services.hasura, json!({"tar_gz_pdfs": archive}))
        .await;
    event
        .results_election(&services.hasura, &results, &north, json!({}))
        .await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution
         SET results_event_id = $2, documents = $3
         WHERE tally_session_id = $1",
        &[
            &uuid_of(&session),
            &uuid_of(&results),
            &json!({"sqlite": sqlite}),
        ],
    )
    .await;
    // The tally worker records nothing for a file of a legacy results event.
    assert_eq!(
        event
            .tally_file(&services.hasura, &sqlite, &results, &session)
            .await,
        TallyDocumentProvenance::Legacy
    );

    assert_north_only(&services, &event, &archive).await;
    assert_event_wide_only(&services, &event, &sqlite).await;
}

/// A legacy tally's SQLite and XLSX that only an execution references, under
/// any key and at any depth, are for event-wide admins only
/// (`LegacyTallyFilePolicy::Restrict`): denied to one Post's labels and to
/// none. A tally file whose row is moved to no event is refused to everyone.
#[rocket::async_test]
async fn a_legacy_tally_file_only_an_execution_references_is_event_wide() {
    assert_eq!(
        tally_provenance::LEGACY_TALLY_FILE_POLICY,
        tally_provenance::LegacyTallyFilePolicy::Restrict
    );
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let session = event
        .tally_session(&services.hasura, &[north.clone()], "SUCCESS")
        .await;
    let sqlite = document(&services, &event, None).await;
    let xlsx = document(&services, &event, None).await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution SET documents = $2
         WHERE tally_session_id = $1",
        &[
            &uuid_of(&session),
            &json!({"sqlite": sqlite, "exports": [{"x": xlsx.to_uppercase()}]}),
        ],
    )
    .await;

    for id in [&sqlite, &xlsx] {
        assert_event_wide_only(&services, &event, id).await;
    }
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.document SET election_event_id = NULL
         WHERE id = $1",
        &[&uuid_of(&sqlite)],
    )
    .await;
    assert_refused_outside_its_event(
        &services,
        &event,
        &json!({"document_id": sqlite}),
    )
    .await;
}

/// A legacy tally file whose row is moved to another event of the tenant,
/// where the caller holds every label, is denied: the execution that
/// references it is of the first event, and the row's event is editable.
#[rocket::async_test]
async fn a_legacy_tally_file_moved_to_another_event_is_denied() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let other = rows::event_of(&services.hasura, &event.tenant_id).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    other.labelled_election(&services.hasura, "north").await;
    let session = event
        .tally_session(&services.hasura, &[north.clone()], "SUCCESS")
        .await;
    let sqlite = document(&services, &event, None).await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution SET documents = $2
         WHERE tally_session_id = $1",
        &[&uuid_of(&session), &json!({"sqlite": sqlite})],
    )
    .await;
    assert_event_wide_only(&services, &event, &sqlite).await;

    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.document SET election_event_id = $2
         WHERE id = $1",
        &[&uuid_of(&sqlite), &Some(uuid_of(&other.election_event_id))],
    )
    .await;
    assert_eq!(
        scope_of(&services, &other, &sqlite).await,
        Err(DocumentScopeError::NotTheDocumentsEvent)
    );
    assert_refused_outside_its_event(
        &services,
        &other,
        &request(&other, &sqlite),
    )
    .await;
}

/// An archive of a legacy results event (no provenance) that no results row
/// gives a Post is for event-wide admins only.
#[rocket::async_test]
async fn a_legacy_archive_without_a_post_is_event_wide() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;

    for key in ["tar_gz", "tar_gz_original", "tar_gz_pdfs"] {
        let archive = document(&services, &event, None).await;
        let mut documents = serde_json::Map::new();
        documents.insert(key.to_string(), json!(archive));
        event
            .results_event(&services.hasura, Value::Object(documents))
            .await;
        assert_event_wide_only(&services, &event, &archive).await;
    }
}

/// An event's document that no tally row references, such as an export,
/// keeps today's access next to legacy tally files.
#[rocket::async_test]
async fn an_event_export_no_tally_row_references_stays_open() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let session = event
        .tally_session(&services.hasura, &[north.clone()], "SUCCESS")
        .await;
    let archive = document(&services, &event, None).await;
    let sqlite = document(&services, &event, None).await;
    let export = document(&services, &event, None).await;
    let results = event
        .results_event(&services.hasura, json!({"tar_gz": archive}))
        .await;
    fabricated_execution(&services, &event, &session, &results, &sqlite).await;

    assert_eq!(
        scope_of(&services, &event, &export).await,
        Ok(DocumentPostScope::Unlisted)
    );
    assert_open_to_all(&services, &event, &export).await;
}

/// A recorded tally's files keep their Post whatever the executions
/// reference: the legacy policy never applies to them, and removing every
/// reference (an admin edit) opens nothing.
#[rocket::async_test]
async fn a_recorded_tallys_files_are_unchanged_by_the_legacy_policy() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (session, results, archive, sqlite) =
        north_tally_files(&services, &event, &north).await;
    let files = [archive.as_str(), sqlite.as_str()];

    fabricated_execution(&services, &event, &session, &results, &sqlite).await;
    assert_files_of(&services, &event, &files, &north).await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution SET documents = NULL
         WHERE tally_session_id = $1",
        &[&uuid_of(&session)],
    )
    .await;
    assert_files_of(&services, &event, &files, &north).await;
}

/// In a tally session with recorded results, editable tally rows never leave
/// a tally file unrecorded: a run that creates no results event goes on with
/// the session's latest recorded one, an execution naming another results
/// event (here one of no provenance, with session ids long enough that no
/// new results event is created) fails, and so does recording a file of a
/// results event the session did not record.
#[rocket::async_test]
async fn a_recorded_sessions_file_is_never_left_unrecorded() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (session, results, _, _) =
        north_tally_files(&services, &event, &north).await;
    let unrecorded = event.results_event(&services.hasura, json!({})).await;
    let sqlite = document(&services, &event, None).await;
    let session_ids: Vec<i32> = (1..=64).collect();
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution
         SET results_event_id = $2, session_ids = $3
         WHERE tally_session_id = $1",
        &[&uuid_of(&session), &uuid_of(&unrecorded), &session_ids],
    )
    .await;

    let mut db = services.hasura.get().await.expect("a connection");
    let tx = db.transaction().await.expect("a transaction");
    let latest = tally_provenance::latest_session_results_event(
        &tx,
        &event.tenant_id,
        &event.election_event_id,
        &session,
    )
    .await
    .expect("the session's results are read")
    .expect("the session has recorded results");
    assert_eq!(uuid_of(&latest.results_event_id), uuid_of(&results));
    assert_eq!(latest.election_ids, vec![north.clone()]);

    let tallied = vec![north.clone()];
    let named = tally_provenance::fallback_results_event(
        Some(&latest),
        Some(&unrecorded),
        Some(&tallied),
    );
    assert!(named.is_err(), "{named:?}");
    let cleared = tally_provenance::fallback_results_event(
        Some(&latest),
        None,
        Some(&tallied),
    )
    .expect("the session's latest results");
    assert_eq!(cleared, Some(latest.results_event_id.clone()));

    let unrecorded_file = tally_provenance::record_tally_document_provenance(
        &tx,
        &event.tenant_id,
        &event.election_event_id,
        &sqlite,
        &unrecorded,
        &session,
        TallyFileKind::Sqlite,
    )
    .await;
    assert!(unrecorded_file.is_err(), "{unrecorded_file:?}");
    drop(tx);

    assert_eq!(
        event
            .tally_file(&services.hasura, &sqlite, &results, &session)
            .await,
        TallyDocumentProvenance::Recorded
    );
    assert_files_of(&services, &event, &[sqlite.as_str()], &north).await;
}

// Post-tally takes its results event from its task and checks it, and its
// SQLite, against the tally worker's records: never against a tally session
// or execution row, which admin-user may insert and edit.

/// What post-tally of `session` does for the results event its task names.
async fn post_tally_run_of(
    services: &Services,
    event: &Event,
    session: &str,
    results: Option<&str>,
) -> Result<PostTallyRun, PostTallyRefusal> {
    let mut db = services.hasura.get().await.expect("a connection");
    let tx = db.transaction().await.expect("a transaction");
    tally_provenance::get_post_tally_run(
        &tx,
        &event.tenant_id,
        &event.election_event_id,
        session,
        results,
    )
    .await
    .expect("the task's records are read")
}

/// Asserts that post-tally of `session` for `results` works on `results`
/// and the SQLite `sqlite`.
async fn assert_post_tally_reads(
    services: &Services,
    event: &Event,
    session: &str,
    results: &str,
    sqlite: &str,
) {
    match post_tally_run_of(services, event, session, Some(results)).await {
        Ok(PostTallyRun::Run(source)) => {
            assert_eq!(uuid_of(&source.results_event_id), uuid_of(results));
            assert_eq!(uuid_of(&source.sqlite_document_id), uuid_of(sqlite));
        }
        other => panic!("post-tally of {results} did not run: {other:?}"),
    }
}

/// An execution of the session, newer than every other one, that names
/// `results` and the SQLite `sqlite`, as admin-user may insert it.
async fn fabricated_execution(
    services: &Services,
    event: &Event,
    session: &str,
    results: &str,
    sqlite: &str,
) {
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.tally_session_execution
            (tenant_id, election_event_id, tally_session_id,
             current_message_id, status, results_event_id, documents,
             created_at)
         VALUES ($1, $2, $3, 2,
            '{\"logs\": [], \"trustees\": [], \"elections_status\": []}',
            $4, $5, now() + interval '1 day')",
        &[
            &uuid_of(&event.tenant_id),
            &uuid_of(&event.election_event_id),
            &uuid_of(session),
            &uuid_of(results),
            &json!({"sqlite": sqlite}),
        ],
    )
    .await;
}

/// A fabricated newer execution, or an edited one, naming another tally's
/// results event and SQLite, or a forged SQLite of the session's own
/// results, never redirects post-tally: it reads the results event its task
/// names and that results event's recorded SQLite.
#[rocket::async_test]
async fn a_fabricated_execution_never_redirects_post_tally() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let south = event.labelled_election(&services.hasura, "south").await;
    let (session, results, _, sqlite) =
        north_tally_files(&services, &event, &north).await;
    let other_session = event
        .tally_session(&services.hasura, &[south.clone()], "SUCCESS")
        .await;
    let other_results = event.results_event(&services.hasura, json!({})).await;
    event
        .tally_results(
            &services.hasura,
            &other_results,
            &other_session,
            &[south.clone()],
        )
        .await;
    let other_sqlite = document(&services, &event, None).await;
    assert_eq!(
        event
            .tally_file(
                &services.hasura,
                &other_sqlite,
                &other_results,
                &other_session,
            )
            .await,
        TallyDocumentProvenance::Recorded
    );
    let forged = document(&services, &event, None).await;

    assert_post_tally_reads(&services, &event, &session, &results, &sqlite)
        .await;
    for (named_results, named_sqlite) in
        [(&other_results, &other_sqlite), (&results, &forged)]
    {
        fabricated_execution(
            &services,
            &event,
            &session,
            named_results,
            named_sqlite,
        )
        .await;
        assert_post_tally_reads(&services, &event, &session, &results, &sqlite)
            .await;
    }
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.tally_session_execution
         SET results_event_id = $2, documents = $3
         WHERE tally_session_id = $1",
        &[
            &uuid_of(&session),
            &uuid_of(&other_results),
            &json!({"sqlite": other_sqlite}),
        ],
    )
    .await;
    assert_post_tally_reads(&services, &event, &session, &results, &sqlite)
        .await;
    // The forged SQLite stays a document no server row lists.
    assert_eq!(
        scope_of(&services, &event, &forged).await,
        Ok(DocumentPostScope::Unlisted)
    );
}

/// A task whose results event and tally session are not a pair the tally
/// worker recorded is refused, as is a task with no results event (one
/// queued before post-tally took it); a task of a results event that a
/// newer one of its session superseded writes nothing.
#[rocket::async_test]
async fn a_post_tally_task_of_an_unrecorded_pair_is_refused() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let south = event.labelled_election(&services.hasura, "south").await;
    let (session, results, _, _) =
        north_tally_files(&services, &event, &north).await;
    let (other_session, other_results, _, _) =
        north_tally_files(&services, &event, &south).await;
    let unrecorded = event.results_event(&services.hasura, json!({})).await;

    for (task_session, task_results, refusal) in [
        (
            &session,
            Some(other_results.as_str()),
            PostTallyRefusal::NotTheSessions,
        ),
        (
            &other_session,
            Some(results.as_str()),
            PostTallyRefusal::NotTheSessions,
        ),
        (
            &session,
            Some(unrecorded.as_str()),
            PostTallyRefusal::NotRecorded,
        ),
        (&session, Some("results"), PostTallyRefusal::InvalidId),
        (&session, None, PostTallyRefusal::NoResultsEvent),
    ] {
        assert_eq!(
            post_tally_run_of(&services, &event, task_session, task_results)
                .await,
            Err(refusal),
            "{task_results:?}"
        );
    }

    let newer = event.results_event(&services.hasura, json!({})).await;
    event
        .tally_results(&services.hasura, &newer, &session, &[north.clone()])
        .await;
    let run =
        post_tally_run_of(&services, &event, &session, Some(&results)).await;
    match run {
        Ok(PostTallyRun::Superseded {
            latest_results_event_id,
        }) => assert_eq!(uuid_of(&latest_results_event_id), uuid_of(&newer)),
        other => panic!("post-tally of superseded results: {other:?}"),
    }
}

/// A tally session with no provenance (a legacy one) is refused by
/// post-tally (`LEGACY_POST_TALLY_POLICY`), whatever its executions name:
/// nothing is recorded, its Post's archive stays its Post's, and its SQLite,
/// which only an execution references, stays for event-wide admins only
/// (`LEGACY_TALLY_FILE_POLICY`).
#[rocket::async_test]
async fn post_tally_of_a_legacy_session_is_refused_and_opens_nothing() {
    assert_eq!(
        tally_provenance::LEGACY_POST_TALLY_POLICY,
        tally_provenance::LegacyPostTallyPolicy::Refuse
    );
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let session = event
        .tally_session(&services.hasura, &[north.clone()], "SUCCESS")
        .await;
    let archive = document(&services, &event, None).await;
    let sqlite = document(&services, &event, None).await;
    let results = event
        .results_event(&services.hasura, json!({"tar_gz": archive}))
        .await;
    event
        .results_election(&services.hasura, &results, &north, json!({}))
        .await;
    fabricated_execution(&services, &event, &session, &results, &sqlite).await;

    for task_results in [Some(results.as_str()), None] {
        assert!(
            post_tally_run_of(&services, &event, &session, task_results)
                .await
                .is_err(),
            "{task_results:?}"
        );
    }
    assert_eq!(
        post_tally_run_of(&services, &event, &session, Some(&results)).await,
        Err(PostTallyRefusal::Legacy)
    );
    let recorded = rows::query(
        &services.hasura,
        "SELECT document_id FROM sequent_backend.tally_document_provenance
         WHERE election_event_id = $1",
        &[&uuid_of(&event.election_event_id)],
    )
    .await;
    assert!(recorded.is_empty());
    assert_north_only(&services, &event, &archive).await;
    assert_event_wide_only(&services, &event, &sqlite).await;
}

// Every file a tally or post-tally stores is recorded, in the transaction
// that stores it, as a file of its results event: a file of the whole tally
// has the Posts the tally worker recorded, and a Post's file that Post,
// whatever its results row says later.

/// The recorded `(results_event_id, kind, election_id)` of `document_id`.
async fn recorded_file(
    services: &Services,
    document_id: &str,
) -> Option<(uuid::Uuid, Option<String>, Option<uuid::Uuid>)> {
    rows::query(
        &services.hasura,
        "SELECT results_event_id, kind, election_id
         FROM sequent_backend.tally_document_provenance
         WHERE document_id = $1",
        &[&uuid_of(document_id)],
    )
    .await
    .first()
    .map(|row| (row.get(0), row.get(1), row.get(2)))
}

/// A document listed under each of `keys`, as an object of `documents`.
async fn listed_files(
    services: &Services,
    event: &Event,
    keys: &[&str],
) -> (Vec<String>, Value) {
    let mut ids = Vec::new();
    let mut documents = serde_json::Map::new();
    for key in keys {
        let id = document(services, event, None).await;
        documents.insert(key.to_string(), json!(id));
        ids.push(id);
    }
    (ids, Value::Object(documents))
}

/// Every kind of file a tally of two Posts stores is recorded with its
/// Posts: the archives with both, which only admins holding both labels
/// fetch, and each Post's and country's reports with their own Post. They
/// keep them once their results rows no longer list them.
#[rocket::async_test]
async fn every_file_a_tally_stores_is_recorded_with_its_posts() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let south = event.labelled_election(&services.hasura, "south").await;
    let country = event.area(&services.hasura, "Country").await;
    let posts = vec![north.clone(), south.clone()];
    let session = event
        .tally_session(&services.hasura, &posts, "SUCCESS")
        .await;
    let archive_keys = ["tar_gz", "tar_gz_original", "tar_gz_pdfs"];
    let (archives, documents) =
        listed_files(&services, &event, &archive_keys).await;
    let results = event.results_event(&services.hasura, documents).await;
    let post_keys = ["pdf", "html", "json", "all_areas_html", "all_areas_json"];
    let (mut north_files, documents) =
        listed_files(&services, &event, &post_keys).await;
    event
        .results_election(&services.hasura, &results, &north, documents)
        .await;
    let (country_files, documents) =
        listed_files(&services, &event, &["pdf", "html"]).await;
    event
        .results_election_area(
            &services.hasura,
            &results,
            &north,
            &country,
            documents,
        )
        .await;
    north_files.extend(country_files);
    let (south_files, documents) =
        listed_files(&services, &event, &["pdf"]).await;
    event
        .results_election(&services.hasura, &results, &south, documents)
        .await;
    event
        .tally_results(&services.hasura, &results, &session, &posts)
        .await;

    // Only the tally's own session records them.
    let other_session = event
        .tally_session(&services.hasura, &posts, "SUCCESS")
        .await;
    let mut db = services.hasura.get().await.expect("a connection");
    let tx = db.transaction().await.expect("a transaction");
    let refused = tally_provenance::record_results_documents_provenance(
        &tx,
        &event.tenant_id,
        &event.election_event_id,
        &results,
        &other_session,
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    drop(tx);

    let all = archives.len() + north_files.len() + south_files.len();
    assert_eq!(
        event
            .tally_files(&services.hasura, &results, &session)
            .await,
        all as u64
    );
    for (id, key) in archives.iter().zip(archive_keys) {
        assert_eq!(
            recorded_file(&services, id).await,
            Some((uuid_of(&results), Some(key.to_string()), None))
        );
    }
    for id in &north_files {
        let (of_results, _, post) =
            recorded_file(&services, id).await.expect("a recorded file");
        assert_eq!(
            (of_results, post),
            (uuid_of(&results), Some(uuid_of(&north)))
        );
    }

    for (table, column) in [
        ("results_event", "id"),
        ("results_election", "results_event_id"),
        ("results_election_area", "results_event_id"),
    ] {
        let sql = format!(
            "UPDATE sequent_backend.{table} SET documents = '{{}}'
             WHERE {column} = $1"
        );
        rows::execute(&services.hasura, &sql, &[&uuid_of(&results)]).await;
    }

    let mut both = posts.clone();
    both.sort();
    for id in &archives {
        assert_eq!(
            scope_of(&services, &event, id).await,
            Ok(DocumentPostScope::Posts(both.clone()))
        );
        assert_fetches(
            &services,
            &event,
            id,
            &[
                (&["north", "south"][..], Status::Ok),
                (&["north"][..], Status::Forbidden),
                (&["south"][..], Status::Forbidden),
                (&[][..], Status::Forbidden),
            ],
        )
        .await;
    }
    let north_ids: Vec<&str> = north_files.iter().map(String::as_str).collect();
    assert_files_of(&services, &event, &north_ids, &north).await;
    for id in &south_files {
        assert_eq!(
            scope_of(&services, &event, id).await,
            Ok(DocumentPostScope::Posts(vec![south.clone()]))
        );
        assert_fetches(
            &services,
            &event,
            id,
            &[
                (&["south"][..], Status::Ok),
                (&["north", "south"][..], Status::Ok),
                (&["north"][..], Status::Forbidden),
                (&[][..], Status::Forbidden),
            ],
        )
        .await;
    }
}

/// A post-tally rerun's new archive and SQLite get rows of their own, and
/// the next run reads that SQLite; a recount's files are recorded with its
/// new results event. The rows of the earlier files are never changed.
#[rocket::async_test]
async fn a_reruns_files_get_their_own_records_and_leave_the_old_ones() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (session, results, archive, sqlite) =
        north_tally_files(&services, &event, &north).await;
    event
        .results_election(&services.hasura, &results, &north, json!({}))
        .await;
    assert_eq!(
        event
            .tally_files(&services.hasura, &results, &session)
            .await,
        1
    );
    let before = rows::query(
        &services.hasura,
        "SELECT document_id, results_event_id, kind, election_id, created_at
         FROM sequent_backend.tally_document_provenance
         WHERE election_event_id = $1
         ORDER BY document_id",
        &[&uuid_of(&event.election_event_id)],
    )
    .await;
    assert_eq!(before.len(), 2);

    // A rerun stores a new archive and SQLite of the same results event.
    let rerun_archive = document(&services, &event, None).await;
    let rerun_sqlite = document(&services, &event, None).await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.results_event
         SET documents = documents
             || jsonb_build_object('tar_gz_pdfs', $2::text)
         WHERE id = $1",
        &[&uuid_of(&results), &rerun_archive],
    )
    .await;
    assert_eq!(
        event
            .tally_files(&services.hasura, &results, &session)
            .await,
        1
    );
    assert_eq!(
        event
            .tally_file(&services.hasura, &rerun_sqlite, &results, &session)
            .await,
        TallyDocumentProvenance::Recorded
    );
    assert_post_tally_reads(
        &services,
        &event,
        &session,
        &results,
        &rerun_sqlite,
    )
    .await;

    // A recount records a new results event and its own archive.
    let recount_archive = document(&services, &event, None).await;
    let recount = event
        .results_event(
            &services.hasura,
            json!({"tar_gz_pdfs": recount_archive}),
        )
        .await;
    event
        .tally_results(&services.hasura, &recount, &session, &[north.clone()])
        .await;
    assert_eq!(
        event
            .tally_files(&services.hasura, &recount, &session)
            .await,
        1
    );
    assert_eq!(
        recorded_file(&services, &recount_archive).await,
        Some((uuid_of(&recount), Some("tar_gz_pdfs".to_string()), None))
    );

    let kept = rows::query(
        &services.hasura,
        "SELECT document_id, results_event_id, kind, election_id, created_at
         FROM sequent_backend.tally_document_provenance
         WHERE election_event_id = $1 AND document_id = ANY($2)
         ORDER BY document_id",
        &[
            &uuid_of(&event.election_event_id),
            &vec![uuid_of(&archive), uuid_of(&sqlite)],
        ],
    )
    .await;
    let fields = |row: &tokio_postgres::Row| {
        (
            row.get::<_, uuid::Uuid>(0),
            row.get::<_, uuid::Uuid>(1),
            row.get::<_, Option<String>>(2),
            row.get::<_, Option<uuid::Uuid>>(3),
            row.get::<_, chrono::DateTime<chrono::Utc>>(4),
        )
    };
    assert_eq!(
        kept.iter().map(fields).collect::<Vec<_>>(),
        before.iter().map(fields).collect::<Vec<_>>()
    );
    let files = [
        archive.as_str(),
        sqlite.as_str(),
        rerun_archive.as_str(),
        rerun_sqlite.as_str(),
        recount_archive.as_str(),
    ];
    assert_files_of(&services, &event, &files, &north).await;
}

/// The results event's `documents` as its own row has them.
async fn results_documents(services: &Services, results: &str) -> Value {
    rows::query(
        &services.hasura,
        "SELECT documents FROM sequent_backend.results_event WHERE id = $1",
        &[&uuid_of(results)],
    )
    .await
    .first()
    .map(|row| row.get::<_, Value>(0))
    .expect("the results event")
}

/// Post-tally sets only the PDF archive's link in the results event's own
/// row, the way it does after each run, and records the new archive. Each
/// replaced archive keeps its record, and every archive stays its Post's.
#[rocket::async_test]
async fn a_replaced_pdf_archive_keeps_its_posts_and_only_its_link_changes() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (session, results, first, _) =
        north_tally_files(&services, &event, &north).await;
    event
        .results_election(&services.hasura, &results, &north, json!({}))
        .await;
    let tar_gz = document(&services, &event, None).await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.results_event
         SET documents = documents || jsonb_build_object('tar_gz', $2::text)
         WHERE id = $1",
        &[&uuid_of(&results), &tar_gz],
    )
    .await;
    assert_eq!(
        event
            .tally_files(&services.hasura, &results, &session)
            .await,
        2
    );
    let first_record = recorded_file(&services, &first).await;
    assert_eq!(
        first_record,
        Some((uuid_of(&results), Some("tar_gz_pdfs".to_string()), None))
    );

    let mut replaced = vec![first.clone()];
    for _ in 0..2 {
        let replacement = document(&services, &event, None).await;
        let mut db = services.hasura.get().await.expect("a connection");
        let tx = db.transaction().await.expect("a transaction");
        results_event::set_results_event_tar_gz_pdfs(
            &tx,
            &event.tenant_id,
            &event.election_event_id,
            &results,
            &replacement,
        )
        .await
        .expect("the archive's link is set");
        tally_provenance::record_results_documents_provenance(
            &tx,
            &event.tenant_id,
            &event.election_event_id,
            &results,
            &session,
        )
        .await
        .expect("the new archive is recorded");
        tx.commit().await.expect("a commit");

        // Only the archive's link changed; the tally archive's is kept.
        assert_eq!(
            results_documents(&services, &results).await,
            json!({"tar_gz": tar_gz, "tar_gz_pdfs": replacement})
        );
        assert_eq!(
            recorded_file(&services, &replacement).await,
            Some((uuid_of(&results), Some("tar_gz_pdfs".to_string()), None))
        );
        // The first archive's record is the same, though no row lists it.
        assert_eq!(recorded_file(&services, &first).await, first_record);
        replaced.push(replacement);
        for id in replaced.iter().chain([&tar_gz]) {
            assert_north_only(&services, &event, id).await;
        }
    }
}

/// A results event the tally worker never recorded (a legacy one) gets no
/// archive record from post-tally's writer, and its PDF archive stays its
/// Post's, from the results rows: never opened by the missing record.
#[rocket::async_test]
async fn a_legacy_pdf_archive_is_recorded_by_nothing_and_stays_denied() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let session = event
        .tally_session(&services.hasura, &[north.clone()], "SUCCESS")
        .await;
    let archive = document(&services, &event, None).await;
    let results = event
        .results_event(&services.hasura, json!({"tar_gz_pdfs": archive}))
        .await;
    event
        .results_election(&services.hasura, &results, &north, json!({}))
        .await;

    let mut db = services.hasura.get().await.expect("a connection");
    let tx = db.transaction().await.expect("a transaction");
    let refused = tally_provenance::record_results_documents_provenance(
        &tx,
        &event.tenant_id,
        &event.election_event_id,
        &results,
        &session,
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    drop(tx);

    assert_eq!(recorded_file(&services, &archive).await, None);
    assert_north_only(&services, &event, &archive).await;
}

/// The tally's records are never updated, and are deleted only with what
/// they describe.
#[rocket::async_test]
async fn a_tallys_provenance_is_neither_updated_nor_deleted() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let south = event.labelled_election(&services.hasura, "south").await;
    let (_, results, archive, sqlite) =
        north_tally_files(&services, &event, &north).await;
    let other_results = event.results_event(&services.hasura, json!({})).await;
    let db = services.hasura.get().await.expect("a connection");

    for (sql, id, value) in [
        (
            "UPDATE sequent_backend.tally_results_provenance
             SET election_ids = ARRAY[$2::uuid] WHERE results_event_id = $1",
            &results,
            &south,
        ),
        (
            "UPDATE sequent_backend.tally_results_provenance
             SET tally_session_id = $2 WHERE results_event_id = $1",
            &results,
            &south,
        ),
        (
            "UPDATE sequent_backend.tally_document_provenance
             SET results_event_id = $2 WHERE document_id = $1",
            &sqlite,
            &other_results,
        ),
        (
            "UPDATE sequent_backend.tally_document_provenance
             SET election_id = $2 WHERE document_id = $1",
            &sqlite,
            &south,
        ),
        (
            "UPDATE sequent_backend.tally_document_provenance
             SET kind = 'xlsx' WHERE document_id = $1
                AND $2::uuid IS NOT NULL",
            &sqlite,
            &south,
        ),
        (
            "DELETE FROM sequent_backend.tally_document_provenance
             WHERE document_id = $1 AND $2::uuid IS NOT NULL",
            &sqlite,
            &south,
        ),
        (
            "DELETE FROM sequent_backend.tally_results_provenance
             WHERE results_event_id = $1 AND $2::uuid IS NOT NULL",
            &results,
            &south,
        ),
    ] {
        let error = db
            .execute(sql, &[&uuid_of(id), &uuid_of(value)])
            .await
            .expect_err(sql);
        assert_eq!(
            error.code(),
            Some(&SqlState::INTEGRITY_CONSTRAINT_VIOLATION),
            "{sql}: {error}"
        );
    }
    let files = [archive.as_str(), sqlite.as_str()];
    assert_files_of(&services, &event, &files, &north).await;
}

/// A document of the event, or of the tenant, that no tally or Post lists
/// is answered as before, whatever the caller's labels.
#[rocket::async_test]
async fn an_unlisted_event_document_is_unchanged_by_the_post_check() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    event.labelled_election(&services.hasura, "north").await;
    let unlisted = document(&services, &event, None).await;

    assert_open_to_all(&services, &event, &unlisted).await;
    assert_eq!(
        scope_of(&services, &event, &unlisted).await,
        Ok(DocumentPostScope::Unlisted)
    );

    let of_tenant = uuid::Uuid::new_v4();
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.document
            (id, tenant_id, name, media_type)
         VALUES ($1, $2, 'record.json', 'application/json')",
        &[&of_tenant, &uuid_of(&event.tenant_id)],
    )
    .await;
    for labels in [&[][..], &["south"][..], &["north"][..]] {
        let (status, body) = fetch(
            &services,
            &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD])
                .permission_labels(labels),
            &json!({"document_id": of_tenant.to_string()}),
        )
        .await;
        assert_eq!(status, Status::Ok, "{labels:?}: {body}");
        assert_eq!(body["url"], format!("https://documents.test/{of_tenant}"));
    }
}

// The rows that list a document are read by tenant and document id, in every
// event of the tenant, and must all be of the document row's own event,
// which admin-user may edit. A document they do not place in its row's event
// is refused to every admin, never opened.

const OUTSIDE_ITS_EVENT: &str =
    "The document is not of the election event that lists it";

/// Asserts that every admin, whatever their labels, is refused `body` as a
/// document outside the event that lists it, with no URL.
async fn assert_refused_outside_its_event(
    services: &Services,
    event: &Event,
    body: &Value,
) {
    for labels in [
        &[][..],
        &["south"][..],
        &["north"][..],
        &["north", "south"][..],
    ] {
        let (status, answer) = fetch(
            services,
            &reader(event, &[Permissions::DOCUMENT_DOWNLOAD])
                .permission_labels(labels),
            body,
        )
        .await;
        assert_eq!(status, Status::Forbidden, "{labels:?}: {answer}");
        assert_eq!(answer["message"], OUTSIDE_ITS_EVENT, "{labels:?}");
        assert_eq!(answer["extensions"]["code"], "Unauthorized");
        assert!(answer.get("url").is_none(), "{labels:?}: {answer}");
    }
}

/// A Post's document whose row is moved to no event, or to another event of
/// the tenant, is refused, also within its Post's label.
#[rocket::async_test]
async fn a_posts_document_moved_out_of_its_event_is_refused() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let other = rows::event_of(&services.hasura, &event.tenant_id).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    other.labelled_election(&services.hasura, "north").await;
    let pdf = results_file(&services, &event, &north, "pdf").await;
    assert_north_only(&services, &event, &pdf).await;

    let elsewhere = Some(uuid_of(&other.election_event_id));
    for (moved_to, body) in [
        (None, json!({"document_id": pdf})),
        (elsewhere, json!({"document_id": pdf})),
        (elsewhere, request(&other, &pdf)),
    ] {
        rows::execute(
            &services.hasura,
            "UPDATE sequent_backend.document SET election_event_id = $2
             WHERE id = $1",
            &[&uuid_of(&pdf), &moved_to],
        )
        .await;
        assert_refused_outside_its_event(&services, &event, &body).await;
    }
    assert_eq!(
        scope_of(&services, &other, &pdf).await,
        Err(DocumentScopeError::NotTheDocumentsEvent)
    );
}

/// A document id that the rows of two events list is refused, whichever
/// event its row is of.
#[rocket::async_test]
async fn a_document_two_events_list_is_refused() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let other = rows::event_of(&services.hasura, &event.tenant_id).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let other_north = other.labelled_election(&services.hasura, "north").await;
    let pdf = results_file(&services, &event, &north, "pdf").await;
    let results = other.results_event(&services.hasura, json!({})).await;
    other
        .results_election(
            &services.hasura,
            &results,
            &other_north,
            json!({"pdf": pdf}),
        )
        .await;

    for body in [request(&event, &pdf), json!({"document_id": pdf})] {
        assert_refused_outside_its_event(&services, &event, &body).await;
    }
    for of in [&event, &other] {
        assert_eq!(
            scope_of(&services, of, &pdf).await,
            Err(DocumentScopeError::ManyEvents)
        );
    }
}

/// A receipt stays a missing document, also when a labelled Post's rows list
/// it: the Post check never tells that a receipt exists.
#[rocket::async_test]
async fn a_receipt_a_posts_results_list_is_still_not_found() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    let receipt = document(
        &services,
        &event,
        Some(json!({"purpose": "ballot-receipt"})),
    )
    .await;
    let results = event.results_event(&services.hasura, json!({})).await;
    event
        .results_election(
            &services.hasura,
            &results,
            &north,
            json!({"pdf": receipt}),
        )
        .await;

    for labels in [&[][..], &["south"][..], &["north"][..]] {
        let (status, body) = fetch(
            &services,
            &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD])
                .permission_labels(labels),
            &request(&event, &receipt),
        )
        .await;
        assert_eq!(status, Status::NotFound, "{labels:?}: {body}");
        assert_eq!(body["message"], "Document not found");
    }
}

// A PDF rendered from a Post's report is a document of that Post. The
// render worker records the report a PDF was rendered from in a row only
// the server writes, committed with the PDF. These tests queue a render
// through the route, then write what the worker writes for that task: the
// PDF's document row in the task's event, and its source through the
// worker's own function. Every row is a synthetic fixture.

/// An HTML report of a tally of `election_id`, as the tally stores it: the
/// Post's results list it, and the tally worker records the results event
/// as its tally session's. Returns the report, the tally session and the
/// results event.
async fn tally_report_results(
    services: &Services,
    event: &Event,
    election_id: &str,
) -> (String, String, String) {
    let session = event
        .tally_session(&services.hasura, &[election_id.to_string()], "SUCCESS")
        .await;
    let html = event
        .document(&services.hasura, "report.html", "text/html", Some(10))
        .await;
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

/// [`tally_report_results`] without its results event.
async fn tally_report(
    services: &Services,
    event: &Event,
    election_id: &str,
) -> (String, String) {
    let (html, session, _) =
        tally_report_results(services, event, election_id).await;
    (html, session)
}

/// Renders `body` as an admin holding `labels`, then completes the queued
/// task as the render worker does. Returns the PDF's document id.
async fn render_and_complete(
    services: &Services,
    event: &Event,
    labels: &[&str],
    body: Value,
) -> String {
    let client = services.client().await;
    let (status, answer) = json(
        post(
            &client,
            "/render-document-pdf",
            &Claims::new(&event.tenant_id, "report-renderer")
                .roles(&[Permissions::REPORT_READ])
                .permission_labels(labels),
            &body,
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{answer}");
    let sent = services.tasks.sent();
    let kwargs = &sent.last().expect("a queued render").kwargs;
    let pdf = kwargs["output_document_id"].as_str().expect("an output id");
    assert_eq!(answer["document_id"], pdf);
    // The task names the report's own event, whatever the request sent.
    let event_id = kwargs["election_event_id"].as_str().expect("an event");
    assert_eq!(event_id, event.election_event_id);
    rows::execute(
        &services.hasura,
        "INSERT INTO sequent_backend.document
            (id, tenant_id, election_event_id, name, media_type, size)
         VALUES ($1, $2, $3, 'report.pdf', 'application/pdf', 10)",
        &[
            &uuid_of(pdf),
            &uuid_of(&event.tenant_id),
            &uuid_of(event_id),
        ],
    )
    .await;
    let source = kwargs["document_id"].as_str().expect("a source");
    let mut db = services.hasura.get().await.expect("a connection");
    let tx = db.transaction().await.expect("a transaction");
    // As the worker does, the source must still be of its event.
    documents::get_document_post_scope(
        &tx,
        &event.tenant_id,
        source,
        Some(event_id),
    )
    .await
    .expect("the source's scope is read")
    .expect("the source is of its event");
    // The worker binds the queued tally again, from the tally's records:
    // the results events that list the report, by tenant and id.
    let listed = tally_provenance::get_document_tally_bindings(
        &tx,
        &event.tenant_id,
        source,
    )
    .await
    .expect("the report's tallies");
    let tally = tally_provenance::bound_tally(
        kwargs["tally_session_id"].as_str(),
        Some(event_id),
        &listed,
        tally_provenance::LEGACY_TALLY_POLICY,
    )
    .expect("the queued tally is the report's");
    rendered_document_source::record_rendered_document_source(
        &tx,
        &event.tenant_id,
        event_id,
        pdf,
        source,
        tally.as_ref(),
    )
    .await
    .expect("the PDF's source is recorded");
    tx.commit().await.expect("the render commits");
    pdf.to_string()
}

#[rocket::async_test]
async fn a_pdf_rendered_from_a_posts_report_is_fetched_only_within_its_post() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (html, session) = tally_report(&services, &event, &north).await;

    let in_tally = render_and_complete(
        &services,
        &event,
        &["north"],
        json!({
            "document_id": html,
            "election_event_id": event.election_event_id,
            "tally_session_id": session,
        }),
    )
    .await;
    // Leaving the event and the tally out does not leave the Post out.
    let bare = render_and_complete(
        &services,
        &event,
        &["north"],
        json!({"document_id": html}),
    )
    .await;

    for pdf in [&in_tally, &bare] {
        assert_north_only(&services, &event, pdf).await;
    }
}

/// A render is bound to the results event that lists its report, not to a
/// newer results event of the report's session, nor to the one a newer
/// execution of it names; and its PDF is fetched only within the report's
/// Post. A regression guard: the newer results event here does not list the
/// report, so this also held before; a second results event that lists it is
/// refused, as a_report_two_results_events_list_is_not_rendered checks.
#[rocket::async_test]
async fn a_render_uses_its_reports_own_results_and_its_pdf_keeps_its_post() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (html, session, results) =
        tally_report_results(&services, &event, &north).await;
    let newer = event.results_event(&services.hasura, json!({})).await;
    event
        .tally_results(&services.hasura, &newer, &session, &[north.clone()])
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
            &uuid_of(&newer),
            &json!({"html": html}),
        ],
    )
    .await;

    let pdf = render_and_complete(
        &services,
        &event,
        &["north"],
        json!({"document_id": html, "tally_session_id": session}),
    )
    .await;

    let recorded = rows::query(
        &services.hasura,
        "SELECT tally_session_id, results_event_id
         FROM sequent_backend.rendered_document_source
         WHERE document_id = $1",
        &[&uuid_of(&pdf)],
    )
    .await;
    assert_eq!(recorded.len(), 1);
    let bound: (Option<uuid::Uuid>, Option<uuid::Uuid>) = (
        recorded[0].get("tally_session_id"),
        recorded[0].get("results_event_id"),
    );
    assert_eq!(bound, (Some(uuid_of(&session)), Some(uuid_of(&results))));
    assert_north_only(&services, &event, &pdf).await;
}

/// The PDF keeps the Posts its report had when it was rendered, once the
/// report and the rows that listed it are gone.
#[rocket::async_test]
async fn a_rendered_pdf_keeps_its_post_once_its_report_is_gone() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (html, session) = tally_report(&services, &event, &north).await;
    let pdf = render_and_complete(
        &services,
        &event,
        &["north"],
        json!({"document_id": html, "tally_session_id": session}),
    )
    .await;

    rows::execute(
        &services.hasura,
        "DELETE FROM sequent_backend.results_election
         WHERE election_id = $1",
        &[&uuid_of(&north)],
    )
    .await;
    rows::execute(
        &services.hasura,
        "DELETE FROM sequent_backend.document WHERE id = $1",
        &[&uuid_of(&html)],
    )
    .await;

    assert_north_only(&services, &event, &pdf).await;
}

/// A rendered PDF whose media type is edited to HTML and rendered again
/// gives a PDF that keeps the first report's Post.
#[rocket::async_test]
async fn a_pdf_rendered_from_a_rendered_pdf_keeps_the_reports_post() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let north = event.labelled_election(&services.hasura, "north").await;
    event.labelled_election(&services.hasura, "south").await;
    let (html, _) = tally_report(&services, &event, &north).await;
    let first = render_and_complete(
        &services,
        &event,
        &["north"],
        json!({"document_id": html}),
    )
    .await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.document SET media_type = 'text/html'
         WHERE id = $1",
        &[&uuid_of(&first)],
    )
    .await;
    let second = render_and_complete(
        &services,
        &event,
        &["north"],
        json!({"document_id": first}),
    )
    .await;
    rows::execute(
        &services.hasura,
        "DELETE FROM sequent_backend.results_election
         WHERE election_id = $1",
        &[&uuid_of(&north)],
    )
    .await;

    assert_north_only(&services, &event, &second).await;
}

/// The PDF of an unlabelled Post's report, and of a report no Post lists,
/// stays available to every admin, as its report is.
#[rocket::async_test]
async fn a_pdf_of_an_unlabelled_posts_report_stays_available_to_every_admin() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let open = event.election(&services.hasura).await;
    event.labelled_election(&services.hasura, "north").await;
    let (html, session) = tally_report(&services, &event, &open).await;
    let unlisted = event
        .document(&services.hasura, "report.html", "text/html", Some(10))
        .await;

    for body in [
        json!({"document_id": html, "tally_session_id": session}),
        json!({"document_id": unlisted}),
    ] {
        let pdf = render_and_complete(&services, &event, &[], body).await;
        assert_open_to_all(&services, &event, &pdf).await;
    }
}

/// A PDF's source is recorded only within the PDF's own event.
#[rocket::async_test]
async fn a_rendered_pdfs_source_is_recorded_only_within_its_event() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let other = rows::event_of(&services.hasura, &event.tenant_id).await;
    let north = other.labelled_election(&services.hasura, "north").await;
    let (html, _) = tally_report(&services, &other, &north).await;
    let pdf = event
        .document(&services.hasura, "report.pdf", "application/pdf", None)
        .await;

    let mut db = services.hasura.get().await.expect("a connection");
    let tx = db.transaction().await.expect("a transaction");
    let recorded = rendered_document_source::record_rendered_document_source(
        &tx,
        &event.tenant_id,
        &event.election_event_id,
        &pdf,
        &html,
        None,
    )
    .await;
    assert!(recorded.is_err(), "{recorded:?}");
    drop(tx);

    let links = rows::query(
        &services.hasura,
        "SELECT 1 FROM sequent_backend.rendered_document_source
         WHERE document_id = $1",
        &[&uuid_of(&pdf)],
    )
    .await;
    assert!(links.is_empty());
}

#[rocket::async_test]
async fn a_download_is_an_entry_naming_the_admin_and_the_document() {
    let services = Services::on_test_database().await;
    let event = rows::event(&services.hasura).await;
    let id = document(&services, &event, None).await;

    let (status, body) = fetch(
        &services,
        &reader(&event, &[Permissions::DOCUMENT_DOWNLOAD]),
        &request(&event, &id),
    )
    .await;

    assert_eq!(status, Status::Ok, "{body}");
    let entries = rows::query(
        &services.hasura,
        "SELECT user_id FROM sequent_backend.audit_log_outbox
         WHERE election_event_id = $1::text::uuid
             AND statement_kind = 'AdminChange' AND details->'object'->>'id' = $2",
        &[&event.election_event_id, &id],
    )
    .await;
    let users: Vec<Option<String>> =
        entries.iter().map(|row| row.get(0)).collect();
    assert_eq!(users, vec![Some("document-reader".to_string())]);
}
