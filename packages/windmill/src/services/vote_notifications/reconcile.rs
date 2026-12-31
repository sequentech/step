// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The reconciliation document of an election event, signed with the active
//! key of its tenant. It lists the notifications the votes on record give
//! under the policies of the election event, whatever became of them, by the
//! rule the notifications apply ([`event`]).
//!
//! A vote cast before the tenant had vote notifications does not name the
//! elections its session was authorized for: it is taken to have been
//! authorized for all.
//!
//! [`event`]: super::event

use crate::postgres::cast_vote::get_valid_cast_votes_for_notification;
use crate::services::database::get_keycloak_pool;
use crate::services::users::get_usernames_by_ids;
use crate::services::vote_notifications::event::{Areas, Vote};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::settings::{self, EventPolicies};
use crate::services::vote_notifications::webhook::{reconciliation_claims, Notification, JWT_TYPE};
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use deadpool_postgres::{Pool, Transaction};
use sequent_core::services::keycloak::get_event_realm;
use std::collections::{HashMap, HashSet};
use tracing::{instrument, warn};
use uuid::Uuid;

/// Usernames read from the identity provider at once.
const USERNAME_BATCH: usize = 5000;

// No `err`: the error of settings that cannot be read can quote them.
#[instrument(skip(pool))]
pub async fn reconcile(pool: &Pool, tenant_id: &Uuid, election_event_id: &Uuid) -> Result<Vec<u8>> {
    let votes = {
        let mut client = pool.get().await.context("Error getting DB pool")?;
        let transaction = client.transaction().await?;
        let votes =
            get_valid_cast_votes_for_notification(&transaction, tenant_id, election_event_id)
                .await?;
        transaction.commit().await?;
        votes
    };
    let voter_ids: Vec<String> = votes
        .iter()
        .map(|vote| vote.voter_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut keycloak = get_keycloak_pool()
        .await
        .get()
        .await
        .context("Error getting the Keycloak DB pool")?;
    let keycloak_transaction = keycloak.transaction().await?;
    let realm = get_event_realm(&tenant_id.to_string(), &election_event_id.to_string());
    let mut usernames = HashMap::with_capacity(voter_ids.len());
    for batch in voter_ids.chunks(USERNAME_BATCH) {
        usernames.extend(get_usernames_by_ids(&keycloak_transaction, &realm, batch).await?);
    }
    keycloak_transaction.commit().await?;
    reconcile_votes(pool, tenant_id, election_event_id, votes, &usernames).await
}

/// The document for `votes`, the election event's valid votes, oldest first.
// No `err`: the error of settings that cannot be read can quote them.
#[instrument(skip(pool, votes, usernames), fields(votes = votes.len()))]
pub(super) async fn reconcile_votes(
    pool: &Pool,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    votes: Vec<Vote>,
    usernames: &HashMap<String, String>,
) -> Result<Vec<u8>> {
    let mut client = pool.get().await.context("Error getting DB pool")?;
    let transaction = client.transaction().await?;
    let settings = settings::load(&transaction, tenant_id)
        .await?
        .ok_or_else(|| anyhow!("The tenant has no vote notification settings"))?;
    let keys = KeyRing::load(&transaction, tenant_id, &settings.keys).await;
    let policies = settings::event_policies(&transaction, tenant_id, election_event_id).await?;
    let notifications = notifications(&transaction, votes, usernames, &policies).await?;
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

/// The notifications that `votes`, the valid votes oldest first, give under
/// `policies`, in the order of the votes that give them. A voter the
/// receiver could not be told about (no username) is left out, as the task
/// leaves them.
#[instrument(skip_all, fields(votes = votes.len()), err)]
pub(super) async fn notifications(
    hasura_transaction: &Transaction<'_>,
    votes: Vec<Vote>,
    usernames: &HashMap<String, String>,
    policies: &EventPolicies,
) -> Result<Vec<Notification>> {
    let mut by_voter: HashMap<&str, Vec<&Vote>> = HashMap::new();
    for vote in &votes {
        by_voter
            .entry(vote.voter_id.as_str())
            .or_default()
            .push(vote);
    }
    let mut areas = Areas::default();
    let mut notifications = Vec::new();
    for (voter_id, votes) in by_voter {
        let username = usernames.get(voter_id).filter(|name| !name.is_empty());
        for given in areas.given(hasura_transaction, policies, &votes).await? {
            let Some(username) = username else {
                warn!(cast_vote_id = %given.vote_id,
                    "The voter has no username; the vote is left out of the reconciliation");
                continue;
            };
            notifications.push(Notification {
                id: given.id,
                username: username.clone(),
                election_id: given.election_id,
                voted_at: given.voted_at,
            });
        }
    }
    notifications.sort_by_key(|notification| (notification.voted_at, notification.id));
    Ok(notifications)
}
