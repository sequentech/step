// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::publication_files;
use crate::postgres::area::get_event_areas;
use crate::postgres::area_contest::export_area_contests;
use crate::postgres::ballot_publication::{get_ballot_publication_by_id, lock_publication_event};
use crate::postgres::ballot_style::insert_ballot_style;
use crate::postgres::candidate::export_candidates;
use crate::postgres::contest::export_contests;
use crate::postgres::election::export_elections;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::keys_ceremony::get_keys_ceremonies;
use crate::postgres::scheduled_event::find_scheduled_event_by_election_event_id;
use crate::services::ballot_box_key::ballot_box_key_for_publication;
use crate::services::ceremonies::keys_ceremony::{
    verify_keys_ceremony_public_key, CeremonyPublicKeyState,
};
use crate::services::database::get_hasura_pool;
use crate::services::election_dates::get_election_dates;
use crate::services::external::utils::remove_datafix_annotations;
use crate::types::error::{Error, Result};
use anyhow::{anyhow, Context, Result as AnyhowResult};
use chrono::Duration;
use deadpool_postgres::{Client as DbClient, Transaction};
use futures::try_join;
use rocket::http::Status;
use sequent_core::ballot::{BallotBoxKey, ContestEncryptionPolicy, ElectionEventPresentation};
use sequent_core::ballot_codec::multi_ballot::BallotChoices;
use sequent_core::types::hasura::core::{
    self as hasura_type, Area, AreaContest, BallotPublication, BallotStyle, Candidate, Contest,
    Election, ElectionEvent, KeysCeremony,
};
use sequent_core::types::scheduled_event::ScheduledEvent;
use sequent_core::voter_credential::VoterCredentialIssuer;
use serde::{Deserialize, Serialize};

use std::collections::{HashMap, HashSet};
use tokio_postgres::IsolationLevel;
use tracing::{event, instrument, Level};
use uuid::Uuid;

use crate::services::pg_lock::PgLock;
use sequent_core::services::date::ISO8601;

use sequent_core::services::area_tree::TreeNode;

pub const EVENT_CONFIG_FILE_NAME: &str = "election_event_config.json";

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ElectionEventConfig {
    pub id: String,
    pub election_event_id: String,
    pub tenant_id: String,
    pub election_event_presentation: ElectionEventPresentation,
}

/**
 * Returns a HashMap<election_id, set<contest_id>> with all
 * the election ids and contest ids related to an area,
 * taking into consideration the parent areas as well.
 *
 * The resolution itself lives in `sequent_core::ballot_style` beside
 * `create_ballot_style`, so that the Election Architect's ballot preview
 * composes ballots exactly the way a publication does. This is the part that
 * knows about a `ballot_publication` row, which sequent-core does not.
 */
pub fn get_elections_contests_map_for_area(
    area: &Area,
    areas_tree: &TreeNode,
    ballot_publication: &BallotPublication,
    contests_map: &HashMap<String, Contest>,
    area_contests_map: &HashMap<String, AreaContest>,
) -> AnyhowResult<HashMap<String, HashSet<String>>> {
    sequent_core::ballot_style::elections_contests_for_area(
        area,
        areas_tree,
        &ballot_publication.election_ids.clone().unwrap_or_default(),
        contests_map,
        area_contests_map,
    )
}

pub async fn create_ballot_style_postgres(
    transaction: &Transaction<'_>,
    area: &Area,
    areas_tree: &TreeNode,
    tenant_id: &str,
    election_event: &ElectionEvent,
    ballot_publication: &BallotPublication,
    elections_map: &HashMap<String, Election>,
    contests_map: &HashMap<String, Contest>,
    candidates_map: &HashMap<String, Candidate>,
    area_contests_map: &HashMap<String, AreaContest>,
    scheduled_events: &Vec<ScheduledEvent>,
    keys_ceremonies_map: &HashMap<String, KeysCeremony>,
    ballot_box_key: Option<&BallotBoxKey>,
    voter_credential_issuer: Option<&VoterCredentialIssuer>,
) -> Result<()> {
    let election_contest_map = get_elections_contests_map_for_area(
        area,
        areas_tree,
        ballot_publication,
        contests_map,
        area_contests_map,
    )?;

    // For create_ballot_style's election-wide encoding-mode resolution.
    let all_election_event_contests: Vec<Contest> = contests_map.values().cloned().collect();

    for (election_id, contest_ids) in election_contest_map.into_iter() {
        let election = elections_map
            .get(&election_id)
            .ok_or(anyhow!("election id not found {}", election_id))?;
        let contests: Vec<Contest> = contest_ids
            .iter()
            .map(|contest_id| {
                contests_map
                    .get(contest_id)
                    .map(|val| val.clone())
                    .ok_or(Error::String(format!("Can't find contest {}", contest_id)))
            })
            .collect::<Result<Vec<Contest>>>()?;
        let candidates: Vec<Candidate> = candidates_map
            .values()
            .filter(|candidate| {
                let Some(contest_id) = candidate.contest_id.clone() else {
                    return false;
                };
                contest_ids.contains(&contest_id)
            })
            .map(|candidate| candidate.clone())
            .collect();
        let public_key = if let Some(keys_ceremony_id) = election.keys_ceremony_id.clone() {
            if let Some(keys_ceremony) = keys_ceremonies_map.get(&keys_ceremony_id) {
                if let Some(status) = keys_ceremony.status().ok() {
                    status.public_key
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let election_dates =
            get_election_dates(election, scheduled_events.clone()).unwrap_or_default();

        let mut voter_election_event = election_event.clone();
        remove_datafix_annotations(voter_election_event.annotations.as_mut());

        let ballot_style_id = Uuid::new_v4();
        let mut election_dto = sequent_core::ballot_style::create_ballot_style(
            ballot_style_id.clone().to_string(),
            area.clone(),
            voter_election_event,
            election.clone(),
            contests.clone(),
            &all_election_event_contests,
            candidates.clone(),
            election_dates.clone(),
            public_key.clone(),
            // windmill has an environment; let it read DEMO_PUBLIC_KEY from
            // there. A browser does not, which is why the parameter exists.
            None,
        )?;
        if let Some(published) = election_dto.public_key.as_mut().filter(|key| !key.is_demo) {
            let ceremony_id = election
                .keys_ceremony_id
                .as_deref()
                .context("Election has a public key without a keys ceremony")?;
            let dkg = crate::services::protocol_board::load_dkg_board(
                transaction,
                tenant_id,
                &election_event.id,
                ceremony_id,
            )
            .await?;
            published.configuration_id = Some(dkg.configuration.configuration_id()?.to_string());
        }
        election_dto.ballot_box_key = ballot_box_key.cloned();
        election_dto.voter_credential_issuer = voter_credential_issuer.cloned();

        let is_multi_contest = election_dto
            .election_event_presentation
            .as_ref()
            .and_then(|presentation| presentation.contest_encryption_policy.clone())
            == Some(ContestEncryptionPolicy::MULTIPLE_CONTESTS);

        if is_multi_contest {
            let max_bytes = BallotChoices::maximum_size_bytes(
                &election_dto.contests,
                election_dto.decline_to_vote_enabled(),
                election_dto.blank_ballots_enabled(),
                election_dto.multi_contest_encoding_mode.unwrap_or_default(),
            )?;

            if max_bytes > BallotChoices::MAX_SIZE_BYTES {
                return Err(Error::String(format!(
                    "Ballot style for election {} in area {} needs {} bytes, exceeding the {}-byte ballot size limit. Reduce the number of candidates or contests, or adjust over-vote policies.",
                    election.id,
                    area.id,
                    max_bytes,
                    BallotChoices::MAX_SIZE_BYTES
                )));
            }
        }

        let election_dto_json_string = publication_files::ordered_json_string(&election_dto)
            .map_err(|error| Error::String(error.to_string()))?;
        let _created_ballot_style = insert_ballot_style(
            transaction,
            &ballot_style_id.to_string(),
            tenant_id,
            &election_event.id,
            &election.id,
            &area.id,
            Some(election_dto_json_string),
            None,
            &ballot_publication.id,
        )
        .await?;
    }

    Ok(())
}

#[instrument(err)]
pub async fn update_election_event_ballot_styles(
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
) -> AnyhowResult<()> {
    let lock = PgLock::acquire(
        format!("create_ballot_style-{tenant_id}-{election_event_id}-{ballot_publication_id}"),
        Uuid::new_v4().to_string(),
        ISO8601::now() + Duration::seconds(publication_files::GENERATION_LEASE_SECONDS),
    )
    .await?;

    let result = async {
        let Some(data) = generate_election_event_ballot_styles(
            tenant_id,
            election_event_id,
            ballot_publication_id,
            &lock,
        )
        .await?
        else {
            return Ok(());
        };
        let pool = get_hasura_pool().await;
        publication_files::prepare_publication_files(
            &pool,
            tenant_id,
            election_event_id,
            ballot_publication_id,
            &lock,
            data,
        )
        .await
    }
    .await;

    // Release on both paths so the lock does not leak until expiry on error.
    // A failed release must not mask the outcome of the work itself: the lock
    // is time-bounded and will expire on its own, whereas reporting a failure
    // here would mark an already-generated ballot publication as failed.
    if let Err(release_error) = lock.release().await {
        event!(
            Level::ERROR,
            "Failed to release the ballot style generation lock for election event {}: {:?}",
            election_event_id,
            release_error
        );
    }
    result
}

async fn generate_election_event_ballot_styles(
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    lease: &PgLock,
) -> AnyhowResult<Option<publication_files::PublicationData>> {
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .with_context(|| "Error getting hasura db pool")?;

    // The producer enqueues this task before committing the publication and
    // holds the event lock until then. Wait for it before taking the snapshot.
    let barrier = hasura_db_client
        .transaction()
        .await
        .with_context(|| "Error starting hasura transaction")?;
    lock_publication_event(&barrier, tenant_id, election_event_id).await?;
    barrier
        .rollback()
        .await
        .with_context(|| "Error releasing the publication event lock")?;

    let transaction = hasura_db_client
        .build_transaction()
        .isolation_level(IsolationLevel::RepeatableRead)
        .start()
        .await
        .with_context(|| "Error starting hasura transaction")?;

    publication_files::lock_generation(&transaction, lease).await?;

    let Some(ballot_publication) = get_ballot_publication_by_id(
        &transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
    )
    .await?
    else {
        return Err(anyhow!("can't find ballot publication"));
    };
    if !publication_needs_generation(&ballot_publication)? {
        publication_files::require_publication_files(&ballot_publication)?;
        return Ok(None);
    }
    if transaction.query_opt(
        "SELECT 1 FROM sequent_backend.ballot_style WHERE tenant_id=$1 AND election_event_id=$2 AND ballot_publication_id=$3 LIMIT 1",
        &[&Uuid::parse_str(tenant_id)?, &Uuid::parse_str(election_event_id)?, &Uuid::parse_str(ballot_publication_id)?],
    ).await?.is_some() {
        return Err(anyhow!("Previous ballot generation did not complete; generate a new publication"));
    }
    let (
        election_event,
        elections,
        contests,
        candidates,
        areas,
        area_contests,
        scheduled_events,
        keys_ceremonies,
    ) = try_join!(
        get_election_event_by_id(&transaction, tenant_id, election_event_id),
        export_elections(&transaction, tenant_id, election_event_id),
        export_contests(&transaction, tenant_id, election_event_id),
        export_candidates(&transaction, tenant_id, election_event_id),
        get_event_areas(&transaction, tenant_id, election_event_id),
        export_area_contests(&transaction, tenant_id, election_event_id),
        find_scheduled_event_by_election_event_id(&transaction, tenant_id, election_event_id),
        get_keys_ceremonies(&transaction, tenant_id, election_event_id),
    )?;

    let elections_map: HashMap<String, Election> = elections
        .into_iter()
        .map(|election: Election| (election.id.clone(), election.clone()))
        .collect();

    let contests_map: HashMap<String, Contest> = contests
        .into_iter()
        .map(|contest| (contest.id.clone(), contest.clone()))
        .collect();

    let candidates_map: HashMap<String, Candidate> = candidates
        .into_iter()
        .map(|candidate: Candidate| (candidate.id.clone(), candidate.clone()))
        .collect();

    let area_contests_map: HashMap<String, AreaContest> = area_contests
        .into_iter()
        .map(|area_contest| (area_contest.id.clone(), area_contest.clone()))
        .collect();

    let keys_ceremonies_map: HashMap<String, KeysCeremony> = keys_ceremonies
        .into_iter()
        .map(|keys_ceremony: KeysCeremony| (keys_ceremony.id.clone(), keys_ceremony.clone()))
        .collect();

    super::slates::validate_elections_slates(
        &ballot_publication.election_ids.clone().unwrap_or_default(),
        &elections_map,
        &contests_map.values().cloned().collect::<Vec<Contest>>(),
        &candidates_map.values().cloned().collect::<Vec<Candidate>>(),
    )?;
    let mut verified_keys_ceremonies = HashSet::new();
    for election_id in ballot_publication.election_ids.iter().flatten() {
        let Some(keys_ceremony) = elections_map
            .get(election_id)
            .and_then(|election| election.keys_ceremony_id.as_ref())
            .and_then(|keys_ceremony_id| keys_ceremonies_map.get(keys_ceremony_id))
        else {
            continue;
        };
        if verified_keys_ceremonies.insert(keys_ceremony.id.clone())
            && verify_keys_ceremony_public_key(
                &transaction,
                tenant_id,
                election_event_id,
                keys_ceremony,
            )
            .await?
                == CeremonyPublicKeyState::NotOnBoard
        {
            return Err(anyhow!(
                "Keys ceremony {} reports a public key that is not on its board",
                keys_ceremony.id
            ));
        }
    }

    let basic_areas = areas.iter().map(|area| area.into()).collect();
    let areas_tree = TreeNode::from_areas(basic_areas)?;
    let ballot_box_key = ballot_box_key_for_publication(&transaction, &election_event).await?;
    if let Some(receipt_key) = ballot_box_key.as_ref() {
        crate::services::public_ballot_keys::for_publication(
            &transaction,
            &election_event,
            receipt_key,
        )
        .await?;
    }

    let voter_credential_issuer =
        crate::services::voter_credentials::issuer_for_publication(&election_event).await?;

    for area in &areas {
        create_ballot_style_postgres(
            &transaction,
            area,
            &areas_tree,
            &tenant_id,
            &election_event,
            &ballot_publication,
            &elections_map,
            &contests_map,
            &candidates_map,
            &area_contests_map,
            &scheduled_events,
            &keys_ceremonies_map,
            ballot_box_key.as_ref(),
            voter_credential_issuer.as_ref(),
        )
        .await?;
    }
    super::ballot_publication::validate_generated_started_election_keys(
        &transaction,
        tenant_id,
        election_event_id,
        &ballot_publication,
    )
    .await?;
    let data = publication_files::publication_data(
        &transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
    )
    .await?;
    publication_files::renew_generation(&transaction, lease).await?;

    transaction
        .commit()
        .await
        .with_context(|| "Commit failed")?;
    Ok(Some(data))
}

/// Completed publications are immutable; repeated task delivery is a no-op.
fn publication_needs_generation(publication: &BallotPublication) -> AnyhowResult<bool> {
    if publication.deleted_at.is_some() {
        return Err(anyhow!("Cannot generate a deleted ballot publication"));
    }
    if publication.published_at.is_some() && !publication.is_generated.unwrap_or(false) {
        return Err(anyhow!(
            "Published ballot publication is missing generated content"
        ));
    }
    Ok(!publication.is_generated.unwrap_or(false))
}

#[cfg(test)]
mod generation_tests {
    use super::*;

    fn publication() -> BallotPublication {
        serde_json::from_value(serde_json::json!({
            "id": "publication", "tenant_id": "tenant", "election_event_id": "event"
        }))
        .unwrap()
    }

    #[test]
    fn completed_generation_is_not_repeated() {
        let mut publication = publication();
        assert!(publication_needs_generation(&publication).unwrap());
        publication.is_generated = Some(false);
        assert!(publication_needs_generation(&publication).unwrap());
        publication.is_generated = Some(true);
        assert!(!publication_needs_generation(&publication).unwrap());
        publication.published_at = Some(ISO8601::now());
        assert!(!publication_needs_generation(&publication).unwrap());
    }

    #[test]
    fn deleted_and_incomplete_published_content_cannot_be_regenerated() {
        let mut publication = publication();
        publication.published_at = Some(ISO8601::now());
        assert!(publication_needs_generation(&publication).is_err());
        publication.is_generated = Some(true);
        publication.deleted_at = Some(ISO8601::now());
        assert!(publication_needs_generation(&publication).is_err());
    }
}
