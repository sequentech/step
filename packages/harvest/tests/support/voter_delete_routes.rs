// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Which voters `/delete-user` and `/delete-users` delete for an admin with
//! Post labels: those of the Posts the labels reach, as `/edit-user` edits
//! them, and nobody when a list has any other voter.

use crate::adapters::memory::identity::LocalIdentityAdmin;
use crate::adapters::memory::task_queue::MemoryTaskQueue;
use crate::route_services::http::{Exchange, HttpServer};
use crate::route_services::rows::{self, Event};
use crate::route_services::{json, post, text, Services};
use crate::test_claims::Claims;
use rocket::http::Status;
use sequent_core::services::keycloak::get_tenant_realm;
use sequent_core::types::keycloak::AREA_ID_ATTR_NAME;
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Value};
use uuid::Uuid;

const THIS_VOTER: &str = "This voter belongs to a Post you can't access.";
const ONE_OF_THESE: &str =
    "At least one of these voters belongs to a Post you can't access.";

/// An election with its own area.
struct Post {
    election: String,
    area: String,
}

/// An event with a BANGKOK and a LIMA Post, and the realm of its voters.
struct Fixture {
    services: Services,
    event: Event,
    realm: String,
    bangkok: Post,
    lima: Post,
}

impl Fixture {
    async fn new() -> Self {
        let services = Services::on_test_database().await;
        let event = rows::event(&services.hasura).await;
        event.ballot_box(&services.hasura).await;
        let realm =
            rows::keycloak_realm(&services.keycloak, &event.realm()).await;
        let bangkok = labelled_post(&services, &event, "BANGKOK").await;
        let lima = labelled_post(&services, &event, "LIMA").await;
        Self {
            services,
            event,
            realm,
            bangkok,
            lima,
        }
    }

    /// A voter of the event, with this value as their area when given one.
    async fn voter(&self, area: Option<&str>) -> String {
        let pool = &self.services.keycloak;
        let username = Uuid::new_v4().to_string();
        let voter =
            rows::keycloak_user(pool, &self.realm, &username, true).await;
        if let Some(area) = area {
            rows::execute(
                pool,
                "INSERT INTO user_attribute (name, value, user_id)
                 VALUES ($1, $2, $3)",
                &[&AREA_ID_ATTR_NAME, &area, &voter],
            )
            .await;
        }
        voter
    }

    /// Voters outside BANGKOK, each with what is wrong with them.
    async fn voters_outside_bangkok(&self) -> [(&'static str, String); 5] {
        let no_post = self.event.area(&self.services.hasura, "no Post").await;
        [
            ("in LIMA", self.voter(Some(&self.lima.area)).await),
            ("without an area", self.voter(None).await),
            ("in an area of no Post", self.voter(Some(&no_post)).await),
            ("in no valid area", self.voter(Some("BANGKOK")).await),
            ("not in the event", Uuid::new_v4().to_string()),
        ]
    }

    /// Keycloak, answering one deletion of each of `voters`.
    fn keycloak(&mut self, voters: &[&str]) -> HttpServer {
        let peer = HttpServer::start(
            voters
                .iter()
                .flat_map(|voter| {
                    let path = format!(
                        "/admin/realms/{}/users/{voter}",
                        self.event.realm()
                    );
                    [
                        Exchange::json("GET", &path, 200, json!({"id": voter})),
                        Exchange::json("DELETE", &path, 204, Value::Null),
                    ]
                })
                .collect(),
        );
        self.services.identity = LocalIdentityAdmin {
            url: Some(peer.url.clone()),
            ..Default::default()
        }
        .into();
        peer
    }

    fn admin(&self, labels: &[&str]) -> Claims {
        let admin = Claims::new(&self.event.tenant_id, "admin")
            .roles([Permissions::VOTER_DELETE]);
        match labels {
            [] => admin,
            labels => admin.permission_labels(labels),
        }
    }

    fn one(&self, voter: &str) -> Value {
        json!({
            "tenant_id": self.event.tenant_id,
            "election_event_id": self.event.election_event_id,
            "user_id": voter,
        })
    }

    fn list(&self, voters: &[&str]) -> Value {
        json!({
            "tenant_id": self.event.tenant_id,
            "election_event_id": self.event.election_event_id,
            "users_id": voters,
        })
    }

    /// The voters of each deletion queued so far.
    fn queued(&self) -> Vec<Value> {
        self.services
            .tasks
            .sent()
            .iter()
            .map(|task| {
                assert_eq!(task.name, "delete_users");
                task.kwargs["user_ids"].clone()
            })
            .collect()
    }
}

async fn labelled_post(
    services: &Services,
    event: &Event,
    label: &str,
) -> Post {
    let pool = &services.hasura;
    let election = event.labelled_election(pool, label).await;
    let contest = event.contest(pool, &election, "plurality-at-large").await;
    let area = event.area(pool, label).await;
    event.area_contest(pool, &area, &contest).await;
    Post { election, area }
}

fn refusal(message: &str) -> (Status, Value) {
    (
        Status::Forbidden,
        json!({"message": message, "extensions": {"code": "Unauthorized"}}),
    )
}

#[test]
fn an_admin_deletes_the_voters_of_the_posts_their_labels_reach() {
    rows::run(async {
        for labels in [&["BANGKOK"][..], &["BANGKOK", "LIMA"], &[]] {
            let mut fixture = Fixture::new().await;
            let mut voters = vec![
                fixture.voter(Some(&fixture.bangkok.area)).await,
                fixture.voter(Some(&fixture.bangkok.area)).await,
            ];
            if labels != ["BANGKOK"] {
                voters.push(fixture.voter(Some(&fixture.lima.area)).await);
            }
            let voters: Vec<&str> = voters.iter().map(String::as_str).collect();
            let peer = fixture.keycloak(&voters);
            let client = fixture.services.client().await;
            let admin = fixture.admin(labels);

            for voter in &voters {
                let response =
                    post(&client, "/delete-user", &admin, &fixture.one(voter))
                        .await;
                assert_eq!(response.status(), Status::Ok, "{labels:?}");
            }
            peer.finish();

            let (status, body) = json(
                post(&client, "/delete-users", &admin, &fixture.list(&voters))
                    .await,
            )
            .await;
            assert_eq!(status, Status::Ok, "{labels:?}: {body}");
            assert_eq!(body["error_msg"], Value::Null, "{labels:?}");
            assert_eq!(fixture.queued(), [json!(voters)], "{labels:?}");
            assert_eq!(fixture.services.ledger.tasks().len(), 1);
        }
    });
}

#[test]
fn an_admin_limited_to_a_post_deletes_no_voter_outside_it() {
    rows::run(async {
        let mut fixture = Fixture::new().await;
        let others = fixture.voters_outside_bangkok().await;
        let peer = fixture.keycloak(&[]);
        let client = fixture.services.client().await;
        let admin = fixture.admin(&["BANGKOK"]);

        for (case, voter) in &others {
            assert_eq!(
                text(
                    post(&client, "/delete-user", &admin, &fixture.one(voter))
                        .await
                )
                .await,
                (Status::Forbidden, THIS_VOTER.to_string()),
                "{case}"
            );
        }

        assert!(peer.finish().is_empty(), "nothing is asked of Keycloak");
    });
}

#[test]
fn a_list_with_any_voter_outside_the_admins_post_deletes_nobody() {
    rows::run(async {
        let fixture = Fixture::new().await;
        let own = fixture.voter(Some(&fixture.bangkok.area)).await;
        let others = fixture.voters_outside_bangkok().await;
        let client = fixture.services.client().await;
        let admin = fixture.admin(&["BANGKOK"]);

        for (case, other) in &others {
            for (voters, message) in [
                (vec![other.as_str()], THIS_VOTER),
                (vec![&own, other], ONE_OF_THESE),
                (vec![other, &own], ONE_OF_THESE),
            ] {
                assert_eq!(
                    json(
                        post(
                            &client,
                            "/delete-users",
                            &admin,
                            &fixture.list(&voters)
                        )
                        .await
                    )
                    .await,
                    refusal(message),
                    "{case}, a list of {}",
                    voters.len()
                );
            }
        }

        assert!(fixture.services.ledger.tasks().is_empty());
        assert!(fixture.queued().is_empty());
    });
}

#[test]
fn the_refusal_does_not_tell_whether_the_voter_has_voted() {
    rows::run(async {
        let mut fixture = Fixture::new().await;
        let voter = fixture.voter(Some(&fixture.lima.area)).await;
        let ballot_box =
            fixture.event.ballot_box(&fixture.services.hasura).await;
        fixture
            .event
            .cast_vote(
                &ballot_box,
                &fixture.lima.election,
                &fixture.lima.area,
                &voter,
            )
            .await;
        let peer = fixture.keycloak(&[]);
        let client = fixture.services.client().await;

        assert_eq!(
            text(
                post(
                    &client,
                    "/delete-user",
                    &fixture.admin(&["BANGKOK"]),
                    &fixture.one(&voter)
                )
                .await
            )
            .await,
            (Status::Forbidden, THIS_VOTER.to_string())
        );
        peer.finish();
    });
}

#[test]
fn post_labels_do_not_limit_deleting_the_tenants_own_users() {
    rows::run(async {
        let services = Services::on_test_database().await;
        let event = rows::event(&services.hasura).await;
        let path = format!(
            "/admin/realms/{}/users/staff",
            get_tenant_realm(&event.tenant_id)
        );
        let peer = HttpServer::start(vec![
            Exchange::json("GET", &path, 200, json!({"id": "staff"})),
            Exchange::json("DELETE", &path, 204, Value::Null),
            Exchange::json("DELETE", &path, 204, Value::Null),
        ]);
        let client = services
            .with_identity(LocalIdentityAdmin {
                url: Some(peer.url.clone()),
                ..Default::default()
            })
            .client()
            .await;
        let admin = Claims::new(&event.tenant_id, "admin")
            .roles([Permissions::USER_WRITE])
            .permission_labels(&["BANGKOK"]);

        for (route, body) in [
            (
                "/delete-user",
                json!({"tenant_id": event.tenant_id, "user_id": "staff"}),
            ),
            (
                "/delete-users",
                json!({"tenant_id": event.tenant_id, "users_id": ["staff"]}),
            ),
        ] {
            let response = post(&client, route, &admin, &body).await;
            assert_eq!(response.status(), Status::Ok, "{route}");
        }
        peer.finish();
    });
}

#[test]
fn a_list_that_cannot_be_queued_is_a_failed_task() {
    rows::run(async {
        for queue in
            [MemoryTaskQueue::refusing(), MemoryTaskQueue::unreachable()]
        {
            let mut fixture = Fixture::new().await;
            fixture.services.tasks = queue;
            let voter = fixture.voter(Some(&fixture.bangkok.area)).await;
            let client = fixture.services.client().await;

            let (status, body) = json(
                post(
                    &client,
                    "/delete-users",
                    &fixture.admin(&["BANGKOK"]),
                    &fixture.list(&[&voter]),
                )
                .await,
            )
            .await;
            assert_eq!(status, Status::Ok, "{body}");
            assert!(
                body["error_msg"].as_str().is_some_and(|error| error
                    .starts_with("Error sending Delete Voters task: ")),
                "{body}"
            );
            let tasks = fixture.services.ledger.tasks();
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].execution_status, "FAILED");
        }
    });
}
