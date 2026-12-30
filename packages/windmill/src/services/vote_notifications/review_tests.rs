// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The state a decision writes on the votes and the review's scan of the
//! due ones, against the database of [`super::test_fixture`].

use super::notify::Notified;
use super::status::{self, Status, GRACE};
use super::test_fixture::{one_key, Fixture, MockEndpoint, DAY};
use crate::services::cast_votes::CastVoteStatus;
use chrono::{Duration as ChronoDuration, Utc};
use serde_json::{json, Value};

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_outcome_is_written_on_the_vote_that_carries_it() {
    let endpoint = MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#)]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let refused = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.state(refused).await, (Some(Status::Pending), None));
    assert_eq!(fixture.notify("voter-1").await, Notified::Failed);
    assert_eq!(fixture.state(refused).await, (Some(Status::Failed), None));

    // The elections of the session stay in the vote's annotations, with
    // the others as they were.
    let authorized = [fixture.election.to_string()];
    let delivered = fixture
        .vote_with(
            "voter-2",
            fixture.election,
            CastVoteStatus::Valid,
            Some(&authorized),
        )
        .await;
    assert_eq!(fixture.notify("voter-2").await, Notified::Delivered);
    assert_eq!(
        fixture.state(delivered).await,
        (Some(Status::Delivered), None)
    );
    let annotations: Value = fixture
        .client
        .query_one(
            "SELECT annotations FROM sequent_backend.cast_vote WHERE id = $1",
            &[&delivered],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(annotations["ip"], json!("203.0.113.1"));
    assert_eq!(
        status::authorized_election_ids(Some(&annotations)),
        Some(authorized.to_vec())
    );

    // A vote that carries nothing is cleared; the reason is in the log.
    let revote = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("already_notified")
    );
    assert_eq!(fixture.state(revote).await, (None, None));

    let expired = fixture.vote("voter-3", fixture.election).await;
    fixture.age(expired, DAY as f64 + 1.0).await;
    assert_eq!(fixture.notify("voter-3").await, Notified::Expired);
    assert_eq!(fixture.state(expired).await, (Some(Status::Failed), None));
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_claim_keeps_other_decisions_away_until_it_runs_out() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    // An attempt in flight: its claim moved the next attempt ahead.
    let vote = fixture.vote("voter-1", fixture.election).await;
    fixture
        .set_state(
            vote,
            Some(Status::Pending),
            Some(Utc::now() + ChronoDuration::seconds(60)),
        )
        .await;
    // A revote meanwhile carries nothing.
    let revote = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("not_due")
    );
    assert_eq!(fixture.state(revote).await, (None, None));
    assert!(endpoint.bodies().is_empty());

    // The worker stopped and the claim ran out: the vote is decided on
    // again, and sent.
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(fixture.state(vote).await, (Some(Status::Delivered), None));
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("nothing_pending")
    );

    // A vote cast while its tenant had no notifications carries none.
    let unmarked = fixture.vote("voter-2", fixture.election).await;
    fixture.set_state(unmarked, None, None).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("nothing_pending")
    );
    assert_eq!(fixture.state(unmarked).await, (None, None));
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_review_finds_the_voters_whose_votes_are_due() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let overdue = GRACE.as_secs_f64() + 20.0;
    let mut voters = 0;
    let mut vote = || {
        voters += 1;
        let fixture = &fixture;
        let voter = format!("voter-{voters}");
        async move { (fixture.vote(&voter, fixture.election).await, voter) }
    };

    // Never decided on: due once its task had time to run.
    let (never, never_voter) = vote().await;
    fixture.age(never, overdue).await;
    // Cast a moment ago: its task is on its way.
    let (fresh, _) = vote().await;
    // To be sent again later.
    let (waiting, _) = vote().await;
    fixture.age(waiting, overdue).await;
    fixture
        .set_state(
            waiting,
            Some(Status::Pending),
            Some(Utc::now() + ChronoDuration::seconds(60)),
        )
        .await;
    // To be sent again now: its time has come.
    let (retry, retry_voter) = vote().await;
    fixture
        .set_state(
            retry,
            Some(Status::Pending),
            Some(Utc::now() - ChronoDuration::seconds(20)),
        )
        .await;
    // Delivered, and carrying nothing.
    let (settled, _) = vote().await;
    fixture.age(settled, overdue).await;
    fixture
        .set_state(settled, Some(Status::Delivered), None)
        .await;
    let (unmarked, _) = vote().await;
    fixture.age(unmarked, overdue).await;
    fixture.set_state(unmarked, None, None).await;
    // Two due votes of one voter: the voter is listed once.
    let (twice, twice_voter) = vote().await;
    fixture.age(twice, overdue).await;
    let again = fixture.vote(&twice_voter, fixture.election).await;
    fixture.age(again, overdue).await;

    let mut expected = vec![never_voter, retry_voter, twice_voter];
    expected.sort();
    assert_eq!(fixture.due(100_000).await, expected);
    // The review only reads: the voters stay due until they are decided on.
    assert_eq!(fixture.due(100_000).await, expected);
    for vote in [fresh, waiting] {
        assert_eq!(fixture.status(vote).await, Some(Status::Pending));
    }

    for voter in &expected {
        assert_eq!(fixture.notify(voter).await, Notified::Delivered);
    }
    assert!(fixture.due(100_000).await.is_empty());
    assert_eq!(endpoint.bodies().len(), 3);

    // No more than the limit are listed at once.
    for _ in 0..2 {
        let (more, _) = vote().await;
        fixture.age(more, overdue).await;
    }
    assert_eq!(fixture.due(100_000).await.len(), 2);
    assert_eq!(fixture.due_anywhere(1).await, 1);
}
