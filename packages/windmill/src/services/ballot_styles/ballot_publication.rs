// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::ballot_publication::{
    get_ballot_publication_by_id, get_newer_published_ballot_publication, get_previous_publication,
    get_previous_publication_election, insert_ballot_publication, lock_publication_event,
    merge_ballot_publication_annotations, soft_delete_other_ballot_publications,
    update_ballot_publication,
};
use crate::postgres::ballot_style::{
    get_publication_ballot_eml_page, get_publication_ballot_styles,
};
use crate::postgres::contest::export_contests;
use crate::postgres::election::{get_election_by_id, get_elections_ids, update_election_status};
use crate::postgres::election_event::{get_election_event_by_id, update_election_event_status};
use crate::services::celery_app::get_celery_app;
use crate::services::election_event_board::get_election_event_board;
use crate::services::election_event_status::{get_election_event_status, get_election_status};
use crate::services::electoral_log::*;
use crate::services::tasks_execution::{
    post as post_task_execution, update_fail as update_task_execution_fail,
};
use crate::tasks::update_election_event_ballot_styles::update_election_event_ballot_styles;
use crate::types::tasks::ETasksExecution;
use anyhow::{anyhow, Context, Result};
use chrono::{Local, Utc};
use deadpool_postgres::Transaction;
use sequent_core::ballot::{ElectionEventStatus, ElectionStatus};
use sequent_core::serialization::deserialize_with_path::*;
use sequent_core::services::connection;
use sequent_core::services::date::ISO8601;
use sequent_core::types::hasura::core::{BallotPublication, TasksExecution};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use thiserror::Error;
use tracing::{event, instrument, Level};

use super::ballot_style;
use super::slates;

const VALIDATION_PAGE_SIZE: i64 = 64;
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
    pub(super) fn new(reasons: Vec<String>) -> Self {
        let message = format!(
            "Ballot publication validation failed:\n- {}",
            reasons.join("\n- ")
        );
        Self { reasons, message }
    }
}

/// Add the acclamation value of each contest in a stored ballot style.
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

/// For each election in `ballot_publication` whose voting has started, its
/// latest published publication.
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
        let election_status = get_election_status(election.status).unwrap_or_default();
        if !election_has_started(&election_status) {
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

/// Call `visit` with each stored ballot style of a publication, optionally of
/// one election only. Styles are read a page at a time, so a publication with
/// thousands of areas is never held in memory at once. As in
/// [`get_publication_json`], a style without a readable EML is skipped.
async fn for_each_publication_style(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication_id: &str,
    election_id: Option<&str>,
    page_size: i64,
    mut visit: impl FnMut(&Value) -> Result<()>,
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
        for ballot_eml in page.into_iter().filter_map(|(_, ballot_eml)| ballot_eml) {
            if let Ok(ballot_style) = deserialize_str::<Value>(&ballot_eml) {
                visit(&ballot_style)?;
            }
        }
    }
}

/// Check a generated publication's stored ballot styles before it goes live:
/// their slates must be valid, and elections whose voting has started can't
/// change their contests' acclamation values or their slates.
async fn validate_publication_styles(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    ballot_publication: &BallotPublication,
) -> Result<()> {
    let contests = export_contests(hasura_transaction, tenant_id, election_event_id).await?;
    let mut current_acclamation = BTreeMap::new();
    let mut current_slates = slates::StoredSlatesCheck::new(&contests);
    for_each_publication_style(
        hasura_transaction,
        tenant_id,
        election_event_id,
        &ballot_publication.id,
        None,
        VALIDATION_PAGE_SIZE,
        |ballot_style| {
            add_acclamation_states(&mut current_acclamation, ballot_style)?;
            current_slates.add(ballot_style)
        },
    )
    .await?;
    let current_slates = current_slates.validate()?;

    let mut previous_acclamation = BTreeMap::new();
    let mut previous_slates = BTreeMap::new();
    for (election_id, publication_id) in started_elections_publications(
        hasura_transaction,
        tenant_id,
        election_event_id,
        ballot_publication,
    )
    .await?
    {
        let mut publication_acclamation = BTreeMap::new();
        for_each_publication_style(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &publication_id,
            Some(&election_id),
            VALIDATION_PAGE_SIZE,
            |ballot_style| {
                add_acclamation_states(&mut publication_acclamation, ballot_style)?;
                slates::record_published_slates(&mut previous_slates, ballot_style)
            },
        )
        .await?;
        merge_acclamation_states(&mut previous_acclamation, publication_acclamation)?;
    }

    validate_acclamation_states(&previous_acclamation, &current_acclamation)?;
    slates::validate_slates_unchanged(&previous_slates, &current_slates)
}

#[instrument(skip(hasura_transaction), err)]
async fn get_election_ids_for_publication(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    election_id_opt: Option<String>,
) -> Result<Vec<String>> {
    if let Some(election_id) = election_id_opt {
        return Ok(vec![election_id]);
    }
    let elections_ids =
        get_elections_ids(hasura_transaction, &tenant_id, &election_event_id).await?;

    Ok(elections_ids)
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

    let election_ids = get_election_ids_for_publication(
        hasura_transaction,
        tenant_id.clone(),
        election_event_id.clone(),
        election_id.clone(),
    )
    .await?;

    let ballot_publication = insert_ballot_publication(
        hasura_transaction,
        &tenant_id.clone(),
        &election_event_id.clone(),
        election_ids.clone(),
        user_id.clone(),
        election_id.clone(),
    )
    .await?
    .with_context(|| "can't find inserted ballot publication")?;

    let task_execution = post_task_execution(
        &tenant_id,
        Some(&election_event_id),
        ETasksExecution::GENERATE_BALLOT_PUBLICATION,
        executer_name,
    )
    .await
    .context("Failed to insert task execution record")?;

    // Publish History finds the progress of the generation, or why it failed,
    // through this annotation.
    if let Err(error) = merge_ballot_publication_annotations(
        hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication.id,
        &json!({ TASK_EXECUTION_ANNOTATION: task_execution.id }),
    )
    .await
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
            Some(user_id),
            Some(username),
        )
        .await
        .map_err(|e| anyhow!("error posting to the electoral log: {e}"))?;
    Ok(())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_publication_json(
    hasura_transaction: &Transaction<'_>,
    tenant_id: String,
    election_event_id: String,
    ballot_publication_id: String,
    election_id: Option<String>,
    area_id: Option<String>,
    limit: Option<usize>,
) -> Result<Value> {
    let ballot_style = get_publication_ballot_styles(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &ballot_publication_id,
        area_id.as_deref(),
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

    // What it replaced or, while it waits, what it would replace now: another
    // publication may have been published after this one was created.
    let published_before = ballot_publication
        .published_at
        .or_else(|| Some(Utc::now().with_timezone(&Local)));

    let previous_publication_id = if let Some(election_id) = ballot_publication.election_id.clone()
    {
        get_previous_publication_election(
            &hasura_transaction,
            &tenant_id,
            &election_event_id,
            published_before,
            &election_id,
        )
        .await?
        .map(|pub_data| pub_data.id)
        .ok_or_else(|| {
            anyhow!(
                "Can't find ballot publication for election id {}",
                election_id
            )
        })
        .with_context(|| "Error retrieving previous ballot publication for election")
        .ok()
    } else {
        get_previous_publication(
            &hasura_transaction,
            &tenant_id,
            &election_event_id,
            published_before,
        )
        .await?
        .map(|pub_data| pub_data.id)
        .ok_or_else(|| anyhow!("Can't find ballot publication"))
        .with_context(|| "Error retrieving previous ballot publication")
        .ok()
    };

    let current_json = get_publication_json(
        &hasura_transaction,
        tenant_id.clone(),
        election_event_id.clone(),
        ballot_publication.id.clone(),
        ballot_publication.election_id.clone(),
        None,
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
            None,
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

    fn publication(contests: Value) -> Value {
        json!([{ "contests": contests }])
    }

    fn collect_acclamation_states(
        publication: &Value,
    ) -> Result<BTreeMap<String, ContestAcclamationState>> {
        let mut states = BTreeMap::new();
        for ballot_style in publication.as_array().unwrap() {
            add_acclamation_states(&mut states, ballot_style)?;
        }
        Ok(states)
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

    #[test]
    fn rejects_inconsistent_values_within_one_publication() {
        let result = collect_acclamation_states(&json!([
            {"contests": [{"id": "contest-1", "is_acclaimed": false}]},
            {"contests": [{"id": "contest-1", "is_acclaimed": true}]}
        ]));

        assert!(result.is_err());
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
                    |ballot_style| {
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
                |_| {
                    visits += 1;
                    Ok(())
                },
            )
            .await?;
            assert_eq!(visits, 0, "page size {page_size}");
        }
        Ok(())
    }
}
