// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Voter events of accepted votes, the source of vote notifications. When
//! the election event has vote notifications, the vote's transaction stores a
//! row in `sequent_backend.voter_event_outbox`, so an accepted vote always
//! has its event. `relay_voter_event_outbox` then resolves each row: once its
//! vote is valid, the event is built and the election event's contract may
//! turn it into a notification, stored as the row is removed.
//!
//! The event is built when it is resolved, from committed data, so
//! `all_ballots_cast` counts every vote committed by then. Two votes of one
//! voter committed together can therefore both say that all ballots are
//! cast; a notification's key makes the second one a duplicate.

use crate::services::cast_votes::CastVoteStatus;
use crate::services::database::get_hasura_pool;
use crate::services::electoral_log_outbox::within;
use crate::services::vote_notifications::contract::{
    load_contracts, loaded_contract_for, Contract, Refused,
};
use crate::services::vote_notifications::settings::{self, Settings};
use crate::services::vote_notifications::store;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::types::hasura::core::ElectionEvent;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use strum_macros::{Display, EnumString};
use tracing::{error, info, warn};
use uuid::Uuid;

/// Most events one relay transaction resolves.
pub const VOTER_EVENT_RELAY_BATCH: i64 = 500;
/// A relay run takes no new batch after this long; the next run goes on.
pub const VOTER_EVENT_RELAY_BUDGET: Duration = Duration::from_secs(10);
/// Longest a relay run waits for its connection and for its rows.
pub const VOTER_EVENT_RELAY_STEP_TIMEOUT: Duration = Duration::from_secs(5);
/// An event whose vote has not become valid after this long is dropped: the
/// vote was discarded or never confirmed.
pub const VOTER_EVENT_MAX_WAIT: Duration = Duration::from_secs(24 * 60 * 60);

/// The kinds of voter event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString)]
pub enum VoterEventType {
    #[serde(rename = "vote_cast")]
    #[strum(serialize = "vote_cast")]
    VoteCast,
}

/// What a contract is told about an accepted vote, and what a notification
/// keeps of it. It names the voter and the election, never the area, the
/// ballot or its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoterEvent {
    pub event_id: Uuid,
    #[serde(rename = "type")]
    pub event_type: VoterEventType,
    pub tenant_id: Uuid,
    pub election_event_id: Uuid,
    pub election_id: Uuid,
    pub voter_id: String,
    pub username: Option<String>,
    pub cast_at: DateTime<Utc>,
    /// Whether the voter has a valid vote in every election they have a
    /// ballot to cast in: those with a published ballot style for their
    /// area, without the ones their session was not authorized for and the
    /// ones whose contests are all acclaimed.
    pub all_ballots_cast: bool,
}

/// Whether votes of the election event store a voter event.
pub fn records_voter_events(election_event: &ElectionEvent) -> bool {
    settings::is_enabled(election_event)
}

/// Stores the event of a vote in the outbox, in the vote's transaction.
/// `cast_vote_id` is the ID the vote is inserted with: it ties the row to
/// that vote and no other, and is not part of the event.
/// `authorized_election_ids` are the elections the voter's session was
/// authorized for, when the caller knows them.
pub async fn store_voter_event(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    election_id: &Uuid,
    area_id: &Uuid,
    voter_id: &str,
    username: &Option<String>,
    cast_vote_id: &Uuid,
    authorized_election_ids: Option<&[String]>,
) -> Result<()> {
    let authorized_election_ids = authorized_election_ids
        .map(serde_json::to_string)
        .transpose()?;
    transaction
        .execute(
            "INSERT INTO sequent_backend.voter_event_outbox \
             (tenant_id, election_event_id, election_id, area_id, voter_id, username, \
              cast_vote_id, authorized_election_ids) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[
                tenant_id,
                election_event_id,
                election_id,
                area_id,
                &voter_id,
                username,
                cast_vote_id,
                &authorized_election_ids,
            ],
        )
        .await
        .context("Error storing the voter event in the outbox")?;
    Ok(())
}

/// What the relay does with an outbox row it takes.
#[derive(Debug, PartialEq, Eq)]
pub enum OutboxDecision {
    Event(VoterEvent),
    /// The row's vote did not become valid; it is removed without an event.
    Drop,
}

struct OutboxRow {
    id: Uuid,
    tenant_id: Uuid,
    election_event_id: Uuid,
    election_id: Uuid,
    area_id: Uuid,
    voter_id: String,
    username: Option<String>,
    /// The elections the voter's session was authorized for, as stored with
    /// the vote: a JSON array of IDs, or nothing when they were not known.
    authorized_election_ids: Option<String>,
    /// Status and time of the vote that stored the row, when it still exists.
    vote: Option<(String, DateTime<Utc>)>,
}

/// What the relay reads of a ballot style to tell whether it has a ballot
/// to cast.
#[derive(Deserialize)]
struct StyleContests {
    #[serde(default)]
    contests: Vec<StyleContest>,
}

#[derive(Deserialize)]
struct StyleContest {
    #[serde(default)]
    is_acclaimed: Option<bool>,
}

/// Whether a ballot style has a ballot to cast. It has none when it has
/// contests and all of them are acclaimed, as the voting portal reads it: the
/// voter is shown the election and no vote is cast. A style that cannot be
/// read counts as having one, so a voter is never taken as finished early.
fn has_ballot(ballot_eml: Option<&str>) -> bool {
    let Some(style) = ballot_eml.and_then(|eml| serde_json::from_str::<StyleContests>(eml).ok())
    else {
        return true;
    };
    style.contests.is_empty()
        || style
            .contests
            .iter()
            .any(|contest| !contest.is_acclaimed.unwrap_or(false))
}

/// The elections with a ballot to cast for an area: those with a published
/// ballot style for it, as the voting portal lists them, that has a ballot.
async fn elections_with_ballot(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    area_id: &Uuid,
) -> Result<Vec<Uuid>> {
    let rows = transaction
        .query(
            "SELECT style.election_id, style.ballot_eml \
             FROM sequent_backend.ballot_style AS style \
             JOIN sequent_backend.ballot_publication AS publication ON \
                 publication.id = style.ballot_publication_id AND \
                 publication.tenant_id = style.tenant_id AND \
                 publication.election_event_id = style.election_event_id \
             WHERE style.tenant_id = $1 AND style.election_event_id = $2 \
               AND style.area_id = $3 AND style.deleted_at IS NULL \
               AND publication.is_generated IS TRUE \
               AND publication.published_at IS NOT NULL \
               AND publication.deleted_at IS NULL",
            &[tenant_id, election_event_id, area_id],
        )
        .await
        .context("Error reading the area's published ballot styles")?;
    let mut elections = Vec::new();
    for row in rows {
        let election_id: Uuid = row.try_get(0)?;
        let ballot_eml: Option<String> = row.try_get(1)?;
        if has_ballot(ballot_eml.as_deref()) && !elections.contains(&election_id) {
            elections.push(election_id);
        }
    }
    Ok(elections)
}

/// Builds the event of an outbox row from its own vote. Another vote of the
/// voter in the election, such as the one a revote replaces, never stands in
/// for it.
async fn decide(
    transaction: &Transaction<'_>,
    row: &OutboxRow,
    run: &mut Run,
) -> Result<OutboxDecision> {
    let valid = CastVoteStatus::Valid.to_string();
    let cast_at = match &row.vote {
        Some((status, cast_at)) if *status == valid => *cast_at,
        _ => return Ok(OutboxDecision::Drop),
    };
    let area = (row.election_event_id, row.area_id);
    if !run.elections_with_ballot.contains_key(&area) {
        let elections = elections_with_ballot(
            transaction,
            &row.tenant_id,
            &row.election_event_id,
            &row.area_id,
        )
        .await?;
        run.elections_with_ballot.insert(area, elections);
    }
    let mut required = run
        .elections_with_ballot
        .get(&area)
        .cloned()
        .unwrap_or_default();
    // A voter authorized for some of the area's elections is not shown the
    // others. A stored list that cannot be read restricts nothing.
    if let Some(authorized) = row
        .authorized_election_ids
        .as_deref()
        .and_then(|ids| serde_json::from_str::<Vec<String>>(ids).ok())
    {
        let authorized: Vec<Uuid> = authorized
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect();
        required.retain(|election_id| authorized.contains(election_id));
    }
    // With no election to vote in there is nothing to have finished.
    let all_ballots_cast: bool = !required.is_empty()
        && transaction
            .query_one(
                "SELECT NOT EXISTS ( \
                     SELECT 1 FROM unnest($3::uuid[]) AS required(election_id) \
                     WHERE NOT EXISTS ( \
                         SELECT 1 FROM sequent_backend.cast_vote AS vote \
                         WHERE vote.tenant_id = $1 AND vote.election_event_id = $2 \
                           AND vote.election_id = required.election_id \
                           AND vote.voter_id_string = $4 AND vote.status = $5))",
                &[
                    &row.tenant_id,
                    &row.election_event_id,
                    &required,
                    &row.voter_id,
                    &valid,
                ],
            )
            .await
            .context("Error reading the voter's remaining elections")?
            .try_get(0)?;
    Ok(OutboxDecision::Event(VoterEvent {
        event_id: row.id,
        event_type: VoterEventType::VoteCast,
        tenant_id: row.tenant_id,
        election_event_id: row.election_event_id,
        election_id: row.election_id,
        voter_id: row.voter_id.clone(),
        username: row.username.clone(),
        cast_at,
        all_ballots_cast,
    }))
}

/// What became of a voter event offered to its election event's contract.
enum Offered {
    /// The row can be removed: the notification is stored, or none is due.
    Done,
    /// The row must wait: the election event's settings cannot be read, or
    /// its contract cannot be asked.
    Wait,
}

/// The settings and the contract of an election event, or nothing when its
/// settings were removed.
type Target = Option<(Settings, Arc<dyn Contract>)>;

/// What a relay run keeps from one batch to the next.
#[derive(Default)]
struct Run {
    /// The target of each election event met, read once.
    targets: HashMap<Uuid, Target>,
    /// The elections with a ballot to cast for each election event and area
    /// met, read once.
    elections_with_ballot: HashMap<(Uuid, Uuid), Vec<Uuid>>,
    /// The election events whose settings cannot be read or whose contract
    /// is not available. Their rows wait until the next run: they are asked
    /// about once, and later batches do not select them.
    waiting: Vec<Uuid>,
    /// The last row selected. The next batch starts after it, so a row that
    /// waits is not selected again in the run.
    last: Option<(DateTime<Utc>, Uuid)>,
}

impl Run {
    /// Sets the election event's rows to wait for the rest of the run.
    fn wait(&mut self, election_event_id: Uuid) -> Offered {
        self.waiting.push(election_event_id);
        Offered::Wait
    }
}

/// Offers a voter event to its election event's contract and stores the
/// notification the contract asks for, in the relay's transaction.
async fn offer(
    transaction: &Transaction<'_>,
    event: &VoterEvent,
    run: &mut Run,
) -> Result<Offered> {
    let election_event_id = event.election_event_id;
    if !run.targets.contains_key(&election_event_id) {
        let target = match settings::load(transaction, &event.tenant_id, &election_event_id).await {
            Ok(Some(settings)) => match loaded_contract_for(&settings) {
                Ok(contract) => Some((settings, contract)),
                Err(err) => {
                    error!(%election_event_id, error = %format!("{err:#}"),
                        "Voter events wait: the vote notification contract is not available");
                    return Ok(run.wait(election_event_id));
                }
            },
            Ok(None) => None,
            Err(err) => {
                error!(%election_event_id, error = %format!("{err:#}"),
                    "Voter events wait: the vote notification settings cannot be read");
                return Ok(run.wait(election_event_id));
            }
        };
        run.targets.insert(election_event_id, target);
    }
    // An election event whose settings were removed has no notifications.
    let Some(Some((settings, contract))) = run.targets.get(&election_event_id) else {
        return Ok(Offered::Done);
    };
    match contract.notification_key(event).await {
        Ok(Some(key)) => {
            store::insert(
                transaction,
                contract.name(),
                &event.tenant_id,
                &event.election_event_id,
                &key,
                &serde_json::to_value(event)?,
                settings.retry_window(),
            )
            .await?;
        }
        Ok(None) => {}
        // The contract would refuse the event the next time too.
        Err(err) if err.is::<Refused>() => error!(event_id = %event.event_id,
            contract = contract.name(), error = %format!("{err:#}"),
            "The contract refused a voter event; no notification is stored"),
        // This event only: the contract may answer for the others.
        Err(err) => {
            error!(event_id = %event.event_id, contract = contract.name(),
                error = %format!("{err:#}"),
                "Voter events wait: the vote notification contract could not be asked");
            return Ok(Offered::Wait);
        }
    }
    Ok(Offered::Done)
}

/// Resolves one batch of outbox rows in one transaction, oldest first after
/// the run's last row: builds each one's event, offers it to the contract
/// and removes the row. Returns the events of the rows it removed and how
/// many rows it selected.
async fn relay_batch(
    client: &mut DbClient,
    max_wait: Duration,
    limit: i64,
    run: &mut Run,
) -> Result<(Vec<VoterEvent>, usize)> {
    let (last_created_at, last_id) = run.last.unzip();
    let waiting = &run.waiting;
    let (transaction, rows) = within(VOTER_EVENT_RELAY_STEP_TIMEOUT, async move {
        let transaction = client.transaction().await?;
        let rows = transaction
            .query(
                "SELECT outbox.id, outbox.tenant_id, outbox.election_event_id, \
                        outbox.election_id, outbox.area_id, outbox.voter_id, outbox.username, \
                        vote.status, vote.created_at, outbox.created_at, \
                        outbox.authorized_election_ids \
                 FROM sequent_backend.voter_event_outbox AS outbox \
                 LEFT JOIN sequent_backend.cast_vote AS vote ON \
                     vote.id = outbox.cast_vote_id AND \
                     vote.tenant_id = outbox.tenant_id AND \
                     vote.election_event_id = outbox.election_event_id \
                 WHERE (vote.status IS DISTINCT FROM $3 \
                        OR outbox.created_at < now() - make_interval(secs => $1)) \
                   AND outbox.election_event_id <> ALL($4) \
                   AND ($5::timestamptz IS NULL \
                        OR (outbox.created_at, outbox.id) > ($5::timestamptz, $6::uuid)) \
                 ORDER BY outbox.created_at, outbox.id LIMIT $2 \
                 FOR UPDATE OF outbox SKIP LOCKED",
                &[
                    &max_wait.as_secs_f64(),
                    &limit,
                    &CastVoteStatus::InProgress.to_string(),
                    waiting,
                    &last_created_at,
                    &last_id,
                ],
            )
            .await
            .context("Error reading the voter event outbox")?;
        Ok((transaction, rows))
    })
    .await?;
    let selected = rows.len();
    let mut finished = Vec::with_capacity(selected);
    let mut events = Vec::new();
    for row in rows {
        run.last = Some((row.try_get(9)?, row.try_get(0)?));
        let row = OutboxRow {
            id: row.try_get(0)?,
            tenant_id: row.try_get(1)?,
            election_event_id: row.try_get(2)?,
            election_id: row.try_get(3)?,
            area_id: row.try_get(4)?,
            voter_id: row.try_get(5)?,
            username: row.try_get(6)?,
            authorized_election_ids: row.try_get(10)?,
            vote: row
                .try_get::<_, Option<String>>(7)?
                .zip(row.try_get::<_, Option<DateTime<Utc>>>(8)?),
        };
        // Selected before its election event was found to be waiting.
        if run.waiting.contains(&row.election_event_id) {
            continue;
        }
        match decide(&transaction, &row, run).await? {
            OutboxDecision::Event(event) => {
                if let Offered::Wait = offer(&transaction, &event, run).await? {
                    continue;
                }
                events.push(event);
            }
            OutboxDecision::Drop => {
                warn!(outbox_id = %row.id, "Voter event dropped: its vote did not become valid");
            }
        }
        finished.push(row.id);
    }
    transaction
        .execute(
            "DELETE FROM sequent_backend.voter_event_outbox WHERE id = ANY($1)",
            &[&finished],
        )
        .await
        .context("Error removing resolved voter events from the outbox")?;
    transaction.commit().await?;
    Ok((events, selected))
}

/// Resolves the outbox rows, oldest first, in batches of `limit` rows, each
/// in its own transaction, until a batch is not full or the run's time is
/// up. A row is taken once its vote is no longer in progress, or once it has
/// waited `max_wait`; rows whose vote is still in progress are not selected,
/// so they never fill a batch and hold back the events of valid votes. Rows
/// are locked while they are resolved, so concurrent relays take different
/// events. Returns the events of the rows it removed.
///
/// Rows that cannot be resolved now wait for the next run without holding
/// back the others: every batch starts after the last row of the one before,
/// and an election event whose settings or contract fail is asked about
/// once and left out of the batches that follow.
pub async fn relay_voter_events(
    client: &mut DbClient,
    max_wait: Duration,
    limit: i64,
) -> Result<Vec<VoterEvent>> {
    // Before any row is locked: the first time, this reads the plugins from
    // the buckets and compiles them.
    if let Err(err) = load_contracts().await {
        error!(error = %format!("{err:#}"), "The vote notification contracts cannot be loaded");
    }
    let started = Instant::now();
    let mut run = Run::default();
    let mut events = Vec::new();
    loop {
        let (resolved, selected) = relay_batch(client, max_wait, limit, &mut run).await?;
        events.extend(resolved);
        let full = i64::try_from(selected).is_ok_and(|selected| selected >= limit);
        if !full || started.elapsed() >= VOTER_EVENT_RELAY_BUDGET {
            break;
        }
    }
    if !events.is_empty() {
        info!("Resolved {} voter events from the outbox", events.len());
    }
    Ok(events)
}

/// Runs the relay against the configured database. An environment with no
/// vote notifications pays one query per run.
pub async fn relay_configured_voter_events() -> Result<usize> {
    let mut client = within(VOTER_EVENT_RELAY_STEP_TIMEOUT, async {
        get_hasura_pool()
            .await
            .get()
            .await
            .context("Error getting DB pool")
    })
    .await?;
    let pending: bool = client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM sequent_backend.voter_event_outbox)",
            &[],
        )
        .await
        .context("Error reading the voter event outbox")?
        .try_get(0)?;
    if !pending {
        return Ok(0);
    }
    let events =
        relay_voter_events(&mut client, VOTER_EVENT_MAX_WAIT, VOTER_EVENT_RELAY_BATCH).await?;
    Ok(events.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_event_names_the_voter_and_the_election_only() {
        let event = VoterEvent {
            event_id: Uuid::nil(),
            event_type: VoterEventType::VoteCast,
            tenant_id: Uuid::nil(),
            election_event_id: Uuid::nil(),
            election_id: Uuid::nil(),
            voter_id: "voter".to_string(),
            username: Some("username".to_string()),
            cast_at: DateTime::parse_from_rfc3339("2026-01-02T03:04:05.678Z")
                .unwrap()
                .into(),
            all_ballots_cast: true,
        };
        let nil = Uuid::nil().to_string();
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({
                "event_id": nil,
                "type": "vote_cast",
                "tenant_id": nil,
                "election_event_id": nil,
                "election_id": nil,
                "voter_id": "voter",
                "username": "username",
                "cast_at": "2026-01-02T03:04:05.678Z",
                "all_ballots_cast": true,
            })
        );
        assert_eq!(VoterEventType::VoteCast.to_string(), "vote_cast");
    }
}
