// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The state a decision writes on the votes and the review's scan of the
//! due ones, against the database of [`super::test_fixture`].

use super::notify::Notified;
use super::status::{self, State, Status, GRACE};
use super::test_fixture::{one_key, Fixture, MockEndpoint, DAY};
use crate::postgres::cast_vote::{
    get_due_vote_notification_voters, get_voter_votes_for_notification, set_vote_notification_state,
};
use crate::services::cast_votes::CastVoteStatus;
use crate::services::database::test_database_pool;
use chrono::{Duration as ChronoDuration, SubsecRound, Utc};
use sequent_core::ballot::VotingStatusChannel;
use serde_json::{json, Value};
use tokio_postgres::types::ToSql;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_outcome_is_written_on_the_vote_that_carries_it() {
    let endpoint = MockEndpoint::start(&[(422, r#"{"code":"unknown_voter"}"#)]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    let settled =
        |status, voter: &str| State::settled(status, Some(fixture.notification_id(voter)));

    let refused = fixture.vote("voter-1", fixture.election).await;
    assert_eq!(fixture.status(refused).await, Some(Status::Pending));
    assert_eq!(fixture.notify("voter-1").await, Notified::Failed);
    assert_eq!(
        fixture.state(refused).await,
        settled(Status::Failed, "voter-1")
    );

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
        settled(Status::Delivered, "voter-2")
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

    // A vote that carries no notification; the reason is in the log.
    let revote = fixture.vote("voter-2", fixture.election).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("already_notified")
    );
    assert_eq!(
        fixture.state(revote).await,
        State::settled(Status::NotDue, None)
    );

    let expired = fixture.vote("voter-3", fixture.election).await;
    fixture.age(expired, DAY as f64 + 1.0).await;
    assert_eq!(fixture.notify("voter-3").await, Notified::Expired);
    assert_eq!(
        fixture.state(expired).await,
        settled(Status::Expired, "voter-3")
    );
    assert_eq!(endpoint.bodies().len(), 2);
}

/// When an election opens, the planner has statistics on the votes of other
/// events only. An index that starts with the tenant and the event then looks
/// better to it than the primary key.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_vote_is_written_without_reading_the_others_of_a_new_event() {
    let old = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let new = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let mut client = new.pool.get().await.unwrap();
    // It is never committed.
    let transaction = client.transaction().await.unwrap();
    let cast = async |fixture: &Fixture| {
        for number in 0..500 {
            fixture
                .insert_vote(
                    &transaction,
                    &format!("voter-{number}"),
                    fixture.election,
                    CastVoteStatus::Valid,
                    VotingStatusChannel::ONLINE,
                    None,
                )
                .await;
        }
    };
    let execute = async |sql: &str| transaction.batch_execute(sql).await.unwrap();
    execute("DELETE FROM sequent_backend.cast_vote").await;
    cast(&old).await;
    execute("ANALYZE sequent_backend.cast_vote").await;
    cast(&new).await;

    let votes_read = async || -> i64 {
        transaction
            .query_one(
                "SELECT seq_tup_read + idx_tup_fetch FROM pg_stat_xact_user_tables \
                 WHERE relid = 'sequent_backend.cast_vote'::regclass",
                &[],
            )
            .await
            .unwrap()
            .get(0)
    };
    let before = votes_read().await;
    let votes = get_voter_votes_for_notification(&transaction, &new.tenant, &new.event, "voter-7")
        .await
        .unwrap();
    assert_eq!(votes.len(), 1);
    assert_eq!(votes_read().await - before, 1);
    let settled = State::settled(Status::NotDue, None);
    let written =
        set_vote_notification_state(&transaction, &votes[0].id, &votes[0].notification, &settled)
            .await
            .unwrap();
    assert!(written);
    assert_eq!(votes_read().await - before, 2);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_claim_keeps_other_decisions_away_until_it_runs_out() {
    let endpoint = MockEndpoint::start(&[]).await;
    let fixture = Fixture::new(&endpoint.url, one_key(), DAY).await;

    // An attempt in flight: its claim moved the next attempt ahead.
    let vote = fixture.vote("voter-1", fixture.election).await;
    let id = Some(fixture.notification_id("voter-1"));
    let claim = State::pending(id, Utc::now() + ChronoDuration::seconds(60));
    fixture.set_state(vote, &claim).await;
    let claimed = fixture.state(vote).await;
    // A revote meanwhile carries no notification.
    let revote = fixture.vote("voter-1", fixture.election).await;
    for _ in 0..2 {
        assert_eq!(
            fixture.notify("voter-1").await,
            Notified::Nothing("waiting")
        );
    }
    assert_eq!(
        fixture.state(revote).await,
        State::settled(Status::NotDue, None)
    );
    assert_eq!(fixture.state(vote).await, claimed);
    assert!(endpoint.bodies().is_empty());

    // The worker stopped and the claim ran out: the vote is decided on
    // again, and sent.
    fixture.come_due(vote).await;
    assert_eq!(fixture.notify("voter-1").await, Notified::Delivered);
    assert_eq!(
        fixture.state(vote).await,
        State::settled(Status::Delivered, id)
    );
    assert_eq!(
        fixture.notify("voter-1").await,
        Notified::Nothing("nothing_pending")
    );

    // A vote cast while notifications were off carries none.
    let unmarked = fixture.vote("voter-2", fixture.election).await;
    fixture.set_state(unmarked, &State::default()).await;
    assert_eq!(
        fixture.notify("voter-2").await,
        Notified::Nothing("nothing_pending")
    );
    assert_eq!(fixture.state(unmarked).await, State::default());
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
    let retried_at = |voter: &str, secs| {
        let id = fixture.notification_id(voter);
        State::pending(Some(id), Utc::now() + ChronoDuration::seconds(secs))
    };
    let (waiting, voter) = vote().await;
    fixture.age(waiting, overdue).await;
    fixture.set_state(waiting, &retried_at(&voter, 60)).await;
    // To be sent again now: its time has come.
    let (retry, retry_voter) = vote().await;
    fixture
        .set_state(retry, &retried_at(&retry_voter, -20))
        .await;
    // Delivered, carrying none, and cast while notifications were off.
    for state in [
        State::settled(Status::Delivered, None),
        State::settled(Status::NotDue, None),
        State::default(),
    ] {
        let (settled, _) = vote().await;
        fixture.age(settled, overdue).await;
        fixture.set_state(settled, &state).await;
    }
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
    assert_eq!(fixture.due_anywhere(1).await.len(), 1);
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_review_lists_the_voters_due_the_longest_first() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let grace = GRACE.as_secs_f64();
    // A century ago, before what other tests leave in the database. One
    // voter in two was never decided on, and the others are to be sent
    // again.
    let century = 100.0 * 365.0 * DAY as f64;
    let mut expected = Vec::new();
    for index in 0..6 {
        let voter = format!("voter-{index}");
        let vote = fixture.vote(&voter, fixture.election).await;
        // The first voter has been due the longest.
        let due_since = century - 3600.0 * f64::from(index);
        if index % 2 == 0 {
            fixture.age(vote, due_since + grace).await;
        } else {
            let due_at = Utc::now() - ChronoDuration::seconds(due_since as i64);
            let id = Some(fixture.notification_id(&voter));
            fixture.set_state(vote, &State::pending(id, due_at)).await;
        }
        expected.push(voter);
    }
    // Others are listed too: the tenants take turns.
    for limit in 1..=6 {
        let listed = listed_of(&[&fixture], limit).await;
        assert!(
            !listed.is_empty() && expected.starts_with(&listed),
            "{listed:?}"
        );
    }
    assert_eq!(listed_of(&[&fixture], 100_000).await, expected);
    fixture.delete_votes().await;
}

/// As in an event with nine elections, when the tasks of its votes were lost
/// or its endpoint was down.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_review_lists_as_many_voters_when_each_has_several_votes() {
    for sent_before in [false, true] {
        let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
        for voter in (0..20).map(|index| format!("voter-{index}")) {
            for _ in 0..9 {
                let vote = fixture.vote(&voter, fixture.election).await;
                if sent_before {
                    let id = Some(fixture.notification_id(&voter));
                    let due_at = Utc::now() - ChronoDuration::seconds(1);
                    fixture.set_state(vote, &State::pending(id, due_at)).await;
                } else {
                    fixture.age(vote, GRACE.as_secs_f64() + 1.0).await;
                }
            }
        }
        let mut client = fixture.pool.get().await.unwrap();
        let transaction = client.transaction().await.unwrap();
        // The votes other tests left take turns too. This is never committed.
        transaction
            .execute(
                "DELETE FROM sequent_backend.cast_vote WHERE tenant_id <> $1",
                &[&fixture.tenant],
            )
            .await
            .unwrap();
        let due = get_due_vote_notification_voters(&transaction, GRACE, 20)
            .await
            .unwrap();
        assert_eq!(due.len(), 20, "sent before: {sent_before}");
    }
}

/// The voters of the tenants of `fixtures` that a review lists, in its order.
async fn listed_of(fixtures: &[&Fixture], limit: i64) -> Vec<String> {
    let tenants: Vec<Uuid> = fixtures.iter().map(|fixture| fixture.tenant).collect();
    let due = fixtures[0].due_anywhere(limit).await;
    due.into_iter()
        .filter(|voter| tenants.contains(&voter.tenant_id))
        .map(|voter| voter.voter_id)
        .collect()
}

/// While an endpoint is down, more voters of its tenant can be due than a
/// review lists, all of them for longer than another tenant's.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_tenants_take_turns_in_the_review() {
    let busy = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let other = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    // A century ago, before what other tests leave in the database.
    let mut age = 100.0 * 365.0 * DAY as f64;
    for (fixture, voter) in [
        (&busy, "busy-1"),
        (&busy, "busy-2"),
        (&busy, "busy-3"),
        (&other, "other-1"),
        (&other, "other-2"),
    ] {
        let vote = fixture.vote(voter, fixture.election).await;
        fixture.age(vote, age).await;
        age -= 3600.0;
    }
    let fixtures = [&busy, &other];
    assert_eq!(listed_of(&fixtures, 2).await, ["busy-1", "other-1"]);
    assert_eq!(
        listed_of(&fixtures, 100_000).await,
        ["busy-1", "other-1", "busy-2", "other-2", "busy-3"]
    );
    for fixture in fixtures {
        fixture.delete_votes().await;
    }
}

/// How a plan reads the votes: for each scan of `cast_vote`, the node above
/// it and the index it uses.
fn vote_scans<'a>(above: &'a str, node: &'a Value, scans: &mut Vec<(&'a str, Option<&'a str>)>) {
    if node["Relation Name"] == "cast_vote" {
        scans.push((above, node["Index Name"].as_str()));
    }
    let name = node["Node Type"].as_str().unwrap_or_default();
    for child in node["Plans"].as_array().into_iter().flatten() {
        vote_scans(name, child, scans);
    }
}

/// The plan of `statement` in a table with many votes: the few of the test
/// database are not read whole.
async fn plan(statement: &str, parameters: &[&(dyn ToSql + Sync)]) -> Value {
    let mut client = test_database_pool().get().await.unwrap();
    let transaction = client.transaction().await.unwrap();
    transaction
        .batch_execute("SET LOCAL enable_seqscan = off; SET LOCAL enable_bitmapscan = off")
        .await
        .unwrap();
    transaction
        .query_one(&format!("EXPLAIN (FORMAT JSON) {statement}"), parameters)
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_review_reads_the_due_votes_in_the_order_of_their_index() {
    let plan = plan(
        include_str!("../../postgres/sql/get_due_vote_notification_voters.sql"),
        &[&GRACE.as_secs_f64(), &10_i64],
    )
    .await;
    let mut scans = Vec::new();
    vote_scans("", &plan[0]["Plan"], &mut scans);
    // No sort between the limit and the index.
    let in_order = ("Limit", Some("idx_cast_vote_notification_due_by_tenant"));
    assert_eq!(scans, [in_order, in_order], "{plan:#}");
}

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_votes_to_be_sent_again_are_read_in_the_order_of_their_index() {
    let event = Uuid::new_v4();
    let plan = plan(
        include_str!("../../postgres/sql/reopen_vote_notifications.sql"),
        &[
            &event,
            &event,
            &vec![Status::Failed.to_string()],
            &true,
            &"",
            &10_i64,
            &Utc::now(),
            &1.0_f64,
        ],
    )
    .await;
    let mut scans = Vec::new();
    vote_scans("", &plan[0]["Plan"], &mut scans);
    let in_order = ("Limit", Some("cast_vote_participation_event_idx"));
    assert_eq!(scans[0], in_order, "{plan:#}");
}

/// The migrations that made the columns of the state, each with its rollback.
const MIGRATIONS: [[&str; 2]; 4] = [
    [
        include_str!("../../../../../hasura/migrations/backend-db/1796400000000_cast_vote_notification_columns/up.sql"),
        include_str!("../../../../../hasura/migrations/backend-db/1796400000000_cast_vote_notification_columns/down.sql"),
    ],
    [
        include_str!("../../../../../hasura/migrations/backend-db/1797933600000_cast_vote_notification_id/up.sql"),
        include_str!("../../../../../hasura/migrations/backend-db/1797933600000_cast_vote_notification_id/down.sql"),
    ],
    [
        include_str!("../../../../../hasura/migrations/backend-db/1797940800000_cast_vote_notification_due_by_tenant/up.sql"),
        include_str!("../../../../../hasura/migrations/backend-db/1797940800000_cast_vote_notification_due_by_tenant/down.sql"),
    ],
    [
        include_str!("../../../../../hasura/migrations/backend-db/1798639200000_cast_vote_notification_requested_at/up.sql"),
        include_str!("../../../../../hasura/migrations/backend-db/1798639200000_cast_vote_notification_requested_at/down.sql"),
    ],
];

#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn the_states_outlive_the_rollback_of_their_migrations() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let id = Some(Uuid::new_v4());
    let later = (Utc::now() + ChronoDuration::hours(1)).trunc_subsecs(6);
    let older_state = json!({
        "authorized_election_ids": ["election-1"],
        "status": Status::Pending.to_string(),
        "next_attempt_at": Utc::now(),
        "notification_id": Uuid::new_v4(),
    });
    let mut votes = Vec::new();
    for state in [
        State::default(),
        State {
            status: Some(Status::Pending),
            ..State::default()
        },
        State::pending(None, later),
        State::pending(id, later),
        State::settled(Status::Delivered, id),
        State::settled(Status::Failed, id),
        State::settled(Status::Expired, id),
        State::settled(Status::NotDue, None),
    ] {
        // One of them has in its annotations what an earlier rollback left.
        for older in [false, true] {
            let voter = format!("voter-{}", votes.len());
            let vote = fixture.vote(&voter, fixture.election).await;
            fixture.set_state(vote, &state).await;
            if older {
                fixture.annotate(vote, &older_state).await;
            }
            votes.push((vote, state.clone(), older));
        }
    }

    let mut client = fixture.pool.get().await.unwrap();
    // It is never committed.
    let transaction = client.transaction().await.unwrap();
    for [_, down] in MIGRATIONS.iter().rev() {
        transaction.batch_execute(down).await.unwrap();
    }
    for [up, _] in &MIGRATIONS {
        transaction.batch_execute(up).await.unwrap();
    }
    for (vote, state, older) in votes {
        let read = fixture.state_in(&transaction, vote).await;
        assert_eq!(read, state, "older state: {older}");
        let kept: Option<Value> = transaction
            .query_one(
                "SELECT annotations->'vote_notification'->'authorized_election_ids' \
                 FROM sequent_backend.cast_vote WHERE id = $1",
                &[&vote],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(kept, older.then(|| json!(["election-1"])));
    }
}

/// Votes are cast and notified of until the rollback has the table.
#[tokio::test]
#[ignore = "requires the disposable devenv database fixture"]
async fn a_state_written_before_a_rollback_has_the_table_is_kept() {
    let fixture = Fixture::new("http://receiver.invalid/", one_key(), DAY).await;
    let state = State::settled(Status::Delivered, Some(Uuid::new_v4()));
    let mut voting = fixture.pool.get().await.unwrap();
    let mut client = fixture.pool.get().await.unwrap();
    for [up, down] in &MIGRATIONS[..2] {
        let writing = voting.transaction().await.unwrap();
        let vote = fixture
            .insert_vote(
                &writing,
                "voter-1",
                fixture.election,
                CastVoteStatus::Valid,
                VotingStatusChannel::ONLINE,
                None,
            )
            .await;
        fixture.set_state_in(&writing, vote, &state).await;
        // It is never committed.
        let transaction = client.transaction().await.unwrap();
        let rollback: i32 = transaction
            .query_one("SELECT pg_backend_pid()", &[])
            .await
            .unwrap()
            .get(0);
        let commit = async {
            fixture.wait_until_blocked(rollback).await;
            writing.commit().await.unwrap();
        };
        let (rolled_back, ()) = tokio::join!(transaction.batch_execute(down), commit);
        rolled_back.unwrap();
        transaction.batch_execute(up).await.unwrap();
        assert_eq!(fixture.state_in(&transaction, vote).await, state);
    }
}
