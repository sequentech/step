// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Voter events of accepted votes, and the notifications the relay stores
//! for them, against a real PostgreSQL with synthetic data only. Run with
//! `CAST_VOTE_TEST_DATABASE_URL=… cargo test -p windmill --lib
//! services::insert_cast_vote::voter_event_tests -- --include-ignored
//! --test-threads=1`.

use super::tests::database::electoral_log_outbox::{open_election, remove};
use super::tests::database::{test_client, ElectionFixture};
use super::*;
use crate::services::vote_notifications::settings::ANNOTATION;
use crate::services::vote_notifications::tests::{load_example_plugin, EXAMPLE_PLUGIN};
use crate::services::voter_event_outbox::{relay_voter_events, VoterEvent};
use deadpool_postgres::Client as DbClient;
use serde_json::json;
use std::time::Duration;
use uuid::Uuid;

const DAY: Duration = Duration::from_secs(86_400);
const SETTINGS: &str = r#"{"plugin": "vote-notification-example", "config":
    {"endpoint": "https://receiver.invalid/v1", "issuer": "voting", "audience": "receiver"}}"#;

/// An election event as the cast vote path reads it, with or without the
/// vote notification annotation.
fn election_event(notifies: bool) -> ElectionEvent {
    serde_json::from_value(json!({
        "id": "event",
        "tenant_id": "tenant",
        "encryption_protocol": "protocol",
        "is_archived": false,
        "annotations": notifies.then(|| json!({ ANNOTATION: SETTINGS })),
    }))
    .unwrap()
}

/// Stores the fixture's election event with `settings` in its annotation,
/// for the relay to read.
async fn configure(client: &DbClient, fixture: &ElectionFixture, settings: &str) {
    client
        .execute(
            "INSERT INTO sequent_backend.election_event \
             (id, tenant_id, encryption_protocol, annotations) \
             VALUES ($1, $2, 'synthetic', $3) \
             ON CONFLICT (id) DO UPDATE SET annotations = EXCLUDED.annotations",
            &[
                &fixture.event,
                &fixture.tenant,
                &json!({ ANNOTATION: settings }),
            ],
        )
        .await
        .unwrap();
}

/// The voters with a notification stored for the fixture's election event.
async fn notified(client: &DbClient, fixture: &ElectionFixture) -> Vec<String> {
    client
        .query(
            "SELECT key FROM sequent_backend.notification_outbox \
             WHERE plugin = $1 AND election_event_id = $2 ORDER BY key",
            &[&EXAMPLE_PLUGIN, &fixture.event],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

async fn relay(client: &mut DbClient, max_wait: Duration) -> Vec<VoterEvent> {
    load_example_plugin().await;
    relay_voter_events(client, max_wait, 500).await.unwrap()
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
    cast_with(
        client,
        fixture,
        election,
        voter,
        election_event,
        status,
        ballot_id,
        None,
    )
    .await
}

/// As [`cast_as`], in a session authorized for `authorized` elections.
#[allow(clippy::too_many_arguments)]
async fn cast_with(
    client: &mut DbClient,
    fixture: &ElectionFixture,
    election: Uuid,
    voter: &str,
    election_event: ElectionEvent,
    status: CastVoteStatus,
    ballot_id: Option<&str>,
    authorized: Option<&[String]>,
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
            authorized_election_ids: authorized,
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

/// Sets the contests of the ballot styles of `election`, each acclaimed or
/// not.
async fn set_contests(
    client: &DbClient,
    fixture: &ElectionFixture,
    election: Uuid,
    acclaimed: &[bool],
) {
    let contests: Vec<_> = acclaimed
        .iter()
        .enumerate()
        .map(|(index, is_acclaimed)| json!({"id": format!("contest-{index}"), "is_acclaimed": is_acclaimed}))
        .collect();
    client
        .execute(
            "UPDATE sequent_backend.ballot_style SET ballot_eml = $3 \
             WHERE election_event_id = $1 AND election_id = $2",
            &[
                &fixture.event,
                &election,
                &json!({"contests": contests}).to_string(),
            ],
        )
        .await
        .unwrap();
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
        "notification_outbox",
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
    client
        .execute(
            "DELETE FROM sequent_backend.election_event WHERE id = $1",
            &[&fixture.event],
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_vote_stores_its_voter_event_only_when_the_event_has_notifications() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;

    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        election_event(false),
    )
    .await;
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-3",
        election_event(true),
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
#[ignore = "requires the disposable database fixture"]
async fn a_voter_is_notified_once_every_election_published_for_the_area_has_a_vote() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    configure(&client, &fixture, SETTINGS).await;
    let notifies = || election_event(true);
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

    cast(&mut client, &fixture, first, "voter-1", notifies()).await;
    let events = relay(&mut client, DAY).await;
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert!(!event.all_ballots_cast);
    assert_eq!(event.election_id, first);
    assert_eq!(event.tenant_id, fixture.tenant);
    assert_eq!(event.election_event_id, fixture.event);
    assert_eq!(event.voter_id, "voter-1");
    assert_eq!(event.username.as_deref(), Some("username-of-voter-1"));
    assert!(!serde_json::to_string(event)
        .unwrap()
        .contains(&fixture.area.to_string()));

    // Another voter's vote in the second election completes nobody.
    cast(&mut client, &fixture, second, "voter-2", notifies()).await;
    assert!(!relay(&mut client, DAY).await[0].all_ballots_cast);
    assert!(notified(&client, &fixture).await.is_empty());

    cast(&mut client, &fixture, second, "voter-1", notifies()).await;
    let events = relay(&mut client, DAY).await;
    assert_eq!(events.len(), 1);
    assert!(events[0].all_ballots_cast);
    assert_eq!(events[0].election_id, second);
    assert_eq!(notified(&client, &fixture).await, ["voter-1"]);
    let stored: serde_json::Value = client
        .query_one(
            "SELECT event FROM sequent_backend.notification_outbox WHERE election_event_id = $1",
            &[&fixture.event],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(stored, serde_json::to_value(&events[0]).unwrap());

    // Resolved events left the outbox and each was resolved once.
    assert_eq!(outbox_rows(&client, &fixture).await, 0);
    assert!(relay(&mut client, DAY).await.is_empty());

    // A revote completes the voter again and stores no second notification.
    client
        .execute(
            "UPDATE sequent_backend.election SET num_allowed_revotes = 2 WHERE id = $1",
            &[&second],
        )
        .await
        .unwrap();
    cast(&mut client, &fixture, second, "voter-1", notifies()).await;
    assert!(relay(&mut client, DAY).await[0].all_ballots_cast);
    assert_eq!(notified(&client, &fixture).await, ["voter-1"]);

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_voter_authorized_for_some_elections_is_notified_once_those_have_a_vote() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    configure(&client, &fixture, SETTINGS).await;
    let notifies = || election_event(true);
    let first = fixture.election;
    let second = add_election(&client, &fixture).await;
    publish_styles(
        &client,
        &fixture,
        true,
        &[(first, fixture.area), (second, fixture.area)],
    )
    .await;
    // The session of the first voter is authorized for one of the area's two
    // elections, and for one that is not of the area; the IDs are compared
    // as IDs, whatever their case.
    let authorized = [first.to_string().to_uppercase(), Uuid::new_v4().to_string()];
    cast_with(
        &mut client,
        &fixture,
        first,
        "scoped",
        notifies(),
        CastVoteStatus::Valid,
        None,
        Some(&authorized),
    )
    .await;
    // A voter of the same area whose session is authorized for both, and one
    // whose authorized elections are not known, still have one to vote in.
    let both = [first.to_string(), second.to_string()];
    cast_with(
        &mut client,
        &fixture,
        first,
        "authorized-for-both",
        notifies(),
        CastVoteStatus::Valid,
        None,
        Some(&both),
    )
    .await;
    cast(&mut client, &fixture, first, "not-known", notifies()).await;
    let finished: Vec<(String, bool)> = relay(&mut client, DAY)
        .await
        .into_iter()
        .map(|event| (event.voter_id, event.all_ballots_cast))
        .collect();
    assert_eq!(
        finished,
        [
            ("scoped".to_string(), true),
            ("authorized-for-both".to_string(), false),
            ("not-known".to_string(), false),
        ]
    );
    assert_eq!(notified(&client, &fixture).await, ["scoped"]);

    // A session authorized for none of the area's elections finishes nothing.
    let none = [Uuid::new_v4().to_string()];
    cast_with(
        &mut client,
        &fixture,
        second,
        "authorized-for-none",
        notifies(),
        CastVoteStatus::Valid,
        None,
        Some(&none),
    )
    .await;
    assert!(!relay(&mut client, DAY).await[0].all_ballots_cast);

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn an_election_whose_contests_are_all_acclaimed_needs_no_vote() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    configure(&client, &fixture, SETTINGS).await;
    let notifies = || election_event(true);
    let voted = fixture.election;
    let acclaimed = add_election(&client, &fixture).await;
    let partly = add_election(&client, &fixture).await;
    publish_styles(
        &client,
        &fixture,
        true,
        &[
            (voted, fixture.area),
            (acclaimed, fixture.area),
            (partly, fixture.area),
        ],
    )
    .await;
    set_contests(&client, &fixture, voted, &[false, false]).await;
    set_contests(&client, &fixture, acclaimed, &[true, true]).await;
    set_contests(&client, &fixture, partly, &[true, false]).await;

    // The election with one contest left to vote on still needs its vote.
    cast(&mut client, &fixture, voted, "voter-1", notifies()).await;
    assert!(!relay(&mut client, DAY).await[0].all_ballots_cast);
    assert!(notified(&client, &fixture).await.is_empty());

    // The fully acclaimed one never has a vote, and is not waited for.
    cast(&mut client, &fixture, partly, "voter-1", notifies()).await;
    let events = relay(&mut client, DAY).await;
    assert!(events[0].all_ballots_cast);
    assert_eq!(events[0].election_id, partly);
    assert_eq!(notified(&client, &fixture).await, ["voter-1"]);

    // An election with no contests, or with a ballot style that cannot be
    // read, is waited for: neither says there is no ballot.
    let empty = add_election(&client, &fixture).await;
    publish_styles(&client, &fixture, true, &[(empty, fixture.area)]).await;
    set_contests(&client, &fixture, empty, &[]).await;
    cast(&mut client, &fixture, voted, "voter-2", notifies()).await;
    cast(&mut client, &fixture, partly, "voter-2", notifies()).await;
    assert!(relay(&mut client, DAY)
        .await
        .iter()
        .all(|event| !event.all_ballots_cast));

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn events_wait_for_settings_or_a_plugin_that_cannot_be_read_and_leave_when_there_are_none() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    publish_styles(&client, &fixture, true, &[(fixture.election, fixture.area)]).await;
    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        election_event(true),
    )
    .await;

    configure(&client, &fixture, "not the settings").await;
    assert!(relay(&mut client, DAY).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 1);

    // Nor is an event lost while the plugin of the settings is not loaded.
    configure(
        &client,
        &fixture,
        &SETTINGS.replace(EXAMPLE_PLUGIN, "plugin-not-loaded"),
    )
    .await;
    assert!(relay(&mut client, DAY).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 1);

    configure(&client, &fixture, SETTINGS).await;
    assert_eq!(relay(&mut client, DAY).await.len(), 1);
    assert_eq!(notified(&client, &fixture).await, ["voter-1"]);

    // With the annotation gone, an event left in the outbox notifies nobody.
    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-2",
        election_event(true),
    )
    .await;
    client
        .execute(
            "UPDATE sequent_backend.election_event SET annotations = NULL WHERE id = $1",
            &[&fixture.event],
        )
        .await
        .unwrap();
    assert_eq!(relay(&mut client, DAY).await.len(), 1);
    assert_eq!(outbox_rows(&client, &fixture).await, 0);
    assert_eq!(notified(&client, &fixture).await, ["voter-1"]);

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_revote_in_progress_is_resolved_once_valid_with_its_own_time() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let notifies = || election_event(true);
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
        notifies(),
    )
    .await;
    let first_cast_at = relay(&mut client, DAY).await[0].cast_at;

    // The revote is not valid yet: its event waits, and the first vote's
    // time does not stand in for it.
    let revote = cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        notifies(),
        CastVoteStatus::InProgress,
        None,
    )
    .await;
    assert!(relay(&mut client, DAY).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 1);

    let revote_cast_at = resolve(&client, &revote, CastVoteStatus::Valid).await;
    let resolved = relay(&mut client, DAY).await[0].cast_at;
    assert_eq!(resolved, revote_cast_at);
    assert_ne!(resolved, first_cast_at);
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn the_same_ballot_cast_again_waits_for_its_own_vote() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let notifies = || election_event(true);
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
        notifies(),
        CastVoteStatus::Valid,
        Some(ballot),
    )
    .await;
    assert_eq!(relay(&mut client, DAY).await.len(), 1);

    // The same ballot again, in progress: the valid vote with that ballot ID
    // does not resolve the second vote's event.
    let again = cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        notifies(),
        CastVoteStatus::InProgress,
        Some(ballot),
    )
    .await;
    assert!(relay(&mut client, DAY).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 1);

    resolve(&client, &again, CastVoteStatus::Discarded).await;
    assert!(relay(&mut client, DAY).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn a_vote_that_does_not_become_valid_has_no_event() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let notifies = || election_event(true);
    let in_progress = CastVoteStatus::InProgress;

    // Discarded: dropped at once.
    let discarded = cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        notifies(),
        in_progress,
        None,
    )
    .await;
    assert!(relay(&mut client, DAY).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 1);
    resolve(&client, &discarded, CastVoteStatus::Discarded).await;
    assert!(relay(&mut client, DAY).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    // Never resolved: dropped when the wait ends.
    cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-2",
        notifies(),
        in_progress,
        None,
    )
    .await;
    assert!(relay(&mut client, DAY).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 1);
    assert!(relay(&mut client, Duration::ZERO).await.is_empty());
    assert_eq!(outbox_rows(&client, &fixture).await, 0);

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn waiting_events_do_not_hold_back_those_of_valid_votes() {
    let mut client = test_client().await;
    let fixture = open_election(&mut client).await;
    let notifies = || election_event(true);

    // The older row waits for its vote; the newer one's vote is valid.
    cast_as(
        &mut client,
        &fixture,
        fixture.election,
        "voter-1",
        notifies(),
        CastVoteStatus::InProgress,
        None,
    )
    .await;
    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-2",
        notifies(),
    )
    .await;

    // A run that takes one row takes the one that can be resolved.
    let events = relay_voter_events(&mut client, DAY, 1).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].voter_id, "voter-2");
    assert_eq!(outbox_rows(&client, &fixture).await, 1);

    clean(&client, &fixture).await;
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn an_election_event_that_waits_does_not_hold_back_another() {
    let mut client = test_client().await;
    let notifies = || election_event(true);

    // The older rows are of an election event whose plugin is not loaded,
    // and there are more of them than a batch takes.
    let waiting = open_election(&mut client).await;
    configure(
        &client,
        &waiting,
        &SETTINGS.replace(EXAMPLE_PLUGIN, "plugin-not-loaded"),
    )
    .await;
    for voter in ["voter-1", "voter-2", "voter-3", "voter-4", "voter-5"] {
        cast(&mut client, &waiting, waiting.election, voter, notifies()).await;
    }
    let fixture = open_election(&mut client).await;
    configure(&client, &fixture, SETTINGS).await;
    publish_styles(&client, &fixture, true, &[(fixture.election, fixture.area)]).await;
    cast(
        &mut client,
        &fixture,
        fixture.election,
        "voter-6",
        notifies(),
    )
    .await;

    load_example_plugin().await;
    let events = relay_voter_events(&mut client, DAY, 2).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].voter_id, "voter-6");
    assert_eq!(notified(&client, &fixture).await, ["voter-6"]);
    assert_eq!(outbox_rows(&client, &fixture).await, 0);
    // Nothing of the other election event is lost.
    assert_eq!(outbox_rows(&client, &waiting).await, 5);

    clean(&client, &waiting).await;
    clean(&client, &fixture).await;
}
