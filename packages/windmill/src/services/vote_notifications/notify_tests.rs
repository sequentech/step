// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The decisions and attempts of the notification task, its keys and its
//! settings, against the database and endpoint of [`super::test_fixture`].

use super::backoff::MAX_DELAY;
use super::keys::{secret_name, store, testing, PublicKey};
use super::notify::Notified;
use super::settings::SETTINGS_KEY;
use super::status::Status;
use super::test_fixture::{
    is_backoff, key, one_key, username_of, verified_claims, Fixture, MockEndpoint, DAY,
    RETRY_AFTER_SECS,
};
use super::webhook::SIGNATURE_LIFETIME_SECS;
use crate::services::cast_votes::CastVoteStatus;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use sequent_core::ballot::VotingStatusChannel;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::net::TcpListener;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_notification_is_signed_posted_and_delivered_with_a_stable_id() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let first = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.state(first).await, (Some(Status::Delivered), None));
    // A worker that stopped after sending and before writing the outcome
    // leaves the claim to run out: the voter is decided on again, and the
    // notification is sent again, as the same notification.
    fixture
        .set_state(first, Some(Status::Pending), Some(Utc::now()))
        .await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify("voter-2").await, Notified::Delivered);

    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 3);
    let mut notified = Vec::new();
    for jws in &bodies {
        let header = decode_header(jws).unwrap();
        assert_eq!(header.kid.as_deref(), Some("key-1"));
        assert_eq!(header.typ.as_deref(), Some("JWT"));
        let claims = verified_claims(jws, &fixture.public_keys[0]);
        assert_eq!(claims["iss"], json!("voting"));
        assert_eq!(claims["jti"], claims["notification_id"]);
        assert_eq!(claims["election_event_id"], json!(fixture.event));
        assert_eq!(
            claims["realm"],
            json!(format!("tenant-{}-event-{}", fixture.tenant, fixture.event))
        );
        assert_eq!(
            claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
            SIGNATURE_LIFETIME_SECS
        );
        notified.push((
            claims["voter_id"].as_str().unwrap().to_string(),
            claims["jti"].as_str().unwrap().to_string(),
        ));
    }
    assert_eq!(
        notified,
        [
            (username_of("voter-1"), fixture.notification_id("voter-1")),
            (username_of("voter-1"), fixture.notification_id("voter-1")),
            (username_of("voter-2"), fixture.notification_id("voter-2")),
        ]
    );
    assert_ne!(
        fixture.notification_id("voter-1"),
        fixture.notification_id("voter-2")
    );
    // The time of the vote, not of the attempt.
    let cast_at = fixture.cast_at(first).await;
    let voted_at = verified_claims(&bodies[0], &fixture.public_keys[0])["voted_at"]
        .as_str()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap();
    assert_eq!(voted_at.timestamp_millis(), cast_at.timestamp_millis());
    let head = endpoint.received.lock().unwrap()[0].head.clone();
    assert!(head.starts_with("POST /notifications HTTP/1.1"));
    assert!(head
        .to_lowercase()
        .contains("content-type: application/jose"));
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_voter_is_notified_of_once_when_they_finish() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;

    // One election of two: nothing is due, and the vote carries nothing.
    let partial = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("not_finished")
    );
    assert_eq!(fixture.state(partial).await, (None, None));
    // Another voter's vote in the other election finishes nobody.
    fixture.vote("voter-2", second).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("not_finished")
    );
    assert!(endpoint.bodies().is_empty());

    let finishing = fixture.vote("voter-1", second).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.status(finishing).await, Some(Status::Delivered));
    // A revote in either election: the voter was notified of already.
    for election in [second, fixture.election] {
        let revote = fixture.vote("voter-1", election).await;
        assert_eq!(
            fixture.notify("voter-1").await,
            Notified::Nothing("already_notified")
        );
        assert_eq!(fixture.state(revote).await, (None, None));
    }
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("nothing_pending")
    );
    assert_eq!(endpoint.bodies().len(), 1);

    // Votes whose tasks were lost are decided on together: one notification,
    // at the time of the vote that finished the voter, carried by their
    // newest vote.
    let first = fixture.vote("voter-3", fixture.election).await;
    let last = fixture.vote("voter-3", second).await;
    let revote = fixture.vote("voter-3", fixture.election).await;
    assert_eq!(fixture.notify("voter-3").await, Notified::Delivered);
    assert_eq!(fixture.status(revote).await, Some(Status::Delivered));
    for vote in [first, last] {
        assert_eq!(fixture.state(vote).await, (None, None));
    }
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 2);
    let voted_at = verified_claims(&bodies[1], &fixture.public_keys[0])["voted_at"]
        .as_str()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap();
    assert_eq!(
        voted_at.timestamp_millis(),
        fixture.cast_at(last).await.timestamp_millis()
    );

    // A voter the receiver cannot be told about: their notification fails.
    fixture.vote("voter-4", fixture.election).await;
    let last = fixture.vote("voter-4", second).await;
    assert_eq!(fixture.notify_as("voter-4", None).await, Notified::Failed);
    assert_eq!(fixture.state(last).await, (Some(Status::Failed), None));
    fixture.vote("voter-4", second).await;
    assert_eq!(
        fixture.notify("voter-4").await,
        Notified::Nothing("already_notified")
    );
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_committed_after_a_later_one_still_notifies() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;

    // Two votes cast together: the first one's transaction starts first,
    // but commits after the second.
    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    let early = fixture
        .insert_vote(
            &transaction,
            "voter-1",
            fixture.election,
            CastVoteStatus::Valid,
            VotingStatusChannel::ONLINE,
            None,
        )
        .await;
    let late = fixture.vote("voter-1", second).await;
    // The second one's task sees it alone.
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("not_finished")
    );
    assert_eq!(fixture.state(late).await, (None, None));
    transaction.commit().await.unwrap();
    assert!(fixture.cast_at(early).await < fixture.cast_at(late).await);

    // The first one's task sees both: the second vote finished the voter,
    // and the first carries the notification.
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.status(early).await, Some(Status::Delivered));
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 1);
    let voted_at = verified_claims(&bodies[0], &fixture.public_keys[0])["voted_at"]
        .as_str()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap();
    assert_eq!(
        voted_at.timestamp_millis(),
        fixture.cast_at(late).await.timestamp_millis()
    );
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn decisions_for_one_voter_at_once_send_once() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;
    for round in 0..5 {
        let voter = format!("voter-{round}");
        fixture.vote(&voter, fixture.election).await;
        fixture.vote(&voter, second).await;
        let outcomes = futures::future::join_all((0..4).map(|_| fixture.notify(&voter))).await;
        let delivered = outcomes
            .iter()
            .filter(|outcome| **outcome == Notified::Delivered)
            .count();
        assert_eq!(delivered, 1, "{outcomes:?}");
        for outcome in &outcomes {
            assert!(matches!(
                outcome,
                Notified::Delivered
                    | Notified::Nothing("not_due")
                    | Notified::Nothing("nothing_pending")
            ));
        }
    }
    assert_eq!(endpoint.bodies().len(), 5);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_in_progress_is_waited_for_until_the_window_ends() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), 3600).await;

    let vote = fixture
        .vote_as("voter-1", fixture.election, CastVoteStatus::InProgress)
        .await;
    let before = Utc::now();
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("waiting_for_confirmation")
    );
    let (status, next) = fixture.state(vote).await;
    assert_eq!(status, Some(Status::Pending));
    let next = next.unwrap();
    assert!(next > before && next <= Utc::now() + ChronoDuration::seconds(1));
    // Decided on again before then, it is left as it is.
    let next = Utc::now() + ChronoDuration::seconds(60);
    fixture
        .set_state(vote, Some(Status::Pending), Some(next))
        .await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("waiting_for_confirmation")
    );
    assert_eq!(
        fixture.state(vote).await.1.map(|at| at.timestamp_millis()),
        Some(next.timestamp_millis())
    );
    assert!(endpoint.bodies().is_empty());
    // Once it is confirmed, its next attempt sends the notification.
    fixture.set_status(vote, CastVoteStatus::Valid).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("not_due")
    );
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);

    // One that is never confirmed is given up when its window ends.
    let unconfirmed = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::InProgress)
        .await;
    fixture.age(unconfirmed, 3601.0).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("not_finished")
    );
    assert_eq!(fixture.state(unconfirmed).await, (None, None));
    // A discarded vote finishes nobody, and a voter with no vote has nothing
    // pending.
    let discarded = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::Discarded)
        .await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("not_finished")
    );
    assert_eq!(fixture.state(discarded).await, (None, None));
    assert_eq!(
        fixture.notify("nobody").await,
        Notified::Nothing("nothing_pending")
    );
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn temporary_answers_are_retried_and_a_refusal_is_final() {
    let endpoint = MockEndpoint::start(&[
        (503, ""),
        (429, ""),
        (401, r#"{"code":"bad_signature"}"#),
        (200, r#"{"code":"duplicate_notification"}"#),
        (422, r#"{"code":"unknown_voter"}"#),
    ])
    .await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let vote = fixture.vote("voter-1", fixture.election).await;
    let before = Utc::now();
    let outcome = fixture.notify("voter-1").await;
    assert!(is_backoff(&outcome, Duration::ZERO), "{outcome:?}");
    let (status, next) = fixture.state(vote).await;
    assert_eq!(status, Some(Status::Pending));
    assert!(next.unwrap() >= before + ChronoDuration::seconds(1));
    // Not before its time.
    fixture
        .set_state(
            vote,
            Some(Status::Pending),
            Some(Utc::now() + ChronoDuration::seconds(60)),
        )
        .await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("not_due")
    );
    assert_eq!(endpoint.bodies().len(), 1);
    // A longer delay the endpoint asks for wins over the backoff.
    fixture.come_due(vote).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Retry(Duration::from_secs(RETRY_AFTER_SECS))
    );
    fixture.come_due(vote).await;
    assert!(matches!(
        fixture.notify("voter-1").await,
        Notified::Retry(_)
    ));
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.state(vote).await, (Some(Status::Delivered), None));
    // Every attempt names the same notification.
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 4);
    for jws in &bodies {
        assert_eq!(
            verified_claims(jws, &fixture.public_keys[0])["jti"],
            json!(fixture.notification_id("voter-1"))
        );
    }

    let refused = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify("voter-2").await, Notified::Failed);
    assert_eq!(fixture.state(refused).await, (Some(Status::Failed), None));
    assert_eq!(endpoint.bodies().len(), 5);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn an_unreachable_endpoint_is_retried_until_the_window_ends() {
    // Nothing listens on the port of a listener that was dropped.
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", unused.local_addr().unwrap());
    drop(unused);

    let fixture = Fixture::new(&url, one_key(), 3600).await;
    let vote = fixture.vote("voter-1", fixture.election).await;
    let outcome = fixture.notify("voter-1").await;
    assert!(is_backoff(&outcome, Duration::ZERO), "{outcome:?}");
    // The delay grows with the notification's age, up to the longest.
    fixture.age(vote, 100.0).await;
    fixture.come_due(vote).await;
    let outcome = fixture.notify("voter-1").await;
    assert!(
        is_backoff(&outcome, Duration::from_secs(100)),
        "{outcome:?}"
    );
    // 1100 s old: the longest delay, and the window still has 2500 s.
    fixture.age(vote, 1000.0).await;
    fixture.come_due(vote).await;
    let outcome = fixture.notify("voter-1").await;
    assert!(is_backoff(&outcome, MAX_DELAY), "{outcome:?}");

    // The window is counted from the vote. A retry that would come after it
    // is not made: the attempt is the last. 3300 s old, the window has 300 s
    // left, less than the shortest delay with jitter.
    fixture.age(vote, 2200.0).await;
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Expired);
    assert_eq!(fixture.state(vote).await, (Some(Status::Failed), None));
    // And after the window nothing is sent at all, also for a vote the
    // review finds late.
    let endpoint = MockEndpoint::start(&[]).await;
    fixture
        .change_settings(|settings| settings["webhook"]["endpoint"] = json!(endpoint.url))
        .await;
    fixture.reopen(vote).await;
    fixture.age(vote, 320.0).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Expired);
    assert_eq!(fixture.state(vote).await, (Some(Status::Failed), None));
    assert!(endpoint.bodies().is_empty());

    // With no window, the first decision finds the notification expired.
    let expiring = Fixture::new(&endpoint.url, one_key(), 0).await;
    expiring.vote("voter-2", expiring.election).await;
    assert_eq!(expiring.notify("voter-2").await, Notified::Expired);
    assert!(endpoint.bodies().is_empty());
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_new_key_signs_from_its_active_from() {
    let endpoint = MockEndpoint::start(&[]).await;
    let mut keys = one_key();
    keys.push(key(
        "key-2",
        Utc::now() + ChronoDuration::milliseconds(1500),
    ));
    let fixture = Fixture::new(&endpoint.url, keys, DAY).await;
    // Both public keys can be handed over before the second one signs.
    assert_eq!(fixture.public_keys.len(), 2);

    fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    tokio::time::sleep(Duration::from_millis(1600)).await;
    fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify("voter-2").await, Notified::Delivered);

    let kids: Vec<String> = endpoint
        .bodies()
        .iter()
        .map(|jws| decode_header(jws).unwrap().kid.unwrap())
        .collect();
    assert_eq!(kids, ["key-1", "key-2"]);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn tenants_sign_with_their_own_keys() {
    let endpoints = [
        MockEndpoint::start(&[]).await,
        MockEndpoint::start(&[]).await,
    ];
    // Two tenants with a key of the same name.
    let first = Fixture::new(&endpoints[0].url, one_key(), DAY).await;
    let second = Fixture::new(&endpoints[1].url, one_key(), DAY).await;
    let mut attempts = Vec::new();
    for voter in 0..8 {
        for fixture in [&first, &second] {
            let name = format!("voter-{voter}");
            fixture.vote(&name, fixture.election).await;
            attempts.push(async move { fixture.notify(&name).await });
        }
    }
    // The tasks of both tenants run at once.
    for outcome in futures::future::join_all(attempts).await {
        assert_eq!(outcome, Notified::Delivered);
    }

    let decodes = |jws: &str, key: &PublicKey| {
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&["receiver"]);
        decode::<Value>(
            jws,
            &DecodingKey::from_rsa_pem(key.pem.as_bytes()).unwrap(),
            &validation,
        )
        .is_ok()
    };
    for (endpoint, own, other) in [
        (&endpoints[0], &first, &second),
        (&endpoints[1], &second, &first),
    ] {
        let bodies = endpoint.bodies();
        assert_eq!(bodies.len(), 8);
        for jws in &bodies {
            let claims = verified_claims(jws, &own.public_keys[0]);
            let realm = claims["realm"].as_str().unwrap();
            assert!(realm.contains(&own.tenant.to_string()));
            assert_eq!(claims["election_event_id"], json!(own.event));
            assert!(!decodes(jws, &other.public_keys[0]));
        }
    }
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_election_events_of_a_tenant_share_its_settings_and_keys() {
    let endpoint = MockEndpoint::start(&[]).await;
    let first = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = first.another_event().await;
    for fixture in [&first, &second] {
        fixture.vote("voter-0", fixture.election).await;
        assert_eq!(fixture.notify("voter-0").await, Notified::Delivered);
    }

    // Both go to the tenant's endpoint, signed with its key, each with the
    // election event of its vote.
    let bodies = endpoint.bodies();
    assert_eq!(bodies.len(), 2);
    for (jws, fixture) in bodies.iter().zip([&first, &second]) {
        let claims = verified_claims(jws, &first.public_keys[0]);
        assert_eq!(claims["election_event_id"], json!(fixture.event));
        assert_eq!(claims["jti"], json!(fixture.notification_id("voter-0")));
    }
    // The same voter of another election event is another notification.
    assert_ne!(
        first.notification_id("voter-0"),
        second.notification_id("voter-0")
    );
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_settings_are_read_from_the_tenant() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let enabled = |tenant: Uuid| {
        let fixture = &fixture;
        async move { fixture.is_enabled(&tenant).await }
    };
    assert!(enabled(fixture.tenant).await);
    assert!(fixture.settings(&fixture.tenant).await.unwrap().is_some());
    // A tenant that does not exist has none.
    assert!(!enabled(Uuid::new_v4()).await);
    assert!(fixture.settings(&Uuid::new_v4()).await.unwrap().is_none());

    // The settings can be JSON in a string.
    let tenant_settings = fixture.tenant_settings().await;
    fixture
        .set_tenant_settings(json!({
            SETTINGS_KEY: tenant_settings[SETTINGS_KEY].to_string(),
            "other": "x",
        }))
        .await;
    let read = fixture.settings(&fixture.tenant).await.unwrap().unwrap();
    assert_eq!(read.webhook.audience, "receiver");
    // Settings that cannot be read still enable vote notifications, so that
    // no vote goes without its pending notification while they are being
    // corrected.
    fixture
        .set_tenant_settings(json!({ SETTINGS_KEY: "not json" }))
        .await;
    assert!(enabled(fixture.tenant).await);
    assert!(fixture.settings(&fixture.tenant).await.is_err());
    // Without the key, or without any settings, they are off.
    fixture.set_tenant_settings(json!({"other": "x"})).await;
    assert!(!enabled(fixture.tenant).await);
    fixture
        .client
        .execute(
            "UPDATE sequent_backend.tenant SET settings = NULL WHERE id = $1",
            &[&fixture.tenant],
        )
        .await
        .unwrap();
    assert!(!enabled(fixture.tenant).await);
    assert!(fixture.settings(&fixture.tenant).await.unwrap().is_none());
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_notification_waits_while_its_settings_or_its_key_are_missing() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let vote = fixture.vote("voter-1", fixture.election).await;
    let tenant_settings = fixture.tenant_settings().await;

    // The settings name no key that is in the secrets: nothing can sign.
    fixture
        .change_settings(|settings| settings["keys"][0]["kid"] = json!("key-missing"))
        .await;
    let outcome = fixture.notify("voter-1").await;
    assert!(is_backoff(&outcome, Duration::ZERO), "{outcome:?}");
    // They have no webhook, or cannot be read: every pending vote of the
    // voter waits for the longest delay.
    fixture.set_tenant_settings(tenant_settings.clone()).await;
    fixture
        .change_settings(|settings| {
            settings.as_object_mut().unwrap().remove("webhook");
        })
        .await;
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Retry(MAX_DELAY));
    fixture
        .set_tenant_settings(json!({ SETTINGS_KEY: "{not json" }))
        .await;
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Retry(MAX_DELAY));
    assert_eq!(fixture.status(vote).await, Some(Status::Pending));
    assert!(endpoint.bodies().is_empty());

    // Once the settings are right again, the next attempt delivers it.
    fixture.set_tenant_settings(tenant_settings).await;
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(endpoint.bodies().len(), 1);

    // A tenant whose settings were removed has no notifications.
    let later = fixture.vote("voter-2", fixture.election).await;
    fixture.set_tenant_settings(json!({})).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("no_settings")
    );
    assert_eq!(fixture.state(later).await, (None, None));
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_key_that_cannot_be_read_does_not_stop_the_others() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    // Entries of keys that are not in the secrets: the next key, added
    // before it is imported, and one that would already sign.
    fixture
        .change_settings(|settings| {
            let keys = settings["keys"].as_array_mut().unwrap();
            for (kid, active_from) in [
                ("key-next", Utc::now() + ChronoDuration::days(1)),
                ("key-missing", Utc::now() - ChronoDuration::minutes(1)),
            ] {
                keys.push(json!(key(kid, active_from)));
            }
        })
        .await;
    fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    let kids: Vec<String> = endpoint
        .bodies()
        .iter()
        .map(|jws| decode_header(jws).unwrap().kid.unwrap())
        .collect();
    assert_eq!(kids, ["key-1"]);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_key_is_stored_encrypted_and_never_replaced() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let stored: Vec<u8> = fixture
        .client
        .query_one(
            "SELECT value FROM sequent_backend.secret WHERE key = $1",
            &[&secret_name(&fixture.tenant, "key-1")],
        )
        .await
        .unwrap()
        .get(0);
    let marker = b"PRIVATE KEY";
    assert!(!stored.windows(marker.len()).any(|window| window == marker));

    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    let key = &one_key()[0];
    assert!(store(
        &transaction,
        &fixture.tenant,
        key,
        &testing::private_key(key.alg)
    )
    .await
    .is_err());
}
