// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! When a voter has cast all their ballots, as their committed votes say it,
//! against the database of [`super::test_fixture`].

use super::event::tests::style_eml;
use super::event::AreaElections;
use super::notify::Notified;
use super::test_fixture::{one_key, Fixture, MockEndpoint, DAY};
use crate::services::cast_votes::CastVoteStatus;
use chrono::{Duration as ChronoDuration, Utc};
use sequent_core::ballot::VotingStatusChannel;
use serde_json::json;
use uuid::Uuid;

/// An endpoint nothing is sent to: these tests read the votes only.
const NO_ENDPOINT: &str = "http://receiver.invalid/";

impl Fixture {
    /// The elections of the fixture's area that have a ballot.
    async fn area_elections(&self) -> Vec<Uuid> {
        let mut client = self.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        let area = AreaElections::load(&transaction, &self.tenant, &self.event, &self.area)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        let mut elections: Vec<Uuid> = area.elections.iter().map(|election| election.id).collect();
        elections.sort();
        elections
    }

    /// Sets the contests of the ballot styles of `election`, each acclaimed
    /// or not.
    async fn set_contests(&self, election: Uuid, acclaimed: &[bool]) {
        let acclaimed: Vec<_> = acclaimed.iter().copied().map(Some).collect();
        self.client
            .execute(
                "UPDATE sequent_backend.ballot_style SET ballot_eml = $3 \
                 WHERE election_event_id = $1 AND election_id = $2",
                &[&self.event, &election, &style_eml(&acclaimed)],
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_voter_has_finished_once_every_election_published_for_the_area_has_a_vote() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let first = fixture.election;
    let second = fixture.add_election().await;
    // The voter's area has two elections. A third is published for another
    // area only and a fourth is in a publication that was never published.
    let (elsewhere, unpublished) = (Uuid::new_v4(), Uuid::new_v4());
    fixture.publish(true, &[(elsewhere, Uuid::new_v4())]).await;
    fixture.publish(false, &[(unpublished, fixture.area)]).await;
    // A style of an election published twice counts once.
    fixture.publish(true, &[(second, fixture.area)]).await;
    let mut expected = vec![first, second];
    expected.sort();
    assert_eq!(fixture.area_elections().await, expected);

    fixture.vote("voter-1", first).await;
    assert_eq!(fixture.completion("voter-1").await, None);
    // Another voter's vote in the second election finishes nobody.
    fixture.vote("voter-2", second).await;
    assert_eq!(fixture.completion("voter-1").await, None);
    assert_eq!(fixture.completion("voter-2").await, None);

    // The vote that finishes: all ballots are cast with it. Revotes after it
    // change nothing.
    let finishing = fixture.vote("voter-1", second).await;
    assert_eq!(fixture.completion("voter-1").await, Some(finishing));
    for election in [second, first] {
        fixture.vote("voter-1", election).await;
        assert_eq!(fixture.completion("voter-1").await, Some(finishing));
    }
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_voter_authorized_for_some_elections_has_finished_once_those_have_a_vote() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let first = fixture.election;
    let second = fixture.add_election().await;

    // A session authorized for one of the area's two elections, and for one
    // that is not of the area; the IDs are compared as IDs, whatever their
    // case, and one that is not an ID names no election.
    let scoped = [
        first.to_string().to_uppercase(),
        Uuid::new_v4().to_string(),
        "not-an-id".to_string(),
    ];
    let vote = fixture
        .vote_with("scoped", first, CastVoteStatus::Valid, Some(&scoped))
        .await;
    assert_eq!(fixture.completion("scoped").await, Some(vote));
    // A session authorized for both, and one whose authorized elections are
    // not known, still have one to vote in.
    let both = [first.to_string(), second.to_string()];
    fixture
        .vote_with("both", first, CastVoteStatus::Valid, Some(&both))
        .await;
    assert_eq!(fixture.completion("both").await, None);
    fixture.vote("unknown", first).await;
    assert_eq!(fixture.completion("unknown").await, None);

    // The vote carries the session's elections to the notification.
    let endpoint = MockEndpoint::start(&[]).await;
    let sending = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let other = sending.add_election().await;
    sending.vote("unscoped", sending.election).await;
    assert_eq!(
        sending.notify("unscoped").await,
        Notified::Nothing("no_notification")
    );
    let authorized = [sending.election.to_string()];
    sending
        .vote_with(
            "scoped",
            sending.election,
            CastVoteStatus::Valid,
            Some(&authorized),
        )
        .await;
    assert_eq!(sending.notify("scoped").await, Notified::Delivered);
    // A later vote in the other election, in a session whose elections are
    // not known: the voter was notified of already.
    sending.vote("scoped", other).await;
    assert_eq!(
        sending.notify("scoped").await,
        Notified::Nothing("already_notified")
    );
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn an_election_whose_contests_are_all_acclaimed_needs_no_vote() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let voted = fixture.election;
    let acclaimed = fixture.add_election().await;
    let partly = fixture.add_election().await;
    fixture.set_contests(voted, &[false, false]).await;
    fixture.set_contests(acclaimed, &[true, true]).await;
    fixture.set_contests(partly, &[true, false]).await;

    // The election with one contest left to vote on still needs its vote.
    fixture.vote("voter-1", voted).await;
    assert_eq!(fixture.completion("voter-1").await, None);
    // The fully acclaimed one never has a vote, and is not waited for.
    let vote = fixture.vote("voter-1", partly).await;
    assert_eq!(fixture.completion("voter-1").await, Some(vote));

    // An election with no contests, or with a ballot style that cannot be
    // read, is waited for: neither says there is no ballot.
    let empty = fixture.add_election().await;
    fixture.set_contests(empty, &[]).await;
    assert_eq!(fixture.completion("voter-1").await, None);
    fixture
        .client
        .execute(
            "UPDATE sequent_backend.ballot_style SET ballot_eml = 'not json' \
             WHERE election_event_id = $1 AND election_id = $2",
            &[&fixture.event, &empty],
        )
        .await
        .unwrap();
    assert_eq!(fixture.completion("voter-1").await, None);
    let vote = fixture.vote("voter-1", empty).await;
    assert_eq!(fixture.completion("voter-1").await, Some(vote));
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn an_election_that_was_not_open_at_the_vote_is_not_waited_for() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let open = fixture.election;
    let closed = fixture.add_election().await;
    let later = fixture.add_election().await;
    let at = |minutes: i64| json!(Utc::now() + ChronoDuration::minutes(minutes));
    // Closed ten minutes ago, and opening in ten minutes.
    fixture
        .set_election_status(
            closed,
            json!({
                "voting_status": "CLOSED",
                "voting_period_dates": {
                    "first_started_at": at(-60), "last_started_at": at(-60),
                    "first_stopped_at": at(-10), "last_stopped_at": at(-10),
                },
            }),
        )
        .await;
    fixture
        .set_election_status(later, json!({"voting_status": "NOT_STARTED"}))
        .await;

    // The voting portal sends a voter who voted in the open election to the
    // end of voting: they have finished.
    let vote = fixture.vote("voter-1", open).await;
    assert_eq!(fixture.completion("voter-1").await, Some(vote));
    // A vote cast while the closed election was still open needed one there.
    let early = fixture.vote("voter-2", open).await;
    fixture.age(early, 30.0 * 60.0).await;
    assert_eq!(fixture.completion("voter-2").await, None);
    // A vote accepted in a grace period, after its election closed, counts
    // for it: here it finishes a voter whose earlier vote left it to vote
    // in.
    let before = fixture.vote("voter-3", open).await;
    fixture.age(before, 30.0 * 60.0).await;
    let grace = fixture.vote("voter-3", closed).await;
    assert_eq!(fixture.completion("voter-3").await, Some(grace));

    // A kiosk vote reads the kiosk channel, which none of them opened: its
    // own election is the only one it needs.
    let kiosk = fixture
        .insert_vote(
            &fixture.client,
            "voter-4",
            later,
            CastVoteStatus::Valid,
            VotingStatusChannel::KIOSK,
            None,
        )
        .await;
    assert_eq!(fixture.completion("voter-4").await, Some(kiosk));
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn an_election_first_published_after_the_vote_is_not_waited_for() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let (first, added) = (fixture.election, Uuid::new_v4());
    fixture.open_election(added).await;
    let both = [(first, fixture.area), (added, fixture.area)];
    let vote = fixture.vote("voter-1", first).await;

    // The voter could not vote in it then.
    fixture.publish_again(&both).await;
    assert_eq!(fixture.completion("voter-1").await, Some(vote));
    fixture.vote("voter-2", first).await;
    assert_eq!(fixture.completion("voter-2").await, None);

    // Publishing the same ballots again does not change what the voters
    // could vote in.
    fixture.publish_again(&both).await;
    assert_eq!(fixture.completion("voter-1").await, Some(vote));
    assert_eq!(fixture.completion("voter-2").await, None);
    let last = fixture.vote("voter-2", added).await;
    assert_eq!(fixture.completion("voter-2").await, Some(last));
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_voter_with_five_ballots_is_notified_of_by_the_fifth() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let mut elections = vec![fixture.election];
    for _ in 0..4 {
        elections.push(fixture.add_election().await);
    }
    for (cast, election) in elections.iter().enumerate() {
        let vote = fixture.vote("voter-1", *election).await;
        let last = cast == elections.len() - 1;
        assert_eq!(fixture.completion("voter-1").await, last.then_some(vote));
        let expected = if last {
            Notified::Delivered
        } else {
            Notified::Nothing("no_notification")
        };
        assert_eq!(fixture.notify("voter-1").await, expected);
    }
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn only_valid_votes_count() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;

    fixture.vote("voter-1", fixture.election).await;
    // A vote still to be confirmed, and one that was discarded, leave their
    // election without a vote.
    let pending = fixture
        .vote_as("voter-1", second, CastVoteStatus::InProgress)
        .await;
    assert_eq!(fixture.completion("voter-1").await, None);
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("waiting_for_confirmation")
    );
    fixture.set_status(pending, CastVoteStatus::Discarded).await;
    assert_eq!(fixture.completion("voter-1").await, None);
    fixture.come_due(pending).await;
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("no_notification")
    );

    // A revote that is still in progress does not take the voter's earlier
    // valid vote in the election away, and is not what finishes them.
    let valid = fixture.vote("voter-1", second).await;
    assert_eq!(fixture.completion("voter-1").await, Some(valid));
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    let revote = fixture
        .vote_as("voter-1", second, CastVoteStatus::InProgress)
        .await;
    assert_eq!(fixture.completion("voter-1").await, Some(valid));
    // Once it is valid it is a revote like any other.
    fixture.set_status(revote, CastVoteStatus::Valid).await;
    assert_eq!(fixture.completion("voter-1").await, Some(valid));
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("already_notified")
    );
    assert_eq!(endpoint.bodies().len(), 1);
}
