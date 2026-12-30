// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The notifications an administrator sends again, against a real PostgreSQL
//! and a mock endpoint (see [`test_fixture`](super::test_fixture)).

use super::notify::Notified;
use super::resend::{resend, resend_by, Resent, Unsent, INTERVAL};
use super::status::{State, Status};
use super::test_fixture::{is_backoff, one_key, Fixture, MockEndpoint, DAY};
use crate::services::cast_votes::CastVoteStatus;
use chrono::Utc;
use serde_json::json;
use std::time::Duration;
use uuid::Uuid;

const NO_ENDPOINT: &str = "http://receiver.invalid/";
const ALL: [Unsent; 3] = [Unsent::Failed, Unsent::Expired, Unsent::Off];

impl Fixture {
    async fn resend(&self, unsent: &[Unsent]) -> Resent {
        resend(&self.pool, &self.tenant, &self.event, unsent)
            .await
            .unwrap()
    }

    /// A valid vote of `voter` in the fixture's election whose notification
    /// is in `state`.
    async fn vote_in(&self, voter: &str, state: &State) -> Uuid {
        let vote = self.vote(voter, self.election).await;
        self.set_state(vote, state).await;
        vote
    }
}

/// By the enum `UnsentVoteNotification` of the Hasura action.
#[test]
fn the_votes_to_send_again_are_named_as_in_the_action() {
    let named: Vec<Unsent> = serde_json::from_value(json!(["failed", "expired", "off"])).unwrap();
    assert_eq!(named, ALL);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn only_the_votes_asked_for_are_sent_again() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let other_event = fixture.another_event().await;
    let id = Some(Uuid::new_v4());
    let failed = State::settled(Status::Failed, id);
    let states = [
        failed.clone(),
        State::settled(Status::Expired, id),
        State::default(),
        State::settled(Status::Delivered, id),
        State::settled(Status::NotDue, None),
        State::pending(id, "2026-01-01T00:00:00Z".parse().unwrap()),
        State {
            status: Some(Status::Pending),
            ..State::default()
        },
    ];
    for (asked, unsent) in ALL.into_iter().enumerate() {
        let mut votes = Vec::new();
        for (voter, state) in states.iter().enumerate() {
            let vote = fixture.vote_in(&format!("{asked}-{voter}"), state).await;
            votes.push((vote, state));
        }
        let before = Utc::now();
        let resent = fixture.resend(&[unsent]).await;
        assert_eq!((resent.votes, resent.voters), (1, 1), "{unsent:?}");
        for (position, (vote, state)) in votes.into_iter().enumerate() {
            let now = fixture.state(vote).await;
            if position != asked {
                assert_eq!(&now, state, "{unsent:?}");
                continue;
            }
            // It keeps the notification it carries.
            assert_eq!(now.status, Some(Status::Pending));
            assert_eq!(now.id, state.id);
            assert_eq!(now.next_attempt_at, Some(resent.until));
            assert!(before <= resent.until && resent.until <= Utc::now());
        }
        fixture.delete_votes().await;
    }

    // Nor those of another election event, the ones that no notification is
    // decided on with, or any when nothing is asked for.
    let elsewhere = other_event.vote_in("voter", &failed).await;
    let discarded = fixture.vote_in("discarded", &failed).await;
    fixture
        .set_status(discarded, CastVoteStatus::Discarded)
        .await;
    let without_area = fixture.vote_in("without-area", &failed).await;
    fixture
        .client
        .execute(
            "UPDATE sequent_backend.cast_vote SET area_id = NULL WHERE id = $1",
            &[&without_area],
        )
        .await
        .unwrap();
    assert_eq!(fixture.resend(&ALL).await.votes, 0);
    let asked_for = fixture.vote_in("voter", &failed).await;
    assert_eq!(fixture.resend(&[]).await.votes, 0);
    for vote in [elsewhere, discarded, without_area, asked_for] {
        assert_eq!(fixture.state(vote).await, failed);
    }
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_voters_are_due_one_after_the_other() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let failed = State::settled(Status::Failed, Some(Uuid::new_v4()));
    let mut votes = Vec::new();
    // Voters with one to three votes, read in pages of two.
    for voter in 0..7 {
        for _ in 0..=voter % 3 {
            let vote = fixture.vote_in(&format!("voter-{voter}"), &failed).await;
            votes.push((voter, vote));
        }
    }
    let resent = resend_by(2, &fixture.pool, &fixture.tenant, &fixture.event, &ALL)
        .await
        .unwrap();
    assert_eq!((resent.votes, resent.voters), (votes.len() as i64, 7));
    let start = resent.until - INTERVAL * 6;
    for (voter, vote) in votes {
        let due_at = fixture.state(vote).await.next_attempt_at;
        assert_eq!(due_at, Some(start + INTERVAL * voter), "voter {voter}");
    }
    // They are not asked for twice.
    let again = fixture.resend(&ALL).await;
    assert_eq!((again.votes, again.voters), (0, 0));
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_notification_sent_again_is_the_same_one_with_a_window_of_its_own() {
    let endpoint = MockEndpoint::start(&[(422, "{}"), (503, "{}")]).await;
    let window = 3600;
    let fixture = Fixture::new(&endpoint.url, one_key(), window).await;
    let vote = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Failed);
    let id = Some(fixture.notification_id("voter-1"));
    assert_eq!(
        fixture.state(vote).await,
        State::settled(Status::Failed, id)
    );

    // Long after its window ended: it is retried as if it was just cast.
    fixture.age(vote, 10.0 * window as f64).await;
    assert_eq!(fixture.resend(&[Unsent::Failed]).await.votes, 1);
    fixture.come_due(vote).await;
    let outcome = fixture.notify("voter-1").await;
    assert!(is_backoff(&outcome, Duration::from_secs(1)), "{outcome:?}");
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(
        fixture.state(vote).await,
        State::settled(Status::Delivered, id)
    );
    let claims = fixture.claims(&endpoint);
    assert_eq!(claims.len(), 3);
    for claims in claims {
        assert_eq!(claims["notification_id"], json!(id));
    }
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_votes_cast_while_notifications_were_off_are_decided_on() {
    let endpoint = MockEndpoint::start(&[]).await;
    let window = 3600;
    let fixture = Fixture::new(&endpoint.url, one_key(), window).await;
    let second = fixture.add_election().await;
    let off = State::default();
    let first_vote = fixture.vote_in("finished", &off).await;
    let last_vote = fixture.vote("finished", second).await;
    let unfinished = fixture.vote_in("unfinished", &off).await;
    // Their confirmation is awaited for a whole window too.
    let waiting = fixture
        .vote_as("waiting", second, CastVoteStatus::InProgress)
        .await;
    let confirmed = fixture.vote_in("waiting", &off).await;
    for vote in [last_vote, waiting] {
        fixture.set_state(vote, &off).await;
    }
    for vote in [first_vote, last_vote, unfinished, waiting, confirmed] {
        fixture.age(vote, 10.0 * window as f64).await;
    }

    let resent = fixture.resend(&[Unsent::Off]).await;
    assert_eq!((resent.votes, resent.voters), (5, 3));
    assert_eq!(fixture.notify("finished").await, Notified::Delivered);
    let id = Some(fixture.notification_id("finished"));
    let not_due = State::settled(Status::NotDue, None);
    assert_eq!(fixture.state(first_vote).await, not_due);
    assert_eq!(
        fixture.state(last_vote).await,
        State::settled(Status::Delivered, id)
    );
    assert_eq!(
        fixture.notify("unfinished").await,
        Notified::Nothing("no_notification")
    );
    assert_eq!(fixture.state(unfinished).await, not_due);
    for vote in [waiting, confirmed] {
        fixture.come_due(vote).await;
    }
    assert_eq!(
        fixture.notify("waiting").await,
        Notified::Nothing("waiting_for_confirmation")
    );
    // It is looked at again as soon as one that was just cast.
    let next_look = fixture.state(waiting).await.next_attempt_at.unwrap();
    assert!(
        next_look < Utc::now() + Duration::from_secs(60),
        "{next_look}"
    );
    fixture.set_status(waiting, CastVoteStatus::Valid).await;
    assert_eq!(fixture.notify("waiting").await, Notified::Delivered);
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn two_requests_at_once_leave_each_vote_pending_once() {
    const VOTERS: i64 = 40;
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let failed = State::settled(Status::Failed, Some(Uuid::new_v4()));
    let mut votes = Vec::new();
    for voter in 0..VOTERS {
        votes.push(fixture.vote_in(&format!("voter-{voter}"), &failed).await);
    }
    let request = || resend_by(5, &fixture.pool, &fixture.tenant, &fixture.event, &ALL);
    let (one, other) = tokio::join!(request(), request());
    let (one, other) = (one.unwrap(), other.unwrap());
    assert_eq!(one.votes + other.votes, VOTERS);
    for vote in votes {
        assert_eq!(fixture.status(vote).await, Some(Status::Pending));
    }
}
