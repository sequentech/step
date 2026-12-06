// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The election event dashboard statistics, counted on the migrated test
//! database, its Keycloak tables and the event's ballot box.

use crate::route_services::rows::{self, Event};
use crate::route_services::{json, post, text, Services};
use crate::test_claims::Claims;
use rocket::http::Status;
use sequent_core::types::permissions::Permissions;
use serde_json::json;

fn dashboard(event: &Event) -> Claims {
    Claims::new(&event.tenant_id, "dashboard-viewer")
        .roles([Permissions::ADMIN_DASHBOARD_VIEW])
}

/// The days around today, when the fixture's votes are cast.
fn stats_request(event: &Event) -> serde_json::Value {
    let today = chrono::Utc::now().date_naive();
    json!({
        "election_event_id": event.election_event_id,
        "start_date": (today - chrono::Days::new(2)).to_string(),
        "end_date": (today + chrono::Days::new(2)).to_string(),
        "user_timezone": "UTC",
    })
}

#[test]
fn the_dashboard_counts_the_events_voters_elections_and_areas() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let election_id = event.election(&services.hasura).await;
        event.election(&services.hasura).await;
        let area_id = event.area(&services.hasura, "North").await;
        event.area(&services.hasura, "South").await;
        let ballot_box = event.ballot_box(&services.hasura).await;
        event.area(&services.hasura, "East").await;
        // Unlimited revotes: one voter votes twice, and counts once.
        for voter in ["voter-1", "voter-1", "voter-2"] {
            event
                .cast_vote(&ballot_box, &election_id, &area_id, voter)
                .await;
        }
        let realm_id =
            rows::keycloak_realm(&services.keycloak, &event.realm()).await;
        rows::keycloak_user(&services.keycloak, &realm_id, "voter-1", true)
            .await;
        rows::keycloak_user(&services.keycloak, &realm_id, "voter-2", true)
            .await;
        rows::keycloak_user(&services.keycloak, &realm_id, "voter-3", false)
            .await;

        let (status, body) = json(
            post(
                &client,
                "/election-event/stats",
                &dashboard(&event),
                &stats_request(&event),
            )
            .await,
        )
        .await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(body["total_eligible_voters"], 2);
        assert_eq!(body["total_distinct_voters"], 2);
        assert_eq!(body["total_elections"], 2);
        assert_eq!(body["total_areas"], 3);
        assert_eq!(
            body["voters_by_channel"],
            json!([{"channel": "ONLINE", "count": 2}])
        );
        let votes: i64 = body["votes_per_day"]
            .as_array()
            .unwrap()
            .iter()
            .map(|day| day["day_count"].as_i64().unwrap_or_default())
            .sum();
        assert_eq!(votes, 3, "{body}");
    })
}

/// As Hasura scoped the cast vote rows, the dashboards count only the ballots
/// of the elections the admin's permission labels allow. An admin whose
/// labels miss an election of the event reads them per election only: the
/// event-level dashboard refuses them, as its election, area and voter counts
/// are event-wide.
#[test]
fn the_dashboards_count_only_the_ballots_of_permitted_elections() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let open = event.election(&services.hasura).await;
        let labelled = event.election(&services.hasura).await;
        rows::execute(
            &services.hasura,
            "UPDATE sequent_backend.election SET permission_label = $2 WHERE id = $1",
            &[&uuid::Uuid::parse_str(&labelled).unwrap(), &"north"],
        )
        .await;
        let area_id = event.area(&services.hasura, "North").await;
        let ballot_box = event.ballot_box(&services.hasura).await;
        event
            .cast_vote(&ballot_box, &open, &area_id, "voter-1")
            .await;
        for voter in ["voter-2", "voter-3"] {
            event
                .cast_vote(&ballot_box, &labelled, &area_id, voter)
                .await;
        }
        let south = dashboard(&event).permission_labels(&["south"]);
        let north = dashboard(&event).permission_labels(&["north"]);

        let (status, message) = text(
            post(
                &client,
                "/election-event/stats",
                &south,
                &stats_request(&event),
            )
            .await,
        )
        .await;
        assert_eq!(status, Status::Forbidden, "{message}");
        // North reaches both elections, the open one and its own.
        let (status, body) = json(
            post(
                &client,
                "/election-event/stats",
                &north,
                &stats_request(&event),
            )
            .await,
        )
        .await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(body["total_distinct_voters"], 3);

        let mut labelled_stats = stats_request(&event);
        labelled_stats["election_id"] = json!(labelled);
        let (status, message) = text(
            post(&client, "/election/stats", &south, &labelled_stats).await,
        )
        .await;
        assert_eq!(status, Status::Forbidden, "{message}");
        let (status, body) = json(
            post(&client, "/election/stats", &north, &labelled_stats).await,
        )
        .await;
        assert_eq!(status, Status::Ok, "{body}");
        assert_eq!(body["total_distinct_voters"], 2);
    })
}

/// The admin of the demo holds the label of every Post, so the event-level
/// dashboard is theirs, as `/election-event/dashboard-scope` tells the Admin
/// Portal. A caller missing a Post's label reads it per election only; one
/// without labels, as before.
#[test]
fn a_caller_with_every_posts_label_reads_the_event_dashboard() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let client = services.client().await;
        let event = rows::event(&services.hasura).await;
        let posts = ["BANGKOK", "HONGKONG", "CANBERRA", "MELBOURNE"];
        for post in posts {
            let election = event.election(&services.hasura).await;
            rows::execute(
                &services.hasura,
                "UPDATE sequent_backend.election SET permission_label = $2 WHERE id = $1",
                &[&uuid::Uuid::parse_str(&election).unwrap(), &post],
            )
            .await;
        }
        let _ballot_box = event.ballot_box(&services.hasura).await;
        let scope_request =
            json!({"election_event_id": event.election_event_id});
        for (labels, stats, scope) in [
            (&posts[..], Status::Ok, "EVENT"),
            (&posts[..1], Status::Forbidden, "ELECTION"),
            (&posts[..3], Status::Forbidden, "ELECTION"),
            (&[][..], Status::Ok, "EVENT"),
        ] {
            let claims = if labels.is_empty() {
                dashboard(&event)
            } else {
                dashboard(&event).permission_labels(labels)
            };
            let response = post(
                &client,
                "/election-event/stats",
                &claims,
                &stats_request(&event),
            )
            .await;
            if stats == Status::Ok {
                let (status, body) = json(response).await;
                assert_eq!(status, stats, "{labels:?}: {body}");
                assert_eq!(body["total_elections"], 4, "{labels:?}");
            } else {
                let (status, message) = text(response).await;
                assert_eq!(status, stats, "{labels:?}: {message}");
            }
            let (status, body) = json(
                post(
                    &client,
                    "/election-event/dashboard-scope",
                    &claims,
                    &scope_request,
                )
                .await,
            )
            .await;
            assert_eq!(status, Status::Ok, "{labels:?}: {body}");
            assert_eq!(body["scope"], scope, "{labels:?}");
        }
    })
}

#[test]
fn the_retired_ip_route_requires_forensic_read_without_accessing_a_database() {
    rows::run(async {
        let services = Services::without_database();
        let client = services.client().await;
        let tenant = uuid::Uuid::new_v4().to_string();
        let body =
            json!({"election_event_id": uuid::Uuid::new_v4().to_string()});
        for roles in [
            vec![],
            vec![Permissions::ADMIN_DASHBOARD_VIEW],
            vec![Permissions::ADMIN_USER],
        ] {
            let claims =
                Claims::new(&tenant, "former-dashboard-reader").roles(roles);
            let (status, message) = text(
                post(
                    &client,
                    "/election-event/top-votes-by-ip",
                    &claims,
                    &body,
                )
                .await,
            )
            .await;
            assert_eq!(status, Status::Unauthorized, "{message}");
        }
        let claims = Claims::new(&tenant, "forensic-reader")
            .roles([Permissions::FORENSIC_READ]);
        let (status, message) = text(
            post(&client, "/election-event/top-votes-by-ip", &claims, &body)
                .await,
        )
        .await;
        assert_eq!(status, Status::Gone, "{message}");
        assert_eq!(message, "Use the audited forensic network actions");
    })
}

#[test]
fn dashboard_routes_answer_500_when_the_database_is_unreachable() {
    rows::run(async {
        let services = Services::without_database();
        let client = services.client().await;
        let event = Event {
            tenant_id: uuid::Uuid::new_v4().to_string(),
            election_event_id: uuid::Uuid::new_v4().to_string(),
        };
        for (path, body) in [
            ("/election-event/stats", stats_request(&event)),
            (
                "/election-event/dashboard-scope",
                json!({"election_event_id": event.election_event_id}),
            ),
        ] {
            let (status, message) =
                text(post(&client, path, &dashboard(&event), &body).await)
                    .await;
            assert_eq!(status, Status::InternalServerError);
            assert!(
                message.starts_with("Error loading hasura db client: "),
                "{path}: {message}"
            );
        }
    })
}
