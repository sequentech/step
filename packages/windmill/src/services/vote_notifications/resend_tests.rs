// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The notifications an administrator sends again, against a real PostgreSQL
//! and a mock endpoint (see [`test_fixture`](super::test_fixture)).

use super::notify::Notified;
use super::resend::{resend, resend_by, Resent, Unsent, INTERVAL};
use super::status::{State, Status};
use super::test_fixture::{is_backoff, one_key, username_of, Fixture, MockEndpoint, DAY, POLICIES};
use crate::postgres::cast_vote::{
    compare_and_set_cast_vote_status, discard_voter_cast_votes, reopen_vote_notifications,
    VotersToReopen,
};
use crate::services::cast_votes::CastVoteStatus;
use chrono::{SubsecRound, Utc};
use futures::future::join_all;
use sequent_core::types::vote_notification::VoteNotificationPolicy;
use serde_json::json;
use std::collections::HashSet;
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
        let before = Utc::now().trunc_subsecs(6);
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

    // Nor those of another election event, the ones discarded while
    // notifications were off, the ones that no notification is decided on
    // with, or any when nothing is asked for.
    let elsewhere = other_event.vote_in("voter", &failed).await;
    let discarded = fixture.vote_in("discarded", &State::default()).await;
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
    for vote in [elsewhere, without_area, asked_for] {
        assert_eq!(fixture.state(vote).await, failed);
    }
    assert_eq!(fixture.state(discarded).await, State::default());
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

/// As when a voter is disabled, which discards their votes, and enabled
/// again.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_notification_of_a_discarded_vote_is_sent_for_the_next_one() {
    let endpoint = MockEndpoint::start(&[(422, "{}"), (422, "{}")]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let mut discarded = Vec::new();
    for voter in ["voting-again", "gone"] {
        let vote = fixture.vote(voter, fixture.election).await;
        assert_eq!(fixture.notify(voter).await, Notified::Failed);
        fixture.set_status(vote, CastVoteStatus::Discarded).await;
        discarded.push(vote);
    }
    // It is the same notification, which was refused.
    let next = fixture.vote("voting-again", fixture.election).await;
    assert_eq!(
        fixture.notify("voting-again").await,
        Notified::Nothing("already_notified")
    );
    let not_due = State::settled(Status::NotDue, None);
    assert_eq!(fixture.state(next).await, not_due);

    assert_eq!(fixture.resend(&[Unsent::Failed]).await.votes, 2);
    for vote in &discarded {
        fixture.come_due(*vote).await;
    }
    assert_eq!(fixture.notify("voting-again").await, Notified::Delivered);
    let id = Some(fixture.notification_id("voting-again"));
    assert_eq!(
        fixture.state(discarded[0]).await,
        State::settled(Status::Delivered, id)
    );
    assert_eq!(fixture.claims(&endpoint)[2]["notification_id"], json!(id));
    // Without another vote there is nothing to notify of.
    assert_eq!(
        fixture.notify("gone").await,
        Notified::Nothing("no_notification")
    );
    assert_eq!(fixture.state(discarded[1]).await, not_due);
    assert_eq!(endpoint.bodies().len(), 3);
}

/// A discarded vote that was left without its notification cannot be sent
/// again: the vote that gives it now is.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_notification_of_a_discarded_vote_is_not_lost_when_they_are_turned_off() {
    let endpoint = MockEndpoint::start(&[(503, "{}")]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let discarded = fixture.vote("voter-1", fixture.election).await;
    let outcome = fixture.notify("voter-1").await;
    assert!(matches!(outcome, Notified::Retry(_)), "{outcome:?}");
    fixture
        .set_status(discarded, CastVoteStatus::Discarded)
        .await;
    let next = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("waiting")
    );
    let not_due = State::settled(Status::NotDue, None);
    assert_eq!(fixture.state(next).await, not_due);

    // They are off when it is to be sent again.
    fixture
        .set_event_policy(VoteNotificationPolicy::Disabled)
        .await;
    fixture.come_due(discarded).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("disabled")
    );
    fixture
        .set_event_policy(VoteNotificationPolicy::AllBallotsCast)
        .await;

    let resent = fixture.resend(&[Unsent::Off]).await;
    assert_eq!((resent.votes, resent.voters), (1, 1));
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    let id = Some(fixture.notification_id("voter-1"));
    assert_eq!(
        fixture.state(next).await,
        State::settled(Status::Delivered, id)
    );
    assert_eq!(fixture.state(discarded).await, State::default());
    assert_eq!(endpoint.bodies().len(), 2);
}

/// As when a voter is disabled at the same time.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_discarded_meanwhile_is_left_pending_only_with_a_notification() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let failed = State::settled(Status::Failed, Some(Uuid::new_v4()));
    let off = fixture.vote_in("voter-1", &State::default()).await;
    let refused = fixture.vote_in("voter-1", &failed).await;

    let mut disabling = fixture.pool.get().await.unwrap();
    let discard = disabling.transaction().await.unwrap();
    discard_voter_cast_votes(&discard, &fixture.tenant, &fixture.event, "voter-1")
        .await
        .unwrap();
    let mut client = fixture.pool.get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    let reopening: i32 = transaction
        .query_one("SELECT pg_backend_pid()", &[])
        .await
        .unwrap()
        .get(0);
    let reopen = async {
        let next = VotersToReopen {
            after: "",
            votes: 10,
            due_at: Utc::now(),
            interval: INTERVAL,
        };
        reopen_vote_notifications(
            &transaction,
            &fixture.tenant,
            &fixture.event,
            &[Some(Status::Failed), None],
            &next,
        )
        .await
        .unwrap()
    };
    let commit = async {
        fixture.wait_until_blocked(reopening).await;
        discard.commit().await.unwrap();
    };
    let (reopened, ()) = tokio::join!(reopen, commit);
    transaction.commit().await.unwrap();

    assert_eq!((reopened.votes, reopened.voters), (1, 1));
    assert_eq!(fixture.state(off).await, State::default());
    assert_eq!(fixture.status(refused).await, Some(Status::Pending));
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_confirmed_after_its_window_is_notified_of_when_it_is_sent_again() {
    let endpoint = MockEndpoint::start(&[(503, "{}")]).await;
    let window = 3600;
    let fixture = Fixture::new(&endpoint.url, one_key(), window).await;
    let second = fixture.add_election().await;
    let early = fixture
        .vote_as("voter-1", fixture.election, CastVoteStatus::InProgress)
        .await;
    let late = fixture.vote("voter-1", second).await;
    for vote in [early, late] {
        fixture.age(vote, 10.0 * window as f64).await;
    }
    assert_eq!(fixture.notify("voter-1").await, Notified::Expired);
    assert_eq!(
        fixture.state(early).await,
        State::settled(Status::Expired, None)
    );
    let not_due = State::settled(Status::NotDue, None);
    assert_eq!(fixture.state(late).await, not_due);

    // The later vote carries the notification. It was not left pending
    // itself, and has a whole window all the same.
    fixture.set_status(early, CastVoteStatus::Valid).await;
    assert_eq!(fixture.resend(&[Unsent::Expired]).await.votes, 1);
    let outcome = fixture.notify("voter-1").await;
    assert!(is_backoff(&outcome, Duration::ZERO), "{outcome:?}");
    assert_eq!(fixture.state(early).await, not_due);
    fixture.come_due(late).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    let id = Some(fixture.notification_id("voter-1"));
    assert_eq!(
        fixture.state(late).await,
        State::settled(Status::Delivered, id)
    );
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

/// The status of a vote when it is cast, when its voter casts the next one
/// and long after.
const FATES: [[CastVoteStatus; 3]; 7] = {
    use CastVoteStatus::{Discarded, InProgress, Valid};
    [
        [Valid, Valid, Valid],
        [Valid, Discarded, Discarded],
        [InProgress, Valid, Valid],
        [InProgress, Discarded, Discarded],
        [InProgress, InProgress, Valid],
        [InProgress, InProgress, Discarded],
        [InProgress, InProgress, InProgress],
    ]
};

/// What a vote can be: in one of two elections, with notifications on or
/// off, and one of the [`FATES`].
const VOTE_KINDS: usize = 2 * 2 * FATES.len();
const VOTES: u32 = 3;

impl Fixture {
    /// Confirms or discards a vote that is still in progress.
    async fn resolve(&self, vote: Uuid, status: CastVoteStatus) {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        compare_and_set_cast_vote_status(
            &transaction,
            &self.tenant.to_string(),
            &self.event.to_string(),
            &vote,
            CastVoteStatus::InProgress,
            status,
        )
        .await
        .unwrap();
        transaction.commit().await.unwrap();
    }

    /// Discards the votes of a voter, as when the voter is disabled.
    async fn discard_votes_of(&self, voter: &str) {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        discard_voter_cast_votes(&transaction, &self.tenant, &self.event, voter)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
    }

    /// Casts the votes of `voter`, whose kinds are the digits of `history`,
    /// each with its task, unless this is lost. Returns them with the status
    /// that the ones still in progress have long after.
    async fn vote_through(
        &self,
        voter: &str,
        elections: [Uuid; 2],
        history: usize,
    ) -> Vec<(Uuid, CastVoteStatus)> {
        let mut votes = Vec::new();
        for position in 0..VOTES {
            let kind = history / VOTE_KINDS.pow(position) % VOTE_KINDS;
            let [cast, next, long_after] = FATES[kind / 4];
            let vote = self.vote_as(voter, elections[kind % 2], cast).await;
            if kind / 2 % 2 == 1 {
                self.set_state(vote, &State::default()).await;
            } else if history % 4 != position as usize {
                self.notify(voter).await;
            }
            // A valid vote is only discarded with all the others.
            if [cast, next] == [CastVoteStatus::Valid, CastVoteStatus::Discarded] {
                self.discard_votes_of(voter).await;
            } else {
                self.resolve(vote, next).await;
            }
            votes.push((vote, long_after));
        }
        votes
    }
}

/// Whatever happened to the votes, once the ones not notified of are sent
/// again the receiver has accepted each notification they give, and none
/// twice.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn each_notification_was_accepted_once_when_all_are_sent_again() {
    const EVERY: usize = 109;
    let script: Vec<(u16, &str)> = (0..VOTE_KINDS.pow(VOTES))
        .map(|n| ([202, 422, 503][n % 3], "{}"))
        .collect();
    for (policy, revote) in POLICIES {
        let endpoint = MockEndpoint::start(&script).await;
        let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
        fixture.set_event_policies(policy, revote).await;
        let elections = [fixture.election, fixture.add_election().await];
        let voters: Vec<(String, usize)> = (0..VOTE_KINDS.pow(VOTES))
            .step_by(EVERY)
            .map(|history| (format!("voter-{history}"), history))
            .collect();
        let mut votes = Vec::new();
        for voters in voters.chunks(50) {
            let cast = voters
                .iter()
                .map(|(voter, history)| fixture.vote_through(voter, elections, *history));
            votes.extend(join_all(cast).await.into_iter().flatten());
        }

        // Long after, nothing is pending and the endpoint is up.
        fixture.age_all(10.0 * DAY as f64).await;
        fixture.review_until_settled().await;
        for (vote, status) in votes {
            fixture.resolve(vote, status).await;
        }
        let mut accepted = fixture.accepted(&endpoint, &script);
        let endpoint = MockEndpoint::start(&[]).await;
        fixture
            .change_settings(|settings| settings["webhook"]["endpoint"] = json!(endpoint.url))
            .await;
        fixture.resend(&ALL).await;
        // The ones never confirmed stay pending.
        for _ in 0..3 {
            fixture.review().await;
        }

        accepted.extend(fixture.accepted(&endpoint, &[]));
        let once: HashSet<&String> = accepted.iter().collect();
        assert_eq!(once.len(), accepted.len(), "{policy} {revote}");
        let usernames = voters
            .iter()
            .map(|(voter, _)| (voter.clone(), username_of(voter)))
            .collect();
        let given = fixture.given(&usernames).await;
        assert!(!given.is_empty());
        for id in &given {
            assert!(once.contains(id), "{policy} {revote} {id}");
        }
    }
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
