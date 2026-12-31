// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Cast votes read from election events' ballot boxes for voters, administrators
//! and reports.

use crate::postgres::election_event::get_election_event_by_id;
use crate::services::cast_votes::CastVoteStatus;
use crate::services::election_event_board::get_election_event_board;
use crate::services::electoral_log_board::get_event_store;
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use electoral_log::adapters::ballot_box::BallotStatus;
use electoral_log::adapters::ballot_box_reads::{BallotIdMatch, StoredBallot};
use electoral_log::adapters::postgres::{PostgresConnection, PostgresStore};
use sequent_core::ballot::ReceiptsPolicy;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use tracing::instrument;
use uuid::Uuid;

/// An election event's ballot box, in the event's electoral-log database.
pub struct EventBallotBox {
    pub store: PostgresStore,
    pub board: String,
}

/// The ballot box of an election event.
#[instrument(skip_all)]
pub async fn get_event_ballot_box(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<EventBallotBox> {
    let board = event_ballot_box_board(hasura_transaction, tenant_id, election_event_id).await?;
    Ok(EventBallotBox {
        store: get_event_store(election_event_id).await?,
        board,
    })
}

/// A read-only store of a board already provisioned for this election event.
pub async fn get_event_ballot_box_read_only(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<EventBallotBox> {
    let board = event_ballot_box_board(hasura_transaction, tenant_id, election_event_id).await?;
    let store = existing_event_store_read_only(election_event_id, tenant_id).await?;
    Ok(EventBallotBox { store, board })
}

// Open only existing catalog and event databases. Keep this readiness-specific
// observation in Windmill so the shared electoral-log implementation stays
// byte-identical. Neither connection may initialize schemas or write.
async fn existing_event_store_read_only(
    election_event_id: &str,
    tenant_id: &str,
) -> Result<PostgresStore> {
    let event = Uuid::parse_str(election_event_id)?;
    let tenant = Uuid::parse_str(tenant_id)?;
    let connection = PostgresConnection::from_env()?;
    let catalog = connection.read_only_store_of(connection.database(), 1)?;
    let entry = catalog
        .client()
        .await?
        .query_opt(
            "SELECT database_name FROM electoral_log_events
             WHERE election_event_id = $1 AND tenant_id = $2",
            &[&event, &tenant],
        )
        .await?
        .with_context(|| {
            format!("Election event {event} has no electoral-log database in this tenant")
        })?;
    let database: String = entry.try_get(0)?;
    connection.read_only_store_of(&database, 1)
}

async fn event_ballot_box_board(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<String> {
    let row = hasura_transaction
        .query_opt(
            "SELECT bulletin_board_reference FROM sequent_backend.election_event \
             WHERE tenant_id = $1::text::uuid AND id = $2::text::uuid",
            &[&tenant_id, &election_event_id],
        )
        .await
        .context("Error reading the election event's board")?
        .ok_or_else(|| anyhow!("Election event {election_event_id} not found"))?;
    let reference: Option<Value> = row.try_get(0)?;
    get_election_event_board(reference).context("Election event has no electoral-log board")
}

/// Ballots of an election's area whose outcome is pending, which the tally refuses
/// to count.
#[instrument(skip_all)]
pub async fn count_unresolved_votes(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    area_id: &Uuid,
) -> Result<i64> {
    let election_event_id = election_event_id.to_string();
    get_event_ballot_box(
        hasura_transaction,
        &tenant_id.to_string(),
        &election_event_id,
    )
    .await?
    .store
    .pending_status_count(
        &election_event_id,
        &election_id.to_string(),
        &area_id.to_string(),
    )
    .await
}

/// The number of ballots of each election and area of an event whose outcome
/// is pending, as [`count_unresolved_votes`] counts them for one area. Those
/// without any are left out. A single query, however many areas the event has.
#[instrument(skip_all, fields(%election_event_id), err)]
pub async fn count_unresolved_votes_by_area(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<HashMap<(Uuid, Uuid), i64>> {
    let ballot_box = get_event_ballot_box(
        hasura_transaction,
        &tenant_id.to_string(),
        &election_event_id.to_string(),
    )
    .await?;
    pending_ballots_by_area(&ballot_box.store.client().await?, election_event_id).await
}

/// The number of pending ballots of each `(election, area)` that has any.
async fn pending_ballots_by_area<C: deadpool_postgres::GenericClient>(
    client: &C,
    election_event_id: &Uuid,
) -> Result<HashMap<(Uuid, Uuid), i64>> {
    // The status is part of the text, because the partial index on pending
    // ballots only serves queries whose plan knows it.
    let query = format!(
        "SELECT election_id, area_id, count(*) FROM ballot_box_ballot \
         WHERE election_event_id = $1 AND status = '{}' \
         GROUP BY election_id, area_id",
        BallotStatus::Pending
    );
    let rows = client
        .query(&query, &[election_event_id])
        .await
        .context("Error counting the event's ballots with a pending outcome")?;
    rows.iter()
        .map(|row| Ok(((row.try_get(0)?, row.try_get(1)?), row.try_get(2)?)))
        .collect()
}

/// The status a stored ballot is shown with.
pub fn cast_vote_status(status: BallotStatus) -> CastVoteStatus {
    match status {
        BallotStatus::Valid => CastVoteStatus::Valid,
        BallotStatus::Pending => CastVoteStatus::InProgress,
        BallotStatus::Rejected => CastVoteStatus::Discarded,
    }
}

/// A time the ballot box gives in microseconds since the epoch.
pub fn ballot_box_time(micros: i64) -> Result<DateTime<Utc>> {
    DateTime::from_timestamp_micros(micros)
        .ok_or_else(|| anyhow!("Ballot box time out of range: {micros}"))
}

/// The voters with a valid ballot in an election, each once, in voter order,
/// with the time the first of those ballots was accepted, in microseconds
/// since the epoch. Pending and rejected ballots don't count, and neither do
/// the voter's ballots in any other election, such as their Post's TEST
/// election. The voters are the population `participation` counts.
pub async fn first_accepted_ballots<C: deadpool_postgres::GenericClient>(
    client: &C,
    election_event_id: &str,
    election_id: &str,
) -> Result<Vec<(String, i64)>> {
    let rows = client
        .query(
            "SELECT voter_id, (extract(epoch FROM min(accepted_at)) * 1000000)::bigint \
             FROM ballot_box_ballot \
             WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid \
               AND status = $3 \
             GROUP BY voter_id \
             ORDER BY voter_id",
            &[
                &election_event_id,
                &election_id,
                &BallotStatus::Valid.to_string(),
            ],
        )
        .await
        .context("Error reading the voters' first accepted ballots")?;
    rows.iter()
        .map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
        .collect()
}

/// A voter's cast vote, as the voting portal reads it.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct VoterCastVote {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: Option<String>,
    pub area_id: Option<String>,
    pub ballot_id: Option<String>,
    pub status: CastVoteStatus,
    /// RFC 3339.
    pub created_at: Option<String>,
    /// Only when looking up ballots by ID.
    pub content: Option<String>,
}

/// Whether a voter's list of cast votes shows their ballot IDs. With receipts
/// signed by the ballot box, voters see a ballot's ID only on its receipt and
/// in the ballot checks.
fn lists_ballot_ids(policy: &ReceiptsPolicy) -> bool {
    match policy {
        ReceiptsPolicy::DISABLED => true,
        ReceiptsPolicy::SIGNED_BY_BALLOT_BOX => false,
    }
}

/// A voter as their token scopes them: one event, one area and some elections.
#[derive(Debug, Clone, Copy)]
pub struct VoterScope<'a> {
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    pub voter_id: &'a str,
    pub area_id: &'a str,
    pub election_ids: &'a [String],
}

/// Which of a voter's cast votes to read.
#[derive(Debug, Clone, Copy)]
pub enum VoterCastVotes<'a> {
    /// All of them, without their content.
    All,
    /// Those of an election whose ballot ID matches, with their content.
    Matching {
        election_id: &'a str,
        ballot_id: BallotIdMatch<'a>,
    },
}

/// A voter's cast votes in their area and authorized elections, in the order they
/// were cast.
#[instrument(skip_all)]
pub async fn get_voter_cast_votes(
    hasura_transaction: &Transaction<'_>,
    scope: &VoterScope<'_>,
    which: VoterCastVotes<'_>,
) -> Result<Vec<VoterCastVote>> {
    if let VoterCastVotes::Matching { election_id, .. } = which {
        if !scope.election_ids.iter().any(|id| id == election_id) {
            return Ok(Vec::new());
        }
    }
    let ballot_box =
        get_event_ballot_box(hasura_transaction, scope.tenant_id, scope.election_event_id).await?;
    let event =
        get_election_event_by_id(hasura_transaction, scope.tenant_id, scope.election_event_id)
            .await?;
    let identity = crate::services::vote_privacy::ballot_identity(&event, scope.voter_id).await?;
    let private_scope = VoterScope {
        voter_id: &identity,
        ..*scope
    };
    let mut votes = ballot_box_voter_votes(&ballot_box.store, &private_scope, which).await?;
    // A sealed cast vote is never shown: the HSM stays off voter-facing reads.
    if crate::services::cast_vote_seal::sealing(
        hasura_transaction,
        scope.tenant_id,
        scope.election_event_id,
    )
    .await?
        != crate::services::cast_vote_seal::Sealing::Legacy
    {
        for vote in &mut votes {
            vote.content = None;
        }
    }
    if let VoterCastVotes::All = which {
        let policy =
            get_election_event_by_id(hasura_transaction, scope.tenant_id, scope.election_event_id)
                .await?
                .get_presentation()
                .map_err(|error| anyhow!("Invalid election event presentation: {error}"))?
                .unwrap_or_default()
                .receipts_policy();
        if !lists_ballot_ids(&policy) {
            for vote in &mut votes {
                vote.ballot_id = None;
            }
        }
    }
    Ok(votes)
}

fn voter_cast_vote(
    scope: &VoterScope<'_>,
    ballot: StoredBallot,
    content: Option<String>,
) -> Result<VoterCastVote> {
    Ok(VoterCastVote {
        id: ballot.id,
        tenant_id: scope.tenant_id.to_string(),
        election_event_id: scope.election_event_id.to_string(),
        election_id: Some(ballot.election_id),
        area_id: Some(ballot.area_id),
        ballot_id: Some(ballot.ballot_id),
        status: cast_vote_status(ballot.status),
        created_at: Some(ballot_box_time(ballot.accepted_at)?.to_rfc3339()),
        content,
    })
}

fn in_scope(scope: &VoterScope<'_>, ballot: &StoredBallot) -> bool {
    ballot.area_id == scope.area_id && scope.election_ids.contains(&ballot.election_id)
}

async fn ballot_box_voter_votes(
    store: &PostgresStore,
    scope: &VoterScope<'_>,
    which: VoterCastVotes<'_>,
) -> Result<Vec<VoterCastVote>> {
    match which {
        VoterCastVotes::All => store
            .voter_ballots(scope.election_event_id, scope.voter_id)
            .await?
            .into_iter()
            .filter(|ballot| in_scope(scope, ballot))
            .map(|ballot| voter_cast_vote(scope, ballot, None))
            .collect(),
        VoterCastVotes::Matching {
            election_id,
            ballot_id,
        } => store
            .voter_ballot_contents(
                scope.election_event_id,
                scope.voter_id,
                election_id,
                ballot_id,
            )
            .await?
            .into_iter()
            .filter(|found| in_scope(scope, &found.ballot))
            .map(|found| voter_cast_vote(scope, found.ballot, Some(found.content)))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ballot_statuses_read_as_cast_vote_statuses() {
        assert_eq!(cast_vote_status(BallotStatus::Valid), CastVoteStatus::Valid);
        assert_eq!(
            cast_vote_status(BallotStatus::Pending),
            CastVoteStatus::InProgress
        );
        assert_eq!(
            cast_vote_status(BallotStatus::Rejected),
            CastVoteStatus::Discarded
        );
    }

    #[test]
    fn voters_list_ballot_ids_only_without_signed_receipts() {
        assert!(lists_ballot_ids(&ReceiptsPolicy::DISABLED));
        assert!(!lists_ballot_ids(&ReceiptsPolicy::SIGNED_BY_BALLOT_BOX));
    }

    #[test]
    fn ballot_box_times_are_microseconds() {
        assert_eq!(
            ballot_box_time(1_791_230_400_123_456).unwrap().to_rfc3339(),
            "2026-10-05T20:00:00.123456+00:00"
        );
        assert!(ballot_box_time(i64::MAX).is_err());
    }

    fn ballot(area_id: &str, election_id: &str) -> StoredBallot {
        StoredBallot {
            id: "id".into(),
            ballot_id: "ballot".into(),
            election_id: election_id.into(),
            area_id: area_id.into(),
            voter_id: "voter".into(),
            status: BallotStatus::Valid,
            voting_channel: "ONLINE".into(),
            accepted_at: 0,
        }
    }

    #[test]
    fn voters_read_only_ballots_of_their_area_and_elections() {
        let elections = vec!["e1".to_string()];
        let scope = VoterScope {
            tenant_id: "t",
            election_event_id: "ev",
            voter_id: "voter",
            area_id: "a1",
            election_ids: &elections,
        };
        assert!(in_scope(&scope, &ballot("a1", "e1")));
        assert!(!in_scope(&scope, &ballot("a2", "e1")));
        assert!(!in_scope(&scope, &ballot("a1", "e2")));
    }

    #[tokio::test]
    #[ignore = "requires PostgreSQL configured through KEYCLOAK_DB__*"]
    async fn pending_ballots_are_counted_for_every_area_at_once() -> Result<()> {
        let pool = crate::services::database::generate_keycloak_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        let event = "00000000-0000-4000-8000-0000000000e1";
        let other_event = "00000000-0000-4000-8000-0000000000e2";
        let [mayor, council] = [
            "00000000-0000-4000-8000-0000000000a1",
            "00000000-0000-4000-8000-0000000000a2",
        ];
        let [north, south, west] = [
            "00000000-0000-4000-8000-0000000000b1",
            "00000000-0000-4000-8000-0000000000b2",
            "00000000-0000-4000-8000-0000000000b3",
        ];
        transaction
            .batch_execute(&format!(
                r#"
                CREATE TEMP TABLE ballot_box_ballot (
                    election_event_id UUID NOT NULL, election_id UUID NOT NULL,
                    area_id UUID NOT NULL, status TEXT NOT NULL
                ) ON COMMIT DROP;
                INSERT INTO ballot_box_ballot VALUES
                    ('{event}', '{mayor}', '{north}', 'pending'),
                    ('{event}', '{mayor}', '{north}', 'pending'),
                    ('{event}', '{mayor}', '{north}', 'valid'),
                    ('{event}', '{council}', '{north}', 'pending'),
                    ('{event}', '{mayor}', '{south}', 'valid'),
                    ('{event}', '{council}', '{south}', 'rejected'),
                    ('{other_event}', '{mayor}', '{west}', 'pending');
                "#
            ))
            .await?;

        assert_eq!(
            pending_ballots_by_area(&transaction, &event.parse()?).await?,
            HashMap::from([
                ((mayor.parse()?, north.parse()?), 2),
                ((council.parse()?, north.parse()?), 1),
            ]),
            "not the ballots with an outcome, nor another event's"
        );
        assert_eq!(
            pending_ballots_by_area(&transaction, &Uuid::nil()).await?,
            HashMap::new()
        );
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires PostgreSQL configured through KEYCLOAK_DB__*"]
    async fn each_voter_is_dated_by_their_first_accepted_ballot_in_the_election() -> Result<()> {
        let pool = crate::services::database::generate_keycloak_pool().await?;
        let mut client = pool.get().await?;
        let transaction = client.transaction().await?;
        let event = "00000000-0000-4000-8000-0000000000e1";
        let official = "00000000-0000-4000-8000-0000000000a1";
        let test_twin = "00000000-0000-4000-8000-0000000000b1";
        transaction
            .batch_execute(&format!(
                r#"
                CREATE TEMP TABLE ballot_box_ballot (
                    election_event_id UUID NOT NULL, election_id UUID NOT NULL,
                    voter_id TEXT NOT NULL, status TEXT NOT NULL,
                    accepted_at TIMESTAMPTZ NOT NULL
                ) ON COMMIT DROP;
                INSERT INTO ballot_box_ballot VALUES
                    ('{event}', '{official}', 'v1', 'valid', '2026-12-06T02:00:00Z'),
                    ('{event}', '{official}', 'v1', 'valid', '2026-12-06T04:00:00Z'),
                    ('{event}', '{test_twin}', 'v1', 'valid', '2026-12-06T00:00:00Z'),
                    ('{event}', '{official}', 'v2', 'rejected', '2026-12-06T00:00:00Z'),
                    ('{event}', '{official}', 'v2', 'pending', '2026-12-06T01:00:00Z'),
                    ('{event}', '{official}', 'v2', 'valid', '2026-12-06T03:00:00Z'),
                    ('{event}', '{official}', 'v3', 'pending', '2026-12-06T01:00:00Z'),
                    ('{event}', '{test_twin}', 'v4', 'valid', '2026-12-06T01:00:00Z'),
                    ('00000000-0000-4000-8000-0000000000e2', '{official}', 'v5', 'valid',
                        '2026-12-05T23:00:00Z');
                "#
            ))
            .await?;

        assert_eq!(
            first_accepted_ballots(&transaction, event, official).await?,
            [
                ("v1".to_string(), 1_796_522_400_000_000),
                ("v2".to_string(), 1_796_526_000_000_000),
            ],
            "the first valid ballot of the election only: not the TEST twin's, \
             a rejected or pending one, or another event's"
        );
        assert_eq!(
            first_accepted_ballots(&transaction, event, test_twin).await?,
            [
                ("v1".to_string(), 1_796_515_200_000_000),
                ("v4".to_string(), 1_796_518_800_000_000),
            ]
        );
        Ok(())
    }
}
