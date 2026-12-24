// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::audit_log_outbox::AuditLogTarget;
use crate::postgres::ballot_publication::{
    get_ballot_publication, get_ballot_publication_by_id, get_newer_published_ballot_publication,
    get_previous_publication, get_previous_publication_election, insert_ballot_publication,
    lock_publication_event, merge_ballot_publication_annotations,
    soft_delete_other_ballot_publications, update_ballot_publication,
};
use crate::postgres::ballot_style::{
    get_publication_ballot_eml_page, get_publication_ballot_styles,
};
use crate::postgres::contest::export_contests;
use crate::postgres::election::{get_election_by_id, update_election_status};
use crate::postgres::election_event::{get_election_event_by_id, update_election_event_status};
use crate::services::audit_log::{
    self, AdminAction, AdminChange, AuditActor, AuditObject, AuditOrigin,
};
use crate::services::celery_app::get_celery_app;
use crate::services::election_event_board::get_election_event_board;
use crate::services::election_event_status::{get_election_event_status, SkippedElection};
use crate::services::electoral_log::*;
use crate::services::initialization_scope::post_display_name;
use crate::services::tasks_execution::{
    post as post_task_execution, update_fail as update_task_execution_fail,
};
use crate::services::{enrollment_windows, realm_localization};
use crate::tasks::update_election_event_ballot_styles::update_election_event_ballot_styles;
use crate::types::tasks::ETasksExecution;
use anyhow::{anyhow, Context, Result};
use chrono::{Local, Utc};
use deadpool_postgres::Transaction;
use sequent_core::ballot::PublicKeyConfig;
use sequent_core::ballot::{
    BallotStyle, Contest, ContestEncryptionPolicy, EBlankVotePolicy, EDuplicatedRankPolicy,
    EOverVotePolicy, EPreferenceGapsPolicy, EUnderVotePolicy, ElectionEventPresentation,
    ElectionEventStatus, ElectionStatus, InvalidVotePolicy, MultiContestEncodingMode,
};
use sequent_core::serialization::deserialize_with_path::*;
use sequent_core::services::connection;
use sequent_core::services::date::ISO8601;
use sequent_core::types::ceremonies::CeremoniesPolicy;
use sequent_core::types::ceremonies::CountingAlgType;
use sequent_core::types::ceremonies::KeysCeremonyExecutionStatus;
use sequent_core::types::hasura::core::{
    BallotPublication, Election, KeysCeremony, TasksExecution,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use strum_macros::{Display, EnumString};
use thiserror::Error;
use tracing::{error, event, instrument, Level};
use uuid::Uuid;

use super::ballot_style;
use super::slates;
use super::style_reader::{StyleReader, STYLE_PAGE_SIZE};

const VALIDATION_PAGE_SIZE: i64 = STYLE_PAGE_SIZE as i64;
/// Id of the task that generates the publication, in its annotations.
pub const TASK_EXECUTION_ANNOTATION: &str = "task_execution_id";

#[derive(Debug, Clone, PartialEq, Eq)]
struct ContestAcclamationState {
    name: Option<String>,
    is_acclaimed: bool,
}

#[derive(Debug, Error)]
#[error("{message}")]
pub struct BallotPublicationValidationError {
    pub reasons: Vec<String>,
    message: String,
}

impl BallotPublicationValidationError {
    pub(crate) fn new(reasons: Vec<String>) -> Self {
        let message = format!(
            "Ballot publication validation failed:\n- {}",
            reasons.join("\n- ")
        );
        Self { reasons, message }
    }
}

fn add_acclamation_states(
    states: &mut BTreeMap<String, ContestAcclamationState>,
    ballot_style: &Value,
) -> Result<()> {
    let contests = ballot_style
        .get("contests")
        .and_then(Value::as_array)
        .context("Ballot style must contain a contests array")?;

    for contest in contests {
        let contest_id = contest
            .get("id")
            .and_then(Value::as_str)
            .context("Ballot contest must contain a string id")?;
        let is_acclaimed = match contest.get("is_acclaimed") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => {
                return Err(anyhow!(
                    "Ballot contest {contest_id} has a non-boolean is_acclaimed value"
                ))
            }
        };
        let state = ContestAcclamationState {
            name: contest
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_owned),
            is_acclaimed,
        };

        if let Some(existing) = states.get(contest_id) {
            if existing.is_acclaimed != state.is_acclaimed {
                return Err(anyhow!(
                    "Contest {contest_id} has inconsistent is_acclaimed values in one ballot publication"
                ));
            }
        } else {
            states.insert(contest_id.to_owned(), state);
        }
    }

    Ok(())
}

fn merge_acclamation_states(
    target: &mut BTreeMap<String, ContestAcclamationState>,
    source: BTreeMap<String, ContestAcclamationState>,
) -> Result<()> {
    for (contest_id, state) in source {
        if let Some(existing) = target.get(&contest_id) {
            if existing.is_acclaimed != state.is_acclaimed {
                return Err(anyhow!(
                    "Contest {contest_id} has inconsistent is_acclaimed values across published ballot styles"
                ));
            }
        } else {
            target.insert(contest_id, state);
        }
    }
    Ok(())
}

fn validate_acclamation_states(
    previous: &BTreeMap<String, ContestAcclamationState>,
    current: &BTreeMap<String, ContestAcclamationState>,
) -> Result<()> {
    let reasons = current
        .iter()
        .filter_map(|(contest_id, current_state)| {
            let previous_state = previous.get(contest_id)?;
            (previous_state.is_acclaimed != current_state.is_acclaimed).then(|| {
                let contest_name = current_state.name.as_deref().unwrap_or(contest_id);
                format!(
                    "Contest \"{contest_name}\" ({contest_id}) changed is_acclaimed from {} to {} after voting started for its election. Restore the published value before publishing again.",
                    previous_state.is_acclaimed, current_state.is_acclaimed
                )
            })
        })
        .collect::<Vec<_>>();

    if reasons.is_empty() {
        Ok(())
    } else {
        Err(BallotPublicationValidationError::new(reasons).into())
    }
}

fn election_has_started(status: &ElectionStatus) -> bool {
    [
        status.voting_period_dates.first_started_at.as_ref(),
        status.kiosk_voting_period_dates.first_started_at.as_ref(),
        status.early_voting_period_dates.first_started_at.as_ref(),
        status
            .telephone_voting_period_dates
            .first_started_at
            .as_ref(),
    ]
    .into_iter()
    .any(|started_at| started_at.is_some())
}

/// Whether an election's voting has started, from its stored status. A
/// status that can't be read counts as started, so a publication never
/// withdraws ballots that may be in use.
fn election_status_has_started(status: Option<&Value>) -> bool {
    match status {
        None | Some(Value::Null) => false,
        Some(value) => match deserialize_value::<ElectionStatus>(value.clone()) {
            Ok(status) => election_has_started(&status),
            Err(error) => {
                event!(
                    Level::WARN,
                    %error,
                    "An election status can't be read, so it counts as started"
                );
                true
            }
        },
    }
}

/// The latest publication of each election in `ballot_publication` whose
/// voting has started, as (election id, publication id).
async fn started_elections_publications(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication: &BallotPublication,
) -> Result<Vec<(String, String)>> {
    let election_ids = ballot_publication
        .election_ids
        .as_ref()
        .context("Ballot publication is missing its election ids")?;
    if election_ids.is_empty() {
        return Err(anyhow!("Ballot publication has no election ids"));
    }

    let mut publications = Vec::new();
    for election_id in election_ids {
        let election = get_election_by_id(
            hasura_transaction,
            tenant_id,
            election_event_id,
            election_id,
        )
        .await?
        .with_context(|| format!("Can't find election {election_id}"))?;
        if !election_status_has_started(election.status.as_ref()) {
            continue;
        }

        // Use the latest publication at final-publish time. A draft may have
        // been generated before another draft was published.
        let Some(previous_publication) = get_previous_publication_election(
            hasura_transaction,
            tenant_id,
            election_event_id,
            Some(Utc::now().with_timezone(&Local)),
            election_id,
        )
        .await?
        else {
            continue;
        };

        publications.push((election_id.clone(), previous_publication.id));
    }
    Ok(publications)
}

/// The parts of a ballot style that decide how its cast ballots decode.
#[derive(Serialize)]
struct BallotStyleDecoding {
    contest_ids: BTreeSet<String>,
    contest_encryption_policy: ContestEncryptionPolicy,
    multi_contest_encoding_mode: MultiContestEncodingMode,
    decline_to_vote_enabled: bool,
    blank_ballots_enabled: bool,
}

impl From<&BallotStyle> for BallotStyleDecoding {
    fn from(style: &BallotStyle) -> Self {
        Self {
            contest_ids: style
                .contests
                .iter()
                .map(|contest| contest.id.clone())
                .collect(),
            contest_encryption_policy: style
                .election_event_presentation
                .as_ref()
                .and_then(|presentation| presentation.contest_encryption_policy.clone())
                .unwrap_or_default(),
            multi_contest_encoding_mode: style.multi_contest_encoding_mode.unwrap_or_default(),
            decline_to_vote_enabled: style.decline_to_vote_enabled(),
            blank_ballots_enabled: style.blank_ballots_enabled(),
        }
    }
}

/// The parts of a contest that decide how its cast choices decode: the
/// codec's bases and candidate positions, and the policies the decoder
/// applies to mark a choice invalid.
#[derive(Serialize)]
struct ContestDecoding {
    candidates: BTreeMap<String, CandidateDecoding>,
    counting_algorithm: CountingAlgType,
    min_votes: i64,
    max_votes: i64,
    allow_writeins: bool,
    base32_writeins: bool,
    cumulative_number_of_checkboxes: u64,
    invalid_vote_policy: InvalidVotePolicy,
    under_vote_policy: EUnderVotePolicy,
    blank_vote_policy: EBlankVotePolicy,
    over_vote_policy: EOverVotePolicy,
    duplicated_rank_policy: EDuplicatedRankPolicy,
    preference_gaps_policy: EPreferenceGapsPolicy,
}

/// The candidate flags the codec reads to place and classify a choice.
#[derive(Serialize)]
struct CandidateDecoding {
    is_explicit_invalid: bool,
    is_explicit_blank: bool,
    is_write_in: bool,
}

impl From<&Contest> for ContestDecoding {
    fn from(contest: &Contest) -> Self {
        let presentation = contest.presentation.clone().unwrap_or_default();
        Self {
            candidates: contest
                .candidates
                .iter()
                .map(|candidate| {
                    (
                        candidate.id.clone(),
                        CandidateDecoding {
                            is_explicit_invalid: candidate.is_explicit_invalid(),
                            is_explicit_blank: candidate.is_explicit_blank(),
                            is_write_in: candidate.is_write_in(),
                        },
                    )
                })
                .collect(),
            counting_algorithm: contest.get_counting_algorithm(),
            min_votes: contest.min_votes,
            max_votes: contest.max_votes,
            allow_writeins: contest.allow_writeins(),
            base32_writeins: contest.base32_writeins(),
            cumulative_number_of_checkboxes: contest.cumulative_number_of_checkboxes(),
            invalid_vote_policy: presentation.invalid_vote_policy.unwrap_or_default(),
            under_vote_policy: presentation.under_vote_policy.unwrap_or_default(),
            blank_vote_policy: presentation.blank_vote_policy.unwrap_or_default(),
            over_vote_policy: presentation.over_vote_policy.unwrap_or_default(),
            duplicated_rank_policy: presentation.duplicated_rank_policy.unwrap_or_default(),
            preference_gaps_policy: presentation.preference_gaps_policy.unwrap_or_default(),
        }
    }
}

/// Names the top-level fields whose values differ between two values of
/// the same type.
fn changed_fields<T: Serialize>(previous: &T, current: &T) -> Result<BTreeSet<String>> {
    let previous = serde_json::to_value(previous)?;
    let current = serde_json::to_value(current)?;
    let previous = previous
        .as_object()
        .context("Expected an object when comparing ballot styles")?;
    let current = current
        .as_object()
        .context("Expected an object when comparing ballot styles")?;

    Ok(previous
        .iter()
        .filter(|(field, value)| current.get(*field) != Some(*value))
        .map(|(field, _)| field.clone())
        .collect())
}

/// SHA-256 over what a ballot style's cast ballots decode with: its
/// [`BallotStyleDecoding`] and the [`ContestDecoding`] of each contest, the
/// first of two with one id. Two styles with one digest decode alike.
fn decoding_digest(style: &BallotStyle) -> Result<[u8; 32]> {
    let mut contests: BTreeMap<&str, ContestDecoding> = BTreeMap::new();
    for contest in &style.contests {
        contests
            .entry(&contest.id)
            .or_insert_with(|| contest.into());
    }
    let decoding = serde_json::to_vec(&(BallotStyleDecoding::from(style), contests))?;
    Ok(Sha256::digest(decoding).into())
}

/// The published ballot style of one area, as [`DecodingCheck`] keeps it.
struct PublishedDecoding {
    style_id: Uuid,
    /// `None` when the style repeats a contest: each of the two is compared,
    /// which one digest can't stand for.
    digest: Option<[u8; 32]>,
    /// Whether the new publication has a ballot style for the area.
    seen: bool,
}

/// Rejects a publication that would change how ballots already cast in the
/// started elections decode: an area left without a ballot style, or any
/// change to a [`BallotStyleDecoding`] or [`ContestDecoding`] field. It is
/// given the published ballot styles first, then the new publication's, one
/// style at a time.
///
/// It keeps each published style's id and digest, not the style. The styles
/// whose digests differ are read again, a few at a time, and given to
/// [`Self::compare`], which says what changed.
#[derive(Default)]
struct DecodingCheck {
    published: BTreeMap<(String, String), PublishedDecoding>,
    /// The published and new style of each area that may decode differently,
    /// in the order the new ones were given.
    differing: Vec<(Uuid, Uuid)>,
    style_reasons: BTreeMap<(String, String), String>,
    changed_contests: BTreeMap<String, (String, BTreeSet<String>)>,
}

impl DecodingCheck {
    fn add_published(&mut self, style_id: Uuid, style: &BallotStyle) -> Result<()> {
        if let Entry::Vacant(entry) = self
            .published
            .entry((style.election_id.clone(), style.area_id.clone()))
        {
            let mut contest_ids = HashSet::new();
            let repeats_a_contest = !style
                .contests
                .iter()
                .all(|contest| contest_ids.insert(&contest.id));
            entry.insert(PublishedDecoding {
                style_id,
                digest: if repeats_a_contest {
                    None
                } else {
                    Some(decoding_digest(style)?)
                },
                seen: false,
            });
        }
        Ok(())
    }

    fn add_current(&mut self, style_id: Uuid, style: &BallotStyle) -> Result<()> {
        let key = (style.election_id.clone(), style.area_id.clone());
        let Some(published) = self.published.get_mut(&key) else {
            return Ok(());
        };
        if published.seen {
            return Ok(());
        }
        published.seen = true;
        if published.digest != Some(decoding_digest(style)?) {
            self.differing.push((published.style_id, style_id));
        }
        Ok(())
    }

    /// Compares the styles that may decode differently, reading them again
    /// from the event's stored ballot styles.
    async fn compare_differing(&mut self, styles: StyleReader<'_>) -> Result<()> {
        // A pair is two styles of a page.
        for pairs in std::mem::take(&mut self.differing).chunks(STYLE_PAGE_SIZE / 2) {
            let ids: Vec<Uuid> = pairs
                .iter()
                .flat_map(|(published, current)| [*published, *current])
                .collect();
            let mut page = HashMap::with_capacity(ids.len());
            styles
                .read_emls(&ids, &mut |id, ballot_eml| {
                    let stored = deserialize_str::<Value>(ballot_eml)?;
                    page.insert(id, slates::read_ballot_style(&stored)?);
                    Ok(())
                })
                .await?;
            for (published, current) in pairs {
                let (Some(published), Some(current)) = (page.get(published), page.get(current))
                else {
                    return Err(anyhow!("A ballot style to compare was not read"));
                };
                self.compare(published, current)?;
            }
        }
        Ok(())
    }

    /// Notes what changed in how the ballots of one area decode.
    fn compare(&mut self, published: &BallotStyle, style: &BallotStyle) -> Result<()> {
        let style_changes = changed_fields(
            &BallotStyleDecoding::from(published),
            &BallotStyleDecoding::from(style),
        )?;
        if !style_changes.is_empty() {
            self.style_reasons.insert(
                (style.election_id.clone(), style.area_id.clone()),
                format!(
                    "The ballot style of area {} in election {} changed {} after voting started for that election. Restore the published values before publishing again.",
                    style.area_id,
                    style.election_id,
                    style_changes.into_iter().collect::<Vec<_>>().join(", ")
                ),
            );
        }

        for published_contest in &published.contests {
            let contest_id = &published_contest.id;
            let Some(current_contest) = style
                .contests
                .iter()
                .find(|contest| &contest.id == contest_id)
            else {
                continue;
            };
            let contest_changes = changed_fields(
                &ContestDecoding::from(published_contest),
                &ContestDecoding::from(current_contest),
            )?;
            if !contest_changes.is_empty() {
                self.changed_contests
                    .entry(contest_id.clone())
                    .or_insert_with(|| {
                        (
                            current_contest
                                .name
                                .clone()
                                .unwrap_or_else(|| contest_id.clone()),
                            BTreeSet::new(),
                        )
                    })
                    .1
                    .extend(contest_changes);
            }
        }
        Ok(())
    }

    fn validate(self) -> Result<()> {
        let mut reasons = Vec::new();
        for (key, published) in &self.published {
            if !published.seen {
                let (election_id, area_id) = key;
                reasons.push(format!(
                    "Area {area_id} has no ballot style for election {election_id} after voting started for that election. Restore its contests before publishing again."
                ));
            } else if let Some(reason) = self.style_reasons.get(key) {
                reasons.push(reason.clone());
            }
        }
        reasons.extend(self.changed_contests.into_iter().map(
            |(contest_id, (contest_name, fields))| {
                format!(
                    "Contest \"{contest_name}\" ({contest_id}) changed {} after voting started for its election. Restore the published values before publishing again.",
                    fields.into_iter().collect::<Vec<_>>().join(", ")
                )
            },
        ));

        if reasons.is_empty() {
            Ok(())
        } else {
            Err(BallotPublicationValidationError::new(reasons).into())
        }
    }
}

/// Whether `current` may replace the key `previous` that voting started
/// under. A demo key (or none) puts the portal in demo mode, where no votes
/// are cast, so it may be replaced. A real key must stay: same public key
/// and, where both name one, the same keys ceremony.
fn keeps_started_election_key(
    previous: Option<&PublicKeyConfig>,
    current: Option<&PublicKeyConfig>,
) -> bool {
    match (previous, current) {
        (None, _) => true,
        (Some(previous), _) if previous.is_demo => true,
        (Some(previous), Some(current)) => {
            previous.public_key == current.public_key
                && match (&previous.keys_ceremony_id, &current.keys_ceremony_id) {
                    (Some(previous_id), Some(current_id)) => previous_id == current_id,
                    _ => true,
                }
        }
        _ => false,
    }
}

/// Ballots already cast in a started election are encrypted to the real key
/// of the publication voting started under, the latest published one. A new
/// publication must keep that key: otherwise the ballot box mixes two keys
/// and the tally can't decrypt it. Replacing a demo key with the ceremony key
/// is allowed. It is given each started election's published ballot styles
/// first, then the new publication's, one style at a time.
#[derive(Default)]
struct StartedElectionKeysCheck {
    started: BTreeMap<String, Option<PublicKeyConfig>>,
    changed: BTreeSet<String>,
}

impl StartedElectionKeysCheck {
    fn add_published(&mut self, election_id: &str, key: Option<&PublicKeyConfig>) {
        if !self.started.contains_key(election_id) {
            self.started.insert(election_id.to_owned(), key.cloned());
        }
    }

    fn add_current(&mut self, election_id: &str, key: Option<&PublicKeyConfig>) {
        if let Some(started_key) = self.started.get(election_id) {
            if !keeps_started_election_key(started_key.as_ref(), key) {
                self.changed.insert(election_id.to_owned());
            }
        }
    }

    fn validate(self) -> Result<()> {
        if self.changed.is_empty() {
            return Ok(());
        }
        Err(BallotPublicationValidationError::new(
            self.changed
                .into_iter()
                .map(|election_id| {
                    format!(
                        "Election {election_id} has already started voting with a different public key; publish to a new election instead of changing its key"
                    )
                })
                .collect(),
        )
        .into())
    }
}

/// The parts of a stored ballot style that name its election's key.
#[derive(Deserialize)]
struct StoredStyleKey {
    election_id: String,
    public_key: Option<PublicKeyConfig>,
}

/// Calls `visit` with the key of each readable stored ballot style of one
/// election in a publication, without parsing the rest of the style.
async fn for_each_publication_key(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    election_id: &str,
    mut visit: impl FnMut(StoredStyleKey),
) -> Result<()> {
    for_each_publication_eml(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
        Some(election_id),
        VALIDATION_PAGE_SIZE,
        |_, ballot_eml| {
            match serde_json::from_str::<StoredStyleKey>(ballot_eml) {
                Ok(key) => visit(key),
                Err(error) if error.is_data() => {
                    return Err(anyhow!("Could not read ballot style: {error}"))
                }
                // Not JSON: skipped, as everywhere stored styles are read.
                Err(_) => {}
            }
            Ok(())
        },
    )
    .await
}

/// Generation-time guard: refuses a draft that would change the public key
/// of an election whose voting has started. Publishing checks it again.
pub(super) async fn validate_generated_started_election_keys(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication: &BallotPublication,
) -> Result<()> {
    // Generation never required election ids; publishing still does.
    if ballot_publication
        .election_ids
        .as_ref()
        .map_or(true, |ids| ids.is_empty())
    {
        return Ok(());
    }
    let mut started_keys = StartedElectionKeysCheck::default();
    for (election_id, publication_id) in started_elections_publications(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication,
    )
    .await?
    {
        for_each_publication_key(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &publication_id,
            &election_id,
            |style| started_keys.add_published(&style.election_id, style.public_key.as_ref()),
        )
        .await?;
        for_each_publication_key(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &ballot_publication.id,
            &election_id,
            |style| started_keys.add_current(&style.election_id, style.public_key.as_ref()),
        )
        .await?;
    }
    started_keys.validate()
}

/// Publishing a native key requires completed custody, even through the API.
fn validate_publication_ceremonies(
    keys: &[PublicKeyConfig],
    ceremonies: &[KeysCeremony],
) -> Result<()> {
    for key in keys.iter().filter(|key| !key.is_demo) {
        let ceremony = key
            .keys_ceremony_id
            .as_deref()
            .and_then(|id| ceremonies.iter().find(|ceremony| ceremony.id == id));
        let complete = ceremony
            .map(|ceremony| -> Result<bool> {
                Ok(ceremony_completed(ceremony)?
                    && ceremony.status()?.public_key.as_deref() == Some(key.public_key.as_str()))
            })
            .transpose()?
            .unwrap_or(false);
        if !complete {
            return Err(BallotPublicationValidationError::new(vec![format!(
                "Keys ceremony {} must complete before ballot publication with its verified joint public key.",
                key.keys_ceremony_id.as_deref().unwrap_or("(missing)")
            )]).into());
        }
    }
    Ok(())
}

/// A ceremony that succeeded with a verified joint public key.
fn ceremony_completed(ceremony: &KeysCeremony) -> Result<bool> {
    let status = ceremony.status()?;
    Ok(
        ceremony.execution_status()? == KeysCeremonyExecutionStatus::SUCCESS
            && status.public_key.is_some()
            && status
                .public_key_hash
                .as_deref()
                .is_some_and(|hash| !hash.is_empty()),
    )
}

/// An election bound to a keys ceremony publishes only styles carrying that
/// ceremony's key. Once the ceremony has completed, a publication whose
/// ballots don't carry its verified key (a demo key, no key or another
/// ceremony's key) is refused the same way, but the reason says so, so it
/// isn't mistaken for an incomplete ceremony. It says nothing about when the
/// publication was generated.
fn validate_election_ceremony_binding(
    key: Option<&PublicKeyConfig>,
    ceremony_id: Option<&str>,
    ceremonies: &[KeysCeremony],
) -> Result<()> {
    if let Some(ceremony_id) = ceremony_id {
        if !key
            .is_some_and(|key| !key.is_demo && key.keys_ceremony_id.as_deref() == Some(ceremony_id))
        {
            let completed = ceremonies
                .iter()
                .find(|ceremony| ceremony.id == ceremony_id)
                .map(ceremony_completed)
                .transpose()?
                .unwrap_or(false);
            let reason = if completed {
                let carried = match key {
                    None => "no key",
                    Some(key) if key.is_demo => "a demo key",
                    Some(_) => "another ceremony's key",
                };
                format!(
                    "Keys ceremony {ceremony_id} has completed, but this publication's ballots carry {carried}, not that ceremony's verified joint public key. Generate a new publication with that key and publish that one."
                )
            } else {
                format!(
                    "Keys ceremony {ceremony_id} must complete before ballot publication; regenerate ballots with its verified joint public key."
                )
            };
            return Err(BallotPublicationValidationError::new(vec![reason]).into());
        }
    }
    Ok(())
}

/// On an event whose ceremonies policy is explicitly manual, every election
/// runs its own keys ceremony, so a demo key on an election without one is a
/// publication that skipped custody. Events without a manual policy (demo
/// events, automated ceremonies) keep publishing demo keys as before.
fn validate_manual_ceremony_demo_key(
    policy: Option<&CeremoniesPolicy>,
    election_label: &str,
    key: Option<&PublicKeyConfig>,
    ceremony_id: Option<&str>,
) -> Result<()> {
    if policy == Some(&CeremoniesPolicy::MANUAL_CEREMONIES)
        && ceremony_id.is_none()
        && key.is_some_and(|key| key.is_demo)
    {
        return Err(BallotPublicationValidationError::new(vec![format!(
            "Election {election_label} has no keys ceremony; run its keys ceremony before publishing"
        )])
        .into());
    }
    Ok(())
}

/// The event's ceremonies policy as set in its presentation; `None` if unset.
fn event_ceremonies_policy(presentation: Option<&Value>) -> Option<CeremoniesPolicy> {
    presentation
        .and_then(|presentation| presentation.get("ceremonies_policy"))
        .and_then(Value::as_str)
        .and_then(|policy| policy.parse().ok())
}

/// The annotation of an event-level publication that lists the elections it
/// leaves out, each with the reason.
pub const SKIPPED_ELECTIONS_ANNOTATION: &str = "skipped_elections";

/// Whether an election's keys let an event-level publication carry it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum ElectionKeysReadiness {
    /// Its keys ceremony completed with a verified joint public key, or it
    /// needs none: it has no keys ceremony on an event without manual ones.
    Ready,
    /// The event's keys ceremonies are manual and the election has none.
    KeysCeremonyMissing,
    /// Its keys ceremony hasn't completed with a verified joint public key.
    KeysCeremonyUnfinished,
}

/// An election of the event, as an event-level publication weighs it.
#[derive(Debug, Clone)]
struct PublicationCandidate {
    election_id: String,
    election_name: String,
    readiness: ElectionKeysReadiness,
    /// Its voting has started on ballots that are published now, which an
    /// event-level publish would withdraw if it left the election out.
    voting_on_live_ballots: bool,
}

/// The readiness of an election bound to the keys ceremony `ceremony_id`, or
/// to none, on an event with the ceremonies `policy`. A ceremony whose status
/// can't be read counts as unfinished, so it never holds back the others.
fn election_keys_readiness(
    policy: Option<&CeremoniesPolicy>,
    ceremony_id: Option<&str>,
    ceremonies: &[KeysCeremony],
) -> ElectionKeysReadiness {
    let Some(ceremony_id) = ceremony_id else {
        return if policy == Some(&CeremoniesPolicy::MANUAL_CEREMONIES) {
            ElectionKeysReadiness::KeysCeremonyMissing
        } else {
            ElectionKeysReadiness::Ready
        };
    };
    let completed = ceremonies
        .iter()
        .find(|ceremony| ceremony.id == ceremony_id)
        .map(|ceremony| {
            ceremony_completed(ceremony).unwrap_or_else(|error| {
                event!(
                    Level::WARN,
                    ceremony_id,
                    "Keys ceremony status can't be read, so it counts as unfinished: {error:?}"
                );
                false
            })
        })
        .unwrap_or(false);
    if completed {
        ElectionKeysReadiness::Ready
    } else {
        ElectionKeysReadiness::KeysCeremonyUnfinished
    }
}

/// The elections an event-level publication carries, in order, and those it
/// leaves out with the reason. When at least one election's keys are ready,
/// it carries the ready ones and every election whose voting has started on
/// ballots published now (the publish checks still apply to those).
/// Otherwise it carries every election, as a draft for the design review
/// before keys, which Publish refuses with its reasons.
fn event_publication_elections(
    candidates: Vec<PublicationCandidate>,
) -> (Vec<String>, Vec<SkippedElection>) {
    let any_ready = candidates
        .iter()
        .any(|candidate| candidate.readiness == ElectionKeysReadiness::Ready);
    let mut carried = Vec::new();
    let mut skipped = Vec::new();
    for candidate in candidates {
        if !any_ready
            || candidate.voting_on_live_ballots
            || candidate.readiness == ElectionKeysReadiness::Ready
        {
            carried.push(candidate.election_id);
        } else {
            skipped.push(SkippedElection {
                election_id: candidate.election_id,
                election_name: candidate.election_name,
                reason: candidate.readiness.to_string(),
            });
        }
    }
    (carried, skipped)
}

/// The annotations of a new publication that leaves out `skipped`; none when
/// it leaves out no election.
fn skipped_elections_annotation(skipped: &[SkippedElection]) -> Result<Option<Value>> {
    if skipped.is_empty() {
        return Ok(None);
    }
    let mut annotations = serde_json::Map::new();
    annotations.insert(
        SKIPPED_ELECTIONS_ANNOTATION.to_string(),
        serde_json::to_value(skipped)?,
    );
    Ok(Some(Value::Object(annotations)))
}

/// The elections `publication` leaves out, with the reason; empty when it
/// carries every election it was generated for.
pub fn publication_skipped_elections(
    publication: &BallotPublication,
) -> Result<Vec<SkippedElection>> {
    let Some(skipped) = publication
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.get(SKIPPED_ELECTIONS_ANNOTATION))
        .filter(|skipped| !skipped.is_null())
    else {
        return Ok(vec![]);
    };
    serde_json::from_value(skipped.clone()).with_context(|| {
        format!(
            "Publication {} has unreadable {SKIPPED_ELECTIONS_ANNOTATION}",
            publication.id
        )
    })
}

/// An event-level publish retires every other publication of the event, so
/// it must carry each election whose voting has started on ballots published
/// now, also one that started after the publication was generated. `started`
/// holds each such election's id and name.
fn validate_event_publication_keeps_started_elections(
    carried: &[String],
    started: &[(String, String)],
) -> Result<()> {
    let reasons = started
        .iter()
        .filter(|(election_id, _)| !carried.contains(election_id))
        .map(|(_, name)| {
            format!(
                "Election {name} started voting after this publication was generated; generate a new publication so its ballots stay published."
            )
        })
        .collect::<Vec<_>>();
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(BallotPublicationValidationError::new(reasons).into())
    }
}

/// Calls `visit` with the id and stored `ballot_eml` of each ballot style of
/// a publication, only those of `election_id` when given, reading them a page
/// at a time.
async fn for_each_publication_eml(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    election_id: Option<&str>,
    page_size: i64,
    mut visit: impl FnMut(Uuid, &str) -> Result<()>,
) -> Result<()> {
    let mut after_id = None;
    loop {
        let page = get_publication_ballot_eml_page(
            hasura_transaction,
            tenant_id,
            election_event_id,
            ballot_publication_id,
            election_id,
            after_id,
            page_size,
        )
        .await?;
        let Some(last_id) = page.last().map(|(id, _)| *id) else {
            return Ok(());
        };
        after_id = Some(last_id);
        for (id, ballot_eml) in page {
            if let Some(ballot_eml) = ballot_eml {
                visit(id, &ballot_eml)?;
            }
        }
    }
}

/// Calls `visit` with the id of each readable stored ballot style of a
/// publication and the style, only those of `election_id` when given, reading them a page at a time.
async fn for_each_publication_style(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    election_id: Option<&str>,
    page_size: i64,
    mut visit: impl FnMut(Uuid, &Value) -> Result<()>,
) -> Result<()> {
    for_each_publication_eml(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication_id,
        election_id,
        page_size,
        |id, ballot_eml| match deserialize_str::<Value>(ballot_eml) {
            Ok(ballot_style) => visit(id, &ballot_style),
            Err(_) => Ok(()),
        },
    )
    .await
}

/// Checks a generated publication before it goes live: its keys ceremonies,
/// its slates, and, for each election where voting has started, that it keeps
/// the published acclamation values, public key, slates and ballot decoding. Ballot styles
/// are read a page at a time, so a publication with many areas is never held
/// in memory at once.
async fn validate_publication_styles(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication: &BallotPublication,
) -> Result<()> {
    let contests = export_contests(hasura_transaction, tenant_id, election_event_id).await?;
    let ceremonies = crate::postgres::keys_ceremony::get_keys_ceremonies(
        hasura_transaction,
        tenant_id,
        election_event_id,
    )
    .await?;
    // Generated styles can predate ceremony creation. Check the current
    // election binding before trusting a cached demo key or old ceremony key.
    let elections =
        crate::postgres::election::get_elections(hasura_transaction, tenant_id, election_event_id)
            .await?;
    let election_event =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    // `update_publish_ballot` holds the event row's lock, which every voting
    // status change takes first, so no Start can commit between this check
    // and the publish.
    if ballot_publication.election_id.is_none() {
        let carried = ballot_publication
            .election_ids
            .as_deref()
            .unwrap_or_default();
        let language = election_event.get_default_language();
        let mut started = Vec::new();
        for election in elections
            .iter()
            .filter(|election| !carried.contains(&election.id))
        {
            if voting_on_live_ballots(hasura_transaction, tenant_id, election_event_id, election)
                .await?
            {
                started.push((election.id.clone(), post_display_name(election, &language)));
            }
        }
        validate_event_publication_keeps_started_elections(carried, &started)?;
    }
    let ceremonies_policy = event_ceremonies_policy(election_event.presentation.as_ref());

    // Check the generated publication on its own first, so an unreadable
    // published style can't hide its errors.
    let mut current_acclamation = BTreeMap::new();
    let mut current_slates = slates::StoredSlatesCheck::new(&contests);
    let mut keys: Vec<PublicKeyConfig> = Vec::new();
    for_each_publication_style(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &ballot_publication.id,
        None,
        VALIDATION_PAGE_SIZE,
        |_, stored| {
            let style = slates::read_ballot_style(stored)?;
            let election = elections
                .iter()
                .find(|election| election.id == style.election_id)
                .context("Published ballot election no longer exists")?;
            // The loaded election row carries no name, so the id identifies it.
            validate_manual_ceremony_demo_key(
                ceremonies_policy.as_ref(),
                &election.id,
                style.public_key.as_ref(),
                election.keys_ceremony_id.as_deref(),
            )?;
            validate_election_ceremony_binding(
                style.public_key.as_ref(),
                election.keys_ceremony_id.as_deref(),
                &ceremonies,
            )?;
            add_acclamation_states(&mut current_acclamation, stored)?;
            current_slates.add(&style);
            // An election's styles share its key.
            keys.extend(style.public_key.filter(|key| !keys.contains(key)));
            Ok(())
        },
    )
    .await?;
    validate_publication_ceremonies(&keys, &ceremonies)?;

    let mut published_acclamation = BTreeMap::new();
    let mut published_slates = BTreeMap::new();
    let mut started_keys = StartedElectionKeysCheck::default();
    let mut decoding = DecodingCheck::default();
    for (election_id, publication_id) in started_elections_publications(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication,
    )
    .await?
    {
        let mut acclamation = BTreeMap::new();
        for_each_publication_style(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &publication_id,
            Some(&election_id),
            VALIDATION_PAGE_SIZE,
            |id, stored| {
                add_acclamation_states(&mut acclamation, stored)?;
                let style = slates::read_ballot_style(stored)?;
                slates::record_published_slates(&mut published_slates, &style)?;
                started_keys.add_published(&style.election_id, style.public_key.as_ref());
                decoding.add_published(id, &style)
            },
        )
        .await?;
        merge_acclamation_states(&mut published_acclamation, acclamation)?;
        // Keys and decoding are compared against the published styles, so the
        // started election's current styles are read again once those are known.
        for_each_publication_style(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &ballot_publication.id,
            Some(&election_id),
            VALIDATION_PAGE_SIZE,
            |id, stored| {
                let style = slates::read_ballot_style(stored)?;
                started_keys.add_current(&style.election_id, style.public_key.as_ref());
                decoding.add_current(id, &style)
            },
        )
        .await?;
        decoding
            .compare_differing(StyleReader {
                transaction: hasura_transaction,
                tenant_id,
                election_event_id,
            })
            .await?;
    }

    validate_acclamation_states(&published_acclamation, &current_acclamation)?;
    started_keys.validate()?;
    decoding.validate()?;
    let current_slates = current_slates.validate()?;
    slates::validate_slates_unchanged(&published_slates, &current_slates)
}

/// The elections an event-level publication carries, and those it leaves out
/// with the reason; see [`event_publication_elections`].
#[instrument(skip(hasura_transaction), err)]
async fn event_publication_election_ids(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<(Vec<String>, Vec<SkippedElection>)> {
    let election_event =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let elections =
        crate::postgres::election::get_elections(hasura_transaction, tenant_id, election_event_id)
            .await?;
    let ceremonies = crate::postgres::keys_ceremony::get_keys_ceremonies(
        hasura_transaction,
        tenant_id,
        election_event_id,
    )
    .await?;
    let policy = event_ceremonies_policy(election_event.presentation.as_ref());
    let language = election_event.get_default_language();
    let mut candidates = Vec::with_capacity(elections.len());
    for election in &elections {
        candidates.push(PublicationCandidate {
            election_id: election.id.clone(),
            election_name: post_display_name(election, &language),
            readiness: election_keys_readiness(
                policy.as_ref(),
                election.keys_ceremony_id.as_deref(),
                &ceremonies,
            ),
            voting_on_live_ballots: voting_on_live_ballots(
                hasura_transaction,
                tenant_id,
                election_event_id,
                election,
            )
            .await?,
        });
    }
    Ok(event_publication_elections(candidates))
}

/// Whether `election`'s voting has started on ballots that are published now:
/// the latest publication that published them hasn't been retired.
async fn voting_on_live_ballots(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election: &Election,
) -> Result<bool> {
    if !election_status_has_started(election.status.as_ref()) {
        return Ok(false);
    }
    Ok(get_previous_publication_election(
        hasura_transaction,
        tenant_id,
        election_event_id,
        Some(Utc::now().with_timezone(&Local)),
        &election.id,
    )
    .await?
    .is_some_and(|publication| publication.deleted_at.is_none()))
}

/// The live publications that publishing `publishing`, an event-level
/// publication, retires along with the ballots of elections it leaves out:
/// each one's id and those elections. An election-level publication leaves
/// none out.
fn retired_left_out_ballots(
    publishing: &BallotPublication,
    publications: &[BallotPublication],
) -> Vec<(String, Vec<String>)> {
    if publishing.election_id.is_some() {
        return vec![];
    }
    let carried = publishing.election_ids.as_deref().unwrap_or_default();
    publications
        .iter()
        .filter(|publication| {
            publication.id != publishing.id
                && publication.published_at.is_some()
                && publication.deleted_at.is_none()
        })
        .filter_map(|publication| {
            let left_out: Vec<String> = publication
                .election_ids
                .iter()
                .flatten()
                .filter(|election_id| !carried.contains(election_id))
                .cloned()
                .collect();
            (!left_out.is_empty()).then(|| (publication.id.clone(), left_out))
        })
        .collect()
}

/// Queues an entry on the event's electoral log for each election whose
/// published ballots publishing `publishing` retires because it leaves the
/// election out. Runs before the other publications are retired.
#[instrument(skip(hasura_transaction, publishing), err)]
pub async fn log_retired_left_out_ballots(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    publishing: &BallotPublication,
    actor: &AuditActor,
) -> Result<()> {
    if publishing.election_id.is_some() {
        return Ok(());
    }
    let publications =
        get_ballot_publication(hasura_transaction, tenant_id, election_event_id).await?;
    let retired = retired_left_out_ballots(publishing, &publications);
    if retired.is_empty() {
        return Ok(());
    }
    let election_event =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let language = election_event.get_default_language();
    let elections =
        crate::postgres::election::get_elections(hasura_transaction, tenant_id, election_event_id)
            .await?;
    let target = AuditLogTarget {
        tenant_id: uuid::Uuid::parse_str(tenant_id)?,
        election_event_id: Some(uuid::Uuid::parse_str(election_event_id)?),
    };
    for (publication_id, election_ids) in retired {
        for election_id in election_ids {
            let name = elections
                .iter()
                .find(|election| election.id == election_id)
                .map(|election| post_display_name(election, &language))
                .unwrap_or_else(|| election_id.clone());
            let mut change = AdminChange::new(
                target,
                AuditObject::new("ballot_publication", &publication_id, None),
                AdminAction::Delete,
                actor.clone(),
                AuditOrigin::Windmill,
            )
            .with_description(format!(
                "Retired ballot publication {publication_id} of election \"{name}\": event publication {} leaves it out",
                publishing.id
            ));
            change.election_id = Some(uuid::Uuid::parse_str(&election_id)?);
            audit_log::stage(hasura_transaction, &change).await?;
        }
    }
    Ok(())
}

#[instrument(err)]
pub async fn prepare_ballot_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    election_id: Option<String>,
    user_id: String,
) -> Result<BallotPublication> {
    // A queued worker takes this same lock before reading the publication.
    // Hold it until commit while allowing the task ledger's foreign-key insert.
    lock_publication_event(hasura_transaction, &tenant_id, &election_event_id).await?;

    let (election_ids, skipped) = match election_id.as_ref() {
        Some(election_id) => (vec![election_id.clone()], vec![]),
        None => {
            event_publication_election_ids(hasura_transaction, &tenant_id, &election_event_id)
                .await?
        }
    };
    if !skipped.is_empty() {
        event!(
            Level::INFO,
            ?skipped,
            "The event publication leaves out the elections whose keys aren't ready"
        );
    }

    insert_ballot_publication(
        hasura_transaction,
        &tenant_id.clone(),
        &election_event_id.clone(),
        election_ids,
        user_id.clone(),
        election_id.clone(),
        skipped_elections_annotation(&skipped)?,
    )
    .await?
    .with_context(|| "can't find inserted ballot publication")
}

/// Publish History finds the progress of the generation, or why it failed,
/// through the id of its task in the publication's annotations.
#[instrument(skip_all, err)]
pub async fn link_publication_to_task(
    hasura_transaction: &Transaction<'_>,
    ballot_publication: &BallotPublication,
    task_execution: &TasksExecution,
) -> Result<()> {
    merge_ballot_publication_annotations(
        hasura_transaction,
        &ballot_publication.tenant_id,
        &ballot_publication.election_event_id,
        &ballot_publication.id,
        &json!({ TASK_EXECUTION_ANNOTATION: task_execution.id }),
    )
    .await
}

#[instrument(err)]
pub async fn add_ballot_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    election_id: Option<String>,
    user_id: String,
    executer_name: &str,
) -> Result<(String, TasksExecution)> {
    let celery_app = get_celery_app().await;
    let ballot_publication = prepare_ballot_publication(
        hasura_transaction,
        tenant_id.clone(),
        election_event_id.clone(),
        election_id,
        user_id,
    )
    .await?;

    let task_execution = post_task_execution(
        &tenant_id,
        Some(&election_event_id),
        ETasksExecution::GENERATE_BALLOT_PUBLICATION,
        executer_name,
    )
    .await
    .context("Failed to insert task execution record")?;

    if let Err(error) =
        link_publication_to_task(hasura_transaction, &ballot_publication, &task_execution).await
    {
        let message = format!("Failed to link the ballot publication to its task: {error:#}");
        update_task_execution_fail(&task_execution, &message)
            .await
            .ok();
        return Err(anyhow!(message));
    }

    let task = match celery_app
        .send_task(update_election_event_ballot_styles::new(
            tenant_id.clone(),
            election_event_id.clone(),
            ballot_publication.id.clone(),
            task_execution.clone(),
        ))
        .await
    {
        Ok(task) => task,
        Err(err) => {
            let message = format!("Failed to enqueue ballot style generation: {err}");
            update_task_execution_fail(&task_execution, &message)
                .await
                .ok();
            return Err(anyhow!(message));
        }
    };
    event!(
        Level::INFO,
        "Sent CREATE_ELECTION_EVENT_BALLOT_STYLES task {}",
        task.task_id
    );

    Ok((ballot_publication.id.clone(), task_execution))
}

/// Refuse to replace ballots with older ones, or with none: a publication can't
/// go live after one created later that covers any of the same elections. One for
/// the whole event can't either while any created later is published, because it
/// would retire it. Call it with the event locked, so that no other publication
/// goes live in between.
pub(crate) async fn ensure_no_newer_publication_is_published(
    hasura_transaction: &Transaction<'_>,
    ballot_publication: &BallotPublication,
) -> Result<()> {
    let newer = get_newer_published_ballot_publication(
        hasura_transaction,
        &ballot_publication.tenant_id,
        &ballot_publication.election_event_id,
        &ballot_publication.id,
    )
    .await?;
    match newer {
        None => Ok(()),
        Some(newer) => Err(BallotPublicationValidationError::new(vec![format!(
            "Publication {newer}, created later, was already published. Publishing this one would bring back older ballots, or leave an election without ballots. Select Regenerate to publish the latest changes."
        )])
        .into()),
    }
}

#[instrument(err)]
pub async fn update_publish_ballot(
    hasura_transaction: &Transaction<'_>,
    user_id: String,
    username: String,
    tenant_id: String,
    election_event_id: String,
    ballot_publication_id: String,
    lifecycle: &crate::services::scheduled_outcome::PublicationLifecycle,
) -> Result<()> {
    lock_publication_event(hasura_transaction, &tenant_id, &election_event_id).await?;

    let ballot_publication = get_ballot_publication_by_id(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication_id,
    )
    .await?
    .with_context(|| "Can't find ballot publication")?;

    if ballot_publication.deleted_at.is_some() {
        // Publishing a newer one retires the older ones, so a review that was still
        // open gets here: say why, instead of an internal error.
        ensure_no_newer_publication_is_published(hasura_transaction, &ballot_publication).await?;
        return Err(anyhow!("Cannot publish a deleted ballot publication"));
    }

    if ballot_publication.is_generated.unwrap_or(false) == false {
        return Err(anyhow!(
            "Ballot publication not generated yet, can't publish."
        ));
    }

    super::publication_files::require_publication_files(&ballot_publication)?;

    if ballot_publication.published_at.is_some() {
        return Ok(());
    }

    ensure_no_newer_publication_is_published(hasura_transaction, &ballot_publication).await?;

    validate_publication_styles(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication,
    )
    .await?;

    let design_check = super::design_check::check_publication_designs(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication_id,
    )
    .await?;
    if let Some(check) = &design_check {
        if !check.mismatches.is_empty() {
            return Err(BallotPublicationValidationError::new(
                check.mismatches.iter().map(ToString::to_string).collect(),
            )
            .into());
        }
    }

    crate::services::vote_privacy::allocate_registry(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
    )
    .await?;

    log_retired_left_out_ballots(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication,
        &AuditActor {
            user_id: Some(user_id.clone()),
            username: Some(username.clone()),
            role: None,
        },
    )
    .await?;

    let _result = soft_delete_other_ballot_publications(
        &hasura_transaction,
        &ballot_publication_id,
        &election_event_id,
        &tenant_id,
        ballot_publication.election_id.clone(),
    )
    .await?;

    update_ballot_publication(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication_id,
        true,
        Some(ISO8601::now()),
    )
    .await?;

    // What the publication says scheduled openings and closings may do
    // (VOTE-LIFECYCLE §5b): the current values, or what an approval signed.
    crate::services::scheduled_outcome::keep_publication_lifecycle(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication_id,
        ballot_publication.election_id.as_deref(),
        lifecycle,
    )
    .await?;

    let election_event = get_election_event_by_id(
        hasura_transaction,
        &tenant_id.clone(),
        &election_event_id.clone(),
    )
    .await?;

    let mut new_status: ElectionEventStatus =
        get_election_event_status(election_event.status.clone()).unwrap_or(Default::default());
    new_status.is_published = Some(true);
    let new_status_js = serde_json::to_value(new_status)?;

    update_election_event_status(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        new_status_js,
    )
    .await?;

    // Update elections status
    let election_ids = ballot_publication.election_ids.clone().unwrap_or(vec![]);
    for election_id in election_ids.clone() {
        update_election_status(
            &hasura_transaction,
            &election_id,
            &tenant_id.clone(),
            &election_event_id.clone(),
            true,
        )
        .await
        .with_context(|| "error updating election status")?;
    }

    let board_name = get_election_event_board(election_event.bulletin_board_reference.clone())
        .with_context(|| "missing bulletin board")?;

    // let electoral_log = ElectoralLog::new(board_name.as_str()).await?;
    let electoral_log = ElectoralLog::for_admin_user(
        hasura_transaction,
        &board_name,
        &tenant_id,
        &election_event.id,
        &user_id,
        Some(username.clone()),
        Some(election_ids.clone()),
        None,
    )
    .await?;
    electoral_log
        .post_election_published(
            election_event_id.clone(),
            Some(election_ids.clone()),
            ballot_publication_id.clone(),
            design_check.map(super::design_check::DesignCheck::published),
            Some(user_id),
            Some(username),
        )
        .await
        .map_err(|e| anyhow!("error posting to the electoral log: {e}"))?;

    sync_enrollment_pages(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        election_event.presentation.clone(),
    )
    .await;
    Ok(())
}

/// The enrollment pages (event realm) follow the published configuration:
/// the event's timezone and enrollment texts, and each Post's enrollment
/// window in its zone (VOTE-LIFECYCLE §4, §8). A Keycloak failure doesn't
/// undo the publication: it is logged, and the next publication or
/// enrollment schedule change writes both again.
async fn sync_enrollment_pages(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    presentation: Option<Value>,
) {
    match presentation
        .map(deserialize_value::<ElectionEventPresentation>)
        .transpose()
    {
        Ok(presentation) => {
            if let Err(err) = realm_localization::sync_event_realm_localization(
                tenant_id,
                election_event_id,
                presentation.as_ref(),
            )
            .await
            {
                error!(
                    "Publication of event {election_event_id}: the event realm's timezone and \
                     enrollment texts were not updated: {err:?}"
                );
            }
        }
        Err(err) => error!(
            "Publication of event {election_event_id}: unreadable event presentation, the event \
             realm's timezone and enrollment texts were not updated: {err:?}"
        ),
    }
    // In a savepoint, so a failed read can't abort the publication's transaction.
    let refreshed =
        enrollment_windows::refresh_in_savepoint(hasura_transaction, tenant_id, election_event_id)
            .await;
    if let Err(err) = refreshed {
        error!(
            "Publication of event {election_event_id}: the enrollment windows were not \
             updated: {err:?}"
        );
    }
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_publication_json(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    ballot_publication_id: String,
    election_id: Option<String>,
    limit: Option<usize>,
) -> Result<Value> {
    let ballot_style = get_publication_ballot_styles(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication_id,
        limit,
    )
    .await?;

    let ballot_style_strings: Vec<Option<String>> = ballot_style
        .into_iter()
        .filter(|ballot_style| {
            election_id
                .clone()
                .map(|id| ballot_style.election_id == id)
                .unwrap_or(true)
        })
        .map(|style| style.ballot_eml.clone())
        .collect();

    let val_arr: Vec<Value> = ballot_style_strings
        .iter()
        .map(|el| el.clone().map(|val| deserialize_str(&val).ok()).flatten())
        .filter(|el| el.is_some())
        .map(|el| el.ok_or(anyhow!("Empty ballot style!")))
        .collect::<Result<Vec<_>>>()?;

    Ok(serde_json::Value::Array(val_arr))
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PublicationStyles {
    ballot_publication_id: String,
    ballot_styles: Value,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct PublicationDiff {
    current: PublicationStyles,
    previous: Option<PublicationStyles>,
}

/// The publication whose ballots `ballot_publication` replaced or, while it
/// waits, would replace now, of its election when it has one: another
/// publication may have been published after this one was created.
pub(crate) async fn previous_publication_id(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication: &BallotPublication,
) -> Result<Option<String>> {
    let published_before = ballot_publication
        .published_at
        .or_else(|| Some(Utc::now().with_timezone(&Local)));
    let previous = match &ballot_publication.election_id {
        Some(election_id) => {
            get_previous_publication_election(
                hasura_transaction,
                tenant_id,
                election_event_id,
                published_before,
                election_id,
            )
            .await?
        }
        None => {
            get_previous_publication(
                hasura_transaction,
                tenant_id,
                election_event_id,
                published_before,
            )
            .await?
        }
    };
    Ok(previous.map(|publication| publication.id))
}

#[instrument(err)]
pub async fn get_ballot_publication_diff(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    ballot_publication_id: String,
    limit: Option<usize>,
) -> Result<PublicationDiff> {
    let ballot_publication = get_ballot_publication_by_id(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication_id,
    )
    .await?
    .with_context(|| "Can't find ballot publication")?;

    let previous_publication_id = previous_publication_id(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication,
    )
    .await?;

    let current_json = get_publication_json(
        &hasura_transaction,
        tenant_id.clone(),
        election_event_id.clone(),
        ballot_publication.id.clone(),
        ballot_publication.election_id.clone(),
        limit,
    )
    .await?;

    let current = PublicationStyles {
        ballot_publication_id: ballot_publication_id.clone(),
        ballot_styles: current_json,
    };

    let previous = if let Some(previous_publication_id) = previous_publication_id {
        let previous_json = get_publication_json(
            &hasura_transaction,
            tenant_id.clone(),
            election_event_id.clone(),
            previous_publication_id.clone(),
            ballot_publication.election_id.clone(),
            limit,
        )
        .await?;

        Some(PublicationStyles {
            ballot_publication_id: previous_publication_id.clone(),
            ballot_styles: previous_json,
        })
    } else {
        None
    };

    Ok(PublicationDiff { current, previous })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_acclamation_states(
        publication: &Value,
    ) -> Result<BTreeMap<String, ContestAcclamationState>> {
        let mut states = BTreeMap::new();
        for ballot_style in publication.as_array().unwrap() {
            add_acclamation_states(&mut states, ballot_style)?;
        }
        Ok(states)
    }

    /// How ballots cast with one area's published ballot style decode.
    struct WholePublishedDecoding {
        style: BallotStyleDecoding,
        contests: Vec<(String, ContestDecoding)>,
    }

    /// The decoding check as it was when it kept what every published style
    /// decodes with: the reference [`DecodingCheck`] is compared with.
    #[derive(Default)]
    struct WholeDecodingCheck {
        published: BTreeMap<(String, String), WholePublishedDecoding>,
        seen: HashSet<(String, String)>,
        style_reasons: BTreeMap<(String, String), String>,
        changed_contests: BTreeMap<String, (String, BTreeSet<String>)>,
    }

    impl WholeDecodingCheck {
        fn add_published(&mut self, style: &BallotStyle) {
            self.published
                .entry((style.election_id.clone(), style.area_id.clone()))
                .or_insert_with(|| WholePublishedDecoding {
                    style: style.into(),
                    contests: style
                        .contests
                        .iter()
                        .map(|contest| (contest.id.clone(), contest.into()))
                        .collect(),
                });
        }

        fn add_current(&mut self, style: &BallotStyle) -> Result<()> {
            let key = (style.election_id.clone(), style.area_id.clone());
            let Some(published) = self.published.get(&key) else {
                return Ok(());
            };
            if !self.seen.insert(key.clone()) {
                return Ok(());
            }

            let style_changes =
                changed_fields(&published.style, &BallotStyleDecoding::from(style))?;
            if !style_changes.is_empty() {
                self.style_reasons.insert(
                    key,
                    format!(
                        "The ballot style of area {} in election {} changed {} after voting started for that election. Restore the published values before publishing again.",
                        style.area_id,
                        style.election_id,
                        style_changes.into_iter().collect::<Vec<_>>().join(", ")
                    ),
                );
            }

            for (contest_id, published_contest) in &published.contests {
                let Some(current_contest) = style
                    .contests
                    .iter()
                    .find(|contest| &contest.id == contest_id)
                else {
                    continue;
                };
                let contest_changes =
                    changed_fields(published_contest, &ContestDecoding::from(current_contest))?;
                if !contest_changes.is_empty() {
                    self.changed_contests
                        .entry(contest_id.clone())
                        .or_insert_with(|| {
                            (
                                current_contest
                                    .name
                                    .clone()
                                    .unwrap_or_else(|| contest_id.clone()),
                                BTreeSet::new(),
                            )
                        })
                        .1
                        .extend(contest_changes);
                }
            }
            Ok(())
        }

        fn validate(self) -> Result<()> {
            let mut reasons = Vec::new();
            for key in self.published.keys() {
                if !self.seen.contains(key) {
                    let (election_id, area_id) = key;
                    reasons.push(format!(
                        "Area {area_id} has no ballot style for election {election_id} after voting started for that election. Restore its contests before publishing again."
                    ));
                } else if let Some(reason) = self.style_reasons.get(key) {
                    reasons.push(reason.clone());
                }
            }
            reasons.extend(self.changed_contests.into_iter().map(
                |(contest_id, (contest_name, fields))| {
                    format!(
                        "Contest \"{contest_name}\" ({contest_id}) changed {} after voting started for its election. Restore the published values before publishing again.",
                        fields.into_iter().collect::<Vec<_>>().join(", ")
                    )
                },
            ));

            if reasons.is_empty() {
                Ok(())
            } else {
                Err(BallotPublicationValidationError::new(reasons).into())
            }
        }
    }

    /// Both checks over the same styles, given in this order. The new one
    /// finds the styles to compare by their place.
    fn validate_decoding(published: &[BallotStyle], current: &[BallotStyle]) -> Result<()> {
        let mut whole = WholeDecodingCheck::default();
        let mut check = DecodingCheck::default();
        let place = |index: usize| Uuid::from_u128(index as u128);
        for (index, style) in published.iter().enumerate() {
            whole.add_published(style);
            check.add_published(place(index), style)?;
        }
        for (index, style) in current.iter().enumerate() {
            whole.add_current(style)?;
            check.add_current(place(index), style)?;
        }
        for (old, new) in std::mem::take(&mut check.differing) {
            check.compare(
                &published[usize::try_from(old.as_u128())?],
                &current[usize::try_from(new.as_u128())?],
            )?;
        }
        let (whole, check) = (whole.validate(), check.validate());
        assert_eq!(
            check.as_ref().map_err(ToString::to_string),
            whole.as_ref().map_err(ToString::to_string)
        );
        check
    }

    fn validate_started_elections_publication(
        previous_publications: &[Value],
        current_publication: &Value,
    ) -> Result<()> {
        let mut previous = BTreeMap::new();
        for publication in previous_publications {
            merge_acclamation_states(&mut previous, collect_acclamation_states(publication)?)?;
        }
        validate_acclamation_states(&previous, &collect_acclamation_states(current_publication)?)?;
        if previous_publications.is_empty() {
            return Ok(());
        }

        let mut started_keys = StartedElectionKeysCheck::default();
        let mut published = Vec::new();
        for publication in previous_publications {
            for ballot_style in publication.as_array().unwrap() {
                let style = slates::read_ballot_style(ballot_style)?;
                started_keys.add_published(&style.election_id, style.public_key.as_ref());
                published.push(style);
            }
        }
        let mut current = Vec::new();
        for ballot_style in current_publication.as_array().unwrap() {
            let style = slates::read_ballot_style(ballot_style)?;
            started_keys.add_current(&style.election_id, style.public_key.as_ref());
            current.push(style);
        }
        started_keys.validate()?;
        validate_decoding(&published, &current)
    }

    fn publication(contests: Value) -> Value {
        json!([{ "contests": contests }])
    }

    #[test]
    fn native_publication_waits_for_completed_custody_and_a_matching_joint_key() {
        let key = PublicKeyConfig {
            public_key: "joint-key".into(),
            is_demo: false,
            keys_ceremony_id: Some("ceremony".into()),
            configuration_id: Some("123".into()),
        };
        let ceremony = |execution_status: KeysCeremonyExecutionStatus| -> KeysCeremony {
            serde_json::from_value(serde_json::json!({
                "id": "ceremony", "tenant_id": "tenant", "election_event_id": "event",
                "trustee_ids": [], "threshold": 2, "execution_status": execution_status.to_string(),
                "status": {"public_key": "joint-key", "public_key_hash": "verified-hash", "logs": [], "trustees": []}
            })).unwrap()
        };
        assert!(validate_publication_ceremonies(
            &[key.clone()],
            &[ceremony(KeysCeremonyExecutionStatus::SUCCESS)]
        )
        .is_ok());
        for status in [
            KeysCeremonyExecutionStatus::STARTED,
            KeysCeremonyExecutionStatus::IN_PROGRESS,
            KeysCeremonyExecutionStatus::FAILED,
            KeysCeremonyExecutionStatus::CANCELLED,
        ] {
            let error =
                validate_publication_ceremonies(&[key.clone()], &[ceremony(status)]).unwrap_err();
            assert!(error.is::<BallotPublicationValidationError>());
            assert!(error
                .to_string()
                .contains("must complete before ballot publication"));
        }
        for field in ["public_key", "public_key_hash"] {
            let mut incomplete = ceremony(KeysCeremonyExecutionStatus::SUCCESS);
            incomplete.status.as_mut().unwrap()[field] = Value::Null;
            assert!(
                validate_publication_ceremonies(&[key.clone()], &[incomplete]).is_err(),
                "{field}"
            );
        }
        let mut changed = ceremony(KeysCeremonyExecutionStatus::SUCCESS);
        changed.status.as_mut().unwrap()["public_key"] = Value::String("other-key".into());
        assert!(validate_publication_ceremonies(&[key.clone()], &[changed]).is_err());
        assert!(validate_publication_ceremonies(&[key.clone()], &[]).is_err());
        let mut unbound = key.clone();
        unbound.keys_ceremony_id = None;
        assert!(validate_publication_ceremonies(
            &[unbound],
            &[ceremony(KeysCeremonyExecutionStatus::SUCCESS)]
        )
        .is_err());
        let demo = PublicKeyConfig {
            is_demo: true,
            ..key
        };
        assert!(validate_publication_ceremonies(&[demo], &[]).is_ok());
        assert!(validate_publication_ceremonies(&[], &[]).is_ok());
    }

    #[test]
    fn manual_policy_refuses_a_demo_key_for_an_election_without_a_ceremony() {
        let demo = PublicKeyConfig {
            public_key: "demo".into(),
            is_demo: true,
            keys_ceremony_id: None,
            configuration_id: None,
        };
        let manual = CeremoniesPolicy::MANUAL_CEREMONIES;
        let automated = CeremoniesPolicy::AUTOMATED_CEREMONIES;
        let error = validate_manual_ceremony_demo_key(Some(&manual), "Senate", Some(&demo), None)
            .unwrap_err();
        assert!(error.to_string().contains(
            "Election Senate has no keys ceremony; run its keys ceremony before publishing"
        ));
        assert!(
            validate_manual_ceremony_demo_key(Some(&automated), "Senate", Some(&demo), None)
                .is_ok()
        );
        assert!(validate_manual_ceremony_demo_key(None, "Senate", Some(&demo), None).is_ok());
        assert!(validate_manual_ceremony_demo_key(
            Some(&manual),
            "Senate",
            Some(&demo),
            Some("ceremony")
        )
        .is_ok());
        let native = PublicKeyConfig {
            is_demo: false,
            keys_ceremony_id: Some("ceremony".into()),
            ..demo
        };
        assert!(validate_manual_ceremony_demo_key(
            Some(&manual),
            "Senate",
            Some(&native),
            Some("ceremony")
        )
        .is_ok());
        assert_eq!(
            event_ceremonies_policy(Some(
                &serde_json::json!({"ceremonies_policy": "manual-ceremonies"})
            )),
            Some(CeremoniesPolicy::MANUAL_CEREMONIES)
        );
        assert_eq!(event_ceremonies_policy(Some(&serde_json::json!({}))), None);
    }

    #[test]
    fn stale_demo_publication_cannot_bypass_an_assigned_keys_ceremony() {
        let demo = PublicKeyConfig {
            public_key: "demo".into(),
            is_demo: true,
            keys_ceremony_id: None,
            configuration_id: None,
        };
        assert!(validate_election_ceremony_binding(Some(&demo), Some("ceremony"), &[]).is_err());
        assert!(validate_election_ceremony_binding(None, Some("ceremony"), &[]).is_err());
        assert!(validate_election_ceremony_binding(Some(&demo), None, &[]).is_ok());
        let native = PublicKeyConfig {
            is_demo: false,
            keys_ceremony_id: Some("ceremony".into()),
            ..demo
        };
        assert!(validate_election_ceremony_binding(Some(&native), Some("ceremony"), &[]).is_ok());
        assert!(validate_election_ceremony_binding(Some(&native), Some("other"), &[]).is_err());
    }

    #[test]
    fn a_publication_without_a_completed_ceremonys_key_is_refused_as_such() {
        let ceremony = |execution_status: KeysCeremonyExecutionStatus| -> KeysCeremony {
            serde_json::from_value(serde_json::json!({
                "id": "ceremony", "tenant_id": "tenant", "election_event_id": "event",
                "trustee_ids": [], "threshold": 2, "execution_status": execution_status.to_string(),
                "status": {"public_key": "joint-key", "public_key_hash": "verified-hash", "logs": [], "trustees": []}
            })).unwrap()
        };
        let demo = PublicKeyConfig {
            public_key: "demo".into(),
            is_demo: true,
            keys_ceremony_id: None,
            configuration_id: None,
        };
        let other = PublicKeyConfig {
            public_key: "old-key".into(),
            is_demo: false,
            keys_ceremony_id: Some("old-ceremony".into()),
            configuration_id: None,
        };
        let reasons = |key: Option<&PublicKeyConfig>, ceremonies: &[KeysCeremony]| {
            validate_election_ceremony_binding(key, Some("ceremony"), ceremonies)
                .unwrap_err()
                .downcast::<BallotPublicationValidationError>()
                .unwrap()
                .reasons
        };
        // After the ceremony completed, a publication without its verified
        // key is still refused. The reason states only which key the ballots
        // carry, not when the publication was generated.
        let completed = [ceremony(KeysCeremonyExecutionStatus::SUCCESS)];
        for (key, carried) in [
            (Some(&demo), "a demo key"),
            (None, "no key"),
            (Some(&other), "another ceremony's key"),
        ] {
            let reasons = reasons(key, &completed);
            assert_eq!(
                reasons,
                vec![format!(
                    "Keys ceremony ceremony has completed, but this publication's ballots carry {carried}, not that ceremony's verified joint public key. Generate a new publication with that key and publish that one."
                )]
            );
            assert!(!reasons[0].contains("before"), "{reasons:?}");
            assert!(!reasons[0].contains("must complete"), "{reasons:?}");
        }
        // While the ceremony is not complete, the refusal is unchanged.
        for status in [
            KeysCeremonyExecutionStatus::IN_PROGRESS,
            KeysCeremonyExecutionStatus::FAILED,
        ] {
            let reasons = reasons(Some(&demo), &[ceremony(status)]);
            assert!(
                reasons[0].contains("must complete before ballot publication"),
                "{reasons:?}"
            );
        }
        assert!(reasons(Some(&demo), &[])[0].contains("must complete before ballot publication"));
    }

    fn keys_ceremony(id: &str, execution_status: &str, status: Value) -> KeysCeremony {
        serde_json::from_value(json!({
            "id": id, "tenant_id": "tenant", "election_event_id": "event",
            "trustee_ids": [], "threshold": 2, "execution_status": execution_status,
            "status": status
        }))
        .unwrap()
    }

    fn verified_status() -> Value {
        json!({"public_key": "joint-key", "public_key_hash": "verified-hash", "logs": [], "trustees": []})
    }

    #[test]
    fn an_elections_keys_are_ready_only_with_a_completed_ceremony_or_none_needed() {
        use ElectionKeysReadiness::*;
        let manual = CeremoniesPolicy::MANUAL_CEREMONIES;
        let automated = CeremoniesPolicy::AUTOMATED_CEREMONIES;
        let completed = [keys_ceremony("done", "SUCCESS", verified_status())];

        assert_eq!(
            election_keys_readiness(Some(&manual), None, &completed),
            KeysCeremonyMissing
        );
        assert_eq!(
            election_keys_readiness(Some(&automated), None, &completed),
            Ready
        );
        assert_eq!(election_keys_readiness(None, None, &completed), Ready);
        for policy in [Some(&manual), Some(&automated), None] {
            assert_eq!(
                election_keys_readiness(policy, Some("done"), &completed),
                Ready
            );
        }

        for status in [
            "USER_CONFIGURATION",
            "STARTED",
            "IN_PROGRESS",
            "FAILED",
            "CANCELLED",
        ] {
            let ceremonies = [keys_ceremony("ceremony", status, verified_status())];
            assert_eq!(
                election_keys_readiness(Some(&manual), Some("ceremony"), &ceremonies),
                KeysCeremonyUnfinished,
                "{status}"
            );
        }
        for field in ["public_key", "public_key_hash"] {
            let mut status = verified_status();
            status[field] = Value::Null;
            let ceremonies = [keys_ceremony("ceremony", "SUCCESS", status)];
            assert_eq!(
                election_keys_readiness(Some(&automated), Some("ceremony"), &ceremonies),
                KeysCeremonyUnfinished,
                "{field}"
            );
        }
        let mut empty_hash = verified_status();
        empty_hash["public_key_hash"] = json!("");
        assert_eq!(
            election_keys_readiness(
                None,
                Some("ceremony"),
                &[keys_ceremony("ceremony", "SUCCESS", empty_hash)]
            ),
            KeysCeremonyUnfinished
        );
        assert_eq!(
            election_keys_readiness(Some(&manual), Some("gone"), &completed),
            KeysCeremonyUnfinished
        );
        let unreadable = [
            keys_ceremony("ceremony", "SUCCESS", json!("not a status")),
            keys_ceremony("other", "NOT_A_STATUS", verified_status()),
        ];
        for id in ["ceremony", "other"] {
            assert_eq!(
                election_keys_readiness(None, Some(id), &unreadable),
                KeysCeremonyUnfinished,
                "{id}"
            );
        }
    }

    #[test]
    fn skip_reasons_are_stable_codes() {
        assert_eq!(
            ElectionKeysReadiness::KeysCeremonyMissing.to_string(),
            "keys-ceremony-missing"
        );
        assert_eq!(
            ElectionKeysReadiness::KeysCeremonyUnfinished.to_string(),
            "keys-ceremony-unfinished"
        );
        assert_eq!(
            "keys-ceremony-unfinished"
                .parse::<ElectionKeysReadiness>()
                .unwrap(),
            ElectionKeysReadiness::KeysCeremonyUnfinished
        );
        assert!("keys_ceremony_missing"
            .parse::<ElectionKeysReadiness>()
            .is_err());
    }

    fn publication_candidate(
        id: &str,
        readiness: ElectionKeysReadiness,
        voting_on_live_ballots: bool,
    ) -> PublicationCandidate {
        PublicationCandidate {
            election_id: id.into(),
            election_name: format!("Post {id}"),
            readiness,
            voting_on_live_ballots,
        }
    }

    fn skipped(id: &str, reason: &str) -> SkippedElection {
        SkippedElection {
            election_id: id.into(),
            election_name: format!("Post {id}"),
            reason: reason.into(),
        }
    }

    #[test]
    fn an_event_publication_carries_the_ready_elections_and_lists_the_rest() {
        use ElectionKeysReadiness::*;
        let (carried, left_out) = event_publication_elections(vec![
            publication_candidate("a", Ready, false),
            publication_candidate("b", KeysCeremonyMissing, false),
            publication_candidate("c", Ready, false),
            publication_candidate("d", KeysCeremonyUnfinished, false),
        ]);
        assert_eq!(carried, vec!["a", "c"]);
        assert_eq!(
            left_out,
            vec![
                skipped("b", "keys-ceremony-missing"),
                skipped("d", "keys-ceremony-unfinished"),
            ]
        );
    }

    #[test]
    fn an_event_publication_never_leaves_out_an_election_whose_voting_started() {
        use ElectionKeysReadiness::*;
        let (carried, left_out) = event_publication_elections(vec![
            publication_candidate("a", Ready, false),
            publication_candidate("started", KeysCeremonyUnfinished, true),
            publication_candidate("b", KeysCeremonyMissing, false),
        ]);
        assert_eq!(carried, vec!["a", "started"]);
        assert_eq!(left_out, vec![skipped("b", "keys-ceremony-missing")]);
    }

    #[test]
    fn an_event_publication_carries_every_election_when_all_or_none_are_ready() {
        use ElectionKeysReadiness::*;
        let (carried, left_out) = event_publication_elections(vec![
            publication_candidate("a", Ready, false),
            publication_candidate("b", Ready, true),
        ]);
        assert_eq!(carried, vec!["a", "b"]);
        assert!(left_out.is_empty());

        // Before any keys ceremony the draft serves the design review, and
        // Publish still refuses it with its reasons.
        let (carried, left_out) = event_publication_elections(vec![
            publication_candidate("a", KeysCeremonyMissing, false),
            publication_candidate("b", KeysCeremonyUnfinished, false),
            publication_candidate("c", KeysCeremonyUnfinished, true),
        ]);
        assert_eq!(carried, vec!["a", "b", "c"]);
        assert!(left_out.is_empty());

        let (carried, left_out) = event_publication_elections(vec![]);
        assert!(carried.is_empty());
        assert!(left_out.is_empty());
    }

    fn publication_with(annotations: Option<Value>) -> BallotPublication {
        BallotPublication {
            id: "publication".into(),
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            labels: None,
            annotations,
            created_at: None,
            deleted_at: None,
            created_by_user_id: None,
            is_generated: None,
            election_ids: None,
            published_at: None,
            election_id: None,
        }
    }

    #[test]
    fn the_left_out_elections_are_kept_on_the_publication() {
        let left_out = vec![
            skipped("b", "keys-ceremony-missing"),
            skipped("d", "keys-ceremony-unfinished"),
        ];
        assert_eq!(skipped_elections_annotation(&[]).unwrap(), None);
        let annotations = skipped_elections_annotation(&left_out).unwrap();
        assert_eq!(
            annotations,
            Some(json!({"skipped_elections": [
                {"election_id": "b", "election_name": "Post b", "reason": "keys-ceremony-missing"},
                {"election_id": "d", "election_name": "Post d", "reason": "keys-ceremony-unfinished"}
            ]}))
        );
        let mut generated = annotations.unwrap();
        generated["ballot_files_v1"] = json!("tenant-t/event-e/publication-p");
        assert_eq!(
            publication_skipped_elections(&publication_with(Some(generated))).unwrap(),
            left_out
        );
    }

    #[test]
    fn a_publication_without_left_out_elections_reads_as_none() {
        assert!(publication_skipped_elections(&publication_with(None))
            .unwrap()
            .is_empty());
        assert!(publication_skipped_elections(&publication_with(Some(
            json!({"ballot_files_v1": "root"})
        )))
        .unwrap()
        .is_empty());
        assert!(publication_skipped_elections(&publication_with(Some(
            json!({"skipped_elections": null})
        )))
        .unwrap()
        .is_empty());
        for malformed in [
            json!({"skipped_elections": "b"}),
            json!({"skipped_elections": [{"election_id": "b"}]}),
        ] {
            assert!(
                publication_skipped_elections(&publication_with(Some(malformed.clone()))).is_err(),
                "{malformed}"
            );
        }
    }

    #[test]
    fn an_event_publish_never_withdraws_an_election_whose_voting_started() {
        let carried = vec!["a".to_string(), "started".to_string()];
        let started = |ids: &[&str]| {
            ids.iter()
                .map(|id| (id.to_string(), format!("Post {id}")))
                .collect::<Vec<_>>()
        };
        assert!(validate_event_publication_keeps_started_elections(&carried, &[]).is_ok());
        assert!(validate_event_publication_keeps_started_elections(
            &carried,
            &started(&["started"])
        )
        .is_ok());
        let reasons = validate_event_publication_keeps_started_elections(
            &carried,
            &started(&["late", "started", "later"]),
        )
        .unwrap_err()
        .downcast::<BallotPublicationValidationError>()
        .unwrap()
        .reasons;
        assert_eq!(
            reasons,
            vec![
                "Election Post late started voting after this publication was generated; generate a new publication so its ballots stay published.",
                "Election Post later started voting after this publication was generated; generate a new publication so its ballots stay published.",
            ]
        );
        assert!(validate_event_publication_keeps_started_elections(&[], &started(&["a"])).is_err());
    }

    #[test]
    fn absent_and_false_acclamation_values_are_equivalent() {
        let previous = collect_acclamation_states(&publication(json!([
            {"id": "contest-1", "name": "Mayor"}
        ])))
        .unwrap();
        let current = collect_acclamation_states(&publication(json!([
            {"id": "contest-1", "name": "Mayor", "is_acclaimed": false}
        ])))
        .unwrap();

        assert!(validate_acclamation_states(&previous, &current).is_ok());
    }

    #[test]
    fn first_publication_can_set_acclamation_values() {
        let current = collect_acclamation_states(&publication(json!([
            {"id": "contest-1", "name": "Mayor", "is_acclaimed": true}
        ])))
        .unwrap();

        assert!(validate_acclamation_states(&BTreeMap::new(), &current).is_ok());
    }

    #[test]
    fn detects_when_any_voting_channel_has_started() {
        let mut status = ElectionStatus::default();
        assert!(!election_has_started(&status));

        status.telephone_voting_period_dates.first_started_at =
            Some("2026-08-28T11:00:00Z".parse().unwrap());

        assert!(election_has_started(&status));
    }

    #[test]
    fn reports_every_changed_acclamation_value_in_contest_id_order() {
        let previous = collect_acclamation_states(&publication(json!([
            {"id": "contest-b", "name": "Council", "is_acclaimed": true},
            {"id": "contest-a", "name": "Mayor", "is_acclaimed": false}
        ])))
        .unwrap();
        let current = collect_acclamation_states(&publication(json!([
            {"id": "contest-b", "name": "Council", "is_acclaimed": false},
            {"id": "contest-a", "name": "Mayor", "is_acclaimed": true}
        ])))
        .unwrap();

        let error = validate_acclamation_states(&previous, &current).unwrap_err();
        let validation_error = error
            .downcast_ref::<BallotPublicationValidationError>()
            .unwrap();

        assert_eq!(validation_error.reasons.len(), 2);
        assert!(validation_error.reasons[0].contains("Mayor"));
        assert!(validation_error.reasons[0].contains("false to true"));
        assert!(validation_error.reasons[1].contains("Council"));
        assert!(validation_error.reasons[1].contains("true to false"));
    }

    fn candidate(contest_id: &str, candidate_id: &str) -> Value {
        json!({
            "id": candidate_id,
            "tenant_id": "tenant-1",
            "election_event_id": "event-1",
            "election_id": "election-1",
            "contest_id": contest_id,
            "name": candidate_id,
        })
    }

    fn contest(contest_id: &str, max_votes: i64, candidate_ids: &[&str]) -> Value {
        json!({
            "id": contest_id,
            "tenant_id": "tenant-1",
            "election_event_id": "event-1",
            "election_id": "election-1",
            "name": "Mayor",
            "description": "Elect the mayor",
            "max_votes": max_votes,
            "min_votes": 0,
            "winning_candidates_num": 1,
            "counting_algorithm": "plurality-at-large",
            "is_encrypted": true,
            "candidates": candidate_ids
                .iter()
                .map(|candidate_id| candidate(contest_id, candidate_id))
                .collect::<Vec<_>>(),
        })
    }

    fn area_style(area_id: &str, contests: Vec<Value>) -> Value {
        json!({
            "id": format!("style-{area_id}"),
            "tenant_id": "tenant-1",
            "election_event_id": "event-1",
            "election_id": "election-1",
            "area_id": area_id,
            "contests": contests,
        })
    }

    fn published_mayor_contest() -> Value {
        contest("contest-1", 1, &["candidate-b", "candidate-c"])
    }

    fn validation_reasons(previous: Value, current: Value) -> Vec<String> {
        let error = validate_started_elections_publication(&[previous], &current)
            .expect_err("the publication must be rejected");
        error
            .downcast_ref::<BallotPublicationValidationError>()
            .expect("a ballot publication validation error")
            .reasons
            .clone()
    }

    #[test]
    fn rejects_added_candidate_after_voting_started() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let current = json!([area_style(
            "area-1",
            vec![contest(
                "contest-1",
                1,
                &["candidate-a", "candidate-b", "candidate-c"]
            )]
        )]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("Mayor"));
        assert!(reasons[0].contains("candidates"));
    }

    #[test]
    fn rejects_replaced_candidate_id_after_voting_started() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let current = json!([area_style(
            "area-1",
            vec![contest("contest-1", 1, &["candidate-a", "candidate-c"])]
        )]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("candidates"));
    }

    #[test]
    fn rejects_changed_vote_limits_after_voting_started() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let mut changed = published_mayor_contest();
        changed["max_votes"] = json!(2);
        changed["min_votes"] = json!(1);
        let current = json!([area_style("area-1", vec![changed])]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("max_votes"));
        assert!(reasons[0].contains("min_votes"));
    }

    #[test]
    fn rejects_changed_counting_algorithm_after_voting_started() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let mut changed = published_mayor_contest();
        changed["counting_algorithm"] = json!("borda");
        let current = json!([area_style("area-1", vec![changed])]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("counting_algorithm"));
    }

    #[test]
    fn rejects_changed_vote_policy_after_voting_started() {
        let mut published = published_mayor_contest();
        published["presentation"] = json!({"blank_vote_policy": "allowed"});
        let previous = json!([area_style("area-1", vec![published])]);
        let mut changed = published_mayor_contest();
        changed["presentation"] = json!({"blank_vote_policy": "not-allowed"});
        let current = json!([area_style("area-1", vec![changed])]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("blank_vote_policy"));
    }

    #[test]
    fn rejects_changed_encoding_mode_after_voting_started() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let mut changed = area_style("area-1", vec![published_mayor_contest()]);
        changed["multi_contest_encoding_mode"] = json!("expanded-capacity");
        let current = json!([changed]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("area-1"));
        assert!(reasons[0].contains("multi_contest_encoding_mode"));
    }

    #[test]
    fn rejects_contest_added_to_area_after_voting_started() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let current = json!([area_style(
            "area-1",
            vec![
                published_mayor_contest(),
                contest("contest-2", 1, &["candidate-d"])
            ]
        )]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("area-1"));
        assert!(reasons[0].contains("contest_ids"));
    }

    #[test]
    fn rejects_missing_area_after_voting_started() {
        let previous = json!([
            area_style("area-1", vec![published_mayor_contest()]),
            area_style("area-2", vec![published_mayor_contest()])
        ]);
        let current = json!([area_style("area-1", vec![published_mayor_contest()])]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("area-2"));
    }

    /// What the old check, keeping every published style, said of ballots
    /// with repeated areas and contests: the first of each counts, and a
    /// contest is named as in the first ballot where it changed.
    #[test]
    fn repeated_areas_and_contests_decode_as_when_every_style_was_kept() {
        let styles = |styles: &[Value]| -> Vec<BallotStyle> {
            styles
                .iter()
                .map(|style| slates::read_ballot_style(style).unwrap())
                .collect()
        };
        let named = |name: &str, max_votes: i64| {
            let mut contest = published_mayor_contest();
            contest["name"] = json!(name);
            contest["max_votes"] = json!(max_votes);
            contest
        };
        let other = || contest("contest-2", 1, &["candidate-d"]);
        let published = styles(&[
            area_style("area-1", vec![named("Mayor", 1), other()]),
            area_style("area-1", vec![named("Mayor", 9)]),
            area_style("area-2", vec![named("Mayor", 1), named("Mayor", 2)]),
            area_style("area-3", vec![named("Mayor", 1)]),
        ]);
        // As published, with the contests of area-1 in another order: only
        // the repeated contest of area-2 differs from itself.
        let same = styles(&[
            area_style("area-1", vec![other(), named("Mayor", 1)]),
            area_style("area-2", vec![named("Mayor", 1), named("Mayor", 2)]),
            area_style("area-3", vec![named("Mayor", 1), named("Mayor", 3)]),
        ]);
        let error = validate_decoding(&published, &same).unwrap_err();
        assert!(error.to_string().contains("max_votes"), "{error}");
        // The names come from the first changed ballot given, not the first
        // in area order, and only a repeated area's first ballot counts.
        let changed = styles(&[
            area_style("area-3", vec![named("Mayor of three", 4)]),
            area_style("area-1", vec![named("Mayor of one", 1)]),
            area_style("area-1", vec![named("Mayor of one", 5)]),
            area_style("area-9", vec![named("Mayor of nine", 5)]),
        ]);
        let error = validate_decoding(&published, &changed).unwrap_err();
        let reasons = &error
            .downcast_ref::<BallotPublicationValidationError>()
            .unwrap()
            .reasons;
        assert_eq!(reasons.len(), 3, "{reasons:?}");
        assert!(reasons[0].contains("area-1") && reasons[0].contains("contest_ids"));
        assert!(reasons[1].contains("Area area-2 has no ballot style"));
        assert!(reasons[2].contains("Mayor of three"));
        // No published ballots, or no new ones.
        assert!(validate_decoding(&[], &changed).is_ok());
        assert!(validate_decoding(&published, &[]).is_err());
    }

    #[test]
    fn reports_a_contest_changed_in_several_areas_once() {
        let previous = json!([
            area_style("area-1", vec![published_mayor_contest()]),
            area_style("area-2", vec![published_mayor_contest()])
        ]);
        let mut changed = published_mayor_contest();
        changed["max_votes"] = json!(2);
        let current = json!([
            area_style("area-1", vec![changed.clone()]),
            area_style("area-2", vec![changed])
        ]);

        let reasons = validation_reasons(previous, current);

        assert_eq!(reasons.len(), 1);
    }

    #[test]
    fn allows_text_changes_after_voting_started() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let mut changed = published_mayor_contest();
        changed["description"] = json!("Elect the mayor for four years");
        changed["candidates"][0]["description"] = json!("Former councillor");
        let current = json!([area_style("area-1", vec![changed])]);

        assert!(validate_started_elections_publication(&[previous], &current).is_ok());
    }

    #[test]
    fn allows_unset_values_that_decode_like_their_defaults() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let mut explicit = area_style("area-1", vec![published_mayor_contest()]);
        explicit["multi_contest_encoding_mode"] = json!("legacy");
        let current = json!([explicit]);

        assert!(validate_started_elections_publication(&[previous], &current).is_ok());
    }

    #[test]
    fn allows_new_area_after_voting_started() {
        let previous = json!([area_style("area-1", vec![published_mayor_contest()])]);
        let current = json!([
            area_style("area-1", vec![published_mayor_contest()]),
            area_style("area-2", vec![published_mayor_contest()])
        ]);

        assert!(validate_started_elections_publication(&[previous], &current).is_ok());
    }

    #[test]
    fn allows_any_change_when_no_election_has_started() {
        let current = json!([area_style(
            "area-1",
            vec![contest("contest-1", 3, &["candidate-a"])]
        )]);

        assert!(validate_started_elections_publication(&[], &current).is_ok());
    }

    fn keyed_style(election_id: &str, key: &str, is_demo: bool, ceremony: Option<&str>) -> Value {
        let mut style = area_style("area-1", vec![published_mayor_contest()]);
        style["election_id"] = json!(election_id);
        style["public_key"] = json!({
            "public_key": key,
            "is_demo": is_demo,
            "keys_ceremony_id": ceremony,
        });
        style
    }

    const KEY_CHANGE: &str = "Election election-1 has already started voting with a different public key; publish to a new election instead of changing its key";

    #[test]
    fn started_election_keeping_its_key_is_allowed() {
        let previous = json!([keyed_style("election-1", "key-a", false, Some("c-1"))]);
        let current = json!([keyed_style("election-1", "key-a", false, Some("c-1"))]);

        assert!(validate_started_elections_publication(&[previous], &current).is_ok());
    }

    #[test]
    fn started_election_changing_its_real_key_is_refused() {
        let previous = json!([keyed_style("election-1", "key-a", false, Some("c-1"))]);
        let current = json!([keyed_style("election-1", "key-b", false, Some("c-1"))]);

        assert_eq!(
            validation_reasons(previous, current),
            vec![KEY_CHANGE.to_string()]
        );
    }

    #[test]
    fn started_election_changing_its_ceremony_is_refused() {
        let previous = json!([keyed_style("election-1", "key-a", false, Some("c-1"))]);
        let current = json!([keyed_style("election-1", "key-a", false, Some("c-2"))]);

        assert_eq!(
            validation_reasons(previous, current),
            vec![KEY_CHANGE.to_string()]
        );
    }

    #[test]
    fn other_started_election_does_not_block_a_not_started_elections_key_change() {
        // election-2 (Y) started; election-1 (X) has not, so only Y is checked.
        let previous = json!([keyed_style("election-2", "key-a", false, Some("c-2"))]);
        let current = json!([
            keyed_style("election-2", "key-a", false, Some("c-2")),
            keyed_style("election-1", "key-b", false, Some("c-1")),
        ]);

        assert!(validate_started_elections_publication(&[previous], &current).is_ok());
        assert!(validate_started_elections_publication(&[], &current).is_ok());
    }

    #[test]
    fn started_election_moving_from_demo_to_ceremony_key_is_allowed() {
        // A demo key keeps the portal in demo mode, which casts no votes.
        let previous = json!([keyed_style("election-1", "demo-key", true, None)]);
        let current = json!([keyed_style("election-1", "joint-key", false, Some("c-1"))]);

        assert!(validate_started_elections_publication(&[previous], &current).is_ok());
    }

    #[test]
    fn started_election_moving_from_demo_to_another_demo_key_is_allowed() {
        let previous = json!([keyed_style("election-1", "demo-key", true, None)]);
        let current = json!([keyed_style("election-1", "demo-key-2", true, None)]);

        assert!(validate_started_elections_publication(&[previous], &current).is_ok());
    }

    #[test]
    fn started_election_moving_from_ceremony_to_demo_key_is_refused() {
        let previous = json!([keyed_style("election-1", "joint-key", false, Some("c-1"))]);
        let current = json!([keyed_style("election-1", "demo-key", true, None)]);

        assert_eq!(
            validation_reasons(previous, current),
            vec![KEY_CHANGE.to_string()]
        );
    }

    #[test]
    fn rejects_inconsistent_values_within_one_publication() {
        let result = collect_acclamation_states(&json!([
            {"contests": [{"id": "contest-1", "is_acclaimed": false}]},
            {"contests": [{"id": "contest-1", "is_acclaimed": true}]}
        ]));

        assert!(result.is_err());
    }

    #[test]
    fn a_missing_or_null_election_status_has_not_started() {
        assert!(!election_status_has_started(None));
        assert!(!election_status_has_started(Some(&Value::Null)));
        assert!(!election_status_has_started(Some(&json!({}))));
    }

    #[test]
    fn a_readable_election_status_has_started_once_a_channel_opened() {
        assert!(!election_status_has_started(Some(&json!({
            "voting_status": "NOT_STARTED"
        }))));
        assert!(election_status_has_started(Some(&json!({
            "voting_status": "OPEN",
            "voting_period_dates": {"first_started_at": "2026-12-07T08:00:00Z"}
        }))));
        assert!(election_status_has_started(Some(&json!({
            "kiosk_voting_period_dates": {"first_started_at": "2026-12-07T08:00:00Z"}
        }))));
    }

    #[test]
    fn an_unreadable_election_status_counts_as_started() {
        assert!(election_status_has_started(Some(&json!("open"))));
        assert!(election_status_has_started(Some(&json!({
            "voting_status": "SOMETIMES"
        }))));
        assert!(election_status_has_started(Some(&json!({
            "voting_period_dates": {"first_started_at": 42}
        }))));
    }

    fn ballot_publication(
        id: &str,
        election_id: Option<&str>,
        election_ids: &[&str],
        published: bool,
        retired: bool,
    ) -> BallotPublication {
        BallotPublication {
            id: id.into(),
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            labels: None,
            annotations: None,
            created_at: None,
            deleted_at: retired.then(Local::now),
            created_by_user_id: None,
            is_generated: Some(true),
            election_ids: Some(election_ids.iter().map(|id| id.to_string()).collect()),
            published_at: published.then(Local::now),
            election_id: election_id.map(str::to_string),
        }
    }

    #[test]
    fn an_event_publish_retires_the_ballots_of_the_elections_it_leaves_out() {
        let publishing = ballot_publication("new", None, &["a"], false, false);
        let publications = [
            ballot_publication("event", None, &["a", "b"], true, false),
            ballot_publication("post", Some("c"), &["c"], true, false),
            publishing.clone(),
        ];
        assert_eq!(
            retired_left_out_ballots(&publishing, &publications),
            vec![
                ("event".to_string(), vec!["b".to_string()]),
                ("post".to_string(), vec!["c".to_string()]),
            ]
        );
    }

    #[test]
    fn an_event_publish_carrying_every_published_election_retires_none() {
        let publishing = ballot_publication("new", None, &["a", "b"], false, false);
        let publications = [
            ballot_publication("event", None, &["a", "b"], true, false),
            ballot_publication("post", Some("b"), &["b"], true, false),
        ];
        assert!(retired_left_out_ballots(&publishing, &publications).is_empty());
    }

    #[test]
    fn drafts_and_retired_publications_publish_no_ballots_to_retire() {
        let publishing = ballot_publication("new", None, &["a"], false, false);
        let publications = [
            ballot_publication("draft", None, &["a", "b"], false, false),
            ballot_publication("retired", None, &["a", "b"], true, true),
            ballot_publication("none", None, &[], true, false),
        ];
        assert!(retired_left_out_ballots(&publishing, &publications).is_empty());
    }

    #[test]
    fn an_election_publish_retires_no_left_out_ballots() {
        let publishing = ballot_publication("new", Some("a"), &["a"], false, false);
        let publications = [ballot_publication("post", Some("b"), &["b"], true, false)];
        assert!(retired_left_out_ballots(&publishing, &publications).is_empty());
    }

    #[test]
    fn acclamation_is_collected_across_styles_of_two_elections() {
        let states = collect_acclamation_states(&json!([
            {"election_id": "election-1", "contests": [{"id": "contest-1", "is_acclaimed": true}]},
            {"election_id": "election-2", "contests": [{"id": "contest-2"}]},
            {"election_id": "election-1", "contests": [{"id": "contest-1", "is_acclaimed": true}]},
        ]))
        .unwrap();

        assert_eq!(states.len(), 2);
        assert!(states["contest-1"].is_acclaimed);
        assert!(!states["contest-2"].is_acclaimed);
    }

    #[test]
    fn a_later_style_cannot_disagree_on_acclamation() {
        assert!(collect_acclamation_states(&json!([
            {"contests": [{"id": "contest-1", "is_acclaimed": true}]},
            {"contests": [{"id": "contest-2"}]},
            {"contests": [{"id": "contest-1", "is_acclaimed": false}]},
        ]))
        .is_err());
    }

    #[tokio::test]
    #[ignore = "requires disposable PostgreSQL; use scripts/test_ballot_files.py"]
    async fn publication_styles_are_read_once_a_page_at_a_time() -> Result<()> {
        use deadpool_postgres::{Manager, Pool};
        use std::collections::BTreeSet;
        use uuid::Uuid;

        let config = std::env::var("BALLOT_FILES_TEST_DSN")?.parse::<tokio_postgres::Config>()?;
        let pool = Pool::builder(Manager::new(config, tokio_postgres::NoTls))
            .max_size(1)
            .build()?;
        let mut db = pool.get().await?;
        db.batch_execute("DROP SCHEMA IF EXISTS sequent_backend CASCADE; CREATE SCHEMA sequent_backend;
            CREATE TABLE sequent_backend.ballot_style(id uuid PRIMARY KEY, tenant_id uuid, election_event_id uuid, election_id uuid, area_id uuid, ballot_eml text, ballot_publication_id uuid);").await?;
        db.batch_execute(include_str!(
            "../../../../../hasura/migrations/backend-db/1788909000000_ballot_publication_style_index/up.sql"
        ))
        .await?;

        let (tenant, event, publication) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let elections = [Uuid::new_v4(), Uuid::new_v4()];
        let insert = "INSERT INTO sequent_backend.ballot_style(id,tenant_id,election_event_id,election_id,area_id,ballot_eml,ballot_publication_id) VALUES ($1,$2,$3,$4,$5,$6,$7)";
        // 130 styles of two elections; 20 have no EML or an unreadable one.
        let mut readable: [BTreeSet<String>; 2] = Default::default();
        for index in 0..130 {
            let election = index % 2;
            let id = Uuid::new_v4();
            let ballot_eml = match index % 13 {
                0 => None,
                1 => Some("not json".to_owned()),
                _ => {
                    readable[election].insert(id.to_string());
                    Some(json!({ "id": id }).to_string())
                }
            };
            db.execute(
                insert,
                &[
                    &id,
                    &tenant,
                    &event,
                    &elections[election],
                    &Uuid::new_v4(),
                    &ballot_eml,
                    &publication,
                ],
            )
            .await?;
        }
        // A style of another publication is never read.
        db.execute(
            insert,
            &[
                &Uuid::new_v4(),
                &tenant,
                &event,
                &elections[0],
                &Uuid::new_v4(),
                &Some(json!({ "id": "other" }).to_string()),
                &Uuid::new_v4(),
            ],
        )
        .await?;

        let tx = db.transaction().await?;
        let (tenant, event, publication) = (
            tenant.to_string(),
            event.to_string(),
            publication.to_string(),
        );
        let all: BTreeSet<String> = readable.iter().flatten().cloned().collect();
        let filters = [
            (None, &all),
            (Some(elections[0].to_string()), &readable[0]),
            (Some(elections[1].to_string()), &readable[1]),
        ];
        for page_size in [1, 64, 65, 110, 128, 130, 1000] {
            for (election_id, expected) in &filters {
                let mut visited = Vec::new();
                for_each_publication_style(
                    &tx,
                    &tenant,
                    &event,
                    &publication,
                    election_id.as_deref(),
                    page_size,
                    |_, ballot_style| {
                        visited.push(ballot_style["id"].as_str().context("style id")?.to_owned());
                        Ok(())
                    },
                )
                .await?;
                assert_eq!(
                    visited.len(),
                    expected.len(),
                    "page size {page_size}, {election_id:?}"
                );
                assert_eq!(&visited.into_iter().collect::<BTreeSet<_>>(), *expected);
            }

            let mut visits = 0;
            for_each_publication_style(
                &tx,
                &tenant,
                &event,
                &Uuid::new_v4().to_string(),
                None,
                page_size,
                |_, _| {
                    visits += 1;
                    Ok(())
                },
            )
            .await?;
            assert_eq!(visits, 0, "page size {page_size}");
        }
        Ok(())
    }

    #[ignore = "requires disposable PostgreSQL; use scripts/test_ballot_files.py"]
    #[tokio::test]
    async fn paged_decoding_check_says_what_keeping_every_style_said() -> Result<()> {
        use deadpool_postgres::{Manager, Pool};

        const AREAS: usize = 150;
        let config = std::env::var("BALLOT_FILES_TEST_DSN")?.parse::<tokio_postgres::Config>()?;
        let pool = Pool::builder(Manager::new(config, tokio_postgres::NoTls))
            .max_size(1)
            .build()?;
        let mut db = pool.get().await?;
        db.batch_execute("DROP SCHEMA IF EXISTS sequent_backend CASCADE; CREATE SCHEMA sequent_backend;
            CREATE TABLE sequent_backend.ballot_style(id uuid PRIMARY KEY, tenant_id uuid, election_event_id uuid, election_id uuid, area_id uuid, ballot_eml text, ballot_publication_id uuid);").await?;
        let tx = db.transaction().await?;
        let (tenant, event, election) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let style = |area: usize, name: &str, max_votes: i64| {
            let mut mayor = published_mayor_contest();
            mayor["name"] = json!(name);
            mayor["max_votes"] = json!(max_votes);
            let mut style = area_style(&format!("area-{area}"), vec![mayor]);
            style["id"] = json!(Uuid::new_v4());
            Some(style.to_string())
        };
        let base: Vec<Option<String>> = (0..AREAS).map(|area| style(area, "Mayor", 1)).collect();
        let with = |change: &dyn Fn(&mut Vec<Option<String>>)| {
            let mut styles = base.clone();
            change(&mut styles);
            styles
        };
        // The new styles, and how many problems they are refused for.
        let cases: Vec<(&str, Vec<Option<String>>, usize)> = vec![
            ("same", base.clone(), 0),
            (
                "one changed",
                with(&|s| s[AREAS - 1] = style(AREAS - 1, "Mayor", 2)),
                1,
            ),
            (
                "every one changed",
                (0..AREAS)
                    .map(|area| {
                        let changed = style(area, &format!("Mayor of {area}"), 3)?;
                        let mut value: Value = serde_json::from_str(&changed).ok()?;
                        value["multi_contest_encoding_mode"] = json!("expanded-capacity");
                        Some(value.to_string())
                    })
                    .collect(),
                AREAS + 1,
            ),
            ("one missing", with(&|s| drop(s.remove(7))), 1),
            ("one extra", with(&|s| s.push(style(AREAS, "Mayor", 5))), 0),
            ("one twice", with(&|s| s.push(base[3].clone())), 0),
            ("one without EML", with(&|s| s[9] = None), 1),
            ("one not JSON", with(&|s| s[9] = Some("not json".into())), 1),
            ("none", Vec::new(), AREAS),
        ];
        let ids = [tenant.to_string(), event.to_string()];
        let mut store = Vec::new();
        for styles in std::iter::once(&base).chain(cases.iter().map(|(_, styles, _)| styles)) {
            let publication = Uuid::new_v4();
            for ballot_eml in styles {
                tx.execute(
                    "INSERT INTO sequent_backend.ballot_style(id,tenant_id,election_event_id,election_id,area_id,ballot_eml,ballot_publication_id) VALUES ($1,$2,$3,$4,$5,$6,$7)",
                    &[&Uuid::new_v4(), &tenant, &event, &election, &Uuid::new_v4(), ballot_eml, &publication],
                )
                .await?;
            }
            store.push(publication.to_string());
        }
        let published = store.remove(0);
        let reader = StyleReader {
            transaction: &tx,
            tenant_id: &ids[0],
            election_event_id: &ids[1],
        };
        for ((case, _, problems), publication) in cases.iter().zip(&store) {
            let mut check = DecodingCheck::default();
            let mut whole = WholeDecodingCheck::default();
            for_each_publication_style(
                &tx,
                &ids[0],
                &ids[1],
                &published,
                None,
                VALIDATION_PAGE_SIZE,
                |id, stored| {
                    let style = slates::read_ballot_style(stored)?;
                    whole.add_published(&style);
                    check.add_published(id, &style)
                },
            )
            .await?;
            for_each_publication_style(
                &tx,
                &ids[0],
                &ids[1],
                publication,
                None,
                VALIDATION_PAGE_SIZE,
                |id, stored| {
                    let style = slates::read_ballot_style(stored)?;
                    whole.add_current(&style)?;
                    check.add_current(id, &style)
                },
            )
            .await?;
            check.compare_differing(reader).await?;
            assert!(check.differing.is_empty(), "{case}");
            let (check, whole) = (check.validate(), whole.validate());
            assert_eq!(
                check.as_ref().map_err(ToString::to_string),
                whole.as_ref().map_err(ToString::to_string),
                "{case}"
            );
            let refused = check.err().map_or(0, |error| {
                error
                    .downcast_ref::<BallotPublicationValidationError>()
                    .map_or(usize::MAX, |refused| refused.reasons.len())
            });
            assert_eq!(refused, *problems, "{case}");
        }

        // A style that was listed and is gone is an error, not a match.
        let gone = Uuid::new_v4();
        let error = reader
            .read_emls(&[gone], &mut |_, _| Ok(()))
            .await
            .unwrap_err();
        assert!(error.to_string().contains(&gone.to_string()), "{error}");
        Ok(())
    }
}
