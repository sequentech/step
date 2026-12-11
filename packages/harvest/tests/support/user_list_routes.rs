// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The user lists through `/get-users` and `/count-users` for an admin with
//! Post labels: the tenant's users in full, and the event's voters only as
//! far as the labels reach, refused as a JSON error Hasura reads.

use crate::route_services::{http, json, post, rows, Services};
use crate::test_claims::Claims;
use rocket::http::Status;
use sequent_core::services::keycloak::{get_event_realm, get_tenant_realm};
use sequent_core::types::permissions::Permissions;
use serde_json::json;
use windmill::services::users::VoterListRefusal;

const POSTS: [&str; 4] = ["BANGKOK", "CANBERRA", "HONGKONG", "MELBOURNE"];
const TENANT_ID: &str = "3c0f6a52-8d14-4b7e-9f21-6a5e0d9b7c13";
const ELECTION_EVENT_ID: &str = "b81e4f07-2c69-4d3a-a5f8-1e7c9d0b4a26";

#[test]
fn a_labelled_admin_lists_the_tenants_users_but_not_an_events_voters() {
    const TEST: &str = "routes::users::user_list_routes::a_labelled_admin_lists_the_tenants_users_but_not_an_events_voters";
    if !crate::request_boundaries::is_isolated_child() {
        // An event-level list reads the event realm's user profile, which the
        // second request finds cached, before it checks the caller's Posts.
        let peer = http::HttpServer::start(vec![
            http::Exchange::json(
                "POST",
                "/realms/master/protocol/openid-connect/token",
                200,
                http::token_json(),
            ),
            http::Exchange::json(
                "GET",
                &format!(
                    "/admin/realms/{}/users/profile",
                    get_event_realm(TENANT_ID, ELECTION_EVENT_ID)
                ),
                200,
                json!({"attributes": []}),
            ),
        ]);
        crate::request_boundaries::run_isolated_with_postgres(
            TEST, &peer.url, true,
        );
        peer.finish();
        return;
    }
    rows::run(async {
        let services = Services::on_test_database().await;
        let database: String =
            rows::query(&services.hasura, "SELECT current_database()", &[])
                .await[0]
                .get(0);
        // The user routes read through Windmill's process-global pools. Only
        // this child points them at the private migrated fixture database.
        std::env::set_var("HASURA_DB__DBNAME", &database);
        std::env::set_var("KEYCLOAK_DB__DBNAME", &database);
        let event =
            rows::event_with_id(&services.hasura, TENANT_ID, ELECTION_EVENT_ID)
                .await;
        let realm = rows::keycloak_realm(
            &services.hasura,
            &get_tenant_realm(&event.tenant_id),
        )
        .await;
        for username in ["ada", "grace"] {
            rows::keycloak_user(&services.hasura, &realm, username, true).await;
        }
        event.labelled_election(&services.hasura, "BANGKOK").await;
        event.labelled_election(&services.hasura, "LIMA").await;
        let client = services.client().await;
        let admin = Claims::new(&event.tenant_id, "admin-user")
            .roles([Permissions::USER_READ, Permissions::VOTER_READ])
            .permission_labels(&POSTS);
        let tenant = json!({"tenant_id": event.tenant_id});

        let (status, body) =
            json(post(&client, "/get-users", &admin, &tenant).await).await;
        assert_eq!(status, Status::Ok, "{body}");
        let mut usernames: Vec<&str> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|user| user["username"].as_str().unwrap())
            .collect();
        usernames.sort();
        assert_eq!(usernames, ["ada", "grace"]);
        assert_eq!(body["total"]["aggregate"]["count"], 2);
        assert_eq!(
            json(post(&client, "/count-users", &admin, &tenant).await).await,
            (Status::Ok, json!({"count": 2}))
        );

        // LIMA is outside the admin's Posts: the event-level list is refused.
        let voters = json!({
            "tenant_id": event.tenant_id,
            "election_event_id": event.election_event_id,
        });
        let refusal = json!({
            "message": VoterListRefusal::EventLevel.to_string(),
            "extensions": {"code": "Unauthorized"},
        });
        for path in ["/get-users", "/count-users"] {
            assert_eq!(
                json(post(&client, path, &admin, &voters).await).await,
                (Status::Forbidden, refusal.clone()),
                "{path}"
            );
        }
    });
}
