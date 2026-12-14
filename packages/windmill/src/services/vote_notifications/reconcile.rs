// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The reconciliation document of an election event, signed with its active
//! key. It lists the notifications the votes on record give, whatever became
//! of them: one per voter who cast all their ballots, of the vote that
//! finished them.
//!
//! A vote cast before the election event had vote notifications has no
//! marker: its voter is taken to have a ballot in all the elections of their
//! area.

use crate::services::cast_votes::CastVoteStatus;
use crate::services::database::get_keycloak_pool;
use crate::services::vote_notifications::event::{
    all_cast, authorized_only, elections_with_ballot, Vote, VOTE_COLUMNS, VOTE_IS_COMPLETE,
};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::notify::notification_id;
use crate::services::vote_notifications::settings;
use crate::services::vote_notifications::webhook::{reconciliation_claims, Notification, JWT_TYPE};
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use deadpool_postgres::{GenericClient, Pool};
use sequent_core::services::keycloak::get_event_realm;
use std::collections::{HashMap, HashSet};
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
    let keys = KeyRing::load(&transaction, tenant_id, election_event_id, &settings.keys).await?;
    let notifications = notifications(&transaction, votes, usernames).await?;
    let claims = reconciliation_claims(
        tenant_id,
        election_event_id,
        &notifications,
        &settings.webhook,
        &Uuid::new_v4(),
        Utc::now(),
    );
    Ok(keys
        .jws_sign(&claims.to_string(), Some(JWT_TYPE))?
        .into_bytes())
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
            &format!(
                "SELECT {VOTE_COLUMNS} FROM sequent_backend.cast_vote \
                 WHERE tenant_id = $1 AND election_event_id = $2 AND status = $3 \
                   AND {VOTE_IS_COMPLETE} \
                 ORDER BY created_at, id"
            ),
            &[tenant_id, election_event_id, &status],
        )
        .await
        .context("Error reading the election event's votes")?;
    rows.iter()
        .map(|row| Vote::from_row(row, tenant_id, election_event_id))
        .collect()
}

/// The usernames of the realm's users with these IDs.
async fn usernames(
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

/// Replays the votes in order and keeps, of each voter, the vote that
/// finished them: the one that sent the notification. A voter the receiver
/// could not be told about (no username) is left out, as the task leaves
/// them.
pub(crate) async fn notifications(
    client: &impl GenericClient,
    votes: Vec<Vote>,
    usernames: &HashMap<String, String>,
) -> Result<Vec<Notification>> {
    let mut with_ballot: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let mut voted: HashMap<String, HashSet<Uuid>> = HashMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut notifications = Vec::new();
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
        let required = authorized_only(
            with_ballot.get(&vote.area_id).cloned().unwrap_or_default(),
            vote.notification
                .as_ref()
                .and_then(|marker| marker.authorized_election_ids.as_deref()),
        );
        let voted = voted.entry(vote.voter_id.clone()).or_default();
        voted.insert(vote.election_id);
        if !all_cast(&required, voted) || seen.contains(&vote.voter_id) {
            continue;
        }
        let Some(username) = usernames
            .get(&vote.voter_id)
            .filter(|name| !name.is_empty())
        else {
            warn!(cast_vote_id = %vote.id,
                "The voter has no username; the vote is left out of the reconciliation");
            continue;
        };
        seen.insert(vote.voter_id.clone());
        notifications.push(Notification {
            id: notification_id(&vote.election_event_id, &vote.voter_id),
            username: username.clone(),
            voted_at: vote.created_at,
        });
    }
    Ok(notifications)
}
