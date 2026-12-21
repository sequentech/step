// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Cast votes, stored in each election event's ballot box in the electoral-log
//! database.

use crate::postgres::election_event::get_election_event_by_id;
use crate::services::ballot_box_reads::get_event_ballot_box;
use crate::services::database::get_hasura_pool;
use crate::services::election_event_board::get_election_event_board;
use crate::services::electoral_log::ElectoralLog;
use crate::services::electoral_log_board::{
    get_board_signer, get_event_databases, get_event_store,
};
use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use electoral_log::adapters::ballot_box::{AcceptBallot, AcceptOutcome};
use electoral_log::adapters::ballot_box_status::VoterBallotState;
use electoral_log::adapters::events::{ActivityMark, BallotActivity};
use electoral_log::adapters::postgres::PostgresStore;
use electoral_log::messages::message::Message;
use electoral_log::messages::newtypes::{
    CastVoteHash, ElectionIdString, EventIdString, PseudonymHash, VoterCountryString,
    VoterIpString, VotingChannelString,
};
use electoral_log::ports::ElectoralLogStore;
use electoral_log::signer::SharedSigner;
use electoral_log::LogEntry;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use strum_macros::{Display, EnumString};
use tracing::instrument;
use voting_crypto::hash::Hash;
use voting_crypto::signing::SigningKey;
use voting_crypto::RistrettoCtx;

/// Most ballots one sequencer append covers.
pub const SEQUENCER_BATCH: i64 = 5_000;
/// How long one sequencer run keeps appending before leaving the rest to the next.
const SEQUENCER_BUDGET: Duration = Duration::from_secs(50);
/// Seconds a sequencer run holds an event; longer than any run, so that a run
/// that dies leaves the event to the next one after this delay at most.
const SEQUENCER_LEASE_SECS: i32 = 150;

/// How long the tally waits for the sequencer to append an area's accepted ballots.
pub const TALLY_SEQUENCER_WAIT: Duration = Duration::from_secs(60);
/// How long the checkpoint of voting's close waits for the sequencer.
pub const CLOSING_SEQUENCER_WAIT: Duration = Duration::from_secs(60);
const SEQUENCER_POLL: Duration = Duration::from_secs(1);

/// Wait until `waiting`, a count of accepted ballots the sequencer has not appended
/// yet, reaches 0 or `timeout` passes. Returns the last count.
pub async fn wait_for_sequencer<F, Fut>(timeout: Duration, mut waiting: F) -> Result<i64>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<i64>>,
{
    let started = Instant::now();
    loop {
        let count = waiting().await?;
        if count == 0 || started.elapsed() >= timeout {
            return Ok(count);
        }
        tokio::time::sleep(SEQUENCER_POLL.min(timeout)).await;
    }
}

/// How a stored ballot's content is encoded, so that formats can coexist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum BallotFormat {
    /// A `HashableBallot`: one ciphertext per contest.
    HashableBallot,
    /// A `HashableMultiBallot`: all contests in one ciphertext.
    HashableMultiBallot,
}

/// Votes a voter may cast in an election: `num_allowed_revotes`, 1 when unset, and 0
/// for unlimited.
pub async fn get_allowed_votes(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
) -> Result<i32> {
    let row = hasura_transaction
        .query_opt(
            r#"
            SELECT num_allowed_revotes
            FROM sequent_backend.election
            WHERE tenant_id = $1::text::uuid AND election_event_id = $2::text::uuid
              AND id = $3::text::uuid
            "#,
            &[&tenant_id, &election_event_id, &election_id],
        )
        .await
        .context("Error reading the election's allowed revotes")?;
    let allowed: Option<i32> = match row {
        Some(row) => row
            .try_get(0)
            .context("Error reading the election's allowed revotes")?,
        None => None,
    };
    Ok(allowed.unwrap_or(1))
}

/// Accept a vote into the event's ballot box: its cast-vote record, signed with
/// `signer`, is on one of the event's ballot boards once this returns it accepted.
/// The event is marked first, so that the review of pending votes visits it.
pub async fn accept_ballot(
    ballot: &AcceptBallot<'_>,
    signer: &SharedSigner,
) -> Result<AcceptOutcome> {
    let databases = get_event_databases().await?;
    databases
        .mark_ballot_activity(ballot.election_event_id, ActivityMark::Throttled)
        .await?;
    databases
        .store(ballot.election_event_id)
        .await?
        .accept_ballot(ballot, signer)
        .await
}

/// How long a ballot box's signer is reused before it is read again.
const SIGNER_TTL: Duration = Duration::from_secs(300);

type Signers = std::sync::Mutex<HashMap<(String, String), (Instant, SharedSigner)>>;
/// The events' ballot box signers, as read lately.
static SIGNERS: std::sync::LazyLock<Signers> = std::sync::LazyLock::new(Default::default);

/// Sign an event's ballot box records with `signer`, for tests of events that
/// exist only in the electoral log.
#[cfg(test)]
pub(crate) fn use_ballot_box_signer(
    tenant_id: &str,
    election_event_id: &str,
    signer: SharedSigner,
) {
    SIGNERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            (tenant_id.to_string(), election_event_id.to_string()),
            (Instant::now(), signer),
        );
}

/// The signer of an event's ballot-box records: the key of the event's board, read
/// once per [`SIGNER_TTL`] and process, since every vote needs it.
pub async fn ballot_box_signer(tenant_id: &str, election_event_id: &str) -> Result<SharedSigner> {
    let key = (tenant_id.to_string(), election_event_id.to_string());
    if let Some((read_at, signer)) = SIGNERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
    {
        if read_at.elapsed() < SIGNER_TTL {
            return Ok(signer.clone());
        }
    }
    let mut client = get_hasura_pool().await.get().await?;
    let transaction = client.build_transaction().read_only(true).start().await?;
    let event = get_election_event_by_id(&transaction, tenant_id, election_event_id).await?;
    let board = get_election_event_board(event.bulletin_board_reference)
        .context("Election event has no electoral-log board")?;
    let signer = get_board_signer(&transaction, tenant_id, Some(election_event_id), &board).await?;
    transaction.commit().await?;
    SIGNERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, (Instant::now(), signer.clone()));
    Ok(signer)
}

/// Mark an event so that the sequencer visits it at its next run, before waiting for
/// it.
pub async fn request_sequencer(election_event_id: &str) -> Result<()> {
    get_event_databases()
        .await?
        .mark_ballot_activity(election_event_id, ActivityMark::Immediate)
        .await
}

/// Append an event's privacy evidence waiting for its board, oldest first, until none
/// waits or the run's time budget is spent. Returns how many it appended, or `None`
/// when another sequencer is working on the event. Ballots never wait: a ballot is
/// on its ballot board once accepted.
#[instrument(err)]
pub async fn sequence_event(tenant_id: &str, election_event_id: &str) -> Result<Option<usize>> {
    let (board, signing_key) = {
        let mut client = get_hasura_pool().await.get().await?;
        let transaction = client.build_transaction().read_only(true).start().await?;
        let event = get_election_event_by_id(&transaction, tenant_id, election_event_id).await?;
        let board = get_election_event_board(event.bulletin_board_reference)
            .context("Election event has no electoral-log board")?;
        let system =
            get_board_signer(&transaction, tenant_id, Some(election_event_id), &board).await?;
        (board, system)
    };
    let store = get_event_store(election_event_id).await?;
    let holder = uuid::Uuid::new_v4().to_string();
    if !store
        .take_sequencer_lease(election_event_id, &holder, SEQUENCER_LEASE_SECS)
        .await?
    {
        return Ok(None);
    }
    let appended = append_pending(&store, &board, tenant_id, election_event_id, &signing_key).await;
    store
        .release_sequencer_lease(election_event_id, &holder)
        .await?;
    let appended = appended?;
    Ok(Some(appended))
}

async fn append_pending(
    store: &PostgresStore,
    board: &str,
    tenant_id: &str,
    election_event_id: &str,
    signing_key: &SharedSigner,
) -> Result<usize> {
    let started = Instant::now();
    let mut appended = 0;
    let scope = crate::services::electoral_log_deferral::scope_key(tenant_id, election_event_id);

    loop {
        // Each round is admitted for its log's order BEFORE anything is signed:
        // not while the log has entries waiting (or an outbox entry not relayed),
        // nor while a batch is processing events of the log, so a ballot never
        // gets ahead of an earlier entry of its log that was already attempted.
        // Refused: nothing signed, nothing appended; the ballots stay in their
        // durable pending queues and the beat runs the sequencer again.
        let _admission = match crate::services::electoral_log::ScopeAdmission::admit(&scope).await {
            Ok(admission) => admission,
            Err(error) if crate::services::electoral_log_deferral::is_scope_gated(&error) => {
                tracing::info!(
                    scope,
                    "The ballot box's sequencer waits for its log's order: {error:#}"
                );
                break;
            }
            Err(error) => return Err(error),
        };
        // Received evidence is queued in the receive transaction. Drain it before
        // casts so a fast confirmation can never overtake its authority binding.
        let received = store
            .pending_received_ballots(election_event_id, SEQUENCER_BATCH)
            .await?;
        if !received.is_empty() {
            // One signing call for the whole batch (see `signer::batch`): the
            // builder is pure, so it may run twice.
            let entries = electoral_log::signer::batch(signing_key, |key| {
                received
                    .iter()
                    .map(|item| {
                        crate::services::vote_privacy::received_log_entry(tenant_id, item, key)
                    })
                    .collect::<Result<Vec<_>>>()
            })?;
            store
                .append(board, &mut entries.into_iter().map(Ok))
                .await?;
            let ids: Vec<i64> = received.iter().map(|item| item.id).collect();
            store
                .remove_pending_received(election_event_id, &ids)
                .await?;
            appended += ids.len();
            if started.elapsed() > SEQUENCER_BUDGET {
                break;
            }
            continue;
        }
        let audit = store
            .pending_privacy_messages(election_event_id, SEQUENCER_BATCH)
            .await?;
        if !audit.is_empty() {
            use voting_crypto::RecordDeserialize;
            let entries = audit
                .iter()
                .map(|item| {
                    let message = Message::record_deserialize(&item.message)?;
                    Ok(LogEntry {
                        delivery_id: item.delivery_id.clone(),
                        message: (&message).try_into()?,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            store
                .append(board, &mut entries.into_iter().map(Ok))
                .await?;
            store
                .remove_pending_privacy_messages(
                    election_event_id,
                    &audit.iter().map(|item| item.id).collect::<Vec<_>>(),
                )
                .await?;
            appended += audit.len();
        }
        if audit.is_empty() || started.elapsed() > SEQUENCER_BUDGET {
            break;
        }
    }
    Ok(appended)
}

/// Whether a voter has pending or valid votes in an election event.
pub async fn get_voter_ballot_state(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
) -> Result<VoterBallotState> {
    let event = get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let identity = if crate::services::vote_privacy::identity_mode(&event)?
        == sequent_core::types::vote_privacy::BallotIdentity::Pseudonym
    {
        let Some(code) = get_event_store(election_event_id)
            .await?
            .voter_pseudonym(election_event_id, voter_id)
            .await?
        else {
            return Ok(VoterBallotState {
                has_pending: false,
                has_valid: false,
            });
        };
        code
    } else {
        voter_id.to_owned()
    };
    get_event_ballot_box(hasura_transaction, tenant_id, election_event_id)
        .await?
        .store
        .voter_ballot_state(election_event_id, &identity)
        .await
}

/// The state of every voter with a pending or valid vote in an election event,
/// by voter ID.
pub async fn get_voter_ballot_states(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<HashMap<String, VoterBallotState>> {
    let store = get_event_ballot_box(hasura_transaction, tenant_id, election_event_id)
        .await?
        .store;
    let states = store.voter_ballot_states(election_event_id).await?;
    if store.ballot_identity(election_event_id).await?
        != electoral_log::adapters::privacy::BallotIdentity::Pseudonym
    {
        return Ok(states.into_iter().collect());
    }
    let codes = states
        .iter()
        .map(|(code, _)| code.clone())
        .collect::<Vec<_>>();
    let voters = store
        .voters_for_pseudonyms(election_event_id, &codes)
        .await?;
    Ok(states
        .into_iter()
        .filter_map(|(code, state)| voters.get(&code).map(|voter| (voter.clone(), state)))
        .collect())
}

/// Internal messaging audience: private participation has no per-ballot time.
pub async fn get_voters_who_participated(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
) -> Result<Vec<String>> {
    let store = get_event_ballot_box(tx, tenant, event).await?.store;
    if store.ballot_identity(event).await?
        == electoral_log::adapters::privacy::BallotIdentity::Pseudonym
    {
        return store.participating_voters(event, None).await;
    }
    Ok(get_voter_ballot_states(tx, tenant, event)
        .await?
        .into_keys()
        .collect())
}

/// Reject a voter's pending and valid votes in an election event, for `reason`.
/// Returns how many it rejected.
pub async fn reject_voter_ballots(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    reason: &str,
) -> Result<i64> {
    let event = get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let identity = if crate::services::vote_privacy::identity_mode(&event)?
        == sequent_core::types::vote_privacy::BallotIdentity::Pseudonym
    {
        let Some(code) = get_event_store(election_event_id)
            .await?
            .voter_pseudonym(election_event_id, voter_id)
            .await?
        else {
            return Ok(0);
        };
        code
    } else {
        voter_id.to_owned()
    };
    let signer = ballot_box_signer(tenant_id, election_event_id).await?;
    get_event_ballot_box(hasura_transaction, tenant_id, election_event_id)
        .await?
        .store
        .reject_voter_ballots(election_event_id, &identity, reason, &signer)
        .await
}

/// What a marked event's ballot box holds for the background tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BallotBoxWork {
    /// Accepted ballots wait for the sequencer.
    Sequencing,
    /// Only votes whose outcome is pending, which the review visits.
    Review,
    /// Nothing; the event's mark can be cleared.
    Idle,
}

/// What an event's ballot box holds for the background tasks.
async fn ballot_box_work(election_event_id: &str) -> Result<BallotBoxWork> {
    let store = get_event_store(election_event_id).await?;
    // This discovery task already runs outside the voting request. Keep each
    // summary refresh bounded, and retain activity until its backlog is empty.
    if store
        .refresh_forensic_summary(election_event_id, SEQUENCER_BATCH)
        .await?
        > 0
    {
        return Ok(BallotBoxWork::Sequencing);
    }
    if store.pending_count(election_event_id).await? > 0 {
        return Ok(BallotBoxWork::Sequencing);
    }
    if store.has_pending_status(election_event_id).await? {
        return Ok(BallotBoxWork::Review);
    }
    Ok(BallotBoxWork::Idle)
}

/// `(tenant_id, election_event_id)` of every event whose ballot box holds ballots
/// waiting for the sequencer. Only events marked when they accepted votes are
/// visited; the mark of an event with nothing left to do is cleared.
#[instrument(err)]
pub async fn events_waiting_for_sequencer() -> Result<Vec<(String, String)>> {
    let databases = get_event_databases().await?;
    let mut waiting = Vec::new();
    for activity in databases.events_with_ballot_activity().await? {
        match ballot_box_work(&activity.election_event_id).await {
            Ok(BallotBoxWork::Sequencing) => {
                waiting.push((activity.tenant_id, activity.election_event_id))
            }
            Ok(BallotBoxWork::Review) => {}
            Ok(BallotBoxWork::Idle) => {
                if let Err(error) = databases.clear_ballot_activity(&activity).await {
                    tracing::error!(
                        "Could not clear the ballot activity of election event {}: {error:?}",
                        activity.election_event_id
                    );
                }
            }
            Err(error) => tracing::error!(
                "Could not read the ballot box of election event {}: {error:?}",
                activity.election_event_id
            ),
        }
    }
    Ok(waiting)
}

/// Events marked when they accepted votes, which may hold votes to review.
pub async fn events_with_ballot_activity() -> Result<Vec<BallotActivity>> {
    get_event_databases()
        .await?
        .events_with_ballot_activity()
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use electoral_log::adapters::ballot_box::BallotStatus;

    #[tokio::test]
    async fn waiting_for_the_sequencer_ends_when_it_catches_up_or_times_out() {
        let mut counts: Vec<i64> = vec![0, 2, 5];
        let left = wait_for_sequencer(Duration::from_secs(5), || {
            let count = counts.pop().unwrap_or(0);
            async move { Ok(count) }
        })
        .await
        .unwrap();
        assert_eq!(left, 0);
        let left = wait_for_sequencer(Duration::ZERO, || async { Ok(7) })
            .await
            .unwrap();
        assert_eq!(left, 7);
        assert!(wait_for_sequencer(Duration::ZERO, || async {
            Err(anyhow::anyhow!("unreachable"))
        })
        .await
        .is_err());
    }

    #[test]
    fn formats_have_stable_names() {
        assert_eq!(BallotFormat::HashableBallot.to_string(), "hashable-ballot");
        assert_eq!(
            BallotFormat::HashableMultiBallot.to_string(),
            "hashable-multi-ballot"
        );
        // A sealed ballot may carry exactly these formats.
        let formats = [
            BallotFormat::HashableBallot,
            BallotFormat::HashableMultiBallot,
        ]
        .map(|format| format.to_string());
        assert_eq!(
            formats,
            electoral_log::cast_vote_seal::INNER_FORMATS.map(str::to_string)
        );
    }

    /// Accepted votes against the real test databases: each is on its event's
    /// ballot boards once accepted, and the sequencer has none to append.
    #[tokio::test]
    #[ignore = "requires ELECTORAL_LOG_TEST_DATABASE_URL and PGMQ_TEST_DATABASE_URL"]
    async fn accepted_ballots_are_on_their_ballot_boards_and_never_wait() -> Result<()> {
        let config = std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?;
        let queue_url = std::env::var("PGMQ_TEST_DATABASE_URL")?;
        anyhow::ensure!(
            std::env::var("QUEUE_DB__URL").as_deref() == Ok(queue_url.as_str()),
            "QUEUE_DB__URL must use the PGMQ test database for this test"
        );
        // Admission reads the queue database, not the ballot database. Set up
        // its schema explicitly instead of relying on another parallel test.
        {
            let pool = crate::services::database::try_get_queue_pool().await?;
            let mut client = pool.get().await?;
            let tx = client.transaction().await?;
            pgmq_broker::setup::setup(
                &tx,
                &pgmq_broker::setup::Installation {
                    environment: "pgmq-test",
                    queues: &[],
                    roles: None,
                },
            )
            .await?;
            tx.commit().await?;
        }
        let store = PostgresStore::new(config)?;
        store.initialize().await?;
        let event = uuid::Uuid::new_v4().to_string();
        let election = uuid::Uuid::new_v4().to_string();
        let area = uuid::Uuid::new_v4().to_string();
        let board = format!("test-ballot-box-{event}");
        store.create_board(&board).await?;
        store.create_ballot_box(&event).await?;
        let key = SigningKey::generate()?;
        let signer = electoral_log::signer::software(key.clone());
        for (index, voter) in ["v1", "v2", "v3"].iter().enumerate() {
            let ballot_id = format!("{index:064x}");
            let outcome = store
                .accept_ballot(
                    &AcceptBallot {
                        election_event_id: &event,
                        election_id: &election,
                        area_id: &area,
                        voter_id: voter,
                        ballot_id: &ballot_id,
                        format: "hashable-ballot",
                        content: "ciphertext",
                        voter_signature: None,
                        pseudonym_hash: &[index as u8; 64],
                        ballot_hash: &[9; 64],
                        voting_channel: "ONLINE",
                        status: BallotStatus::Valid,
                        voter_ip: None,
                        voter_country: None,
                        username: Some(voter),
                        allowed_votes: 1,
                    },
                    &signer,
                )
                .await?;
            assert!(matches!(outcome, AcceptOutcome::Accepted { .. }));
        }

        // Nothing waits for the sequencer: the votes are on their boards.
        assert_eq!(store.pending_count(&event).await?, 0);
        assert_eq!(
            append_pending(
                &store,
                &board,
                &uuid::Uuid::nil().to_string(),
                &event,
                &electoral_log::signer::software(key.clone())
            )
            .await?,
            0
        );
        assert!(store
            .query(&board, &electoral_log::LogQuery::default())
            .await?
            .is_empty());

        let mut users = vec![];
        for ballot_board in store.ballot_boards(&event).await? {
            let records = store
                .query(&ballot_board, &electoral_log::LogQuery::default())
                .await?;
            assert!(records
                .iter()
                .all(|record| record.statement_kind.starts_with("CastVote")));
            users.extend(records.iter().map(|record| record.user_id.clone()));
            let report = store.audit(&ballot_board, &[]).await?;
            assert!(report.is_clean(), "{:?}", report.findings());
        }
        users.sort();
        assert_eq!(
            users,
            ["v1", "v2", "v3"].map(|voter| Some(voter.to_string()))
        );

        store.delete_board(&board).await?;
        store.drop_ballot_box(&event).await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "ballot_box_privacy_tests.rs"]
mod privacy_tests;
