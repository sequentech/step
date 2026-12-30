// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The decisions and attempts of the notification task, its keys and its
//! settings, against the database and endpoint of [`super::test_fixture`].

use super::backoff::MAX_DELAY;
use super::keys::{secret_name, store, testing, PublicKey};
use super::notify::{http_client, lock_voter, send, Notified};
use super::settings::SETTINGS_KEY;
use super::slots::{with_connection, Slots, CONNECTIONS, FAILURE_LIMIT, USERNAME_TIMEOUT};
use super::status::{State, Status, CLAIM};
use super::test_fixture::{
    is_backoff, key, one_key, silent_database, username_of, verified_claims, Fixture, MockEndpoint,
    DAY, RETRY_AFTER_SECS,
};
use super::webhook::{classify, Outcome, SIGNATURE_LIFETIME_SECS};
use crate::postgres::cast_vote::set_vote_notification_state;
use crate::services::cast_votes::CastVoteStatus;
use crate::services::database::test_database_pool;
use crate::tasks::vote_notifications::notify_in_slot;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use futures::future::join_all;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use sequent_core::ballot::VotingStatusChannel;
use sequent_core::types::vote_notification::{
    VoteNotificationPolicy, VoteNotificationRevotePolicy,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::{pause, resume, sleep, timeout};
use uuid::Uuid;

impl Fixture {
    /// The claims of every request `endpoint` got, in the order it got them.
    fn claims(&self, endpoint: &MockEndpoint) -> Vec<Value> {
        endpoint
            .bodies()
            .iter()
            .map(|jws| verified_claims(jws, &self.public_keys[0]))
            .collect()
    }

    /// Whether `claims` report the time `vote` was cast.
    async fn reports_the_time_of(&self, claims: &Value, vote: Uuid) -> bool {
        let voted_at: DateTime<Utc> = claims["voted_at"].as_str().unwrap().parse().unwrap();
        voted_at.timestamp_millis() == self.cast_at(vote).await.timestamp_millis()
    }

    /// Casts the `n`th of many votes at once: it is committed some time
    /// after it is inserted, so later votes can be committed before it, and
    /// then its task runs. One task in four is lost.
    async fn cast_among_others(&self, voter: &str, election: Uuid, n: u64) {
        sleep(Duration::from_millis(n * 7 % 40)).await;
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        self.insert_vote(
            &transaction,
            voter,
            election,
            CastVoteStatus::Valid,
            VotingStatusChannel::ONLINE,
            None,
        )
        .await;
        sleep(Duration::from_millis(n * 13 % 40)).await;
        transaction.commit().await.unwrap();
        drop(client);
        if n % 4 != 0 {
            self.notify(voter).await;
        }
    }

    /// Brings the pending votes to their next attempt and decides on their
    /// voters, once for each vote and all at the same time, until no vote is
    /// pending.
    async fn review_until_settled(&self) {
        for _ in 0..20 {
            let voters: Vec<String> = self
                .client
                .query(
                    "UPDATE sequent_backend.cast_vote \
                     SET notification_next_attempt_at = now() - interval '1 second' \
                     WHERE election_event_id = $1 AND notification_status = 'pending' \
                     RETURNING voter_id_string",
                    &[&self.event],
                )
                .await
                .unwrap()
                .iter()
                .map(|row| row.get(0))
                .collect();
            if voters.is_empty() {
                return;
            }
            join_all(voters.iter().map(|voter| self.notify(voter))).await;
        }
        panic!("Some votes are still pending");
    }
}

fn not_due() -> State {
    State::settled(Status::NotDue, None)
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_notification_is_signed_posted_and_delivered_with_a_stable_id() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let first = fixture.vote("voter-1", fixture.election).await;
    let id = Some(fixture.notification_id("voter-1"));
    let delivered = State::settled(Status::Delivered, id);
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.state(first).await, delivered);
    // A worker that stopped after sending and before writing the outcome
    // leaves the claim to run out: the voter is decided on again, and the
    // notification is sent again, as the same notification.
    fixture
        .set_state(first, &State::pending(id, Utc::now()))
        .await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.state(first).await, delivered);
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
            claims["jti"].as_str().unwrap().parse::<Uuid>().unwrap(),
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
    let claims = fixture.claims(&endpoint);
    assert!(fixture.reports_the_time_of(&claims[0], first).await);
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

    // One election of two: the vote carries no notification.
    let partial = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("no_notification")
    );
    assert_eq!(fixture.state(partial).await, not_due());
    // Another voter's vote in the other election finishes nobody.
    fixture.vote("voter-2", second).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("no_notification")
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
        assert_eq!(fixture.state(revote).await, not_due());
    }
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("nothing_pending")
    );
    assert_eq!(endpoint.bodies().len(), 1);

    // Votes whose tasks were lost are decided on together: one notification,
    // of the vote that finished the voter.
    let first = fixture.vote("voter-3", fixture.election).await;
    let last = fixture.vote("voter-3", second).await;
    let revote = fixture.vote("voter-3", fixture.election).await;
    assert_eq!(fixture.notify("voter-3").await, Notified::Delivered);
    assert_eq!(fixture.status(last).await, Some(Status::Delivered));
    for vote in [first, revote] {
        assert_eq!(fixture.state(vote).await, not_due());
    }
    let claims = fixture.claims(&endpoint);
    assert_eq!(claims.len(), 2);
    assert!(fixture.reports_the_time_of(&claims[1], last).await);

    // A voter the receiver cannot be told about: their notification fails.
    fixture.vote("voter-4", fixture.election).await;
    let last = fixture.vote("voter-4", second).await;
    assert_eq!(fixture.notify_as("voter-4", None).await, Notified::Failed);
    assert_eq!(
        fixture.state(last).await,
        State::settled(Status::Failed, Some(fixture.notification_id("voter-4")))
    );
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
        Notified::Nothing("no_notification")
    );
    assert_eq!(fixture.state(late).await, not_due());
    transaction.commit().await.unwrap();
    assert!(fixture.cast_at(early).await < fixture.cast_at(late).await);

    // The first one's task sees both: the second vote finished the voter,
    // and carries the notification although it had been settled with none.
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.status(late).await, Some(Status::Delivered));
    assert_eq!(fixture.state(early).await, not_due());

    // So does a vote whose earlier one is confirmed after it was decided on.
    let early = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::InProgress)
        .await;
    let late = fixture.vote("voter-2", second).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("waiting_for_confirmation")
    );
    assert_eq!(fixture.state(late).await, not_due());
    fixture.set_status(early, CastVoteStatus::Valid).await;
    assert_eq!(fixture.notify("voter-2").await, Notified::Delivered);
    assert_eq!(fixture.status(late).await, Some(Status::Delivered));
    assert_eq!(fixture.state(early).await, not_due());

    let claims = fixture.claims(&endpoint);
    assert_eq!(claims.len(), 2);
    assert!(fixture.reports_the_time_of(&claims[1], late).await);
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
        let outcomes = join_all((0..4).map(|_| fixture.notify(&voter))).await;
        let delivered = outcomes
            .iter()
            .filter(|outcome| **outcome == Notified::Delivered)
            .count();
        assert_eq!(delivered, 1, "{outcomes:?}");
        for outcome in &outcomes {
            assert!(matches!(
                outcome,
                Notified::Delivered
                    | Notified::Nothing("waiting")
                    | Notified::Nothing("nothing_pending")
            ));
        }
    }
    assert_eq!(endpoint.bodies().len(), 5);
}

/// A decision that has not seen a vote is in progress when the next one
/// starts: each would give the notification to a vote of its own.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_decision_waits_for_the_one_in_progress() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;
    fixture.vote("voter-1", fixture.election).await;
    let finishing = fixture.vote("voter-1", second).await;
    let revote = fixture.vote("voter-1", second).await;

    // The decision in progress read the votes before the finishing one was
    // committed: for it the revote finished the voter, and it claims it.
    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    lock_voter(&transaction, &fixture.voter("voter-1"))
        .await
        .unwrap();
    let undecided = fixture.state(revote).await;
    let id = Some(fixture.notification_id("voter-1"));
    assert!(set_vote_notification_state(
        &transaction,
        &revote,
        &undecided,
        &State::pending(id, Utc::now() + CLAIM),
    )
    .await
    .unwrap());

    let next = fixture.notify("voter-1");
    tokio::pin!(next);
    let unfinished = timeout(Duration::from_millis(300), &mut next).await;
    assert!(unfinished.is_err(), "{unfinished:?}");
    transaction.commit().await.unwrap();
    assert_eq!(next.await, Notified::Nothing("waiting"));
    assert_eq!(fixture.state(finishing).await, not_due());
    assert_eq!(fixture.state(revote).await.id, id);
    assert!(endpoint.bodies().is_empty());
}

/// Votes committed out of order, tasks that run at once or are lost and an
/// endpoint that fails one request in three: once no vote is pending, the
/// endpoint has accepted each notification of the reconciliation once.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn each_notification_is_accepted_once_whatever_happens_on_the_way() {
    const VOTERS: u64 = 25;
    const VOTES: u64 = 5;
    let script: Vec<(u16, &str)> = (0..150)
        .map(|n| (if n % 3 == 0 { 503 } else { 202 }, "{}"))
        .collect();
    let voter = |n: u64| format!("voter-{}", n / VOTES);
    let usernames: HashMap<String, String> = (0..VOTERS * VOTES)
        .map(|n| (voter(n), username_of(&voter(n))))
        .collect();
    for (policy, revote) in [
        (
            VoteNotificationPolicy::AllBallotsCast,
            VoteNotificationRevotePolicy::FirstVote,
        ),
        (
            VoteNotificationPolicy::AllBallotsCast,
            VoteNotificationRevotePolicy::EveryVote,
        ),
        (
            VoteNotificationPolicy::EachElection,
            VoteNotificationRevotePolicy::FirstVote,
        ),
        (
            VoteNotificationPolicy::EachElection,
            VoteNotificationRevotePolicy::EveryVote,
        ),
    ] {
        let endpoint = MockEndpoint::start(&script).await;
        let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
        fixture.set_event_policies(policy, revote).await;
        let elections = [
            fixture.election,
            fixture.add_election().await,
            fixture.add_election().await,
        ];
        // Each voter votes in every election, and again in two of them.
        let votes: Vec<(String, Uuid, u64)> = (0..VOTERS * VOTES)
            .map(|n| (voter(n), elections[(n % VOTES % 3) as usize], n))
            .collect();
        join_all(
            votes
                .iter()
                .map(|(voter, election, n)| fixture.cast_among_others(voter, *election, *n)),
        )
        .await;
        fixture.review_until_settled().await;

        let mut accepted: Vec<String> = fixture
            .claims(&endpoint)
            .iter()
            .enumerate()
            .filter(|(n, _)| script.get(*n).is_none_or(|(status, _)| *status == 202))
            .map(|(_, claims)| claims["notification_id"].as_str().unwrap().to_string())
            .collect();
        accepted.sort();
        let mut given: Vec<String> = fixture
            .notifications(fixture.valid_votes().await, &usernames)
            .await
            .iter()
            .map(|notification| notification.id.to_string())
            .collect();
        given.sort();
        assert!(given.len() >= VOTERS as usize);
        assert_eq!(accepted, given, "{policy} {revote}");
    }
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
    let state = fixture.state(vote).await;
    assert_eq!((state.status, state.id), (Some(Status::Pending), None));
    let next = state.next_attempt_at.unwrap();
    assert!(next > before && next <= Utc::now() + ChronoDuration::seconds(1));
    // Decided on again before then, it is left as it is.
    fixture
        .set_state(
            vote,
            &State::pending(None, Utc::now() + ChronoDuration::seconds(60)),
        )
        .await;
    let waiting = fixture.state(vote).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("waiting_for_confirmation")
    );
    assert_eq!(fixture.state(vote).await, waiting);
    assert!(endpoint.bodies().is_empty());
    // Once it is confirmed, the next decision sends the notification.
    fixture.set_status(vote, CastVoteStatus::Valid).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);

    // One that is never confirmed is given up when its window ends.
    let unconfirmed = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::InProgress)
        .await;
    fixture.age(unconfirmed, 3601.0).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("no_notification")
    );
    assert_eq!(fixture.state(unconfirmed).await, not_due());
    // A discarded vote finishes nobody, and a voter with no vote has nothing
    // pending.
    let discarded = fixture
        .vote_as("voter-2", fixture.election, CastVoteStatus::Discarded)
        .await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("no_notification")
    );
    assert_eq!(fixture.state(discarded).await, not_due());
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
    let id = Some(fixture.notification_id("voter-1"));
    let before = Utc::now();
    let outcome = fixture.notify("voter-1").await;
    assert!(is_backoff(&outcome, Duration::ZERO), "{outcome:?}");
    let state = fixture.state(vote).await;
    assert_eq!((state.status, state.id), (Some(Status::Pending), id));
    assert!(state.next_attempt_at.unwrap() >= before + ChronoDuration::seconds(1));
    // Not before its time.
    let later = State::pending(id, Utc::now() + ChronoDuration::seconds(60));
    fixture.set_state(vote, &later).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("waiting")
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
    assert_eq!(
        fixture.state(vote).await,
        State::settled(Status::Delivered, id)
    );
    // Every attempt names the same notification.
    let claims = fixture.claims(&endpoint);
    assert_eq!(claims.len(), 4);
    for claims in &claims {
        assert_eq!(claims["jti"], json!(id));
    }

    let refused = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(fixture.notify("voter-2").await, Notified::Failed);
    assert_eq!(fixture.status(refused).await, Some(Status::Failed));
    assert_eq!(endpoint.bodies().len(), 5);
}

/// The address of an endpoint that answers one request with `head` and
/// closes the connection before the end of the body it announces.
async fn endpoint_that_stops_midway(head: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let read = stream.read(&mut [0u8; 4096]).await.unwrap();
        assert_ne!(read, 0);
        let answer = format!("HTTP/1.1 {head}\r\nContent-Length: 100\r\n\r\n{{");
        stream.write_all(answer.as_bytes()).await.unwrap();
    });
    url
}

#[tokio::test]
async fn an_answer_whose_body_cannot_be_read_is_read_by_its_status() {
    let config = serde_json::from_value(json!({
        "endpoint": "https://receiver.invalid/",
        "issuer": "voting",
        "audience": "receiver",
    }))
    .unwrap();
    for (head, expected) in [
        ("202 Accepted", Some(Outcome::Delivered(None))),
        (
            "429 Too Many Requests\r\nRetry-After: 7",
            Some(Outcome::Retry(Some(Duration::from_secs(7)))),
        ),
        (
            "422 Unprocessable Content",
            Some(Outcome::Failed(Some("422".to_string()))),
        ),
        // Its body tells whether it is to be sent again.
        ("401 Unauthorized", None),
    ] {
        let endpoint = endpoint_that_stops_midway(head).await;
        let answer = send(&http_client().unwrap(), &endpoint, String::new()).await;
        let outcome = answer.ok().map(|answer| classify(&answer, &config));
        assert_eq!(outcome, expected, "{head}");
    }
}

/// The address of an endpoint that is down: nothing listens on the port of a
/// listener that was dropped.
async fn unreachable_endpoint() -> String {
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    format!("http://{}/", unused.local_addr().unwrap())
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn requests_to_be_repeated_show_that_the_endpoint_is_down() {
    let fixture = Fixture::new(&unreachable_endpoint().await, one_key(), DAY).await;
    let slots = Slots::of(&fixture.tenant);
    let vote_and_notify = |number: usize| {
        let fixture = &fixture;
        async move {
            let voter = format!("voter-{number}");
            fixture.vote(&voter, fixture.election).await;
            fixture.notify(&voter).await
        }
    };
    // An endpoint that cannot be reached, and one that is not available.
    for number in 1..FAILURE_LIMIT {
        assert!(matches!(vote_and_notify(number).await, Notified::Retry(_)));
    }
    assert!(slots.is_up());
    let endpoint = MockEndpoint::start(&[(503, "{}"), (422, "{}")]).await;
    fixture
        .change_settings(|settings| settings["webhook"]["endpoint"] = json!(endpoint.url))
        .await;
    let outcome = vote_and_notify(FAILURE_LIMIT).await;
    assert!(matches!(outcome, Notified::Retry(_)), "{outcome:?}");
    assert!(!slots.is_up());

    // One that refuses a notification for good is back.
    let outcome = vote_and_notify(FAILURE_LIMIT + 1).await;
    assert_eq!(outcome, Notified::Failed);
    assert!(slots.is_up());
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_voter_who_gets_no_slot_is_left_as_they_are() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let vote = fixture.vote("voter-1", fixture.election).await;
    let undecided = fixture.state(vote).await;
    let (http, voter) = (http_client().unwrap(), fixture.voter("voter-1"));
    let notify = |username| {
        let keycloak = async || unreachable!("there is no username to be read");
        notify_in_slot(&fixture.pool, keycloak, &http, &voter, username)
    };
    // The only slot there is while the endpoint is down.
    let slots = Slots::of(&fixture.tenant);
    (0..FAILURE_LIMIT).for_each(|_| slots.record_failure());
    let taken = slots.take().await;
    assert!(taken.is_some());
    // The review sends its tasks without the username.
    for username in [Some(username_of("voter-1")), None] {
        assert_eq!(notify(username).await, None);
        assert_eq!(fixture.state(vote).await, undecided);
    }

    drop(taken);
    let outcome = notify(Some(username_of("voter-1"))).await;
    assert_eq!(outcome, Some(Notified::Delivered));
    assert_eq!(endpoint.bodies().len(), 1);
    assert!(slots.is_up());
}

/// The votes whose tasks have the username do not wait for it.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn usernames_that_cannot_be_read_keep_no_slot_and_no_connection_from_others() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.vote("voter-1", fixture.election).await;
    let (_silent, keycloak) = silent_database().await;
    let keycloak = Arc::new(keycloak);
    let (http, voter) = (http_client().unwrap(), fixture.voter("voter-1"));
    let notify = |username| {
        let keycloak = async || keycloak.clone();
        notify_in_slot(&fixture.pool, keycloak, &http, &voter, username)
    };
    // The only slot there is while the endpoint is down.
    let slots = Slots::of(&fixture.tenant);
    (0..FAILURE_LIMIT).for_each(|_| slots.record_failure());
    let unknown = join_all((0..2 * CONNECTIONS).map(|_| notify(None)));
    let known = async {
        let known = notify(Some(username_of("voter-1")));
        let outcome = timeout(USERNAME_TIMEOUT / 2, known).await;
        // The others have only their time left to wait for.
        pause();
        outcome
    };
    let (unknown, known) = tokio::join!(unknown, known);
    assert_eq!(known, Ok(Some(Notified::Delivered)));
    assert!(unknown.iter().all(Option::is_none));
    assert_eq!(keycloak.status().size, 0);
}

/// As when the host of the database is lost, which closes no connection.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_database_that_does_not_answer_keeps_no_connection() {
    let pool = test_database_pool();
    for _ in 0..=CONNECTIONS {
        drop(pool.get().await.unwrap());
        assert_eq!(pool.status().size, 1);
        pause();
        let stuck = with_connection(&pool, async |client| {
            Ok(client.batch_execute("SELECT pg_sleep(5)").await?)
        });
        let err = timeout(CLAIM, stuck).await.unwrap().unwrap_err();
        resume();
        assert!(err.to_string().contains("did not answer"), "{err:#}");
        assert_eq!(pool.status().size, 0);
    }
    let answered = with_connection(&pool, async |client| {
        Ok(client.batch_execute("SELECT 1").await?)
    });
    answered.await.unwrap();
    assert_eq!(pool.status().available, 1);
}

/// Casting votes needs the disk that these commits would wait for.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_commits_of_a_notification_do_not_wait_for_the_disk() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let vote = fixture.vote("voter-1", fixture.election).await;
    // Every write of a state leaves in the vote how it is committed.
    let keep_commits = format!(
        "CREATE OR REPLACE FUNCTION keep_commits() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             NEW.annotations := jsonb_build_object('commits',
                 coalesce(NEW.annotations->'commits', '[]')
                     || to_jsonb(current_setting('synchronous_commit')));
             RETURN NEW;
         END $$;
         CREATE OR REPLACE TRIGGER keep_commits BEFORE UPDATE ON sequent_backend.cast_vote
             FOR EACH ROW WHEN (NEW.election_event_id = '{}')
             EXECUTE FUNCTION keep_commits();",
        fixture.event
    );
    fixture.client.batch_execute(&keep_commits).await.unwrap();
    let outcome = fixture.notify("voter-1").await;
    let commits: Value = fixture
        .client
        .query_one(
            "SELECT annotations->'commits' FROM sequent_backend.cast_vote WHERE id = $1",
            &[&vote],
        )
        .await
        .unwrap()
        .get(0);
    fixture
        .client
        .batch_execute("DROP FUNCTION keep_commits CASCADE")
        .await
        .unwrap();
    assert_eq!(outcome, Notified::Delivered);
    // Of the claim and of the outcome.
    assert_eq!(commits, json!(["off", "off"]));
}

/// Casting votes needs the connections that the notifications leave.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn many_notifications_at_once_take_few_connections() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture.pool.resize(5 * CONNECTIONS);
    let voters: Vec<String> = (0..5 * CONNECTIONS).map(|n| format!("voter-{n}")).collect();
    for voter in &voters {
        fixture.vote(voter, fixture.election).await;
    }
    let taken = || {
        let status = fixture.pool.status();
        status.size.saturating_sub(status.available)
    };
    // The fixture's own.
    let others = taken();
    let most = AtomicUsize::new(0);
    let watch = async {
        loop {
            most.fetch_max(taken() - others, Ordering::Relaxed);
            sleep(Duration::from_millis(1)).await;
        }
    };
    let outcomes = join_all(voters.iter().map(|voter| fixture.notify(voter)));
    let outcomes = tokio::select! {
        outcomes = outcomes => outcomes,
        () = watch => unreachable!(),
    };
    assert!(outcomes
        .iter()
        .all(|outcome| *outcome == Notified::Delivered));
    let most = most.load(Ordering::Relaxed);
    assert!((2..=CONNECTIONS).contains(&most), "{most} connections");
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn an_unreachable_endpoint_is_retried_until_the_window_ends() {
    let fixture = Fixture::new(&unreachable_endpoint().await, one_key(), 3600).await;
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
    assert_eq!(fixture.status(vote).await, Some(Status::Expired));
    // And after the window nothing is sent at all, also for a vote the
    // review finds late.
    let endpoint = MockEndpoint::start(&[]).await;
    fixture
        .change_settings(|settings| settings["webhook"]["endpoint"] = json!(endpoint.url))
        .await;
    fixture.reopen(vote).await;
    fixture.age(vote, 320.0).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Expired);
    assert_eq!(fixture.status(vote).await, Some(Status::Expired));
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
    keys.push(key("key-2", Utc::now() + ChronoDuration::hours(1)));
    let fixture = Fixture::new(&endpoint.url, keys, DAY).await;
    // Both public keys can be handed over before the second one signs.
    assert_eq!(fixture.public_keys.len(), 2);

    fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    fixture
        .change_settings(|settings| settings["keys"][1]["active_from"] = json!(Utc::now()))
        .await;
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
    // Settings that cannot be read in full still enable vote notifications
    // when their policy can, so that no vote goes without its pending
    // notification while they are being corrected.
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

    // A notification that is being sent keeps its claim: only the votes to
    // be decided on are put off.
    let id = Some(fixture.notification_id("voter-1"));
    let claim = State::pending(id, Utc::now() + ChronoDuration::seconds(60));
    fixture.set_state(vote, &claim).await;
    let claimed = fixture.state(vote).await;
    let revote = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Retry(MAX_DELAY));
    assert_eq!(fixture.state(vote).await, claimed);
    let put_off = fixture.state(revote).await;
    assert_eq!((put_off.status, put_off.id), (Some(Status::Pending), None));
    assert!(put_off.next_attempt_at.unwrap() > Utc::now() + ChronoDuration::minutes(10));

    // Once the settings are right again, the next attempt delivers it.
    fixture.set_tenant_settings(tenant_settings).await;
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.state(revote).await, not_due());
    assert_eq!(endpoint.bodies().len(), 1);

    // A tenant whose settings were removed has no notifications.
    let later = fixture.vote("voter-2", fixture.election).await;
    fixture.set_tenant_settings(json!({})).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("disabled")
    );
    assert_eq!(fixture.state(later).await, not_due());
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_is_not_notified_of_once_notifications_are_turned_off() {
    let endpoint = MockEndpoint::start(&[(503, "")]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    // The election event turns them off with a vote not decided on yet, and
    // with a notification to be sent again.
    let vote = fixture.vote("voter-1", fixture.election).await;
    let retried = fixture.vote("voter-2", fixture.election).await;
    assert!(matches!(
        fixture.notify("voter-2").await,
        Notified::Retry(_)
    ));
    fixture
        .set_event_policy(VoteNotificationPolicy::Disabled)
        .await;
    fixture.come_due(retried).await;
    for (voter, vote) in [("voter-1", vote), ("voter-2", retried)] {
        assert_eq!(fixture.notify(voter).await, Notified::Nothing("disabled"));
        assert_eq!(fixture.state(vote).await, not_due());
    }
    // Turning them on again does not send them.
    fixture
        .set_event_policy(VoteNotificationPolicy::AllBallotsCast)
        .await;
    for voter in ["voter-1", "voter-2"] {
        assert_eq!(
            fixture.notify(voter).await,
            Notified::Nothing("nothing_pending")
        );
    }

    // The tenant turns them off: no election event of it notifies, and the
    // rest of its settings are kept.
    let later = fixture.vote("voter-3", fixture.election).await;
    fixture
        .change_settings(|settings| settings["policy"] = json!("disabled"))
        .await;
    assert!(!fixture.is_enabled(&fixture.tenant).await);
    assert_eq!(
        fixture.notify("voter-3").await,
        Notified::Nothing("disabled")
    );
    assert_eq!(fixture.state(later).await, not_due());
    let kept = fixture.settings(&fixture.tenant).await.unwrap().unwrap();
    assert_eq!(kept.keys.len(), 1);
    // So does a tenant whose settings have no policy.
    fixture.vote("voter-4", fixture.election).await;
    fixture
        .change_settings(|settings| {
            settings.as_object_mut().unwrap().remove("policy");
        })
        .await;
    assert_eq!(
        fixture.notify("voter-4").await,
        Notified::Nothing("disabled")
    );
    assert_eq!(endpoint.bodies().len(), 1);
}

/// The vote that finished the voter was cast long ago, while notifications
/// were off: the one that carries its notification now has a whole window.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_later_vote_carries_an_old_notification_for_a_whole_window() {
    let endpoint = MockEndpoint::start(&[(503, "{}")]).await;
    let window = 3600;
    let fixture = Fixture::new(&endpoint.url, one_key(), window).await;
    let finishing = fixture.vote("voter-1", fixture.election).await;
    fixture.set_state(finishing, &State::default()).await;
    fixture.age(finishing, 10.0 * window as f64).await;

    let revote = fixture.vote("voter-1", fixture.election).await;
    let outcome = fixture.notify("voter-1").await;
    assert!(is_backoff(&outcome, Duration::from_secs(1)), "{outcome:?}");
    fixture.come_due(revote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    let claims = &fixture.claims(&endpoint)[1];
    assert!(fixture.reports_the_time_of(claims, finishing).await);

    // From its own time on, the window ends as for any other.
    fixture.reopen(revote).await;
    fixture.age(revote, window as f64 + 1.0).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Expired);
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn each_election_is_notified_of_on_its_own_when_the_event_says_so() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;
    let elections = [fixture.election, second];
    fixture
        .set_event_policy(VoteNotificationPolicy::EachElection)
        .await;

    // The first ballot notifies with a ballot still left to cast, and the
    // second gives a notification of its own.
    for election in elections {
        let vote = fixture.vote("voter-1", election).await;
        assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
        let id = fixture.election_notification_id("voter-1", Some(election), None);
        assert_eq!(
            fixture.state(vote).await,
            State::settled(Status::Delivered, Some(id))
        );
    }
    // A revote in an election already notified of gives nothing.
    let revote = fixture.vote("voter-1", second).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("already_notified")
    );
    assert_eq!(fixture.state(revote).await, not_due());

    // Votes whose tasks were lost: one task sends both notifications.
    for election in elections {
        fixture.vote("voter-2", election).await;
    }
    assert_eq!(fixture.notify("voter-2").await, Notified::Delivered);
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("nothing_pending")
    );

    let claims = fixture.claims(&endpoint);
    assert_eq!(claims.len(), 4);
    for (index, claims) in claims.iter().enumerate() {
        let voter = ["voter-1", "voter-2"][index / 2];
        let election = elections[index % 2];
        let id = fixture.election_notification_id(voter, Some(election), None);
        assert_eq!(claims["voter_id"], json!(username_of(voter)));
        assert_eq!(claims["election_id"], json!(election));
        assert_eq!(claims["jti"], json!(id));
        assert_eq!(claims["jti"], claims["notification_id"]);
    }
    assert_ne!(claims[0]["jti"], claims[1]["jti"]);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_notifications_of_a_voter_stop_at_the_first_to_be_sent_again() {
    let endpoint =
        MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#), (503, ""), (503, "")]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    fixture
        .set_event_policy(VoteNotificationPolicy::EachElection)
        .await;
    let mut votes = vec![fixture.vote("voter-1", fixture.election).await];
    for _ in 0..3 {
        let election = fixture.add_election().await;
        votes.push(fixture.vote("voter-1", election).await);
    }

    // The first is refused, which is final. The second has to be sent again:
    // the endpoint is not asked about the ones left.
    assert!(matches!(
        fixture.notify("voter-1").await,
        Notified::Retry(_)
    ));
    assert_eq!(endpoint.bodies().len(), 2);
    assert_eq!(fixture.status(votes[0]).await, Some(Status::Failed));
    let now = Utc::now();
    assert!(fixture.state(votes[1]).await.is_held(now));
    for vote in &votes[2..] {
        let left = fixture.state(*vote).await;
        assert!(left.is_due(now) && left.id.is_some(), "{left:?}");
    }
    // Their voter is due for the review, which sends the next one.
    assert_eq!(fixture.due(100_000).await, ["voter-1"]);
    assert!(matches!(
        fixture.notify("voter-1").await,
        Notified::Retry(_)
    ));
    assert_eq!(endpoint.bodies().len(), 3);

    // The endpoint is back: one task sends all that are due.
    for vote in &votes[1..] {
        fixture.come_due(*vote).await;
    }
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    for vote in &votes[1..] {
        assert_eq!(fixture.status(*vote).await, Some(Status::Delivered));
    }
    let sent: Vec<Value> = fixture
        .claims(&endpoint)
        .iter()
        .map(|claims| claims["election_id"].clone())
        .collect();
    assert_eq!(sent.len(), 6);
    assert!(fixture.due(100_000).await.is_empty());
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
    fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    let revote = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    // The revote decided on again sends the same notification.
    fixture.reopen(revote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);

    let claims = fixture.claims(&endpoint);
    let again = fixture.election_notification_id("voter-1", None, Some(revote));
    assert_eq!(
        claims
            .iter()
            .map(|claims| claims["jti"].clone())
            .collect::<Vec<_>>(),
        [
            json!(fixture.notification_id("voter-1")),
            json!(again),
            json!(again)
        ]
    );
    assert!(fixture.reports_the_time_of(&claims[1], revote).await);
    assert_eq!(claims[1].get("election_id"), None);

    // With each election notified of on its own, the revote names it too.
    fixture
        .set_event_policies(
            VoteNotificationPolicy::EachElection,
            VoteNotificationRevotePolicy::EveryVote,
        )
        .await;
    let later = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    let claims = fixture.claims(&endpoint);
    let id = fixture.election_notification_id("voter-1", Some(fixture.election), Some(later));
    assert_eq!(claims[3]["election_id"], json!(fixture.election));
    assert_eq!(claims[3]["jti"], json!(id));
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_notification_is_not_sent_once_its_vote_is_discarded() {
    let endpoint = MockEndpoint::start(&[(503, ""), (503, "")]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let mut votes = Vec::new();
    for voter in ["voter-1", "voter-2"] {
        votes.push(fixture.vote(voter, fixture.election).await);
        assert!(matches!(fixture.notify(voter).await, Notified::Retry(_)));
    }

    // The voter has no valid vote left.
    fixture
        .set_status(votes[0], CastVoteStatus::Discarded)
        .await;
    fixture.come_due(votes[0]).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("no_notification")
    );
    assert_eq!(fixture.state(votes[0]).await, not_due());
    // They vote again: it is sent with that vote.
    let revote = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);

    // A voter who votes again while the notification of their discarded vote
    // waits to be sent again is notified of once too.
    fixture
        .set_status(votes[1], CastVoteStatus::Discarded)
        .await;
    let kept = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("waiting")
    );
    fixture.come_due(votes[1]).await;
    assert_eq!(fixture.notify("voter-2").await, Notified::Delivered);

    let claims = fixture.claims(&endpoint);
    assert_eq!(claims.len(), 4);
    assert!(fixture.reports_the_time_of(&claims[2], revote).await);
    assert!(fixture.reports_the_time_of(&claims[3], kept).await);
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
    let private_key = testing::private_key(key.alg);
    let again = store(&transaction, &fixture.tenant, key, &private_key).await;
    assert_eq!(again.unwrap(), None);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn of_two_imports_of_a_key_at_once_only_one_stores_it() {
    let fixture = Fixture::new("http://receiver.invalid/", Vec::new(), DAY).await;
    let key = &one_key()[0];
    let private_key = testing::private_key(key.alg);
    let import = async || {
        let mut client = fixture.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let stored = store(&transaction, &fixture.tenant, key, &private_key).await;
        // The other import starts before this one ends.
        sleep(Duration::from_millis(100)).await;
        transaction.commit().await.unwrap();
        stored.unwrap()
    };
    let (one, other) = tokio::join!(import(), import());
    assert_eq!([one, other].iter().flatten().count(), 1);
}
