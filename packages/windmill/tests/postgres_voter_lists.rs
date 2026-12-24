// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The voters an election lists, and those the event-level list shows a
//! caller with permission labels: four Posts, each with its election and its
//! TEST election in the Post's one area, as an overseas event has them.
#[path = "support/schema.rs"]
mod schema;

use deadpool_postgres::Transaction;
use sequent_core::types::keycloak::{AREA_ID_ATTR_NAME, AUTHORIZED_ELECTION_IDS_NAME};
use sequent_core::types::templates::AudienceSelection;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use uuid::Uuid;
use windmill::postgres::election::get_election_area_links;
use windmill::postgres::messaging::record_bulk_send_with_participation;
use windmill::services::export::export_users::{export_users_filter, ExportBody};
use windmill::services::participation_authorization::authorized_bulk_send;
use windmill::services::signing::{PostReach, SigningCaller};
use windmill::services::users::{
    bulk_send_election_areas, count_keycloak_enabled_voters_of_areas, count_keycloak_users,
    list_keycloak_enabled_users_by_area_id_and_authorized_elections, list_users,
    voter_list_election_areas, ListUsersFilter, VoterListRefusal, VoterMultiplicityColumn,
    DELEGATE_TO_ATTR_NAME,
};
use windmill::tasks::send_template::bulk_send_filter;

const POSTS: [&str; 4] = ["BANGKOK", "HONGKONG", "CANBERRA", "MELBOURNE"];
const REALM: &str = "event-voter-lists";

/// The value naming a Post's election in `authorized-election-ids`.
fn alias(post: &str) -> String {
    format!("center:76021001:context:{post} PCG")
}

fn test_alias(post: &str) -> String {
    format!("{}:test", alias(post))
}

struct Event {
    tenant: Uuid,
    event: Uuid,
    /// The area of each Post.
    areas: BTreeMap<&'static str, Uuid>,
    /// Each election, with the area of its Post and its alias.
    elections: Vec<(Uuid, Uuid, String)>,
}

/// The event's Posts, and Keycloak's tables in a schema of their own, named
/// `fixture`, that this transaction reads them from.
async fn event(tx: &Transaction<'_>, fixture: &str) -> Event {
    let tenant = Uuid::new_v4();
    let event = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant(id,slug) VALUES($1,$2)",
        &[&tenant, &tenant.to_string()],
    )
    .await
    .unwrap();
    tx.execute(
        "INSERT INTO sequent_backend.election_event(id,tenant_id,encryption_protocol,presentation,voting_channels) VALUES($1,$2,'RSA256',$3,$4)",
        &[&event, &tenant, &json!({"ballot_identity":"voter-id"}), &json!({"online":true,"telephone":false})],
    )
    .await
    .unwrap();
    let mut areas = BTreeMap::new();
    let mut elections = vec![];
    for post in POSTS {
        let area = Uuid::new_v4();
        tx.execute(
            "INSERT INTO sequent_backend.area(id,tenant_id,election_event_id,name) VALUES($1,$2,$3,$4)",
            &[&area, &tenant, &event, &post],
        )
        .await
        .unwrap();
        areas.insert(post, area);
        for external_id in [alias(post), test_alias(post)] {
            let election = Uuid::new_v4();
            tx.execute(
                "INSERT INTO sequent_backend.election(id,tenant_id,election_event_id,external_id,permission_label) VALUES($1,$2,$3,$4,$5)",
                &[&election, &tenant, &event, &external_id, &post],
            )
            .await
            .unwrap();
            let contest = Uuid::new_v4();
            tx.execute(
                "INSERT INTO sequent_backend.contest(id,tenant_id,election_event_id,election_id) VALUES($1,$2,$3,$4)",
                &[&contest, &tenant, &event, &election],
            )
            .await
            .unwrap();
            tx.execute(
                "INSERT INTO sequent_backend.area_contest(id,tenant_id,election_event_id,area_id,contest_id) VALUES($1,$2,$3,$4,$5)",
                &[&Uuid::new_v4(), &tenant, &event, &area, &contest],
            )
            .await
            .unwrap();
            elections.push((election, area, external_id));
        }
    }
    tx.batch_execute(&format!(
        "CREATE SCHEMA {fixture}; SET LOCAL search_path TO {fixture},public;
         CREATE TABLE realm(id text PRIMARY KEY,name text);
         CREATE TABLE user_entity(id text PRIMARY KEY,realm_id text,username text,email text,email_verified boolean DEFAULT false,enabled boolean,first_name text,last_name text,created_timestamp bigint,service_account_client_link text);
         CREATE TABLE user_attribute(id text,name text,value text,user_id text);
         INSERT INTO realm VALUES('realm','{REALM}');"
    ))
    .await
    .unwrap();
    Event {
        tenant,
        event,
        areas,
        elections,
    }
}

/// A voter with the given attributes.
async fn voter(tx: &Transaction<'_>, username: &str, attributes: &[(&str, &str)]) {
    tx.execute(
        "INSERT INTO user_entity(id,realm_id,username,enabled) VALUES($1,'realm',$1,true)",
        &[&username],
    )
    .await
    .unwrap();
    for (name, value) in attributes {
        tx.execute(
            "INSERT INTO user_attribute(id,name,value,user_id) VALUES($1,$2,$3,$4)",
            &[&Uuid::new_v4().to_string(), name, value, &username],
        )
        .await
        .unwrap();
    }
}

fn caller(labels: &[&str]) -> SigningCaller {
    SigningCaller {
        user_id: "admin".into(),
        username: "admin".into(),
        display_name: "admin".into(),
        roles: HashSet::new(),
        labels: labels.iter().map(|label| label.to_string()).collect(),
        auth_time: None,
        trustee: None,
        reach: PostReach::Labels,
    }
}

impl Event {
    fn filter(&self) -> ListUsersFilter {
        ListUsersFilter {
            election_event_id: Some(self.event.to_string()),
            limit: Some(100),
            ..ListUsersFilter::new(&self.tenant.to_string(), REALM)
        }
    }

    /// The filter of the list `caller` reads, as harvest scopes it.
    async fn scoped(
        &self,
        tx: &Transaction<'_>,
        caller: &SigningCaller,
        alias: Option<&str>,
    ) -> Result<ListUsersFilter, VoterListRefusal> {
        let links = get_election_area_links(tx, &self.tenant.to_string(), &self.event.to_string())
            .await
            .unwrap();
        Ok(ListUsersFilter {
            authorized_to_election_alias: alias.map(str::to_string),
            election_areas: voter_list_election_areas(caller, alias, &links)?,
            ..self.filter()
        })
    }

    /// The filter of an election's list in the Admin Portal.
    fn election_list(&self, election: Uuid, alias: &str) -> ListUsersFilter {
        ListUsersFilter {
            election_id: Some(election.to_string()),
            authorized_to_election_alias: Some(alias.to_string()),
            ..self.filter()
        }
    }
}

/// The usernames a filter lists, after checking that both counts agree.
async fn listed(tx: &Transaction<'_>, filter: ListUsersFilter) -> BTreeSet<String> {
    let (users, total) = list_users(tx, tx, filter.clone()).await.unwrap();
    let count = count_keycloak_users(tx, tx, filter).await.unwrap();
    let usernames: BTreeSet<String> = users
        .into_iter()
        .map(|user| user.username.unwrap())
        .collect();
    assert_eq!(total as usize, usernames.len());
    assert_eq!(count as usize, usernames.len());
    usernames
}

fn names(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn post_voters(post: &str) -> BTreeSet<String> {
    names(&[&format!("{post}-1"), &format!("{post}-2")])
}

/// The voters of every Post.
fn every_voter() -> BTreeSet<String> {
    POSTS.iter().flat_map(|post| post_voters(post)).collect()
}

#[tokio::test]
async fn voters_with_only_an_area_are_in_every_election_of_their_area() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_area_only").await;
    // One voter of each area has no `authorized-election-ids`, the other
    // holds "" in it.
    for (post, area) in &event.areas {
        let area = area.to_string();
        voter(&tx, &format!("{post}-1"), &[(AREA_ID_ATTR_NAME, &area)]).await;
        voter(
            &tx,
            &format!("{post}-2"),
            &[
                (AREA_ID_ATTR_NAME, &area),
                (AUTHORIZED_ELECTION_IDS_NAME, ""),
            ],
        )
        .await;
    }

    for (election, area, election_alias) in &event.elections {
        let post = event.areas.iter().find(|(_, id)| *id == area).unwrap().0;
        assert_eq!(
            listed(&tx, event.election_list(*election, election_alias)).await,
            post_voters(post),
            "{election_alias}"
        );
        let census = count_keycloak_enabled_voters_of_areas(
            &tx,
            REALM,
            &[area.to_string()],
            &[],
            election_alias,
        )
        .await
        .unwrap();
        assert_eq!(census, 2, "{election_alias}");
        let census_file = tempfile::NamedTempFile::new().unwrap();
        list_keycloak_enabled_users_by_area_id_and_authorized_elections(
            &tx,
            REALM,
            &area.to_string(),
            election_alias,
            &census_file.path().to_path_buf(),
            VoterMultiplicityColumn::None,
            &[],
        )
        .await
        .unwrap();
        let census_voters: BTreeSet<String> = std::fs::read_to_string(census_file.path())
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(census_voters, post_voters(post), "{election_alias}");
    }

    let admin = event.scoped(&tx, &caller(&POSTS), None).await.unwrap();
    assert_eq!(listed(&tx, admin).await, every_voter());
    for labels in [&POSTS[..1], &POSTS[..3]] {
        assert_eq!(
            event.scoped(&tx, &caller(labels), None).await.unwrap_err(),
            VoterListRefusal::EventLevel
        );
    }
    let inspector = event
        .scoped(&tx, &caller(&["CANBERRA"]), Some(&test_alias("CANBERRA")))
        .await
        .unwrap();
    assert_eq!(listed(&tx, inspector).await, post_voters("CANBERRA"));
    // A caller without labels, as before.
    assert_eq!(listed(&tx, event.filter()).await, every_voter());
}

#[tokio::test]
async fn the_event_level_list_shows_each_voter_once_through_the_elections_they_vote_in() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_aliases").await;
    // Every voter but one is authorized only for their Post's TEST election.
    for (post, area) in &event.areas {
        let area = area.to_string();
        voter(
            &tx,
            &format!("{post}-1"),
            &[
                (AREA_ID_ATTR_NAME, &area),
                (AUTHORIZED_ELECTION_IDS_NAME, &test_alias(post)),
            ],
        )
        .await;
        let second = format!("{post}-2");
        if *post == "CANBERRA" {
            voter(&tx, &second, &[(AREA_ID_ATTR_NAME, &area)]).await;
        } else {
            voter(
                &tx,
                &second,
                &[
                    (AREA_ID_ATTR_NAME, &area),
                    (AUTHORIZED_ELECTION_IDS_NAME, &test_alias(post)),
                ],
            )
            .await;
        }
    }
    let admin = event.scoped(&tx, &caller(&POSTS), None).await.unwrap();
    assert_eq!(listed(&tx, admin.clone()).await, every_voter());
    for (election, _, election_alias) in &event.elections {
        let expected = match election_alias.strip_suffix(":test") {
            Some(post_alias) => {
                let post = POSTS.iter().find(|post| alias(post) == post_alias).unwrap();
                post_voters(post)
            }
            None if *election_alias == alias("CANBERRA") => names(&["CANBERRA-2"]),
            None => names(&[]),
        };
        assert_eq!(
            listed(&tx, event.election_list(*election, election_alias)).await,
            expected,
            "{election_alias}"
        );
    }

    // The same voters authorized for both elections of their Post.
    for post in POSTS {
        for number in [1, 2] {
            tx.execute(
                "INSERT INTO user_attribute(id,name,value,user_id) VALUES($1,$2,$3,$4)",
                &[
                    &Uuid::new_v4().to_string(),
                    &AUTHORIZED_ELECTION_IDS_NAME,
                    &alias(post),
                    &format!("{post}-{number}"),
                ],
            )
            .await
            .unwrap();
        }
    }
    assert_eq!(listed(&tx, admin).await, every_voter());
}

#[tokio::test]
async fn the_event_level_list_leaves_out_voters_no_election_lists() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_outside").await;
    for (post, area) in &event.areas {
        let area = area.to_string();
        voter(&tx, &format!("{post}-1"), &[(AREA_ID_ATTR_NAME, &area)]).await;
        voter(&tx, &format!("{post}-2"), &[(AREA_ID_ATTR_NAME, &area)]).await;
    }
    let bangkok = event.areas["BANGKOK"].to_string();
    voter(&tx, "no-area", &[]).await;
    let unlinked = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.area(id,tenant_id,election_event_id,name) VALUES($1,$2,$3,'NO ELECTION')",
        &[&unlinked, &event.tenant, &event.event],
    )
    .await
    .unwrap();
    voter(
        &tx,
        "area-without-election",
        &[(AREA_ID_ATTR_NAME, &unlinked.to_string())],
    )
    .await;
    voter(
        &tx,
        "another-posts-election",
        &[
            (AREA_ID_ATTR_NAME, &bangkok),
            (AUTHORIZED_ELECTION_IDS_NAME, &alias("HONGKONG")),
        ],
    )
    .await;

    let admin = event.scoped(&tx, &caller(&POSTS), None).await.unwrap();
    assert_eq!(listed(&tx, admin).await, every_voter());
    let mut everyone = every_voter();
    everyone.extend(names(&[
        "no-area",
        "area-without-election",
        "another-posts-election",
    ]));
    assert_eq!(listed(&tx, event.filter()).await, everyone);
}

#[tokio::test]
async fn an_alias_keeps_the_list_to_that_aliases_areas() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_alias").await;
    for (post, area) in &event.areas {
        let area = area.to_string();
        voter(&tx, &format!("{post}-1"), &[(AREA_ID_ATTR_NAME, &area)]).await;
        voter(
            &tx,
            &format!("{post}-2"),
            &[
                (AREA_ID_ATTR_NAME, &area),
                (AUTHORIZED_ELECTION_IDS_NAME, &alias(post)),
            ],
        )
        .await;
    }
    for election_alias in [alias("BANGKOK"), test_alias("BANGKOK")] {
        let inspector = event
            .scoped(&tx, &caller(&["BANGKOK"]), Some(&election_alias))
            .await
            .unwrap();
        assert_eq!(inspector.election_id, None);
        let expected = if election_alias.ends_with(":test") {
            names(&["BANGKOK-1"])
        } else {
            post_voters("BANGKOK")
        };
        assert_eq!(listed(&tx, inspector).await, expected, "{election_alias}");
    }
    assert_eq!(
        event
            .scoped(&tx, &caller(&["BANGKOK"]), Some(&alias("HONGKONG")))
            .await
            .unwrap_err(),
        VoterListRefusal::OutsidePosts(alias("HONGKONG"))
    );
}

/// Harvest checks the alias, but the election's id picks the election: a
/// caller who sends another Post's election id still lists only voters of the
/// election they were checked for.
#[tokio::test]
async fn another_posts_election_id_does_not_widen_a_checked_alias() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_mixed").await;
    for (post, area) in &event.areas {
        let area = area.to_string();
        voter(&tx, &format!("{post}-1"), &[(AREA_ID_ATTR_NAME, &area)]).await;
        voter(
            &tx,
            &format!("{post}-2"),
            &[
                (AREA_ID_ATTR_NAME, &area),
                (AUTHORIZED_ELECTION_IDS_NAME, &alias(post)),
            ],
        )
        .await;
    }
    voter(
        &tx,
        "in-both-posts",
        &[
            (AREA_ID_ATTR_NAME, &event.areas["BANGKOK"].to_string()),
            (AREA_ID_ATTR_NAME, &event.areas["HONGKONG"].to_string()),
            (AUTHORIZED_ELECTION_IDS_NAME, &alias("BANGKOK")),
            (AUTHORIZED_ELECTION_IDS_NAME, &alias("HONGKONG")),
        ],
    )
    .await;
    let (hongkong, _, _) = event
        .elections
        .iter()
        .find(|(_, _, election_alias)| *election_alias == alias("HONGKONG"))
        .unwrap();
    let inspector = ListUsersFilter {
        election_id: Some(hongkong.to_string()),
        ..event
            .scoped(&tx, &caller(&["BANGKOK"]), Some(&alias("BANGKOK")))
            .await
            .unwrap()
    };
    // As the bulk delete of every matching voter queues it.
    let queued: ListUsersFilter =
        serde_json::from_value(serde_json::to_value(&inspector).unwrap()).unwrap();
    for filter in [inspector.clone(), queued] {
        assert_eq!(listed(&tx, filter).await, names(&["in-both-posts"]));
    }
    // Without the Post limit, the same request lists the election's voters.
    let admin = ListUsersFilter {
        election_areas: None,
        ..inspector
    };
    assert_eq!(
        listed(&tx, admin).await,
        names(&["HONGKONG-1", "HONGKONG-2", "in-both-posts"])
    );
}

#[tokio::test]
async fn a_delegator_with_an_empty_authorization_delegates_in_every_election_of_their_area() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_delegates").await;
    let area = event.areas["MELBOURNE"].to_string();
    voter(&tx, "delegate", &[(AREA_ID_ATTR_NAME, &area)]).await;
    voter(
        &tx,
        "delegator",
        &[
            (AREA_ID_ATTR_NAME, &area),
            (AUTHORIZED_ELECTION_IDS_NAME, ""),
            (DELEGATE_TO_ATTR_NAME, "delegate"),
        ],
    )
    .await;
    for election_alias in [alias("MELBOURNE"), test_alias("MELBOURNE")] {
        let census_file = tempfile::NamedTempFile::new().unwrap();
        list_keycloak_enabled_users_by_area_id_and_authorized_elections(
            &tx,
            REALM,
            &area,
            &election_alias,
            &census_file.path().to_path_buf(),
            VoterMultiplicityColumn::DelegateCount,
            &[],
        )
        .await
        .unwrap();
        let census = std::fs::read_to_string(census_file.path()).unwrap();
        assert!(
            census.lines().any(|line| line == "delegate,1"),
            "{election_alias}: {census}"
        );
    }
}

/// Two voters in each Post's area, and one voter of each group that no
/// election lists: with no area, in an area linked to no election, and
/// authorized for another Post's election than their area's.
async fn voters_and_outsiders(tx: &Transaction<'_>, event: &Event) -> BTreeSet<String> {
    for (post, area) in &event.areas {
        let area = area.to_string();
        voter(tx, &format!("{post}-1"), &[(AREA_ID_ATTR_NAME, &area)]).await;
        voter(tx, &format!("{post}-2"), &[(AREA_ID_ATTR_NAME, &area)]).await;
    }
    voter(tx, "no-area", &[]).await;
    let unlinked = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.area(id,tenant_id,election_event_id,name) VALUES($1,$2,$3,'NO ELECTION')",
        &[&unlinked, &event.tenant, &event.event],
    )
    .await
    .unwrap();
    voter(
        tx,
        "area-without-election",
        &[(AREA_ID_ATTR_NAME, &unlinked.to_string())],
    )
    .await;
    voter(
        tx,
        "another-posts-election",
        &[
            (AREA_ID_ATTR_NAME, &event.areas["BANGKOK"].to_string()),
            (AUTHORIZED_ELECTION_IDS_NAME, &alias("HONGKONG")),
        ],
    )
    .await;
    names(&["no-area", "area-without-election", "another-posts-election"])
}

impl Event {
    fn election_ids(&self) -> Vec<String> {
        self.elections
            .iter()
            .map(|(election, _, _)| election.to_string())
            .collect()
    }

    /// The filter a bulk send by `caller` to `audience` lists its voters
    /// with, read back from the send that harvest records.
    async fn bulk_send(
        &self,
        tx: &Transaction<'_>,
        caller: &SigningCaller,
        audience: AudienceSelection,
        voter_ids: Option<Vec<String>>,
    ) -> Result<ListUsersFilter, VoterListRefusal> {
        let links = get_election_area_links(tx, &self.tenant.to_string(), &self.event.to_string())
            .await
            .unwrap();
        let election_areas = bulk_send_election_areas(caller, Some(&audience), Some(&links))?;
        let payload = json!({
            "audience_selection": audience,
            "audience_voter_ids": voter_ids,
        });
        let send_id = record_bulk_send_with_participation(
            tx,
            &self.tenant,
            Some(&self.event),
            Some("admin"),
            &payload,
            election_areas.as_ref().map(|_| self.election_ids()),
            election_areas,
        )
        .await
        .unwrap();
        let command = authorized_bulk_send(tx, &self.tenant, &send_id)
            .await
            .unwrap()
            .unwrap();
        Ok(bulk_send_filter(
            &self.tenant.to_string(),
            Some(&self.event.to_string()),
            REALM,
            command.body.audience_voter_ids.clone(),
            command.participation.as_ref(),
            100,
            0,
        ))
    }

    /// The filter of an event-level export by `caller`, scoped as harvest
    /// scopes it.
    async fn export(
        &self,
        tx: &Transaction<'_>,
        caller: &SigningCaller,
    ) -> Result<ListUsersFilter, VoterListRefusal> {
        let links = get_election_area_links(tx, &self.tenant.to_string(), &self.event.to_string())
            .await
            .unwrap();
        let election_areas = voter_list_election_areas(caller, None, &links)?;
        Ok(export_users_filter(
            &ExportBody::Users {
                tenant_id: self.tenant.to_string(),
                election_event_id: Some(self.event.to_string()),
                election_id: None,
                include_secret_attributes: false,
            },
            REALM,
            Some(&self.election_ids()),
            election_areas.as_deref(),
            100,
            0,
        ))
    }
}

#[tokio::test]
async fn an_event_level_export_holds_the_event_level_lists_voters() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_export").await;
    let outsiders = voters_and_outsiders(&tx, &event).await;

    let admin = caller(&POSTS);
    let listed_to_admin = listed(&tx, event.scoped(&tx, &admin, None).await.unwrap()).await;
    assert_eq!(listed_to_admin, every_voter());
    assert_eq!(
        listed(&tx, event.export(&tx, &admin).await.unwrap()).await,
        listed_to_admin
    );
    for labels in [&POSTS[..1], &POSTS[..3]] {
        assert_eq!(
            event.export(&tx, &caller(labels)).await.unwrap_err(),
            VoterListRefusal::EventLevel
        );
    }
    let mut everyone = every_voter();
    everyone.extend(outsiders);
    assert_eq!(
        listed(&tx, event.export(&tx, &caller(&[])).await.unwrap()).await,
        everyone
    );
}

#[tokio::test]
async fn an_elections_export_holds_only_the_voters_authorized_for_it() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_election_export").await;
    for (post, area) in &event.areas {
        let area = area.to_string();
        voter(&tx, &format!("{post}-any"), &[(AREA_ID_ATTR_NAME, &area)]).await;
        for (name, election_alias) in [("post", alias(post)), ("test", test_alias(post))] {
            voter(
                &tx,
                &format!("{post}-{name}"),
                &[
                    (AREA_ID_ATTR_NAME, &area),
                    (AUTHORIZED_ELECTION_IDS_NAME, &election_alias),
                ],
            )
            .await;
        }
    }
    for post in POSTS {
        for (name, election_alias) in [("post", alias(post)), ("test", test_alias(post))] {
            let (election, _, _) = event
                .elections
                .iter()
                .find(|(_, _, of)| *of == election_alias)
                .unwrap();
            // An export names its election by id alone.
            let export = export_users_filter(
                &ExportBody::Users {
                    tenant_id: event.tenant.to_string(),
                    election_event_id: Some(event.event.to_string()),
                    election_id: Some(election.to_string()),
                    include_secret_attributes: false,
                },
                REALM,
                Some(&[election.to_string()]),
                None,
                100,
                0,
            );
            let expected = names(&[&format!("{post}-any"), &format!("{post}-{name}")]);
            assert_eq!(listed(&tx, export).await, expected, "{election_alias}");
        }
    }
}

#[tokio::test]
async fn an_event_level_send_reaches_the_event_level_lists_voters() {
    let pool = schema::pool().await;
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let event = event(&tx, "voter_lists_send").await;
    let outsiders = voters_and_outsiders(&tx, &event).await;

    let admin = caller(&POSTS);
    let listed_to_admin = listed(&tx, event.scoped(&tx, &admin, None).await.unwrap()).await;
    for audience in [
        AudienceSelection::ALL_USERS,
        AudienceSelection::VOTED,
        AudienceSelection::NOT_VOTED,
    ] {
        assert_eq!(
            listed(
                &tx,
                event
                    .bulk_send(&tx, &admin, audience.clone(), None)
                    .await
                    .unwrap()
            )
            .await,
            listed_to_admin,
            "{audience}"
        );
        for labels in [&POSTS[..1], &POSTS[..3]] {
            assert_eq!(
                event
                    .bulk_send(&tx, &caller(labels), audience.clone(), None)
                    .await
                    .unwrap_err(),
                VoterListRefusal::EventLevel,
                "{audience}"
            );
        }
    }

    // Selected voters: only those that a list of the sender's elections shows.
    let selected: Vec<String> = [
        "BANGKOK-1",
        "HONGKONG-1",
        "no-area",
        "another-posts-election",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let inspector = event
        .bulk_send(
            &tx,
            &caller(&["BANGKOK"]),
            AudienceSelection::SELECTED,
            Some(selected.clone()),
        )
        .await
        .unwrap();
    assert_eq!(listed(&tx, inspector).await, names(&["BANGKOK-1"]));
    let full = event
        .bulk_send(
            &tx,
            &admin,
            AudienceSelection::SELECTED,
            Some(selected.clone()),
        )
        .await
        .unwrap();
    assert_eq!(listed(&tx, full).await, names(&["BANGKOK-1", "HONGKONG-1"]));

    // An admin with no labels sends as before: to every voter of the event.
    let mut everyone = every_voter();
    everyone.extend(outsiders);
    assert_eq!(
        listed(
            &tx,
            event
                .bulk_send(&tx, &caller(&[]), AudienceSelection::ALL_USERS, None)
                .await
                .unwrap()
        )
        .await,
        everyone
    );
}
