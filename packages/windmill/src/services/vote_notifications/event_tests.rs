// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! When a voter has cast all their ballots, as the voter event of a vote
//! says it, against a real PostgreSQL with synthetic data only. Run with
//! the tests of [`super::tests`], whose fixture these use.

use super::event::{all_ballots_cast, load_vote, required_elections, Vote};
use super::notify::Notified;
use super::tests::{one_key, username_of, Fixture, MockEndpoint, DAY};
use crate::services::cast_votes::CastVoteStatus;
use serde_json::json;
use uuid::Uuid;

/// An endpoint nothing is sent to: these tests read the event only.
const NO_ENDPOINT: &str = "http://receiver.invalid/";

impl Fixture {
    async fn load(&self, vote: Uuid) -> Vote {
        load_vote(&self.client, &self.tenant, &self.event, &vote)
            .await
            .unwrap()
            .unwrap()
    }

    /// Whether the voter of `vote` has cast all their ballots, in a session
    /// authorized for `authorized` elections: now, and before the vote.
    async fn finished(&self, vote: Uuid, authorized: Option<&[String]>) -> (bool, bool) {
        let vote = self.load(vote).await;
        let required = required_elections(&self.client, &vote, authorized)
            .await
            .unwrap();
        (
            all_ballots_cast(&self.client, &vote, &required, false)
                .await
                .unwrap(),
            all_ballots_cast(&self.client, &vote, &required, true)
                .await
                .unwrap(),
        )
    }

    /// Sets the contests of the ballot styles of `election`, each acclaimed
    /// or not.
    async fn set_contests(&self, election: Uuid, acclaimed: &[bool]) {
        let contests: Vec<_> = acclaimed
            .iter()
            .enumerate()
            .map(|(index, is_acclaimed)| {
                json!({"id": format!("contest-{index}"), "is_acclaimed": is_acclaimed})
            })
            .collect();
        self.client
            .execute(
                "UPDATE sequent_backend.ballot_style SET ballot_eml = $3 \
                 WHERE election_event_id = $1 AND election_id = $2",
                &[
                    &self.event,
                    &election,
                    &json!({"contests": contests}).to_string(),
                ],
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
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

    let vote = fixture.vote("voter-1", first).await;
    let loaded = fixture.load(vote).await;
    let mut required = required_elections(&fixture.client, &loaded, None)
        .await
        .unwrap();
    required.sort();
    let mut expected = vec![first, second];
    expected.sort();
    assert_eq!(required, expected);
    assert_eq!(fixture.finished(vote, None).await, (false, false));

    // The event names the voter and the election, never the area.
    let event = loaded.event(Some(username_of("voter-1")), false);
    assert_eq!(event.event_id, vote);
    assert_eq!(event.election_id, first);
    assert_eq!(event.tenant_id, fixture.tenant);
    assert_eq!(event.election_event_id, fixture.event);
    assert_eq!(event.voter_id, "voter-1");
    assert_eq!(event.cast_at, loaded.created_at);
    assert!(!serde_json::to_string(&event)
        .unwrap()
        .contains(&fixture.area.to_string()));

    // Another voter's vote in the second election finishes nobody.
    let other = fixture.vote("voter-2", second).await;
    assert_eq!(fixture.finished(other, None).await, (false, false));
    assert_eq!(fixture.finished(vote, None).await, (false, false));

    // The vote that finishes: all ballots are cast with it, not before it.
    let finishing = fixture.vote("voter-1", second).await;
    assert_eq!(fixture.finished(finishing, None).await, (true, false));
    // A revote in either election finds them cast before it too.
    for election in [second, first] {
        let revote = fixture.vote("voter-1", election).await;
        assert_eq!(fixture.finished(revote, None).await, (true, true));
    }
    // Read again later, the first vote sees the voter's later votes; before
    // it there was none.
    assert_eq!(fixture.finished(vote, None).await, (true, false));
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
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
    let vote = fixture.vote("scoped", first).await;
    assert_eq!(fixture.finished(vote, Some(&scoped)).await, (true, false));
    // A session authorized for both, and one whose authorized elections are
    // not known, still have one to vote in.
    let both = [first.to_string(), second.to_string()];
    assert_eq!(fixture.finished(vote, Some(&both)).await, (false, false));
    assert_eq!(fixture.finished(vote, None).await, (false, false));
    // A session authorized for none of the area's elections finishes
    // nothing: there is nothing to have finished.
    let none = [Uuid::new_v4().to_string()];
    assert_eq!(fixture.finished(vote, Some(&none)).await, (false, false));
    assert_eq!(fixture.finished(vote, Some(&[])).await, (false, false));

    // The task carries the session's elections to the notification.
    let endpoint = MockEndpoint::start(&[]).await;
    let sending = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let other = sending.add_election().await;
    let vote = sending.vote("scoped", sending.election).await;
    assert_eq!(
        sending.notify(vote, "scoped", 1).await,
        Notified::Nothing("no_notification")
    );
    let mut cast = sending.cast(vote, "scoped");
    cast.authorized_election_ids = Some(vec![sending.election.to_string()]);
    let http = super::notify::http_client().unwrap();
    assert_eq!(
        super::notify::notify_vote_cast(&sending.pool, &http, &cast, 1).await,
        Notified::Delivered
    );
    // A later vote in the other election, in a session whose elections are
    // not known, has both to count: for it the voter had one left before,
    // so it sends the notification again, with the same ID.
    let later = sending.vote("scoped", other).await;
    assert_eq!(
        sending.notify(later, "scoped", 1).await,
        Notified::Delivered
    );
    assert_eq!(endpoint.bodies().len(), 2);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn an_election_whose_contests_are_all_acclaimed_needs_no_vote() {
    let fixture = Fixture::new(NO_ENDPOINT, one_key(), DAY).await;
    let voted = fixture.election;
    let acclaimed = fixture.add_election().await;
    let partly = fixture.add_election().await;
    fixture.set_contests(voted, &[false, false]).await;
    fixture.set_contests(acclaimed, &[true, true]).await;
    fixture.set_contests(partly, &[true, false]).await;

    // The election with one contest left to vote on still needs its vote.
    let vote = fixture.vote("voter-1", voted).await;
    assert_eq!(fixture.finished(vote, None).await, (false, false));
    // The fully acclaimed one never has a vote, and is not waited for.
    let vote = fixture.vote("voter-1", partly).await;
    assert_eq!(fixture.finished(vote, None).await, (true, false));

    // An election with no contests, or with a ballot style that cannot be
    // read, is waited for: neither says there is no ballot.
    let empty = fixture.add_election().await;
    fixture.set_contests(empty, &[]).await;
    assert_eq!(fixture.finished(vote, None).await, (false, false));
    fixture
        .client
        .execute(
            "UPDATE sequent_backend.ballot_style SET ballot_eml = 'not json' \
             WHERE election_event_id = $1 AND election_id = $2",
            &[&fixture.event, &empty],
        )
        .await
        .unwrap();
    assert_eq!(fixture.finished(vote, None).await, (false, false));
    let vote = fixture.vote("voter-1", empty).await;
    assert_eq!(fixture.finished(vote, None).await, (true, false));
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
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
        assert_eq!(fixture.finished(vote, None).await, (last, false));
        let expected = if last {
            Notified::Delivered
        } else {
            Notified::Nothing("no_notification")
        };
        assert_eq!(fixture.notify(vote, "voter-1", 1).await, expected);
    }
    assert_eq!(endpoint.bodies().len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable database fixture"]
async fn only_valid_votes_count() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;
    let second = fixture.add_election().await;

    let first = fixture.vote("voter-1", fixture.election).await;
    // A vote still to be confirmed, and one that was discarded, leave their
    // election without a vote.
    let pending = fixture
        .vote_as("voter-1", second, CastVoteStatus::InProgress)
        .await;
    assert_eq!(fixture.finished(first, None).await, (false, false));
    assert_eq!(fixture.finished(pending, None).await, (false, false));
    fixture.set_status(pending, CastVoteStatus::Discarded).await;
    assert_eq!(fixture.finished(pending, None).await, (false, false));
    assert_eq!(
        fixture.notify(pending, "voter-1", 1).await,
        Notified::Nothing("vote_not_valid")
    );

    // A revote that is still in progress does not take the voter's earlier
    // valid vote in the election away, and is not what finishes them.
    let valid = fixture.vote("voter-1", second).await;
    let revote = fixture
        .vote_as("voter-1", second, CastVoteStatus::InProgress)
        .await;
    assert_eq!(fixture.finished(valid, None).await, (true, false));
    assert_eq!(
        fixture.notify(valid, "voter-1", 1).await,
        Notified::Delivered
    );
    assert!(matches!(
        fixture.notify(revote, "voter-1", 1).await,
        Notified::Retry(_)
    ));
    // Once it is valid it is a revote like any other.
    fixture.set_status(revote, CastVoteStatus::Valid).await;
    assert_eq!(fixture.finished(revote, None).await, (true, true));
    assert_eq!(
        fixture.notify(revote, "voter-1", 2).await,
        Notified::Nothing("duplicate")
    );
    assert_eq!(endpoint.bodies().len(), 1);
}
