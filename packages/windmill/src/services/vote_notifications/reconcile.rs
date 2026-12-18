// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The reconciliation document of an election event, signed with the active
//! key of its tenant. It lists the notifications the votes on record give,
//! whatever became of them, under the policies of the election event: one
//! per voter who cast all their ballots, of the vote that finished them, or
//! one per voter and election, and one per later vote when those are
//! notified of too.
//!
//! A vote cast before the tenant had vote notifications has no marker: its
//! voter is taken to have a ballot in all the elections of their area.

use crate::postgres::cast_vote::get_valid_cast_votes_for_notification;
use crate::services::database::get_keycloak_pool;
use crate::services::users::get_usernames_by_ids;
use crate::services::vote_notifications::event::{
    all_cast, authorized_only, elections_with_ballot, Due, Vote,
};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::notify::{notification_id_of, notified_election};
use crate::services::vote_notifications::settings::{self, EventPolicies};
use crate::services::vote_notifications::webhook::{reconciliation_claims, Notification, JWT_TYPE};
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use deadpool_postgres::{Pool, Transaction};
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::vote_notification::{
    VoteNotificationPolicy, VoteNotificationRevotePolicy,
};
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
    let keys = KeyRing::load(&transaction, tenant_id, &settings.keys).await?;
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

/// Replays the votes in order and keeps the ones the policies of the
/// election event notify of: the vote that finished each voter, or their
/// first in each election, and their later votes when those are notified of
/// too. A voter the receiver could not be told about (no username) is left
/// out, as the task leaves them.
#[instrument(skip_all, fields(votes = votes.len()), err)]
pub(super) async fn notifications(
    hasura_transaction: &Transaction<'_>,
    votes: Vec<Vote>,
    usernames: &HashMap<String, String>,
    policies: &EventPolicies,
) -> Result<Vec<Notification>> {
    let mut with_ballot: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let mut voted: HashMap<String, HashSet<Uuid>> = HashMap::new();
    let mut seen: HashSet<(String, Option<Uuid>)> = HashSet::new();
    let mut notifications = Vec::new();
    for vote in votes {
        let election = notified_election(&vote, policies);
        match policies.notify {
            VoteNotificationPolicy::Disabled => break,
            VoteNotificationPolicy::EachElection => {}
            VoteNotificationPolicy::AllBallotsCast => {
                if !with_ballot.contains_key(&vote.area_id) {
                    let elections = elections_with_ballot(
                        hasura_transaction,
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
                if !all_cast(&required, voted) {
                    continue;
                }
            }
        }
        let scope = (vote.voter_id.clone(), election);
        let due = match (seen.contains(&scope), policies.revote) {
            (false, _) => Due::First,
            (true, VoteNotificationRevotePolicy::EveryVote) => Due::Again,
            (true, VoteNotificationRevotePolicy::FirstVote) => continue,
        };
        let Some(username) = usernames
            .get(&vote.voter_id)
            .filter(|name| !name.is_empty())
        else {
            warn!(cast_vote_id = %vote.id,
                "The voter has no username; the vote is left out of the reconciliation");
            continue;
        };
        seen.insert(scope);
        notifications.push(Notification {
            id: notification_id_of(&vote, policies, due),
            username: username.clone(),
            election_id: election,
            voted_at: vote.created_at,
        });
    }
    Ok(notifications)
}
