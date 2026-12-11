// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The reconciliation document of an election event, built by its contract
//! and signed with its active key. It lists the notifications the votes on
//! record give: one per key, of the first vote that gave it, with what that
//! vote's marker says of its delivery.
//!
//! A vote cast before the election event had vote notifications has no
//! marker: its voter is taken to have a ballot in all the elections of their
//! area, and its notification has no status.

use crate::services::cast_votes::CastVoteStatus;
use crate::services::database::get_keycloak_pool;
use crate::services::vote_notifications::contract::{
    contract_for, Contract, Record, Refused, Signer,
};
use crate::services::vote_notifications::event::{elections_with_ballot, Vote};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::marker::{Marker, Status};
use crate::services::vote_notifications::notify::notification_id;
use crate::services::vote_notifications::settings;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::{GenericClient, Pool};
use sequent_core::services::keycloak::get_event_realm;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tracing::warn;
use uuid::Uuid;

/// Usernames read from the identity provider at once.
const USERNAME_BATCH: usize = 5000;

pub async fn reconcile(pool: &Pool, tenant_id: &Uuid, election_event_id: &Uuid) -> Result<Vec<u8>> {
    let votes = valid_votes(&get_reader(pool).await?, tenant_id, election_event_id).await?;
    let voter_ids: Vec<String> = votes
        .iter()
        .map(|vote| vote.voter_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let keycloak = get_keycloak_pool().await;
    let keycloak = keycloak
        .get()
        .await
        .context("Error getting the Keycloak DB pool")?;
    let realm = get_event_realm(&tenant_id.to_string(), &election_event_id.to_string());
    let usernames = usernames(&keycloak, &realm, &voter_ids).await?;
    reconcile_votes(pool, tenant_id, election_event_id, votes, &usernames).await
}

async fn get_reader(pool: &Pool) -> Result<deadpool_postgres::Client> {
    pool.get().await.context("Error getting DB pool")
}

/// The document for `votes`, the election event's valid votes, oldest first.
pub async fn reconcile_votes(
    pool: &Pool,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    votes: Vec<Vote>,
    usernames: &HashMap<String, String>,
) -> Result<Vec<u8>> {
    let mut client = get_reader(pool).await?;
    let transaction = client.transaction().await?;
    let settings = settings::load(&transaction, tenant_id, election_event_id)
        .await?
        .ok_or_else(|| anyhow!("The election event has no vote notification settings"))?;
    let keys: Arc<dyn Signer> =
        Arc::new(KeyRing::load(&transaction, tenant_id, election_event_id, &settings.keys).await?);
    let contract = contract_for(&settings).await?;
    let records = records(&transaction, &*contract, votes, usernames).await?;
    contract
        .build_reconciliation(tenant_id, election_event_id, &records, &keys)
        .await
}

/// The election event's valid votes, oldest first.
pub async fn valid_votes(
    client: &impl GenericClient,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<Vec<Vote>> {
    let status = CastVoteStatus::Valid.to_string();
    let rows = client
        .query(
            "SELECT id, election_id, area_id, voter_id_string, created_at, annotations \
             FROM sequent_backend.cast_vote \
             WHERE tenant_id = $1 AND election_event_id = $2 AND status = $3 \
               AND election_id IS NOT NULL AND area_id IS NOT NULL \
               AND voter_id_string IS NOT NULL AND created_at IS NOT NULL \
             ORDER BY created_at, id",
            &[tenant_id, election_event_id, &status],
        )
        .await
        .context("Error reading the election event's votes")?;
    rows.iter()
        .map(|row| {
            Ok(Vote {
                id: row.try_get(0)?,
                tenant_id: *tenant_id,
                election_event_id: *election_event_id,
                election_id: row.try_get(1)?,
                area_id: row.try_get(2)?,
                voter_id: row.try_get(3)?,
                status: status.clone(),
                created_at: row.try_get(4)?,
                notification: Marker::of(row.try_get::<_, Option<Value>>(5)?.as_ref()),
            })
        })
        .collect()
}

/// The usernames of the realm's users with these IDs.
pub(crate) async fn usernames(
    keycloak: &impl GenericClient,
    realm: &str,
    voter_ids: &[String],
) -> Result<HashMap<String, String>> {
    let mut usernames = HashMap::with_capacity(voter_ids.len());
    for batch in voter_ids.chunks(USERNAME_BATCH) {
        let rows = keycloak
            .query(
                "SELECT u.id, u.username FROM user_entity AS u \
                 JOIN realm AS ra ON ra.id = u.realm_id \
                 WHERE ra.name = $1 AND u.id = ANY($2)",
                &[&realm, &batch],
            )
            .await
            .context("Error reading the voters' usernames")?;
        for row in rows {
            let username: Option<String> = row.try_get(1)?;
            if let Some(username) = username {
                usernames.insert(row.try_get(0)?, username);
            }
        }
    }
    Ok(usernames)
}

/// Replays the votes in order, asking the contract for the key of each as
/// the voter's votes up to it leave them, and keeps the first vote of each
/// key: the one that sent the notification.
pub(crate) async fn records(
    client: &impl GenericClient,
    contract: &dyn Contract,
    votes: Vec<Vote>,
    usernames: &HashMap<String, String>,
) -> Result<Vec<Record>> {
    let mut with_ballot: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let mut voted: HashMap<String, HashSet<Uuid>> = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut records = Vec::new();
    for vote in votes {
        if !with_ballot.contains_key(&vote.area_id) {
            let elections = elections_with_ballot(
                client,
                &vote.tenant_id,
                &vote.election_event_id,
                &vote.area_id,
            )
            .await?;
            with_ballot.insert(vote.area_id, elections);
        }
        let mut required = with_ballot.get(&vote.area_id).cloned().unwrap_or_default();
        let authorized = vote
            .notification
            .as_ref()
            .and_then(|marker| marker.authorized_election_ids.as_ref());
        if let Some(authorized) = authorized {
            // Compared as IDs, as the task does.
            let authorized: Vec<Uuid> = authorized
                .iter()
                .filter_map(|id| Uuid::parse_str(id).ok())
                .collect();
            required.retain(|election| authorized.contains(election));
        }
        let voted = voted.entry(vote.voter_id.clone()).or_default();
        voted.insert(vote.election_id);
        let all_ballots_cast =
            !required.is_empty() && required.iter().all(|election| voted.contains(election));
        let event = vote.event(usernames.get(&vote.voter_id).cloned(), all_ballots_cast);
        let key = match contract.notification_key(&event).await {
            Ok(Some(key)) => key,
            Ok(None) => continue,
            Err(err) if err.is::<Refused>() => {
                warn!(cast_vote_id = %vote.id, error = %format!("{err:#}"),
                    "The contract refused a vote; it is left out of the reconciliation");
                continue;
            }
            Err(err) => return Err(err),
        };
        if !seen.insert(key.clone()) {
            continue;
        }
        let status = vote.notification.as_ref().map(|marker| marker.status);
        let delivered_at = vote
            .notification
            .as_ref()
            .filter(|marker| marker.status == Status::Delivered)
            .and_then(|marker| marker.updated_at);
        records.push(Record {
            notification_id: notification_id(&vote.election_event_id, contract.name(), &key),
            key,
            event,
            status,
            delivered_at,
        });
    }
    Ok(records)
}
