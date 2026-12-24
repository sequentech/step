// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The marker an attempt writes and the review's scan of the overdue ones,
//! against the database of [`super::test_fixture`].

use super::marker::{Marker, Status, OVERDUE_AFTER};
use super::notify::{Notified, VoteCast};
use super::test_fixture::{one_key, Fixture, MockEndpoint, DAY};
use crate::services::cast_votes::CastVoteStatus;
use chrono::{Duration as ChronoDuration, Utc};
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_outcome_of_an_attempt_is_written_in_the_marker() {
    let endpoint = MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#)]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let refused = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.marker(refused).await, Some(Marker::pending(None)));
    assert_eq!(fixture.notify(refused, "voter-1").await, Notified::Failed);
    let marker = fixture.marker(refused).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::Failed, 1));
    assert!(marker.updated_at.is_some());
    assert_eq!((marker.next_attempt_at, marker.reason), (None, None));

    // The elections of the session stay in the marker.
    let authorized = [fixture.election.to_string()];
    let delivered = fixture
        .vote_with(
            "voter-2",
            fixture.election,
            CastVoteStatus::Valid,
            Some(&authorized),
        )
        .await;
    assert_eq!(
        fixture.notify(delivered, "voter-2").await,
        Notified::Delivered
    );
    let marker = fixture.marker(delivered).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::Delivered, 1));
    assert_eq!(
        marker.authorized_election_ids.as_deref(),
        Some(&authorized[..])
    );

    // A vote that gives no notification says why.
    let revote = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(
        fixture.notify(revote, "voter-2").await,
        Notified::Nothing("duplicate")
    );
    let marker = fixture.marker(revote).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::NotDue, 1));
    assert_eq!(marker.reason.as_deref(), Some("duplicate"));

    let expired = fixture.vote("voter-3", fixture.election).await;
    fixture.age(expired, DAY as f64 + 1.0).await;
    assert_eq!(fixture.notify(expired, "voter-3").await, Notified::Expired);
    let marker = fixture.marker(expired).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::Expired, 1));

    // The vote's other annotations are as they were.
    let ip: Option<String> = fixture
        .client
        .query_one(
            "SELECT annotations->>'ip' FROM sequent_backend.cast_vote WHERE id = $1",
            &[&delivered],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(ip.as_deref(), Some("203.0.113.1"));
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_retry_postpones_the_marker_and_only_the_task_of_its_count_goes_on() {
    let endpoint = MockEndpoint::start(&[(503, "")]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let vote = fixture.vote("voter-1", fixture.election).await;
    let first = fixture.cast(vote, "voter-1").await;
    assert_eq!(first.attempts, 0);
    let before = Utc::now();
    let Notified::Retry(delay) = fixture.notify_cast(&first).await else {
        panic!("not retried");
    };
    let marker = fixture.marker(vote).await.unwrap();
    assert_eq!((marker.status, marker.attempts), (Status::Pending, 1));
    let next = marker.next_attempt_at.unwrap();
    assert!(next >= before + delay && next <= Utc::now() + delay);

    // The same task again, as a broker that delivers it twice leaves it:
    // the vote has moved on, and nothing is sent.
    assert_eq!(
        fixture.notify_cast(&first).await,
        Notified::Nothing("superseded")
    );
    assert_eq!(fixture.marker(vote).await.unwrap(), marker);
    assert_eq!(endpoint.bodies().len(), 1);

    // The task sent for the retry carries the new count.
    let second = fixture.cast(vote, "voter-1").await;
    assert_eq!(second.attempts, 1);
    assert_eq!(fixture.notify_cast(&second).await, Notified::Delivered);
    let settled = fixture.marker(vote).await.unwrap();
    assert_eq!((settled.status, settled.attempts), (Status::Delivered, 2));
    assert_eq!(settled.next_attempt_at, None);
    assert_eq!(endpoint.bodies().len(), 2);

    // Once the marker is settled no task sends anything, whatever its count.
    for cast in [
        &first,
        &second,
        &VoteCast {
            attempts: 2,
            ..second.clone()
        },
    ] {
        assert_eq!(
            fixture.notify_cast(cast).await,
            Notified::Nothing("settled")
        );
    }
    assert_eq!(fixture.marker(vote).await.unwrap(), settled);

    // A vote without a marker is not of the notifications.
    let unmarked = fixture.vote("voter-2", fixture.election).await;
    fixture.set_marker(unmarked, None).await;
    assert_eq!(
        fixture.notify(unmarked, "voter-2").await,
        Notified::Nothing("no_marker")
    );
    assert_eq!(fixture.marker(unmarked).await, None);
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_review_takes_the_pending_votes_that_are_overdue() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let overdue = OVERDUE_AFTER.as_secs_f64() + 20.0;
    let overdue_ago = Utc::now() - ChronoDuration::seconds(overdue as i64);
    let mut voters = 0;
    let mut vote = || {
        voters += 1;
        let fixture = &fixture;
        let voter = format!("voter-{voters}");
        async move { fixture.vote(&voter, fixture.election).await }
    };

    // Its task was never run: it is due from its casting.
    let never = vote().await;
    fixture.age(never, overdue).await;
    // Cast a moment ago: its task is on its way.
    let fresh = vote().await;
    // Waiting for a retry that is still to come.
    let waiting = vote().await;
    fixture.age(waiting, overdue).await;
    let pending = Marker::pending(None);
    fixture
        .set_marker(
            waiting,
            Some(&pending.postponed(Utc::now() + ChronoDuration::seconds(60))),
        )
        .await;
    // The task of its retry was lost.
    let lost = vote().await;
    let postponed = Marker {
        attempts: 3,
        next_attempt_at: Some(overdue_ago),
        ..pending.clone()
    };
    fixture.set_marker(lost, Some(&postponed)).await;
    // Settled, and without a marker.
    let settled = vote().await;
    fixture.age(settled, overdue).await;
    fixture
        .set_marker(settled, Some(&pending.settled(Status::Delivered, None)))
        .await;
    let unmarked = vote().await;
    fixture.age(unmarked, overdue).await;
    fixture.set_marker(unmarked, None).await;

    // Other election events' votes in the database may be overdue too.
    let take = || async {
        let mut taken: Vec<(Uuid, u32)> = fixture
            .take_overdue(100_000)
            .await
            .into_iter()
            .filter(|vote| vote.election_event_id == fixture.event)
            .inspect(|vote| assert_eq!(vote.tenant_id, fixture.tenant))
            .map(|vote| (vote.cast_vote_id, vote.attempts))
            .collect();
        taken.sort();
        taken
    };
    let mut expected = vec![(never, 0), (lost, 3)];
    expected.sort();
    assert_eq!(take().await, expected);
    // Taken, they are due now, and are not overdue again for a while.
    assert!(take().await.is_empty());
    for (vote, attempts) in [(never, 0), (lost, 3)] {
        let marker = fixture.marker(vote).await.unwrap();
        assert_eq!(
            (marker.status, marker.attempts),
            (Status::Pending, attempts)
        );
        let due = marker.next_attempt_at.unwrap();
        assert!(due > overdue_ago && due <= Utc::now());
    }
    for vote in [fresh, waiting, settled] {
        assert!(fixture.marker(vote).await.unwrap().next_attempt_at != Some(overdue_ago));
    }
    assert_eq!(fixture.marker(fresh).await, Some(pending));

    // The task the review sends carries the attempts it took, and goes on.
    assert_eq!(fixture.notify(never, "voter-1").await, Notified::Delivered);
    assert_eq!(fixture.notify(lost, "voter-4").await, Notified::Delivered);
    assert_eq!(fixture.marker(lost).await.unwrap().attempts, 4);

    // No more than the limit are taken at once.
    for _ in 0..2 {
        let more = vote().await;
        fixture.age(more, overdue).await;
    }
    assert_eq!(fixture.take_overdue(1).await.len(), 1);
}
