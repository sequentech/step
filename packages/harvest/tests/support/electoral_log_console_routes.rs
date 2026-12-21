// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The electoral-log console on the migrated test database and the event's
//! own electoral-log database. A page or record of one election answers
//! admins whose permission labels allow that election; any other read takes
//! in the event's whole database, so it answers only admins whose labels
//! allow every election of the event.

use crate::route_services::rows::{self, Event};
use crate::route_services::{
    configure_super_admin_tenant, json, post, Services, SUPER_ADMIN_TENANT_ID,
};
use crate::test_claims::Claims;
use rocket::http::Status;
use rocket::local::asynchronous::Client;
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};

/// An event with an election labelled `north` and one labelled `south`, a
/// ballot in each, and the record of the northern vote on its board.
struct LabelledEvent {
    event: Event,
    north: String,
    south: String,
    record: i64,
}

async fn labelled_event(services: &Services, event: Event) -> LabelledEvent {
    let north = event.labelled_election(&services.hasura, "north").await;
    let south = event.labelled_election(&services.hasura, "south").await;
    let area_id = event.area(&services.hasura, "Area").await;
    let ballot_box = event.ballot_box(&services.hasura).await;
    event
        .cast_vote(&ballot_box, &north, &area_id, "voter-north")
        .await;
    event
        .cast_vote(&ballot_box, &south, &area_id, "voter-south")
        .await;
    let record = event
        .cast_vote_record(&ballot_box, &event.board(), &north, "voter-north")
        .await;
    LabelledEvent {
        event,
        north,
        south,
        record,
    }
}

fn reader(tenant_id: &str) -> Claims {
    Claims::new(tenant_id, "console-reader")
        .roles([Permissions::ELECTORAL_LOG_CONSOLE_READ])
}

fn querier(labels: &[&str]) -> Claims {
    Claims::new(SUPER_ADMIN_TENANT_ID, "console-querier")
        .roles([
            Permissions::ELECTORAL_LOG_CONSOLE_QUERY,
            Permissions::ELECTORAL_LOG_PERSONAL_DATA_READ,
        ])
        .permission_labels(labels)
}

async fn page(
    client: &Client,
    claims: &Claims,
    event: &Event,
    table: &str,
) -> (Status, Value) {
    election_page(client, claims, event, table, None).await
}

/// A page of the table, filtered by the election if one is given.
async fn election_page(
    client: &Client,
    claims: &Claims,
    event: &Event,
    table: &str,
    election_id: Option<&str>,
) -> (Status, Value) {
    json(
        post(
            client,
            "/electoral-log-console/page",
            claims,
            &json!({
                "tenant_id": event.tenant_id,
                "election_event_id": event.election_event_id,
                "table": table,
                "filters": {"election_id": election_id},
            }),
        )
        .await,
    )
    .await
}

async fn record(
    client: &Client,
    claims: &Claims,
    fixture: &LabelledEvent,
) -> (Status, Value) {
    election_record(client, claims, fixture, None).await
}

/// The fixture's record, opened from a page of the election if one is given.
async fn election_record(
    client: &Client,
    claims: &Claims,
    fixture: &LabelledEvent,
    election_id: Option<&str>,
) -> (Status, Value) {
    json(
        post(
            client,
            "/electoral-log-console/record",
            claims,
            &json!({
                "election_event_id": fixture.event.election_event_id,
                "election_id": election_id,
                "position": fixture.record,
            }),
        )
        .await,
    )
    .await
}

async fn query(
    client: &Client,
    claims: &Claims,
    event: &Event,
) -> (Status, Value) {
    json(
        post(
            client,
            "/electoral-log-console/query",
            claims,
            &json!({
                "tenant_id": event.tenant_id,
                "election_event_id": event.election_event_id,
                "sql": "SELECT election_id::text FROM cast_vote_records",
            }),
        )
        .await,
    )
    .await
}

fn assert_refused(status: Status, body: &Value) {
    assert_eq!(status, Status::Forbidden, "{body}");
    assert_eq!(body["extensions"]["code"], "Unauthorized", "{body}");
}

fn row_count(body: &Value) -> usize {
    body["rows"].as_array().map(Vec::len).unwrap_or_default()
}

#[test]
fn the_console_refuses_admins_whose_labels_leave_out_an_election() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let fixture =
            labelled_event(&services, rows::event(&services.hasura).await)
                .await;
        let event = &fixture.event;
        let north = reader(&event.tenant_id).permission_labels(&["north"]);

        for table in ["records", "ballots", "voters", "queue"] {
            let (status, body) = page(&client, &north, event, table).await;
            assert_refused(status, &body);
        }
        let (status, body) = record(&client, &north, &fixture).await;
        assert_refused(status, &body);
    })
}

#[test]
fn the_console_answers_admins_whose_labels_allow_every_election() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let fixture =
            labelled_event(&services, rows::event(&services.hasura).await)
                .await;
        let event = &fixture.event;
        let both =
            reader(&event.tenant_id).permission_labels(&["north", "south"]);

        let (status, body) = page(&client, &both, event, "ballots").await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(row_count(&body), 2, "{body}");
        assert!(body["estimated_rows"].is_i64(), "{body}");
        // Each vote is a record of a ballot board, besides the main board's.
        let (status, body) = page(&client, &both, event, "records").await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(row_count(&body), 3, "{body}");
        let (status, body) = record(&client, &both, &fixture).await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(body["position"], fixture.record, "{body}");
        assert_eq!(body["kind"], "CastVote", "{body}");
    })
}

/// A page filtered by one election reads only that election's rows, so it
/// needs labels that allow that election alone; a record opened from it must
/// be one of that election (meta#15631).
#[test]
fn the_console_answers_admins_whose_labels_allow_the_chosen_election() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let fixture =
            labelled_event(&services, rows::event(&services.hasura).await)
                .await;
        let event = &fixture.event;
        let north_admin =
            reader(&event.tenant_id).permission_labels(&["north"]);
        let north = Some(fixture.north.as_str());
        let south = Some(fixture.south.as_str());

        // The northern vote's ballot-board record and the main board's.
        for (table, rows) in [
            ("records", Some(2)),
            ("ballots", Some(1)),
            ("voters", None),
            ("queue", None),
        ] {
            let (status, body) =
                election_page(&client, &north_admin, event, table, north).await;
            assert_eq!(status, Status::Ok, "{table}: {body}");
            // The count before filters takes in the southern election too.
            let estimate = body.get("estimated_rows");
            assert_eq!(estimate, None, "{table}: {body}");
            if let Some(rows) = rows {
                assert_eq!(row_count(&body), rows, "{table}: {body}");
            }
            for row in body["rows"].as_array().into_iter().flatten() {
                assert!(
                    !row.to_string().contains(&fixture.south),
                    "{table} shows the southern election: {body}"
                );
            }
            let (status, body) =
                election_page(&client, &north_admin, event, table, south).await;
            assert_refused(status, &body);
        }
        // Likewise for the other election and an admin of it alone.
        let south_admin =
            reader(&event.tenant_id).permission_labels(&["south"]);
        let (status, body) =
            election_page(&client, &south_admin, event, "ballots", south).await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(row_count(&body), 1, "{body}");
        assert_eq!(body.get("estimated_rows"), None, "{body}");
        let (status, body) =
            election_record(&client, &north_admin, &fixture, north).await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(body["position"], fixture.record, "{body}");
        let (status, body) =
            election_record(&client, &north_admin, &fixture, south).await;
        assert_refused(status, &body);

        // The northern record is no record of the southern election, even
        // for an admin who reaches both.
        let both =
            reader(&event.tenant_id).permission_labels(&["north", "south"]);
        let (status, body) =
            election_record(&client, &both, &fixture, south).await;
        assert_eq!(status, Status::NotFound, "{body}");
    })
}

/// Without an election the console reads every election's rows and those of
/// none: it refuses, naming each election and label the admin does not
/// reach and asking to choose an election (meta#15631).
#[test]
fn the_console_asks_to_choose_an_election_the_labels_reach() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let fixture =
            labelled_event(&services, rows::event(&services.hasura).await)
                .await;
        let event = &fixture.event;
        let north_admin =
            reader(&event.tenant_id).permission_labels(&["north"]);

        for election in [None, Some("")] {
            let (status, body) = election_page(
                &client,
                &north_admin,
                event,
                "records",
                election,
            )
            .await;
            assert_refused(status, &body);
            let message = body["message"].as_str().unwrap_or_default();
            assert!(message.contains(&fixture.south), "{body}");
            assert!(message.contains("\"south\""), "{body}");
            assert!(!message.contains(&fixture.north), "{body}");
            assert!(message.contains("Choose an election"), "{body}");
        }
        // An election that is not one of the event is no way around it.
        for election in [uuid::Uuid::new_v4().to_string(), "north".to_string()]
        {
            let (status, body) = election_page(
                &client,
                &north_admin,
                event,
                "records",
                Some(election.as_str()),
            )
            .await;
            assert_eq!(status, Status::BadRequest, "{election}: {body}");
        }
    })
}

/// A Post's official election and its TEST twin, which carries the Post's
/// own label (meta#15602), on one area: the shape of the event that rc.48
/// refused event-wide (meta#15631).
async fn post_with_test_twin(
    services: &Services,
    event: &Event,
    label: &str,
) -> (String, String) {
    let pool = &services.hasura;
    let area = event.area(pool, label).await;
    let official = event.labelled_election(pool, label).await;
    let twin = event.labelled_election(pool, label).await;
    rows::execute(
        pool,
        "UPDATE sequent_backend.election
            SET annotations = jsonb_build_object('test_copy_of', $2::text)
          WHERE id = $1::text::uuid",
        &[&twin, &official],
    )
    .await;
    for election in [&official, &twin] {
        let contest = event.contest(pool, election, "plurality-at-large").await;
        event.area_contest(pool, &area, &contest).await;
    }
    (official, twin)
}

/// An admin whose labels name every Post browses the whole event's log
/// without choosing an election, TEST elections included, since those carry
/// their Post's label. An admin of one Post is asked for an election and
/// reads that Post's official and TEST elections alone (meta#15631).
#[test]
fn an_admin_of_every_post_browses_the_whole_event_with_its_test_elections() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let (bangkok, bangkok_test) =
            post_with_test_twin(&services, &event, "BANGKOK").await;
        let (canberra, canberra_test) =
            post_with_test_twin(&services, &event, "CANBERRA").await;
        let area = event.area(&services.hasura, "Votes").await;
        let ballot_box = event.ballot_box(&services.hasura).await;
        for (election, voter) in [
            (&bangkok, "voter-bangkok"),
            (&bangkok_test, "voter-bangkok-test"),
            (&canberra, "voter-canberra"),
            (&canberra_test, "voter-canberra-test"),
        ] {
            event.cast_vote(&ballot_box, election, &area, voter).await;
        }
        event
            .cast_vote_record(
                &ballot_box,
                &event.board(),
                &bangkok,
                "voter-bangkok",
            )
            .await;

        let every_post = reader(&event.tenant_id)
            .permission_labels(&["BANGKOK", "CANBERRA"]);
        for table in ["records", "ballots", "voters", "queue"] {
            let (status, body) =
                page(&client, &every_post, &event, table).await;
            assert_eq!(status, Status::Ok, "{table}: {body}");
        }
        let (_, body) = page(&client, &every_post, &event, "ballots").await;
        assert_eq!(row_count(&body), 4, "{body}");
        // The four votes' ballot-board records and the main board's.
        let (status, body) =
            page(&client, &every_post, &event, "records").await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(row_count(&body), 5, "{body}");

        let one_post = reader(&event.tenant_id).permission_labels(&["BANGKOK"]);
        let (status, body) = page(&client, &one_post, &event, "records").await;
        assert_refused(status, &body);
        let message = body["message"].as_str().unwrap_or_default();
        assert!(message.contains(&canberra), "{body}");
        assert!(message.contains(&canberra_test), "{body}");
        assert!(!message.contains(&bangkok), "{body}");
        assert!(message.contains("Choose an election"), "{body}");
        for election in [&bangkok, &bangkok_test] {
            let (status, body) = election_page(
                &client,
                &one_post,
                &event,
                "ballots",
                Some(election.as_str()),
            )
            .await;
            assert_eq!(status, Status::Ok, "{body}");
            assert_eq!(row_count(&body), 1, "{body}");
        }
        let (status, body) = election_page(
            &client,
            &one_post,
            &event,
            "ballots",
            Some(canberra_test.as_str()),
        )
        .await;
        assert_refused(status, &body);
    })
}

/// Labels name elections of the user's own tenant, so users of the
/// super-admin tenant browse other tenants' events whatever their labels.
#[test]
fn super_admins_browse_other_tenants_events_whatever_their_labels() {
    rows::run(async {
        configure_super_admin_tenant();
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let fixture =
            labelled_event(&services, rows::event(&services.hasura).await)
                .await;
        let super_admin = reader(SUPER_ADMIN_TENANT_ID);

        let (status, body) =
            page(&client, &super_admin, &fixture.event, "ballots").await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(row_count(&body), 2, "{body}");
        // Still, a chosen election must be one of the event (meta#15631).
        for election in [uuid::Uuid::new_v4().to_string(), "north".to_string()]
        {
            let (status, body) = election_page(
                &client,
                &super_admin,
                &fixture.event,
                "records",
                Some(election.as_str()),
            )
            .await;
            assert_eq!(status, Status::BadRequest, "{election}: {body}");
        }
        let (status, body) =
            query(&client, &querier(&[]), &fixture.event).await;
        assert_eq!(status, Status::Ok, "{body}");
    })
}

#[test]
fn queries_need_labels_that_allow_every_election_of_the_event() {
    rows::run(async {
        configure_super_admin_tenant();
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let fixture = labelled_event(
            &services,
            rows::event_of(&services.hasura, SUPER_ADMIN_TENANT_ID).await,
        )
        .await;
        let event = &fixture.event;

        let (status, body) = query(&client, &querier(&["north"]), event).await;
        assert_refused(status, &body);
        let (status, body) =
            query(&client, &querier(&["north", "south"]), event).await;
        assert_eq!(status, Status::Ok, "{body}");
        // Without ELECTORAL_LOG_PG_READER_USER the console has no role to query as.
        match body.get("error") {
            Some(error) => assert_eq!(
                error, "Queries are not available in this environment",
                "{body}"
            ),
            None => assert_eq!(row_count(&body), 2, "{body}"),
        }
    })
}
