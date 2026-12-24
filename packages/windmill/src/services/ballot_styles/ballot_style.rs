// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::publication_files::{self, BUILDING_END_PERCENTAGE};
use crate::postgres::area::get_event_areas;
use crate::postgres::area_contest::export_area_contests;
use crate::postgres::ballot_publication::{get_ballot_publication_by_id, lock_publication_event};
use crate::postgres::ballot_style::{BallotStyleWriter, NewBallotStyle};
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
use crate::services::task_progress::{format_amount, ProgressMessage, TaskProgressReporter};
use crate::types::error::{Error, Result};
use anyhow::{anyhow, Context, Result as AnyhowResult};
use chrono::Duration;
use deadpool_postgres::{Client as DbClient, Transaction};
use futures::try_join;
use rocket::http::Status;
use sequent_core::ballot::{
    BallotBoxKey, ContestEncryptionPolicy, ElectionEventPresentation, StringifiedPeriodDates,
};
use sequent_core::ballot_codec::multi_ballot::BallotChoices;
use sequent_core::ballot_style::AreaContestIndex;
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

/// Ballot styles inserted per statement.
const INSERT_BATCH_SIZE: usize = 64;

/// What the voters of one election see: its dates and its public key.
struct ElectionInputs {
    dates: StringifiedPeriodDates,
    public_key: Option<String>,
}

/// The dates and public key of each of the publication's elections.
fn election_inputs(
    election_ids: &[String],
    elections: &HashMap<String, Election>,
    scheduled_events: &[ScheduledEvent],
    keys_ceremonies: &HashMap<String, KeysCeremony>,
) -> HashMap<String, ElectionInputs> {
    election_ids
        .iter()
        .filter_map(|election_id| elections.get(election_id))
        .map(|election| {
            let public_key = election
                .keys_ceremony_id
                .as_ref()
                .and_then(|id| keys_ceremonies.get(id))
                .and_then(|keys_ceremony| keys_ceremony.status().ok())
                .and_then(|status| status.public_key);
            let inputs = ElectionInputs {
                dates: get_election_dates(election, scheduled_events).unwrap_or_default(),
                public_key,
            };
            (election.id.clone(), inputs)
        })
        .collect()
}

fn candidates_by_contest(candidates: &[Candidate]) -> HashMap<&str, Vec<&Candidate>> {
    let mut by_contest: HashMap<&str, Vec<&Candidate>> = HashMap::new();
    for candidate in candidates {
        if let Some(contest_id) = candidate.contest_id.as_deref() {
            by_contest.entry(contest_id).or_default().push(candidate);
        }
    }
    by_contest
}

fn contest_candidates(
    candidates_by_contest: &HashMap<&str, Vec<&Candidate>>,
    contest_ids: &HashSet<String>,
) -> Vec<Candidate> {
    contest_ids
        .iter()
        .filter_map(|contest_id| candidates_by_contest.get(contest_id.as_str()))
        .flatten()
        .map(|candidate| (*candidate).clone())
        .collect()
}

/// The event's rows for one generation, read and indexed once.
struct Generation<'a> {
    tenant_id: &'a str,
    election_event_id: &'a str,
    election_ids: &'a [String],
    area_contests: AreaContestIndex<'a>,
    elections: &'a HashMap<String, Election>,
    contests: &'a HashMap<String, Contest>,
    all_contests: &'a [Contest],
    candidates_by_contest: HashMap<&'a str, Vec<&'a Candidate>>,
    election_inputs: HashMap<String, ElectionInputs>,
    voter_election_event: ElectionEvent,
    ballot_box_key: Option<&'a BallotBoxKey>,
    voter_credential_issuer: Option<&'a VoterCredentialIssuer>,
}

/// The ballot style of one election in one area, before its DKG
/// configuration id is filled in.
struct AreaStyle<'a> {
    id: Uuid,
    election: &'a Election,
    style: sequent_core::ballot::BallotStyle,
}

impl<'a> Generation<'a> {
    /// Builds the ballot style of each of the publication's elections that
    /// has contests in the area.
    fn area_styles(&self, area: &Area) -> Result<Vec<AreaStyle<'a>>> {
        let mut styles = Vec::new();
        for (election_id, contest_ids) in self
            .area_contests
            .elections_contests(&area.id, self.election_ids)?
        {
            let election = self
                .elections
                .get(&election_id)
                .ok_or(anyhow!("election id not found {}", election_id))?;
            let inputs = self
                .election_inputs
                .get(&election_id)
                .ok_or(anyhow!("election id not found {}", election_id))?;
            let contests: Vec<Contest> = contest_ids
                .iter()
                .map(|contest_id| {
                    self.contests
                        .get(contest_id)
                        .map(|val| val.clone())
                        .ok_or(Error::String(format!("Can't find contest {}", contest_id)))
                })
                .collect::<Result<Vec<Contest>>>()?;

            let id = Uuid::new_v4();
            let mut style = sequent_core::ballot_style::create_ballot_style(
                id.to_string(),
                area.clone(),
                self.voter_election_event.clone(),
                election.clone(),
                contests,
                self.all_contests,
                contest_candidates(&self.candidates_by_contest, &contest_ids),
                inputs.dates.clone(),
                inputs.public_key.clone(),
                // windmill has an environment; let it read DEMO_PUBLIC_KEY from
                // there. A browser does not, which is why the parameter exists.
                None,
            )?;
            style.ballot_box_key = self.ballot_box_key.cloned();
            style.voter_credential_issuer = self.voter_credential_issuer.cloned();
            styles.push(AreaStyle {
                id,
                election,
                style,
            });
        }
        Ok(styles)
    }

    /// The area's ballot styles as stored. `configuration_ids` keeps each
    /// keys ceremony's DKG configuration id, read from its board once.
    async fn area_ballot_styles(
        &self,
        transaction: &Transaction<'_>,
        area: &Area,
        configuration_ids: &mut HashMap<String, String>,
    ) -> Result<Vec<NewBallotStyle>> {
        let mut styles = Vec::new();
        for AreaStyle {
            id,
            election,
            style: mut election_dto,
        } in self.area_styles(area)?
        {
            if let Some(published) = election_dto.public_key.as_mut().filter(|key| !key.is_demo) {
                let ceremony_id = election
                    .keys_ceremony_id
                    .as_deref()
                    .context("Election has a public key without a keys ceremony")?;
                let configuration_id = match configuration_ids.get(ceremony_id) {
                    Some(configuration_id) => configuration_id.clone(),
                    None => {
                        let dkg = crate::services::protocol_board::load_dkg_board(
                            transaction,
                            self.tenant_id,
                            self.election_event_id,
                            ceremony_id,
                        )
                        .await?;
                        let configuration_id = dkg.configuration.configuration_id()?.to_string();
                        configuration_ids.insert(ceremony_id.to_owned(), configuration_id.clone());
                        configuration_id
                    }
                };
                published.configuration_id = Some(configuration_id);
            }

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

            styles.push(NewBallotStyle {
                id,
                election_id: Uuid::parse_str(&election.id).context("Invalid election id")?,
                area_id: Uuid::parse_str(&area.id).context("Invalid area id")?,
                ballot_eml: publication_files::ordered_json_string(&election_dto)
                    .map_err(|error| Error::String(error.to_string()))?,
            });
        }
        Ok(styles)
    }
}

#[instrument(skip(progress), err)]
pub async fn update_election_event_ballot_styles(
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    progress: &TaskProgressReporter,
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
            progress,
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
            progress,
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
    progress: &TaskProgressReporter,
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

    let election_ids = ballot_publication.election_ids.clone().unwrap_or_default();
    let all_contests: Vec<Contest> = contests_map.values().cloned().collect();
    let all_candidates: Vec<Candidate> = candidates_map.values().cloned().collect();
    let mut voter_election_event = election_event.clone();
    remove_datafix_annotations(voter_election_event.annotations.as_mut());
    let generation = Generation {
        tenant_id,
        election_event_id,
        election_ids: &election_ids,
        area_contests: AreaContestIndex::new(&areas_tree, &contests_map, &area_contests_map),
        elections: &elections_map,
        contests: &contests_map,
        all_contests: &all_contests,
        candidates_by_contest: candidates_by_contest(&all_candidates),
        election_inputs: election_inputs(
            &election_ids,
            &elections_map,
            &scheduled_events,
            &keys_ceremonies_map,
        ),
        voter_election_event,
        ballot_box_key: ballot_box_key.as_ref(),
        voter_credential_issuer: voter_credential_issuer.as_ref(),
    };
    let mut writer = BallotStyleWriter::new(
        Uuid::parse_str(tenant_id).context("Invalid tenant id")?,
        Uuid::parse_str(election_event_id).context("Invalid election event id")?,
        Uuid::parse_str(&ballot_publication.id).context("Invalid ballot publication id")?,
        INSERT_BATCH_SIZE,
    );
    let mut configuration_ids = HashMap::new();
    let area_count = areas.len() as u64;
    progress.phase(
        ProgressMessage {
            key: "ballotPublication.building",
            text: "Building ballots",
            unit: "areas",
            log: format!(
                "Building ballots for {}",
                format_amount(area_count, "area", "areas")
            ),
        },
        0..=BUILDING_END_PERCENTAGE,
        Some(area_count),
    );
    for area in &areas {
        let styles = generation
            .area_ballot_styles(&transaction, area, &mut configuration_ids)
            .await?;
        writer.write(&transaction, styles).await?;
        progress.advance(1);
    }
    writer.finish(&transaction).await?;
    super::ballot_publication::validate_generated_started_election_keys(
        &transaction,
        tenant_id,
        election_event_id,
        &ballot_publication,
        progress,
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

    fn row<T: serde::de::DeserializeOwned>(fields: serde_json::Value) -> T {
        let mut row = serde_json::json!({"tenant_id": "tenant", "election_event_id": "event"});
        row.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        serde_json::from_value(row).unwrap()
    }

    /// Areas `root` > `leaf` and `other`; the publication holds elections
    /// `e1` and `e2` but not `e3`.
    struct Event {
        election_ids: Vec<String>,
        elections: HashMap<String, Election>,
        contests: HashMap<String, Contest>,
        all_contests: Vec<Contest>,
        candidates: Vec<Candidate>,
        area_contests: HashMap<String, AreaContest>,
        tree: TreeNode,
        event: ElectionEvent,
    }

    fn event() -> Event {
        if std::env::var("DEMO_PUBLIC_KEY").is_err() {
            std::env::set_var("DEMO_PUBLIC_KEY", "demo-public-key");
        }
        let areas: Vec<Area> = [("root", None), ("leaf", Some("root")), ("other", None)]
            .into_iter()
            .map(|(id, parent)| row(serde_json::json!({"id": id, "parent_id": parent})))
            .collect();
        let contests: Vec<Contest> = [
            ("root-e1", "e1"),
            ("leaf-e1", "e1"),
            ("leaf-e2", "e2"),
            ("leaf-e3", "e3"),
        ]
        .into_iter()
        .map(|(id, election)| {
            row(serde_json::json!({
                "id": id, "election_id": election, "counting_algorithm": "plurality-at-large"
            }))
        })
        .collect();
        let area_contests = [
            ("root", "root-e1"),
            ("leaf", "leaf-e1"),
            ("leaf", "leaf-e2"),
            ("leaf", "leaf-e3"),
        ]
        .into_iter()
        .map(|(area, contest)| {
            let id = format!("{area}-{contest}");
            let area_contest = AreaContest {
                id: id.clone(),
                area_id: area.into(),
                contest_id: contest.into(),
            };
            (id, area_contest)
        })
        .collect();
        Event {
            election_ids: vec!["e1".into(), "e2".into()],
            elections: ["e1", "e2", "e3"]
                .into_iter()
                .map(|id| (id.to_string(), row(serde_json::json!({ "id": id }))))
                .collect(),
            contests: contests
                .iter()
                .map(|contest| (contest.id.clone(), contest.clone()))
                .collect(),
            all_contests: contests,
            candidates: [("a", "root-e1"), ("b", "leaf-e1"), ("c", "leaf-e2")]
                .into_iter()
                .map(|(id, contest)| row(serde_json::json!({"id": id, "contest_id": contest})))
                .collect(),
            area_contests,
            tree: TreeNode::from_areas(areas.iter().map(|area| area.into()).collect()).unwrap(),
            event: row(serde_json::json!({
                "id": "event", "is_archived": false, "encryption_protocol": "RSA_ElGamal"
            })),
        }
    }

    fn generation(event: &Event) -> Generation<'_> {
        Generation {
            tenant_id: "tenant",
            election_event_id: "event",
            election_ids: &event.election_ids,
            area_contests: AreaContestIndex::new(
                &event.tree,
                &event.contests,
                &event.area_contests,
            ),
            elections: &event.elections,
            contests: &event.contests,
            all_contests: &event.all_contests,
            candidates_by_contest: candidates_by_contest(&event.candidates),
            election_inputs: election_inputs(
                &event.election_ids,
                &event.elections,
                &[],
                &HashMap::new(),
            ),
            voter_election_event: event.event.clone(),
            ballot_box_key: None,
            voter_credential_issuer: None,
        }
    }

    fn sorted<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
        let mut ids: Vec<&str> = ids.into_iter().collect();
        ids.sort();
        ids
    }

    #[test]
    fn inputs_are_prepared_for_the_publication_elections_only() {
        let event = event();
        let inputs = election_inputs(&event.election_ids, &event.elections, &[], &HashMap::new());
        assert_eq!(sorted(inputs.keys().map(String::as_str)), ["e1", "e2"]);
    }

    #[test]
    fn an_area_gets_one_style_per_publication_election_with_its_contests_and_candidates() {
        let event = event();
        let area: Area = row(serde_json::json!({ "id": "leaf" }));
        let mut styles = generation(&event).area_styles(&area).unwrap();
        styles.sort_by(|a, b| a.election.id.cmp(&b.election.id));
        assert_eq!(styles.len(), 2);

        let style = &styles[0].style;
        assert_eq!(styles[0].election.id, "e1");
        assert_eq!(style.id, styles[0].id.to_string());
        assert_eq!(
            (style.election_id.as_str(), style.area_id.as_str()),
            ("e1", "leaf")
        );
        assert_eq!(
            sorted(style.contests.iter().map(|contest| contest.id.as_str())),
            ["leaf-e1", "root-e1"]
        );
        assert_eq!(
            sorted(
                style
                    .contests
                    .iter()
                    .flat_map(|contest| &contest.candidates)
                    .map(|candidate| candidate.id.as_str())
            ),
            ["a", "b"]
        );

        let style = &styles[1].style;
        assert_eq!(
            (style.election_id.as_str(), style.area_id.as_str()),
            ("e2", "leaf")
        );
        assert_eq!(
            sorted(style.contests.iter().map(|contest| contest.id.as_str())),
            ["leaf-e2"]
        );
        assert_ne!(styles[0].id, styles[1].id);
    }

    #[test]
    fn an_area_without_contests_gets_no_styles() {
        let event = event();
        let area: Area = row(serde_json::json!({ "id": "other" }));
        assert!(generation(&event).area_styles(&area).unwrap().is_empty());
    }
}
