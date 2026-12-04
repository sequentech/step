// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Voter events of accepted votes against real PostgreSQL and RabbitMQ
//! services, with synthetic data only. Run with
//! `CAST_VOTE_TEST_DATABASE_URL=… ELECTORAL_LOG_TEST_AMQP_URL=… cargo test -p
//! windmill --lib services::insert_cast_vote::voter_event_tests --
//! --include-ignored --test-threads=1`.

use super::tests::database::electoral_log_outbox::{open_election, remove};
use super::tests::database::{test_client, ElectionFixture};
use super::*;
use crate::services::voter_event_outbox::{relay_voter_events, VoterEvent};
use deadpool_postgres::Client as DbClient;
use lapin::{
    options::{BasicAckOptions, BasicGetOptions, QueueDeleteOptions},
    Connection, ConnectionProperties,
};
use serde_json::json;
use std::time::Duration;
use uuid::Uuid;

const DAY: Duration = Duration::from_secs(86_400);
const BUDGET: Duration = Duration::from_secs(10);

fn election_event(policy: Option<&str>) -> ElectionEvent {
    serde_json::from_value(json!({
        "id": "event",
        "tenant_id": "tenant",
        "encryption_protocol": "protocol",
        "is_archived": false,
        "presentation": policy.map(|policy| json!({ "voter_events_policy": policy })),
    }))
    .unwrap()
}

/// Casts a synthetic vote of `voter` in `election` through the production
/// insert and commit.
async fn cast(
    client: &mut DbClient,
    fixture: &ElectionFixture,
    election: Uuid,
    voter: &str,
    election_event: ElectionEvent,
) {
    cast_as(
        client,
        fixture,
        election,
        voter,
        election_event,
        CastVoteStatus::Valid,
        None,
    )
    .await;
}

/// Casts a vote that starts with `status`, with `ballot_id` or a new one,
/// and returns its ID.
async fn cast_as(
    client: &mut DbClient,
    fixture: &ElectionFixture,
    election: Uuid,
    voter: &str,
    election_event: ElectionEvent,
    status: CastVoteStatus,
    ballot_id: Option<&str>,
) -> Uuid {
    let tenant = fixture.tenant.to_string();
    let event = fixture.event.to_string();
    let election_id = election.to_string();
    let area = fixture.area.to_string();
    let signing_key = StrandSignatureSk::gen().unwrap();
    let electoral_log = ElectoralLog::for_voter_with_signing_key("synthetic", voter, &signing_key);
    let pseudonym_h = PseudonymHash(HashWrapper::new(hash_voter_id(voter).unwrap()));
    let vote_h = CastVoteHash(HashWrapper::new([7u8; 64]));
    let username = Some(format!("username-of-{voter}"));
    let audit = CastVoteAudit {
        electoral_log: &electoral_log,
        tenant_id: &tenant,
        election_event_id: &event,
        election_id: &election_id,
        pseudonym_h: &pseudonym_h,
        vote_h: &vote_h,
        ip: "ip: ",
        country: "country: ",
        voter_id: voter,
        username: &username,
        area_id: &area,
    };
    let ballot_id = ballot_id
        .map(str::to_string)
        .unwrap_or_else(|| format!("synthetic-ballot-{}", Uuid::new_v4()));
    let transaction = client.transaction().await.unwrap();
    insert_cast_vote_and_commit(
        InsertCastVoteInput {
            ballot_id,
            election_id: election,
            content: "synthetic-encrypted-ballot".to_string(),
        },
        transaction,
        election_event,
        VotingStatusChannel::ONLINE,
        CastVoteIds {
            election_event_id: &event,
            tenant_id: &tenant,
            voter_id: voter,
            area_id: &area,
        },
        signing_key.clone(),
        &Some(ISO8601::now().timestamp()),
        &None,
        &None,
        &None,
        // No ciphertext fingerprints: these tests cast synthetic ballots.
        &[],
        false,
        status,
        &audit,
    )
    .await
    .unwrap()
    .0
    .id
    .parse()
    .unwrap()
}

/// Sets the status of a vote and returns when it was cast.
async fn resolve(
    client: &DbClient,
    cast_vote_id: &Uuid,
    status: CastVoteStatus,
) -> chrono::DateTime<chrono::Utc> {
    client
        .query_one(
            "UPDATE sequent_backend.cast_vote SET status = $2 WHERE id = $1 \
             RETURNING created_at",
            &[cast_vote_id, &status.to_string()],
        )
        .await
        .unwrap()
        .get(0)
}

/// Another open election of the fixture's event.
async fn add_election(client: &DbClient, fixture: &ElectionFixture) -> Uuid {
    let election = Uuid::new_v4();
    client
        .execute(
            r#"INSERT INTO sequent_backend.election
                (id, tenant_id, election_event_id, num_allowed_revotes, status, voting_channels)
            VALUES ($1, $2, $3, 1, '{"voting_status":"OPEN"}', '{"online": true}')"#,
            &[&election, &fixture.tenant, &fixture.event],
        )
        .await
        .unwrap();
    election
}

/// A ballot publication of the fixture's event with one ballot style for
/// each `(election, area)`.
async fn publish_styles(
    client: &DbClient,
    fixture: &ElectionFixture,
    published: bool,
    styles: &[(Uuid, Uuid)],
) {
    let publication: Uuid = client
        .query_one(
            "INSERT INTO sequent_backend.ballot_publication \
             (tenant_id, election_event_id, is_generated, published_at) \
             VALUES ($1, $2, true, CASE WHEN $3 THEN now() END) RETURNING id",
            &[&fixture.tenant, &fixture.event, &published],
        )
        .await
        .unwrap()
        .get(0);
    for (election, area) in styles {
        client
            .execute(
                "INSERT INTO sequent_backend.ballot_style \
                 (tenant_id, election_event_id, election_id, area_id, ballot_publication_id) \
                 VALUES ($1, $2, $3, $4, $5)",
                &[
                    &fixture.tenant,
                    &fixture.event,
                    election,
                    area,
                    &publication,
                ],
            )
            .await
            .unwrap();
    }
}

async fn outbox_rows(client: &DbClient, fixture: &ElectionFixture) -> i64 {
    client
        .query_one(
            "SELECT count(*) FROM sequent_backend.voter_event_outbox \
             WHERE election_event_id = $1",
            &[&fixture.event],
        )
        .await
        .unwrap()
        .get(0)
}

async fn clean(client: &DbClient, fixture: &ElectionFixture) {
    remove(client, fixture).await;
    for table in [
        "voter_event_outbox",
        "ballot_style",
        "ballot_publication",
        "election",
    ] {
        client
            .execute(
                &format!("DELETE FROM sequent_backend.{table} WHERE election_event_id = $1"),
                &[&fixture.event],
            )
            .await
            .unwrap();
    }
}

struct Broker {
    connection: Connection,
    queue: String,
}

impl Broker {
    async fn new() -> Self {
        let url =
            std::env::var("ELECTORAL_LOG_TEST_AMQP_URL").expect("ELECTORAL_LOG_TEST_AMQP_URL");
        Self {
            connection: Connection::connect(&url, ConnectionProperties::default())
                .await
                .unwrap(),
            queue: format!("voter_event_test_{}", Uuid::new_v4()),
        }
    }

    async fn relay(&self, client: &mut DbClient, max_wait: Duration) -> usize {
        relay_voter_events(client, &self.connection, &self.queue, max_wait, 500, BUDGET)
            .await
            .unwrap()
    }

    /// The next message of the queue, as published and as parsed.
    async fn next(&self) -> Option<(serde_json::Value, VoterEvent)> {
        let channel = self.connection.create_channel().await.unwrap();
        let message = channel
            .basic_get(&self.queue, BasicGetOptions::default())
            .await
            .unwrap()?;
        message.ack(BasicAckOptions::default()).await.unwrap();
        assert_eq!(
            message.properties.delivery_mode(),
            &Some(2),
            "the message is persistent"
        );
        Some((
            serde_json::from_slice(&message.data).unwrap(),
            serde_json::from_slice(&message.data).unwrap(),
        ))
    }

    async fn delete(self) {
        let channel = self.connection.create_channel().await.unwrap();
        let _ = channel
            .queue_delete(&self.queue, QueueDeleteOptions::default())
            .await;
    }
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_vote_stores_its_voter_event_only_when_the_event_publishes_them() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;

    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        election_event(None),
    )
    .await;
    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-2",
        election_event(Some("disabled")),
    )
    .await;
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-3",
        election_event(Some("publish")),
    )
    .await;
    let row = client
        .query_one(
            "SELECT tenant_id, election_id, area_id, voter_id, username \
             FROM sequent_backend.voter_event_outbox WHERE election_event_id = $1",
            &[&fixture.event],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, Uuid>(0), fixture.tenant);
    assert_eq!(row.get::<_, Uuid>(1), fixture.election);
    assert_eq!(row.get::<_, Uuid>(2), fixture.area);
    assert_eq!(row.get::<_, String>(3), "voter-3");
    assert_eq!(
        row.get::<_, Option<String>>(4).as_deref(),
        Some("username-of-voter-3")
    );

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture and RabbitMQ"]
async fn all_ballots_are_cast_once_every_election_published_for_the_area_has_a_vote() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let broker = Broker::new().await;
    let publish = || election_event(Some("publish"));
    let first = fixture.election;
    let second = add_election(&client, &fixture).await;
    let elsewhere = add_election(&client, &fixture).await;
    let unpublished = add_election(&client, &fixture).await;
    // The voter's area has two elections. A third is published for another
    // area only and a fourth is in a publication that was never published.
    publish_styles(
        &client,
        &fixture,
        true,
        &[
            (first, fixture.area),
            (second, fixture.area),
            (elsewhere, Uuid::new_v4()),
        ],
    )
    .await;
    publish_styles(&client, &fixture, false, &[(unpublished, fixture.area)]).await;

    cast(&mut client, &fixture, first, "voter-1", publish()).await;
    assert_eq!(broker.relay(&mut client, DAY).await, 1);
    let (raw, event) = broker.next().await.unwrap();
    assert!(!event.all_ballots_cast);
    assert_eq!(event.election_id, first);
    assert_eq!(event.tenant_id, fixture.tenant);
    assert_eq!(event.election_event_id, fixture.event);
    assert_eq!(event.voter_id, "voter-1");
    assert_eq!(event.username.as_deref(), Some("username-of-voter-1"));
    assert_eq!(raw["type"], json!("vote_cast"));
    let mut fields: Vec<&str> = raw
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "all_ballots_cast",
            "cast_at",
            "election_event_id",
            "election_id",
            "event_id",
            "tenant_id",
            "type",
            "username",
            "voter_id"
        ]
    );
    assert!(!raw.to_string().contains(&fixture.area.to_string()));

    // Another voter's vote in the second election completes nobody.
    cast(&mut client, &fixture, second, "voter-2", publish()).await;
    assert_eq!(broker.relay(&mut client, DAY).await, 1);
    assert!(!broker.next().await.unwrap().1.all_ballots_cast);

    cast(&mut client, &fixture, second, "voter-1", publish()).await;
    assert_eq!(broker.relay(&mut client, DAY).await, 1);
    let (_, event) = broker.next().await.unwrap();
    assert!(event.all_ballots_cast);
    assert_eq!(event.election_id, second);

    // Published events left the outbox and each was published once.
    assert_eq!(outbox_rows(&client, &fixture).await, 0);
    assert_eq!(broker.relay(&mut client, DAY).await, 0);
    assert!(broker.next().await.is_none());

    broker.delete().await;
    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture and RabbitMQ"]
async fn a_revote_in_progress_is_published_once_valid_with_its_own_time() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let broker = Broker::new().await;
    let publish = || election_event(Some("publish"));
    client
        .execute(
            "UPDATE sequent_backend.election SET num_allowed_revotes = 2 WHERE id = $1",
            &[&fixture.election],
        )
        .await
        .unwrap();

    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        publish(),
    )
    .await;
    assert_eq!(broker.relay(&mut client, DAY).await, 1);
    let first_cast_at = broker.next().await.unwrap().1.cast_at;

    // The revote is not valid yet: its event waits, and the first vote's
    // time is not published in its place.
    let revote = cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        publish(),
        CastVoteStatus::InProgress,
        None,
    )
    .await;
    assert_eq!(broker.relay(&mut client, DAY).await, 0);
    assert_eq!(outbox_rows(&client, &fixture).await, 1);
    assert!(broker.next().await.is_none());

    let revote_cast_at = resolve(&client, &revote, CastVoteStatus::Valid).await;
    assert_eq!(broker.relay(&mut client, DAY).await, 1);
    let published = broker.next().await.unwrap().1.cast_at;
    assert_eq!(published, revote_cast_at);
    assert_ne!(published, first_cast_at);
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    broker.delete().await;
    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture and RabbitMQ"]
async fn the_same_ballot_cast_again_waits_for_its_own_vote() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let broker = Broker::new().await;
    let publish = || election_event(Some("publish"));
    client
        .execute(
            "UPDATE sequent_backend.election SET num_allowed_revotes = 2 WHERE id = $1",
            &[&fixture.election],
        )
        .await
        .unwrap();
    let ballot = "synthetic-ballot-cast-twice";

    cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        publish(),
        CastVoteStatus::Valid,
        Some(ballot),
    )
    .await;
    assert_eq!(broker.relay(&mut client, DAY).await, 1);
    broker.next().await.unwrap();

    // The same ballot again, in progress: the valid vote with that ballot ID
    // does not publish the second vote's event.
    let again = cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        publish(),
        CastVoteStatus::InProgress,
        Some(ballot),
    )
    .await;
    assert_eq!(broker.relay(&mut client, DAY).await, 0);
    assert_eq!(outbox_rows(&client, &fixture).await, 1);
    assert!(broker.next().await.is_none());

    resolve(&client, &again, CastVoteStatus::Discarded).await;
    assert_eq!(broker.relay(&mut client, DAY).await, 0);
    assert_eq!(outbox_rows(&client, &fixture).await, 0);
    assert!(broker.next().await.is_none());

    broker.delete().await;
    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture and RabbitMQ"]
async fn a_vote_that_does_not_become_valid_publishes_nothing() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let broker = Broker::new().await;
    let publish = || election_event(Some("publish"));
    let in_progress = CastVoteStatus::InProgress;

    // Discarded: dropped at once.
    let discarded = cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        publish(),
        in_progress,
        None,
    )
    .await;
    assert_eq!(broker.relay(&mut client, DAY).await, 0);
    assert_eq!(outbox_rows(&client, &fixture).await, 1);
    resolve(&client, &discarded, CastVoteStatus::Discarded).await;
    assert_eq!(broker.relay(&mut client, DAY).await, 0);
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    // Never resolved: dropped when the wait ends.
    cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-2",
        publish(),
        in_progress,
        None,
    )
    .await;
    assert_eq!(broker.relay(&mut client, DAY).await, 0);
    assert_eq!(outbox_rows(&client, &fixture).await, 1);
    assert_eq!(broker.relay(&mut client, Duration::ZERO).await, 0);
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    broker.delete().await;
    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture and RabbitMQ"]
async fn waiting_events_do_not_hold_back_those_of_valid_votes() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let broker = Broker::new().await;
    let publish = || election_event(Some("publish"));

    // The older row waits for its vote; the newer one's vote is valid.
    cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        publish(),
        CastVoteStatus::InProgress,
        None,
    )
    .await;
    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-2",
        publish(),
    )
    .await;

    // A run that takes one row takes the one that can be published.
    let published = relay_voter_events(
        &mut client,
        &broker.connection,
        &broker.queue,
        DAY,
        1,
        BUDGET,
    )
    .await
    .unwrap();
    assert_eq!(published, 1);
    assert_eq!(broker.next().await.unwrap().1.voter_id, "voter-2");
    assert_eq!(outbox_rows(&client, &fixture).await, 1);

    broker.delete().await;
    clean(&client, &fixture).await;
}
