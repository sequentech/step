// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The reconciliation document, against the database of
//! [`super::test_fixture`].

use super::notify::Notified;
use super::reconcile::reconcile_votes;
use super::test_fixture::{
    one_key, username_of, verified_claims, verified_reconciliation, Fixture, MockEndpoint, DAY,
};
use crate::services::cast_votes::CastVoteStatus;
use chrono::{DateTime, Utc};
use sequent_core::types::vote_notification::{
    VoteNotificationPolicy, VoteNotificationRevotePolicy,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_reconciliation_lists_every_voter_who_finished_whatever_became_of_the_notification() {
    let endpoint = MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#)]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;
    let finish = |voter: &'static str| {
        let fixture = &fixture;
        async move {
            fixture.vote(voter, fixture.election).await;
            fixture.vote(voter, second).await
        }
    };
    // The first is refused and the second delivered. The third revotes
    // after finishing; no task of theirs ever ran. The fourth has one
    // election left, and the fifth has no username.
    let refused = finish("voter-1").await;
    assert_eq!(fixture.notify(refused, "voter-1").await, Notified::Failed);
    let delivered = finish("voter-2").await;
    assert_eq!(
        fixture.notify(delivered, "voter-2").await,
        Notified::Delivered
    );
    let unsent = finish("voter-3").await;
    fixture.vote("voter-3", fixture.election).await;
    fixture.vote("voter-4", second).await;
    finish("voter-5").await;
    // A vote that is not valid finishes nobody.
    fixture.vote("voter-6", fixture.election).await;
    fixture
        .vote_as("voter-6", second, CastVoteStatus::InProgress)
        .await;

    let votes = fixture.valid_votes().await;
    assert_eq!(votes.len(), 11);
    let usernames: HashMap<String, String> =
        ["voter-1", "voter-2", "voter-3", "voter-4", "voter-6"]
            .iter()
            .map(|voter| (voter.to_string(), username_of(voter)))
            .collect();
    let document = reconcile_votes(
        &fixture.pool,
        &fixture.tenant,
        &fixture.event,
        votes.clone(),
        &usernames,
    )
    .await
    .unwrap();
    let claims = verified_reconciliation(
        &String::from_utf8(document).unwrap(),
        &fixture.public_keys[0],
    );
    assert_eq!(claims["total_voters"], json!(3));
    assert_eq!(claims["election_event_id"], json!(fixture.event));
    let listed: Vec<(&str, &str)> = claims["votes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|vote| {
            (
                vote["voter_id"].as_str().unwrap(),
                vote["notification_id"].as_str().unwrap(),
            )
        })
        .collect();
    let expected: Vec<(String, String)> = ["voter-1", "voter-2", "voter-3"]
        .iter()
        .map(|voter| (username_of(voter), fixture.notification_id(voter)))
        .collect();
    assert_eq!(
        listed,
        expected
            .iter()
            .map(|(voter, id)| (voter.as_str(), id.as_str()))
            .collect::<Vec<_>>()
    );
    // The IDs are the ones the notifications carried.
    let sent: Vec<Value> = endpoint
        .bodies()
        .iter()
        .map(|jws| verified_claims(jws, &fixture.public_keys[0])["jti"].clone())
        .collect();
    assert_eq!(sent, [json!(expected[0].1), json!(expected[1].1)]);
    // Each voter is listed at the time of the vote that finished them.
    let finished_at: DateTime<Utc> = fixture
        .client
        .query_one(
            "SELECT created_at FROM sequent_backend.cast_vote WHERE id = $1",
            &[&unsent],
        )
        .await
        .unwrap()
        .get(0);
    let voted_at = claims["votes"][2]["voted_at"]
        .as_str()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap();
    assert_eq!(voted_at.timestamp_millis(), finished_at.timestamp_millis());

    // A tenant without settings has no reconciliation.
    assert!(reconcile_votes(
        &fixture.pool,
        &Uuid::new_v4(),
        &fixture.event,
        Vec::new(),
        &usernames
    )
    .await
    .is_err());
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_reconciliation_counts_the_elections_a_voter_was_authorized_for() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let second = fixture.add_election().await;
    // A session authorized for one of the area's two elections finishes with
    // its vote there. One whose elections are not known has one left.
    let scoped = [fixture.election.to_string().to_uppercase()];
    let finished = fixture
        .vote_with(
            "scoped",
            fixture.election,
            CastVoteStatus::Valid,
            Some(&scoped),
        )
        .await;
    fixture.vote("unscoped", fixture.election).await;
    // Votes from before the election event had vote notifications have no
    // marker: their voter has all the area's elections to vote in.
    let early = fixture.vote("early", fixture.election).await;
    fixture.set_marker(early, None).await;
    let early = fixture.vote("early", second).await;
    fixture.set_marker(early, None).await;

    let votes = fixture.valid_votes().await;
    let usernames: HashMap<String, String> = ["scoped", "unscoped", "early"]
        .iter()
        .map(|voter| (voter.to_string(), username_of(voter)))
        .collect();
    let listed = fixture.notifications(votes, &usernames).await;
    assert_eq!(
        listed
            .iter()
            .map(|notification| (notification.username.clone(), notification.id.to_string()))
            .collect::<Vec<_>>(),
        [
            (username_of("scoped"), fixture.notification_id("scoped")),
            (username_of("early"), fixture.notification_id("early")),
        ]
    );
    let voted_at = |vote: Uuid| {
        let fixture = &fixture;
        async move {
            fixture
                .client
                .query_one(
                    "SELECT created_at FROM sequent_backend.cast_vote WHERE id = $1",
                    &[&vote],
                )
                .await
                .unwrap()
                .get::<_, DateTime<Utc>>(0)
        }
    };
    assert_eq!(listed[0].voted_at, voted_at(finished).await);
    assert_eq!(listed[1].voted_at, voted_at(early).await);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_reconciliation_follows_the_policies_of_the_election_event() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let second = fixture.add_election().await;
    // One voter casts both ballots and votes again; another casts one.
    fixture.vote("both", fixture.election).await;
    fixture.vote("both", second).await;
    let revote = fixture.vote("both", fixture.election).await;
    fixture.vote("one", second).await;
    let usernames: HashMap<String, String> = ["both", "one"]
        .iter()
        .map(|voter| (voter.to_string(), username_of(voter)))
        .collect();
    let listed = |policy, revote_policy| {
        let (fixture, usernames) = (&fixture, &usernames);
        async move {
            fixture.set_event_policies(policy, revote_policy).await;
            fixture
                .notifications(fixture.valid_votes().await, usernames)
                .await
                .into_iter()
                .map(|notification| (notification.id.to_string(), notification.election_id))
                .collect::<Vec<_>>()
        }
    };
    let id = |voter: &str, election: Option<Uuid>, again: Option<Uuid>| {
        fixture.election_notification_id(voter, election, again)
    };
    use VoteNotificationPolicy::{AllBallotsCast, Disabled, EachElection};
    use VoteNotificationRevotePolicy::{EveryVote, FirstVote};

    assert_eq!(
        listed(AllBallotsCast, FirstVote).await,
        [(id("both", None, None), None)]
    );
    assert_eq!(
        listed(AllBallotsCast, EveryVote).await,
        [
            (id("both", None, None), None),
            (id("both", None, Some(revote)), None),
        ]
    );
    assert_eq!(
        listed(EachElection, FirstVote).await,
        [
            (
                id("both", Some(fixture.election), None),
                Some(fixture.election)
            ),
            (id("both", Some(second), None), Some(second)),
            (id("one", Some(second), None), Some(second)),
        ]
    );
    assert_eq!(
        listed(EachElection, EveryVote).await,
        [
            (
                id("both", Some(fixture.election), None),
                Some(fixture.election)
            ),
            (id("both", Some(second), None), Some(second)),
            (
                id("both", Some(fixture.election), Some(revote)),
                Some(fixture.election)
            ),
            (id("one", Some(second), None), Some(second)),
        ]
    );
    assert!(listed(Disabled, EveryVote).await.is_empty());
}
