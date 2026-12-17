// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The attempts of the notification task, its keys and its settings, against
//! the database and endpoint of [`super::test_fixture`].

use super::backoff::MAX_DELAY;
use super::keys::{secret_name, store, testing, PublicKey};
use super::marker::{Marker, Status};
use super::notify::{http_client, notify_vote, Notified, DISABLED};
use super::settings::SETTINGS_KEY;
use super::test_fixture::{
    is_backoff, key, one_key, username_of, verified_claims, Fixture, MockEndpoint, DAY,
    RETRY_AFTER_SECS,
};
use super::webhook::SIGNATURE_LIFETIME_SECS;
use crate::services::cast_votes::CastVoteStatus;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use sequent_core::types::vote_notification::{
    VoteNotificationPolicy, VoteNotificationRevotePolicy,
};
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
    assert_eq!(fixture.notify(first, "voter-1").await, Notified::Delivered);
    // The same task run again after a worker stopped before writing its
    // outcome: sent again, as the same notification.
    fixture.reopen(first).await;
    assert_eq!(fixture.notify(first, "voter-1").await, Notified::Delivered);
    let second = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify(second, "voter-2").await, Notified::Delivered);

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
    let cast_at: DateTime<Utc> = fixture
        .client
        .query_one(
            "SELECT created_at FROM sequent_backend.cast_vote WHERE id = $1",
            &[&first],
        )
        .await
        .unwrap()
        .get(0);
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
async fn a_voter_is_notified_of_by_the_vote_that_finishes_and_not_by_a_revote() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;

    // One election of two: nothing is due, and nothing is sent.
    let partial = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(
        fixture.notify(partial, "voter-1").await,
        Notified::Nothing("no_notification")
    );
    // Another voter's vote in the other election finishes nobody.
    let other = fixture.vote("voter-2", second).await;
    assert_eq!(
        fixture.notify(other, "voter-2").await,
        Notified::Nothing("no_notification")
    );
    assert!(endpoint.bodies().is_empty());

    let finishing = fixture.vote("voter-1", second).await;
    assert_eq!(
        fixture.notify(finishing, "voter-1").await,
        Notified::Delivered
    );
    // A revote in either election finds the notification already due.
    for election in [second, fixture.election] {
        let revote = fixture.vote("voter-1", election).await;
        assert_eq!(
            fixture.notify(revote, "voter-1").await,
            Notified::Nothing("duplicate")
        );
    }
    assert_eq!(endpoint.bodies().len(), 1);

    // Votes whose tasks were lost are all sent late, in any order: only the
    // one that finished the voter notifies.
    let first = fixture.vote("voter-3", fixture.election).await;
    let last = fixture.vote("voter-3", second).await;
    let revote = fixture.vote("voter-3", fixture.election).await;
    for vote in [revote, first] {
        assert_eq!(
            fixture.notify(vote, "voter-3").await,
            Notified::Nothing("duplicate")
        );
    }
    assert_eq!(fixture.notify(last, "voter-3").await, Notified::Delivered);
    assert_eq!(endpoint.bodies().len(), 2);

    // The finishing vote's task ran before an earlier vote was committed
    // and gave nothing: the earlier vote notifies in its place.
    let early = fixture.vote("voter-5", fixture.election).await;
    let late = fixture.vote("voter-5", second).await;
    fixture
        .set_marker(
            late,
            Some(&Marker::pending(None).settled(Status::NotDue, Some("no_notification"))),
        )
        .await;
    assert_eq!(fixture.notify(early, "voter-5").await, Notified::Delivered);
    assert_eq!(endpoint.bodies().len(), 3);

    // A voter the receiver cannot be told about is refused.
    let http = http_client().unwrap();
    let finishing = fixture.vote("voter-4", fixture.election).await;
    let last = fixture.vote("voter-4", second).await;
    for vote in [finishing, last] {
        let mut cast = fixture.cast(vote, "voter-4").await;
        cast.username = None;
        assert_eq!(
            notify_vote(&fixture.pool, &http, &cast).await,
            Notified::Nothing("refused")
        );
    }
    assert_eq!(endpoint.bodies().len(), 3);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_in_progress_is_waited_for_until_the_window_ends() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), 3600).await;

    let vote = fixture
        .vote_as("voter-1", fixture.election, CastVoteStatus::InProgress)
        .await;
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 1));
    fixture.set_attempts(vote, 3).await;
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 4));
    assert!(endpoint.bodies().is_empty());
    // Once it is confirmed, the next attempt sends its notification.
    fixture.set_status(vote, CastVoteStatus::Valid).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);

    // One that is never confirmed is given up when its window ends.
    let unconfirmed = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::InProgress)
        .await;
    fixture.age(unconfirmed, 3601.0).await;
    assert_eq!(
        fixture.notify(unconfirmed, "voter-2").await,
        Notified::Expired
    );
    // A discarded vote, and one that is not there, have no notification.
    let discarded = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::Discarded)
        .await;
    assert_eq!(
        fixture.notify(discarded, "voter-2").await,
        Notified::Nothing("vote_not_valid")
    );
    assert_eq!(
        fixture.notify(Uuid::new_v4(), "voter-2").await,
        Notified::Nothing("no_vote")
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
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 1));
    // The delay the endpoint asks for replaces the backoff.
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Retry(Duration::from_secs(RETRY_AFTER_SECS))
    );
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 3));
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);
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
    assert_eq!(fixture.notify(refused, "voter-2").await, Notified::Failed);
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
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 1));
    // The longest wait between two attempts.
    fixture.set_attempts(vote, 29).await;
    assert!(is_backoff(&fixture.notify(vote, "voter-1").await, 30));
    let Notified::Retry(longest) = fixture.notify(vote, "voter-1").await else {
        panic!("not retried");
    };
    assert!(longest <= MAX_DELAY);

    // The window is counted from the vote. A retry that would come after it
    // is not made: the attempt is the last.
    fixture.age(vote, 3590.0).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Expired);
    // And after the window nothing is sent at all, also for a vote the
    // review sends late.
    let endpoint = MockEndpoint::start(&[]).await;
    fixture
        .change_settings(|settings| settings["webhook"]["endpoint"] = json!(endpoint.url))
        .await;
    fixture.reopen(vote).await;
    fixture.age(vote, 20.0).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Expired);
    assert!(endpoint.bodies().is_empty());

    // With no window, the first attempt finds the notification expired.
    let expiring = Fixture::new(&endpoint.url, one_key(), 0).await;
    let vote = expiring.vote("voter-2", expiring.election).await;
    assert_eq!(expiring.notify(vote, "voter-2").await, Notified::Expired);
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

    let vote = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let vote = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify(vote, "voter-2").await, Notified::Delivered);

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
            let vote = fixture.vote(&name, fixture.election).await;
            attempts.push(async move { fixture.notify(vote, &name).await });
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
        let vote = fixture.vote("voter-0", fixture.election).await;
        assert_eq!(fixture.notify(vote, "voter-0").await, Notified::Delivered);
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
    // Settings that cannot be read in full still enable vote notifications
    // when their policy can, so that no vote goes without its marker while
    // they are being corrected.
    fixture
        .set_tenant_settings(json!({ SETTINGS_KEY: {"policy": "enabled", "extra": 1} }))
        .await;
    assert!(enabled(fixture.tenant).await);
    assert!(fixture.settings(&fixture.tenant).await.is_err());
    // Without a policy that can be read, they are off.
    fixture
        .set_tenant_settings(json!({ SETTINGS_KEY: "not json" }))
        .await;
    assert!(!enabled(fixture.tenant).await);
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

    // The settings name a key that is not in the secrets.
    fixture
        .change_settings(|settings| settings["keys"][0]["kid"] = json!("key-missing"))
        .await;
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Retry(MAX_DELAY)
    );
    // They have no webhook.
    fixture.set_tenant_settings(tenant_settings.clone()).await;
    fixture
        .change_settings(|settings| {
            settings.as_object_mut().unwrap().remove("webhook");
        })
        .await;
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Retry(MAX_DELAY)
    );
    // They cannot be read.
    fixture
        .set_tenant_settings(json!({ SETTINGS_KEY: "{not json" }))
        .await;
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Retry(MAX_DELAY)
    );
    assert!(endpoint.bodies().is_empty());

    // Once the settings are right again, the next attempt delivers it.
    fixture.set_tenant_settings(tenant_settings).await;
    assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);
    assert_eq!(endpoint.bodies().len(), 1);

    // A tenant whose settings were removed has no notifications.
    let later = fixture.vote("voter-2", fixture.election).await;
    fixture.set_tenant_settings(json!({})).await;
    assert_eq!(
        fixture.notify(later, "voter-2").await,
        Notified::Nothing("no_settings")
    );
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_is_not_notified_of_once_notifications_are_turned_off() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    // The election event turns them off after the vote was cast.
    let vote = fixture.vote("voter-1", fixture.election).await;
    fixture
        .set_event_policy(VoteNotificationPolicy::Disabled)
        .await;
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Nothing(DISABLED)
    );
    let marker = fixture.marker(vote).await.unwrap();
    assert_eq!(marker.status, Status::NotDue);
    assert_eq!(marker.reason.as_deref(), Some(DISABLED));
    // Turning them on again does not send it.
    fixture
        .set_event_policy(VoteNotificationPolicy::AllBallotsCast)
        .await;
    assert_eq!(
        fixture.notify(vote, "voter-1").await,
        Notified::Nothing("settled")
    );

    // The tenant turns them off: no election event of it notifies, and the
    // rest of its settings are kept.
    let later = fixture.vote("voter-2", fixture.election).await;
    fixture
        .change_settings(|settings| settings["policy"] = json!("disabled"))
        .await;
    assert!(!fixture.is_enabled(&fixture.tenant).await);
    assert_eq!(
        fixture.notify(later, "voter-2").await,
        Notified::Nothing(DISABLED)
    );
    let kept = fixture.settings(&fixture.tenant).await.unwrap().unwrap();
    assert_eq!(kept.keys.len(), 1);
    // So does a tenant whose settings have no policy.
    let last = fixture.vote("voter-3", fixture.election).await;
    fixture
        .change_settings(|settings| {
            settings.as_object_mut().unwrap().remove("policy");
        })
        .await;
    assert_eq!(
        fixture.notify(last, "voter-3").await,
        Notified::Nothing(DISABLED)
    );
    assert!(endpoint.bodies().is_empty());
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

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn each_election_is_notified_of_on_its_own_when_the_event_says_so() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;
    fixture
        .set_event_policy(VoteNotificationPolicy::EachElection)
        .await;

    // The first ballot notifies with a ballot still left to cast, and the
    // second gives a notification of its own.
    for election in [fixture.election, second] {
        let vote = fixture.vote("voter-1", election).await;
        assert_eq!(fixture.notify(vote, "voter-1").await, Notified::Delivered);
    }
    // A revote in an election already notified of gives nothing.
    let revote = fixture.vote("voter-1", second).await;
    assert_eq!(
        fixture.notify(revote, "voter-1").await,
        Notified::Nothing("duplicate")
    );

    let claims: Vec<Value> = endpoint
        .bodies()
        .iter()
        .map(|jws| verified_claims(jws, &fixture.public_keys[0]))
        .collect();
    assert_eq!(claims.len(), 2);
    for (claims, election) in claims.iter().zip([fixture.election, second]) {
        assert_eq!(claims["election_id"], json!(election));
        assert_eq!(
            claims["jti"],
            json!(fixture.election_notification_id("voter-1", Some(election), None))
        );
        assert_eq!(claims["jti"], claims["notification_id"]);
    }
    assert_ne!(claims[0]["jti"], claims[1]["jti"]);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_revote_is_notified_of_when_the_event_notifies_of_every_vote() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture
        .set_event_policies(
            VoteNotificationPolicy::AllBallotsCast,
            VoteNotificationRevotePolicy::EveryVote,
        )
        .await;
    let first = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify(first, "voter-1").await, Notified::Delivered);
    let revote = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify(revote, "voter-1").await, Notified::Delivered);
    // The task of the revote run again sends the same notification.
    fixture.reopen(revote).await;
    assert_eq!(fixture.notify(revote, "voter-1").await, Notified::Delivered);

    let ids: Vec<Value> = endpoint
        .bodies()
        .iter()
        .map(|jws| verified_claims(jws, &fixture.public_keys[0])["jti"].clone())
        .collect();
    let again = json!(fixture.election_notification_id("voter-1", None, Some(revote)));
    assert_eq!(
        ids,
        [
            json!(fixture.notification_id("voter-1")),
            again.clone(),
            again
        ]
    );

    // With each election notified of on its own, the revote names it too.
    fixture
        .set_event_policies(
            VoteNotificationPolicy::EachElection,
            VoteNotificationRevotePolicy::EveryVote,
        )
        .await;
    let later = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify(later, "voter-1").await, Notified::Delivered);
    let bodies = endpoint.bodies();
    let claims = verified_claims(bodies.last().unwrap(), &fixture.public_keys[0]);
    assert_eq!(claims["election_id"], json!(fixture.election));
    assert_eq!(
        claims["jti"],
        json!(fixture.election_notification_id("voter-1", Some(fixture.election), Some(later)))
    );
}
