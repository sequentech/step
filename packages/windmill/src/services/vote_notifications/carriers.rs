// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Which of a voter's votes carries each notification their votes give.
//!
//! One vote carries a notification: its row keeps the notification's ID and
//! how it went. What a voter's votes give is read again at every decision,
//! because it changes when a vote is committed or confirmed after a later
//! one, or when the policies of the election event change. The notifications
//! to be sent are the given ones that no vote carries, so each is sent
//! whatever the order the votes are decided on, and no two votes send the
//! same one.

use crate::services::vote_notifications::event::{Given, Vote};
use crate::services::vote_notifications::status::Status;
use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::time::Duration;
use uuid::Uuid;

/// What a decision does with a voter's pending votes. A vote whose
/// notification is being sent, or is to be sent again later, is in none of
/// the lists.
#[derive(Debug)]
pub(super) struct Carriers<'a> {
    /// The notifications to be sent now, each with the vote that carries it,
    /// in the order they were given.
    pub due: Vec<(&'a Vote, &'a Given)>,
    /// The votes whose confirmation is awaited.
    pub unconfirmed: Vec<&'a Vote>,
    /// The votes whose confirmation did not come within the retry window.
    pub given_up: Vec<&'a Vote>,
    /// The votes that carry no notification.
    pub not_due: Vec<&'a Vote>,
}

/// Pairs the notifications of `given` that are to be sent now with the votes
/// that carry them. `votes` are all the votes of a voter in the order they
/// were cast, and `given` what the valid ones give.
///
/// A notification that no vote carries yet goes to the vote that gives it,
/// when that vote is not decided on, or was settled with none and is later
/// than a vote that is not decided on: what it gives depended on that one.
/// Otherwise it goes to the newest vote that is not decided on and gives
/// none itself, of the same election when the notification is of one.
pub(super) fn carriers<'a>(
    votes: &'a [Vote],
    given: &'a [Given],
    retry_window: Duration,
    now: DateTime<Utc>,
) -> Carriers<'a> {
    // Once it is due, a notification stays with its vote only while the
    // votes still give it.
    let carried_by = |vote: &Vote| {
        vote.notification.id.filter(|id| {
            !vote.notification.is_due(now) || given.iter().any(|given| given.id == *id)
        })
    };
    let undecided = |vote: &Vote| vote.notification.is_pending() && carried_by(vote).is_none();
    let carried: HashSet<Uuid> = votes.iter().filter_map(carried_by).collect();

    let free: Vec<&Vote> = votes
        .iter()
        .filter(|vote| vote.is_valid())
        .skip_while(|vote| !undecided(vote))
        .filter(|vote| undecided(vote) || vote.notification.status == Some(Status::NotDue))
        .collect();
    let gives_its_own = |vote: &Vote| {
        given
            .iter()
            .any(|given| given.vote_id == vote.id && !carried.contains(&given.id))
    };
    let mut spare: Vec<&Vote> = free
        .iter()
        .copied()
        .filter(|vote| undecided(vote) && !gives_its_own(vote))
        .collect();

    let mut due = Vec::new();
    for given in given {
        let carrier = if carried.contains(&given.id) {
            votes.iter().find(|vote| {
                vote.notification.is_due(now) && vote.notification.id == Some(given.id)
            })
        } else if let Some(own) = free.iter().find(|vote| vote.id == given.vote_id) {
            Some(*own)
        } else {
            spare
                .iter()
                .rposition(|vote| given.election_id.is_none_or(|id| id == vote.election_id))
                .map(|position| spare.remove(position))
        };
        if let Some(carrier) = carrier {
            due.push((carrier, given));
        }
    }
    let (in_progress, not_due): (Vec<&Vote>, Vec<&Vote>) = votes
        .iter()
        .filter(|vote| undecided(vote) && !due.iter().any(|(carrier, _)| carrier.id == vote.id))
        .partition(|vote| vote.is_in_progress());
    let (unconfirmed, given_up) = in_progress
        .into_iter()
        .partition(|vote| now < vote.since() + retry_window);
    Carriers {
        due,
        unconfirmed,
        given_up,
        not_due,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::cast_votes::CastVoteStatus;
    use crate::services::vote_notifications::event::tests::vote;
    use crate::services::vote_notifications::event::{completion, given};
    use crate::services::vote_notifications::settings::EventPolicies;
    use crate::services::vote_notifications::status::State;
    use sequent_core::types::vote_notification::VoteNotificationPolicy::{
        AllBallotsCast, EachElection,
    };
    use sequent_core::types::vote_notification::VoteNotificationRevotePolicy::{
        EveryVote, FirstVote,
    };

    const WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

    const POLICIES: [EventPolicies; 4] = [
        EventPolicies {
            notify: AllBallotsCast,
            revote: FirstVote,
        },
        EventPolicies {
            notify: AllBallotsCast,
            revote: EveryVote,
        },
        EventPolicies {
            notify: EachElection,
            revote: FirstVote,
        },
        EventPolicies {
            notify: EachElection,
            revote: EveryVote,
        },
    ];

    fn pending() -> State {
        State {
            status: Some(Status::Pending),
            ..State::default()
        }
    }

    /// A voter with a ballot in two elections, whose votes were cast at
    /// minutes 0, 1, 2…
    struct Voter {
        elections: [Uuid; 2],
        /// The votes the decisions read.
        votes: Vec<Vote>,
        /// The notifications the endpoint got.
        sent: Vec<Uuid>,
    }

    impl Voter {
        fn new() -> Self {
            Self {
                elections: [1, 2].map(Uuid::from_u128),
                votes: Vec::new(),
                sent: Vec::new(),
            }
        }

        /// A pending vote in the election with this index, not committed yet.
        fn cast(&self, election: usize, minute: i64) -> Vote {
            Vote {
                notification: pending(),
                ..vote(self.elections[election], minute)
            }
        }

        fn commit(&mut self, vote: Vote) -> Uuid {
            let id = vote.id;
            self.votes.push(vote);
            self.votes.sort_by_key(|vote| vote.created_at);
            id
        }

        fn given(&self, policies: &EventPolicies) -> Vec<Given> {
            let valid: Vec<&Vote> = self.votes.iter().filter(|vote| vote.is_valid()).collect();
            let completion = completion(valid.iter().copied(), |_| self.elections.to_vec());
            given(policies, &valid, completion.map(|vote| vote.id))
        }

        /// One decision, which sends what is due at `now` or, when the
        /// endpoint is `down`, leaves it to be sent again a day later.
        fn decide(&mut self, policies: &EventPolicies, now: DateTime<Utc>, down: bool) {
            let given = self.given(policies);
            let read = self.votes.clone();
            let carriers = carriers(&read, &given, WINDOW, now);
            let mut written: Vec<(Uuid, State)> = Vec::new();
            for (vote, given) in carriers.due {
                let state = if down {
                    State::pending(Some(given.id), now + chrono::Duration::days(1))
                } else {
                    self.sent.push(given.id);
                    State::settled(Status::Delivered, Some(given.id))
                };
                written.push((vote.id, state));
            }
            for vote in carriers.not_due {
                written.push((vote.id, State::settled(Status::NotDue, None)));
            }
            for vote in carriers.given_up {
                written.push((vote.id, State::settled(Status::Expired, None)));
            }
            for (id, state) in written {
                self.vote(id).notification = state;
            }
        }

        fn vote(&mut self, id: Uuid) -> &mut Vote {
            self.votes.iter_mut().find(|vote| vote.id == id).unwrap()
        }

        fn status(&mut self, id: Uuid) -> Option<Status> {
            self.vote(id).notification.status
        }
    }

    /// Every order of `items`.
    fn orders(items: Vec<usize>) -> Vec<Vec<usize>> {
        if items.is_empty() {
            return vec![Vec::new()];
        }
        let mut all = Vec::new();
        for position in 0..items.len() {
            let mut rest = items.clone();
            let first = rest.remove(position);
            for mut order in orders(rest) {
                order.insert(0, first);
                all.push(order);
            }
        }
        all
    }

    #[test]
    fn each_notification_is_sent_once_whatever_the_order_the_votes_are_decided_on() {
        const VOTES: usize = 4;
        let now = Utc::now();
        // The votes in either election, committed or confirmed in any order;
        // a decision after each, or only after the last when the tasks were
        // lost; and the endpoint up, or down until all of them were decided
        // on.
        for elections in 0..1 << VOTES {
            for order in orders((0..VOTES).collect()) {
                for (lost, down) in [(false, false), (true, false), (false, true)] {
                    for policies in &POLICIES {
                        let mut voter = Voter::new();
                        for (step, minute) in order.iter().enumerate() {
                            let vote = voter.cast((elections >> minute) & 1, *minute as i64);
                            voter.commit(vote);
                            if !lost || step == VOTES - 1 {
                                voter.decide(policies, now, down);
                            }
                        }
                        voter.decide(policies, now + chrono::Duration::days(2), false);
                        let mut given: Vec<Uuid> =
                            voter.given(policies).iter().map(|given| given.id).collect();
                        given.sort();
                        voter.sent.sort();
                        assert_eq!(
                            voter.sent, given,
                            "elections {elections:b}, order {order:?}, lost {lost}, \
                             down {down}, {policies:?}"
                        );
                        assert!(voter
                            .votes
                            .iter()
                            .all(|vote| !vote.notification.is_pending()));
                    }
                }
            }
        }
    }

    #[test]
    fn a_vote_carries_its_own_notification() {
        let now = Utc::now();
        // Every vote was decided on in its turn: each notification is on the
        // vote that gave it.
        for (policies, expected) in POLICIES.iter().zip([
            [false, true, false, false],
            [false, true, true, true],
            [true, true, false, false],
            [true, true, true, true],
        ]) {
            let mut voter = Voter::new();
            for (minute, notified) in expected.into_iter().enumerate() {
                let vote = voter.cast(minute % 2, minute as i64);
                let vote = voter.commit(vote);
                voter.decide(policies, now, false);
                let status = if notified {
                    Status::Delivered
                } else {
                    Status::NotDue
                };
                assert_eq!(voter.status(vote), Some(status), "{policies:?} {minute}");
            }
        }
    }

    #[test]
    fn a_vote_waits_for_its_confirmation_within_the_window() {
        let policies = &POLICIES[2];
        let mut voter = Voter::new();
        let vote = Vote {
            status: CastVoteStatus::InProgress.to_string(),
            ..voter.cast(0, 0)
        };
        let cast_at = vote.created_at;
        let vote = voter.commit(vote);
        let later = voter.cast(0, 1);
        let later = voter.commit(later);
        let decided = |voter: &Voter, now| {
            let given = voter.given(policies);
            let carriers = carriers(&voter.votes, &given, WINDOW, now);
            let ids = |votes: Vec<&Vote>| votes.iter().map(|vote| vote.id).collect::<Vec<_>>();
            let due: Vec<Uuid> = carriers.due.iter().map(|(vote, _)| vote.id).collect();
            // The later vote does not wait for it.
            assert_eq!(due, [later]);
            [carriers.unconfirmed, carriers.given_up, carriers.not_due].map(ids)
        };
        let awaited = [vec![vote], Vec::new(), Vec::new()];
        let given_up = [Vec::new(), vec![vote], Vec::new()];
        assert_eq!(decided(&voter, cast_at), awaited);
        assert_eq!(decided(&voter, cast_at + WINDOW), given_up);
        // One whose notification is sent again has another window.
        voter.vote(vote).requested_at = Some(cast_at + WINDOW);
        assert_eq!(decided(&voter, cast_at + WINDOW), awaited);
        assert_eq!(decided(&voter, cast_at + WINDOW * 2), given_up);
        // One that was discarded gives nothing.
        voter.vote(vote).status = CastVoteStatus::Discarded.to_string();
        let not_due = [Vec::new(), Vec::new(), vec![vote]];
        assert_eq!(decided(&voter, cast_at), not_due);
        assert_eq!(decided(&voter, cast_at + WINDOW * 2), not_due);
    }

    #[test]
    fn a_discarded_vote_sends_its_notification_again_when_another_gives_it() {
        let now = Utc::now();
        let policies = &POLICIES[2];
        let mut voter = Voter::new();
        let vote = voter.cast(0, 0);
        let discarded = voter.commit(vote);
        voter.decide(policies, now, false);
        let id = voter.sent[0];
        voter.vote(discarded).status = CastVoteStatus::Discarded.to_string();
        let vote = voter.cast(0, 1);
        let next = voter.commit(vote);
        voter.decide(policies, now, false);
        assert_eq!(voter.sent, [id]);
        assert_eq!(voter.status(next), Some(Status::NotDue));

        let sent_again = State::pending(Some(id), now);
        voter.vote(discarded).notification = sent_again.clone();
        voter.decide(policies, now, false);
        assert_eq!(voter.sent, [id, id]);
        assert_eq!(voter.status(discarded), Some(Status::Delivered));
        assert_eq!(voter.status(next), Some(Status::NotDue));

        voter.vote(next).status = CastVoteStatus::Discarded.to_string();
        voter.vote(discarded).notification = sent_again;
        voter.decide(policies, now, false);
        assert_eq!(voter.sent, [id, id]);
        assert_eq!(
            voter.vote(discarded).notification,
            State::settled(Status::NotDue, None)
        );
    }

    #[test]
    fn a_notification_being_sent_is_left_alone_and_a_due_one_is_sent_again() {
        let now = Utc::now();
        let policies = &POLICIES[0];
        let mut voter = Voter::new();
        let vote = voter.cast(0, 0);
        voter.commit(vote);
        let last = voter.cast(1, 1);
        let last = voter.commit(last);
        // The endpoint is down: the notification stays on the vote.
        voter.decide(policies, now, true);
        let held = voter.vote(last).notification.clone();
        assert!(held.is_held(now));
        let revote = voter.cast(1, 2);
        let revote = voter.commit(revote);
        voter.decide(policies, now, false);
        assert!(voter.sent.is_empty());
        assert_eq!(voter.vote(last).notification, held);
        assert_eq!(voter.status(revote), Some(Status::NotDue));
        // Its time comes.
        voter.decide(policies, now + chrono::Duration::days(1), false);
        assert_eq!(voter.sent, [held.id.unwrap()]);
        assert_eq!(voter.status(last), Some(Status::Delivered));
    }

    #[test]
    fn a_change_of_policy_applies_to_the_votes_not_decided_on() {
        let now = Utc::now();
        // Notified of in the first election; with their second ballot under
        // `all-ballots-cast` they have finished.
        let mut voter = Voter::new();
        let vote = voter.cast(0, 0);
        voter.commit(vote);
        voter.decide(&POLICIES[2], now, false);
        let vote = voter.cast(1, 1);
        voter.commit(vote);
        voter.decide(&POLICIES[0], now, false);
        assert_eq!(voter.sent.len(), 2);
        assert_eq!(voter.sent[1], voter.given(&POLICIES[0])[0].id);

        // From `first-vote` to `every-vote`: the votes settled before are not
        // sent, the next one is.
        for minute in 2..4 {
            let vote = voter.cast(0, minute);
            voter.commit(vote);
            voter.decide(&POLICIES[0], now, false);
        }
        assert_eq!(voter.sent.len(), 2);
        let next = voter.cast(0, 4);
        let next = voter.commit(next);
        voter.decide(&POLICIES[1], now, false);
        assert_eq!(voter.sent.len(), 3);
        assert_eq!(voter.status(next), Some(Status::Delivered));

        // A notification that is due and that the policies no longer give is
        // not sent: its vote gives what they give now.
        let mut voter = Voter::new();
        let vote = voter.cast(0, 0);
        let vote = voter.commit(vote);
        voter.decide(&POLICIES[2], now, true);
        voter.decide(&POLICIES[0], now + chrono::Duration::days(1), false);
        assert!(voter.sent.is_empty());
        assert_eq!(
            voter.vote(vote).notification,
            State::settled(Status::NotDue, None)
        );
    }

    #[test]
    fn a_voter_who_finished_while_notifications_were_off_is_notified_of_with_a_later_vote() {
        let now = Utc::now();
        let mut voter = Voter::new();
        for election in 0..2 {
            let vote = Vote {
                notification: State::default(),
                ..voter.cast(election, election as i64)
            };
            voter.commit(vote);
        }
        voter.decide(&POLICIES[0], now, false);
        assert!(voter.sent.is_empty());
        let revote = voter.cast(0, 2);
        let revote = voter.commit(revote);
        voter.decide(&POLICIES[0], now, false);
        assert_eq!(voter.sent, [voter.given(&POLICIES[0])[0].id]);
        assert_eq!(voter.status(revote), Some(Status::Delivered));

        // With each election notified of on its own, only a vote in the
        // same election can carry the one of a vote cast while they were off.
        let mut voter = Voter::new();
        let off = Vote {
            notification: State::default(),
            ..voter.cast(0, 0)
        };
        voter.commit(off);
        for (minute, election, sent) in [(1, 1, 1), (2, 1, 1), (3, 0, 2)] {
            let vote = voter.cast(election, minute);
            voter.commit(vote);
            voter.decide(&POLICIES[2], now, false);
            assert_eq!(voter.sent.len(), sent, "minute {minute}");
        }
    }
}
