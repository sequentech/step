// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The routes of protected actions on the migrated test database: with the
//! action's rule on they answer `signing_request` and change nothing else;
//! with it off they run as before. Generating a publication cancels the
//! one waiting to be published.

use crate::route_services::rows::{self, Event};
use crate::route_services::{json, post, Services};
use crate::test_claims::Claims;
use chrono::Utc;
use deadpool_postgres::Pool;
use rocket::http::Status;
use sequent_core::signing::{
    RequesterSigning, SigningAction, SigningRequirement, SigningRule,
};
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};
use uuid::Uuid;
use windmill::postgres::signing::upsert_signing_rule;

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

/// Two configurations: a Post label and how many sign.
const PRESETS: [(&str, u16); 2] = [("madrid-pe", 2), ("faculty-of-science", 3)];

fn ids(event: &Event) -> (Uuid, Uuid) {
    (
        Uuid::parse_str(&event.tenant_id).unwrap(),
        Uuid::parse_str(&event.election_event_id).unwrap(),
    )
}

async fn rule(
    pool: &Pool,
    event: &Event,
    action: SigningAction,
    signatures: u16,
) {
    let (tenant, election_event) = ids(event);
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    upsert_signing_rule(
        &tx,
        tenant,
        election_event,
        &SigningRule {
            action,
            requirement: SigningRequirement::Required,
            signatures,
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

/// An election of `event` with the Post label `label`.
async fn post_of(pool: &Pool, event: &Event, label: &str) -> String {
    let election = event.election(pool).await;
    rows::execute(
        pool,
        "UPDATE sequent_backend.election
         SET permission_label = $2, presentation = '{}' WHERE id = $1",
        &[&Uuid::parse_str(&election).unwrap(), &label],
    )
    .await;
    election
}

fn gold(event: &Event, roles: &[Permissions], label: &str) -> Claims {
    Claims::new(&event.tenant_id, "starter")
        .username("starter")
        .roles(roles.iter().cloned())
        .permission_labels(&[label])
        .acr(&Permissions::GOLD.to_string())
        .auth_time(Utc::now().timestamp())
}

async fn request(pool: &Pool, id: &Value) -> (String, String, Value, i32) {
    let id = Uuid::parse_str(id.as_str().unwrap()).unwrap();
    let row = rows::query(
        pool,
        "SELECT action, status, subject, required FROM sequent_backend.signing_request
         WHERE id = $1",
        &[&id],
    )
    .await
    .remove(0);
    (row.get(0), row.get(1), row.get(2), row.get(3))
}

/// Opens every channel of the Post.
async fn open_post(pool: &Pool, election: &str) {
    rows::execute(
        pool,
        "UPDATE sequent_backend.election SET status = $2 WHERE id = $1 AND set_config('sequent.trusted_write', 'on', true) = 'on'",
        &[
            &Uuid::parse_str(election).unwrap(),
            &json!({"voting_status": "OPEN"}),
        ],
    )
    .await;
}

/// A published event-level ballot publication of the Post; its id.
async fn published_for(pool: &Pool, event: &Event, election: &str) -> String {
    let (tenant, election_event) = ids(event);
    let id = Uuid::new_v4();
    trusted_seed(
        pool,
        "INSERT INTO sequent_backend.ballot_publication
             (id, tenant_id, election_event_id, is_generated, election_ids, published_at)
         VALUES ($1, $2, $3, true, ARRAY[$4::uuid], now())",
        &[&id, &tenant, &election_event, &Uuid::parse_str(election).unwrap()],
    )
    .await;
    id.to_string()
}

async fn election_status(pool: &Pool, election: &str) -> Option<Value> {
    rows::query(
        pool,
        "SELECT status FROM sequent_backend.election WHERE id = $1",
        &[&Uuid::parse_str(election).unwrap()],
    )
    .await
    .remove(0)
    .get(0)
}

#[rocket::async_test]
async fn closing_a_post_answers_its_signing_request_and_changes_nothing() {
    for (label, required) in PRESETS {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let election = post_of(&services.hasura, &event, label).await;
        rule(
            &services.hasura,
            &event,
            SigningAction::CloseVoting,
            required,
        )
        .await;
        open_post(&services.hasura, &election).await;
        let before = election_status(&services.hasura, &election).await;

        let (status, body) = json(
            post(
                &client,
                "/update-election-voting-status",
                &gold(&event, &[Permissions::ELECTION_STATE_WRITE], label),
                &json!({
                    "election_event_id": event.election_event_id,
                    "election_id": election,
                    "voting_status": "CLOSED",
                    "voting_channels": ["ONLINE"],
                }),
            )
            .await,
        )
        .await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(body["election_id"], json!(election));
        let summary = &body["signing_request"];
        assert_eq!(summary["required"], json!(required));
        assert_eq!(summary["code"].as_str().map(str::len), Some(9));
        let (action, state, subject, needed) =
            request(&services.hasura, &summary["id"]).await;
        assert_eq!(action, "close-voting");
        assert_eq!(state, "waiting");
        assert_eq!(
            subject,
            json!({"channels": ["ONLINE"], "from": ["ONLINE=OPEN"]})
        );
        assert_eq!(needed, i32::from(required));
        assert_eq!(election_status(&services.hasura, &election).await, before);
    }
}

#[rocket::async_test]
async fn opening_a_post_with_the_rule_off_runs_the_status_change_as_before() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election = post_of(&services.hasura, &event, "rule-off").await;
    let response = post(
        &client,
        "/update-election-voting-status",
        &gold(&event, &[Permissions::ELECTION_STATE_WRITE], "rule-off"),
        &json!({
            "election_event_id": event.election_event_id,
            "election_id": election,
            "voting_status": "OPEN",
            "voting_channels": ["ONLINE"],
        }),
    )
    .await;
    // The status service ran: this event has no bulletin board to post to.
    let (status, body) = json(response).await;
    assert_eq!(status, Status::InternalServerError);
    assert_eq!(body["message"], "Could not update voting status.");
    assert_eq!(body["extensions"]["code"], "InternalServerError");
    assert_eq!(
        rows::query(
            &services.hasura,
            "SELECT count(*) FROM sequent_backend.signing_request WHERE election_event_id = $1",
            &[&ids(&event).1],
        )
        .await
        .remove(0)
        .get::<_, i64>(0),
        0
    );
}

#[rocket::async_test]
async fn closing_a_closed_post_with_the_rule_off_answers_ok_and_changes_nothing(
) {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election = post_of(&services.hasura, &event, "closed-post").await;
    rows::execute(
        &services.hasura,
        "UPDATE sequent_backend.election SET status = $2 WHERE id = $1 AND set_config('sequent.trusted_write', 'on', true) = 'on'",
        &[
            &Uuid::parse_str(&election).unwrap(),
            &json!({"voting_status": "CLOSED"}),
        ],
    )
    .await;
    let before = election_status(&services.hasura, &election).await;
    // The close is a no-op: no channel changes, so nothing goes to the
    // bulletin board, and the route still asks the sealer to run.
    let (status, body) = json(
        post(
            &client,
            "/update-election-voting-status",
            &gold(&event, &[Permissions::ELECTION_STATE_WRITE], "closed-post"),
            &json!({
                "election_event_id": event.election_event_id,
                "election_id": election,
                "voting_status": "CLOSED",
                "voting_channels": ["ONLINE"],
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(body, json!({"election_id": election}));
    assert_eq!(election_status(&services.hasura, &election).await, before);
}

#[rocket::async_test]
async fn initializing_a_post_answers_its_signing_request_without_a_tally() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election = post_of(&services.hasura, &event, "init-post").await;
    rule(&services.hasura, &event, SigningAction::InitializeVoting, 2).await;
    let publication = published_for(&services.hasura, &event, &election).await;
    let (status, body) = json(
        post(
            &client,
            "/create-tally-ceremony",
            &gold(&event, &[Permissions::ADMIN_CEREMONY], "init-post"),
            &json!({
                "election_event_id": event.election_event_id,
                "election_ids": [election],
                "tally_type": "INITIALIZATION_REPORT",
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(body["tally_session_id"], Value::Null);
    let (action, _, subject, _) =
        request(&services.hasura, &body["signing_request"]["id"]).await;
    assert_eq!(action, "initialize-voting");
    assert_eq!(subject, json!({"publication_id": publication}));
    let sessions: i64 = rows::query(
        &services.hasura,
        "SELECT count(*) FROM sequent_backend.tally_session WHERE election_event_id = $1",
        &[&ids(&event).1],
    )
    .await
    .remove(0)
    .get(0);
    assert_eq!(sessions, 0);
}

#[rocket::async_test]
async fn publishing_waits_for_signatures_and_a_new_publication_cancels_the_request(
) {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    event.election(&services.hasura).await;
    rule(
        &services.hasura,
        &event,
        SigningAction::ApproveConfiguration,
        2,
    )
    .await;
    let publication =
        generated_publication(&services.hasura, &event, false).await;
    let publisher = Claims::new(&event.tenant_id, "publisher")
        .roles([Permissions::PUBLISH_WRITE])
        .acr(&Permissions::GOLD.to_string())
        .auth_time(Utc::now().timestamp());

    let (status, body) = json(
        post(
            &client,
            "/publish-ballot",
            &publisher,
            &json!({
                "election_event_id": event.election_event_id,
                "ballot_publication_id": publication,
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    assert_eq!(body["ballot_publication_id"], json!(publication));
    let id = body["signing_request"]["id"].clone();
    let (action, state, subject, _) = request(&services.hasura, &id).await;
    assert_eq!(action, "approve-configuration");
    assert_eq!(state, "waiting");
    assert_eq!(subject["ballot_publication_id"], json!(publication));
    assert!(
        services.ledger.tasks().is_empty(),
        "no publish task while it waits"
    );
    let published: Option<chrono::DateTime<Utc>> = rows::query(
        &services.hasura,
        "SELECT published_at FROM sequent_backend.ballot_publication WHERE id = $1",
        &[&Uuid::parse_str(&publication).unwrap()],
    )
    .await
    .remove(0)
    .get(0);
    assert_eq!(published, None);

    let (status, body) = json(
        post(
            &client,
            "/generate-ballot-publication",
            &publisher,
            &json!({"election_event_id": event.election_event_id}),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    let (_, state, ..) = request(&services.hasura, &id).await;
    assert_eq!(state, "cancelled");
}

#[rocket::async_test]
async fn the_whole_event_does_not_open_or_close_while_a_post_needs_signatures()
{
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    rule(&services.hasura, &event, SigningAction::CloseVoting, 2).await;
    let claims = gold(&event, &[Permissions::ELECTION_STATE_WRITE], "any");
    let closing = json!({
        "election_event_id": event.election_event_id,
        "voting_status": "CLOSED",
    });
    let (status, body) = json(
        post(&client, "/update-event-voting-status", &claims, &closing).await,
    )
    .await;
    assert_eq!(status, Status::Conflict);
    assert_eq!(body["extensions"]["code"], json!("signing-required"));
    // Opening needs no signatures here, so the event-level change runs (and
    // fails only for want of a bulletin board).
    let opening = json!({
        "election_event_id": event.election_event_id,
        "voting_status": "OPEN",
    });
    let response =
        post(&client, "/update-event-voting-status", &claims, &opening).await;
    assert_ne!(response.status(), Status::Conflict);
}

/// The event's own voting status.
async fn event_status(pool: &Pool, event: &Event) -> Option<Value> {
    let (_, election_event) = ids(event);
    rows::query(
        pool,
        "SELECT status FROM sequent_backend.election_event WHERE id = $1",
        &[&election_event],
    )
    .await
    .remove(0)
    .get(0)
}

/// While opening needs signatures, opening the whole event answers one
/// request of the event, which lists the Posts it would open (only those
/// with published ballots), and changes nothing yet.
#[rocket::async_test]
async fn opening_the_whole_event_answers_one_signing_request_for_its_posts() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let published = post_of(&services.hasura, &event, "event-wide").await;
    let unpublished = post_of(&services.hasura, &event, "event-wide").await;
    published_for(&services.hasura, &event, &published).await;
    rule(&services.hasura, &event, SigningAction::OpenVoting, 2).await;
    let before = (
        event_status(&services.hasura, &event).await,
        election_status(&services.hasura, &published).await,
        election_status(&services.hasura, &unpublished).await,
    );

    let (status, body) = json(
        post(
            &client,
            "/update-event-voting-status",
            &gold(&event, &[Permissions::ELECTION_STATE_WRITE], "event-wide"),
            &json!({
                "election_event_id": event.election_event_id,
                "voting_status": "OPEN",
                "voting_channels": ["ONLINE"],
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{body}");
    let summary = &body["signing_request"];
    assert_eq!(summary["required"], json!(2));
    let (action, state, subject, _) =
        request(&services.hasura, &summary["id"]).await;
    assert_eq!(action, "open-voting");
    assert_eq!(state, "waiting");
    assert_eq!(subject["channels"], json!(["ONLINE"]));
    assert_eq!(subject["from"], json!(["ONLINE=NOT_STARTED"]));
    assert_eq!(subject["election_ids"], json!([published]));
    assert_eq!(subject["posts"].as_array().map(Vec::len), Some(1));
    let id = Uuid::parse_str(summary["id"].as_str().unwrap()).unwrap();
    let post: Option<Uuid> = rows::query(
        &services.hasura,
        "SELECT election_id FROM sequent_backend.signing_request WHERE id = $1",
        &[&id],
    )
    .await
    .remove(0)
    .get(0);
    assert_eq!(post, None);
    assert_eq!(
        (
            event_status(&services.hasura, &event).await,
            election_status(&services.hasura, &published).await,
            election_status(&services.hasura, &unpublished).await,
        ),
        before
    );
}

/// While opening needs signatures, an opening that would open no Post is
/// refused before anyone signs, and starts no request.
#[rocket::async_test]
async fn opening_the_whole_event_with_no_published_post_starts_no_request() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    post_of(&services.hasura, &event, "event-wide").await;
    rule(&services.hasura, &event, SigningAction::OpenVoting, 2).await;

    let response = post(
        &client,
        "/update-event-voting-status",
        &gold(&event, &[Permissions::ELECTION_STATE_WRITE], "event-wide"),
        &json!({
            "election_event_id": event.election_event_id,
            "voting_status": "OPEN",
            "voting_channels": ["ONLINE"],
        }),
    )
    .await;
    let (status, body) = json(response).await;
    assert_ne!(status, Status::Ok, "{body}");
    assert!(body.get("signing_request").is_none(), "{body}");
    let (_, election_event) = ids(&event);
    let requests: i64 = rows::query(
        &services.hasura,
        "SELECT count(*) FROM sequent_backend.signing_request
         WHERE election_event_id = $1",
        &[&election_event],
    )
    .await
    .remove(0)
    .get(0);
    assert_eq!(requests, 0);
}

/// An application of a Post's area, and its registry record in Keycloak.
async fn application_of(
    pool: &Pool,
    event: &Event,
    election: &str,
) -> (String, String) {
    let (tenant, election_event) = ids(event);
    let election = Uuid::parse_str(election).unwrap();
    let (area, contest, application) =
        (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    rows::execute(
        pool,
        "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name)
         VALUES ($1, $2, $3, 'Country')",
        &[&area, &tenant, &election_event],
    )
    .await;
    rows::execute(
        pool,
        "INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id)
         VALUES ($1, $2, $3, $4)",
        &[&contest, &tenant, &election_event, &election],
    )
    .await;
    rows::execute(
        pool,
        "INSERT INTO sequent_backend.area_contest
             (id, tenant_id, election_event_id, area_id, contest_id)
         VALUES ($1, $2, $3, $4, $5)",
        &[&Uuid::new_v4(), &tenant, &election_event, &area, &contest],
    )
    .await;
    rows::execute(
        pool,
        "INSERT INTO sequent_backend.applications
             (id, tenant_id, election_event_id, area_id, applicant_id, status,
              verification_type, applicant_data, annotations, created_at)
         VALUES ($1, $2, $3, $4, 'applicant', 'PENDING', 'MANUAL', '{}', '{}',
                 '2028-03-02T10:00:00Z')",
        &[&application, &tenant, &election_event, &area],
    )
    .await;
    let realm = rows::keycloak_realm(
        pool,
        &format!("tenant-{tenant}-event-{election_event}"),
    )
    .await;
    let registry = rows::keycloak_user(pool, &realm, "ramon", true).await;
    (application.to_string(), registry)
}

#[rocket::async_test]
async fn approving_a_voter_answers_its_signing_request() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election = post_of(&services.hasura, &event, "approvals").await;
    rule(&services.hasura, &event, SigningAction::ApproveVoter, 2).await;
    let (application, registry) =
        application_of(&services.hasura, &event, &election).await;
    // The OFOV staff member holds the Post's label: a labelled Post is
    // hidden from staff without it.
    let ofov = Claims::new(&event.tenant_id, "ofov")
        .username("ofov")
        .roles([Permissions::APPLICATION_WRITE])
        .permission_labels(&["approvals"]);
    let approval = json!({
        "tenant_id": event.tenant_id,
        "election_event_id": event.election_event_id,
        "id": application,
        "user_id": registry,
    });
    let (status, answer) = json(
        post(&client, "/change-application-status", &ofov, &approval).await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{answer}");
    assert_eq!(answer["message"], Value::Null);
    let id = answer["signing_request"]["id"].clone();
    let (action, state, subject, _) = request(&services.hasura, &id).await;
    assert_eq!(action, "approve-voter");
    assert_eq!(state, "waiting");
    assert_eq!(subject["application_id"], json!(application));
    assert_eq!(subject["applicant_registry_id"], json!(registry));
    assert_eq!(subject["registry_record"], json!("ramon"));
    // The actual Approvals route binds the resolved Post AND its application area,
    // not the Post-only scope of Voters -> manual identity verification.
    let bound: bool = rows::query(
        &services.hasura,
        "SELECT r.tenant_id=a.tenant_id AND r.election_event_id=a.election_event_id
             AND r.area_id IS NOT NULL AND r.area_id=a.area_id AND r.election_id=$3
             AND r.canonical_payload::jsonb->>'area_id'=a.area_id::text
             AND r.canonical_payload::jsonb->>'election_id'=r.election_id::text
         FROM sequent_backend.signing_request r, sequent_backend.applications a
         WHERE r.id=$1 AND a.id=$2",
        &[&Uuid::parse_str(id.as_str().unwrap()).unwrap(),
          &Uuid::parse_str(&application).unwrap(), &Uuid::parse_str(&election).unwrap()],
    ).await.remove(0).get(0);
    assert!(bound);
    let application_status: String = rows::query(
        &services.hasura,
        "SELECT status FROM sequent_backend.applications WHERE id = $1",
        &[&Uuid::parse_str(&application).unwrap()],
    )
    .await
    .remove(0)
    .get(0);
    assert_eq!(application_status, "PENDING");
}

/// Rejecting by hand is the same protected action as approving
/// (sequentech/meta#15551): it answers its signing request and the
/// application stays pending until the signatures are in.
#[rocket::async_test]
async fn rejecting_a_voter_answers_its_signing_request() {
    let services = Services::on_test_database().await;
    let client = services.client().await;
    let event = rows::event(&services.hasura).await;
    let election = post_of(&services.hasura, &event, "approvals").await;
    rule(&services.hasura, &event, SigningAction::ApproveVoter, 2).await;
    let (application, _registry) =
        application_of(&services.hasura, &event, &election).await;
    let ofov = Claims::new(&event.tenant_id, "ofov")
        .username("ofov")
        .roles([Permissions::APPLICATION_WRITE])
        .permission_labels(&["approvals"]);
    let rejection = json!({
        "tenant_id": event.tenant_id,
        "election_event_id": event.election_event_id,
        "id": application,
        "user_id": "",
        "rejection_reason": "insufficient-information",
    });
    let (status, answer) = json(
        post(&client, "/change-application-status", &ofov, &rejection).await,
    )
    .await;
    assert_eq!(status, Status::Ok, "{answer}");
    assert_eq!(answer["message"], Value::Null);
    let id = answer["signing_request"]["id"].clone();
    let (action, state, subject, _) = request(&services.hasura, &id).await;
    assert_eq!(action, "approve-voter");
    assert_eq!(state, "waiting");
    assert_eq!(subject["decision"], json!("reject"));
    assert_eq!(
        subject["rejection_reason"],
        json!("insufficient-information")
    );
    let application_status: String = rows::query(
        &services.hasura,
        "SELECT status FROM sequent_backend.applications WHERE id = $1",
        &[&Uuid::parse_str(&application).unwrap()],
    )
    .await
    .remove(0)
    .get(0);
    assert_eq!(application_status, "PENDING");
}

/// One short-send shape: a send refused for signatures answers 409 in the
/// contract's error shape, `signing-required` while signing applies and
/// `signatures-short` when a package without signing has too few uploaded
/// signatures.
#[test]
fn a_refused_send_answers_its_code() {
    use crate::routes::miru_plugin::transmission_failure;
    use windmill::services::consolidation::send_transmission_package_service::TransmissionSignaturesShort;
    use windmill::services::signing::actions::transmission::TransmissionRefusal;

    let short = transmission_failure(&TransmissionRefusal::SignaturesShort(
        TransmissionSignaturesShort {
            signatures: 1,
            threshold: 2,
        },
    ));
    assert_eq!(short.status, Status::Conflict);
    assert_eq!(short.code.to_string(), "signatures-short");
    assert!(
        short.message.contains("1 of the 2 signatures"),
        "{}",
        short.message
    );
    let unsigned = transmission_failure(&TransmissionRefusal::NotSigned {
        code: None,
        status: None,
    });
    assert_eq!(unsigned.status, Status::Conflict);
    assert_eq!(unsigned.code.to_string(), "signing-required");
}

/// A package whose destinations all receive it by hand is not sent: 409,
/// saying to download it.
#[test]
fn a_package_received_by_hand_is_not_sent() {
    use crate::routes::miru_plugin::send_refusal;
    use windmill::services::consolidation::send_transmission_package_service::SendRefusal;

    let refused = send_refusal(&SendRefusal::ManualReceiptOnly);
    assert_eq!(refused.status, Status::Conflict);
    assert!(
        refused.message.contains("receives it by hand"),
        "{}",
        refused.message
    );
    assert_eq!(
        send_refusal(&SendRefusal::NoTallySession).status,
        Status::NotFound
    );
}

/// A download's record answers the file and its hash; a document that is
/// not the package's answers 404, and a failure to record it 500.
#[test]
fn a_recorded_download_answers_the_file_and_its_hash() {
    use crate::routes::miru_plugin::recorded_download_reply;
    use windmill::services::consolidation::download_log::{
        DownloadRefusal, RecordedDownload,
    };

    let recorded = recorded_download_reply(Ok(Ok(RecordedDownload {
        file_name: "all_servers.zip".to_string(),
        sha256: "E8D67AC4".to_string(),
    })))
    .unwrap()
    .into_inner();
    assert_eq!(
        (recorded.file_name.as_str(), recorded.sha256.as_str()),
        ("all_servers.zip", "E8D67AC4")
    );
    let (status, message) =
        recorded_download_reply(Ok(Err(DownloadRefusal::NotAPackageFile)))
            .unwrap_err();
    assert_eq!(status, Status::NotFound);
    assert_eq!(
        message,
        "The document is not a file of this transmission package."
    );
    let (status, message) =
        recorded_download_reply(Err(anyhow::anyhow!("no database")))
            .unwrap_err();
    assert_eq!(status, Status::InternalServerError);
    assert!(message.contains("no database"), "{message}");
}

/// Rows the key step's transaction wrote, on the connection that holds the
/// marker table.
async fn markers(client: &deadpool_postgres::Object) -> i64 {
    client
        .query_one("SELECT count(*) FROM key_step_marker", &[])
        .await
        .unwrap()
        .get(0)
}

/// A key step whose custody proof is not the trustee's records nothing and
/// answers `is_valid: false`; a step that ran, or that waits for the
/// trustee's signature, commits what it recorded and answers the request
/// to sign, if any.
#[rocket::async_test]
async fn a_key_step_commits_its_outcome_and_answers_the_request_to_sign() {
    use crate::routes::keys_ceremony::finish_custody_proof_step;
    use windmill::services::signing::custody_proofs::CustodyProofOutcome;
    use windmill::services::signing::guard::SigningRequestSummary;

    let services = Services::on_test_database().await;
    let mut client = services.hasura.get().await.unwrap();
    client
        .batch_execute("CREATE TEMP TABLE key_step_marker (step text)")
        .await
        .unwrap();
    let summary = SigningRequestSummary {
        id: Uuid::new_v4(),
        code: "7F3A-91C2".to_string(),
        required: 1,
        expires_at: Some(Utc::now()),
    };
    for (step, outcome, answer, recorded) in [
        ("invalid", CustodyProofOutcome::Invalid, (false, None), 0),
        ("done", CustodyProofOutcome::Done(None), (true, None), 1),
        (
            "done with a request",
            CustodyProofOutcome::Done(Some(json!({"request_id": summary.id}))),
            (true, None),
            2,
        ),
        (
            "waiting for a signature",
            CustodyProofOutcome::SigningRequired(summary.clone()),
            (true, Some(summary.clone())),
            3,
        ),
    ] {
        let transaction = client.transaction().await.unwrap();
        transaction
            .execute("INSERT INTO key_step_marker VALUES ($1)", &[&step])
            .await
            .unwrap();
        let answered = finish_custody_proof_step(transaction, outcome).await;
        assert_eq!(answered, Ok(answer), "{step}");
        assert_eq!(markers(&client).await, recorded, "{step}");
    }
}

/// Hasura must receive a JSON action error and retain the initialization
/// refusal, rather than replacing a plain-text webhook failure with a generic
/// invalid-JSON message. Neither route may open the uninitialized Post.
#[rocket::async_test]
async fn initialization_refusals_are_readable_json_for_post_and_event_opening()
{
    for route in [
        "/update-election-voting-status",
        "/update-event-voting-status",
    ] {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let election = post_of(&services.hasura, &event, "required-init").await;
        published_for(&services.hasura, &event, &election).await;
        rows::execute(
            &services.hasura,
            "UPDATE sequent_backend.election SET presentation=$2 WHERE id=$1",
            &[
                &Uuid::parse_str(&election).unwrap(),
                &json!({
                    "initialization_report_policy": "required"
                }),
            ],
        )
        .await;
        let before = election_status(&services.hasura, &election).await;
        let response = post(
            &client,
            route,
            &gold(
                &event,
                &[Permissions::ELECTION_STATE_WRITE],
                "required-init",
            ),
            &json!({
                "election_event_id": event.election_event_id,
                "election_id": election,
                "voting_status": "OPEN",
                "voting_channels": ["ONLINE"],
            }),
        )
        .await;
        let (status, body) = json(response).await;
        assert_eq!(status, Status::BadRequest, "{body}");
        let message = body["message"]
            .as_str()
            .expect("Hasura action error message");
        assert!(message.contains("initializ"), "{route}: {body}");
        assert!(!message.contains("Stack backtrace"), "{body}");
        assert!(!message.contains("/packages/"), "{body}");
        assert_eq!(body["extensions"]["code"], "VotingStatusValidation");
        assert_eq!(election_status(&services.hasura, &election).await, before);
    }
}
