// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use rocket::http::Status;
use sequent_core::types::ceremonies::{
    TallyExecutionStatus, TallyResolution, TallySessionResolution, TallySessionResolutionData,
    TallySessionResolutionStatus, TallySessionResolutionType,
};
use sequent_core::types::results::{PROCESS_RESULTS, TIE_BREAK};
use serde_json::Value;
use std::collections::HashMap;
use thiserror::Error;
use tracing::info;
use uuid::Uuid;
use velvet::pipes::do_tally::lot::LotTie;

use super::tally_ceremony::begin_tally_session_recount;
use super::tally_validation::TallyValidationError;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::results_event::{get_results_event_by_id, RESULTS_EVENT_LOT};
use crate::postgres::tally_session::{
    get_tally_session_by_id, lock_tally_session_for_update, update_tally_session_status,
};
use crate::postgres::tally_session_execution::get_tally_session_executions;
use crate::postgres::tally_session_resolution::{
    create_tally_session_resolution, get_pending_resolutions, get_resolution_by_tally_session,
    submit_resolution, update_resolution,
};
use crate::services::election_event_board::get_election_event_board;
use crate::services::electoral_log::ElectoralLog;

/// Groups resolved tie-break rows (instant-runoff and count ties) into a
/// per-contest map keyed by the actual contest UUID.
pub fn build_tie_resolutions_map(
    resolutions: &[TallySessionResolution],
) -> HashMap<String, Vec<TallySessionResolutionData>> {
    let mut map: HashMap<String, Vec<TallySessionResolutionData>> = HashMap::new();
    for r in resolutions
        .iter()
        .filter(|r| r.status == TallySessionResolutionStatus::Resolved)
        .filter(|r| r.resolution_type == TallySessionResolutionType::TieBreak)
        .filter(|r| r.resolution_data.is_some())
    {
        let Some(actual_contest_id) = r.contest_id.as_deref() else {
            continue;
        };
        let Some(resolution_data) = r.resolution_data.clone() else {
            continue;
        };
        map.entry(actual_contest_id.to_string())
            .or_default()
            .push(resolution_data);
    }
    map
}

/// Returns true if `existing` already contains a pending tie-break resolution
/// for the given `contest_id` and the same `round_number` as in `tie_metadata`.
///
/// Using `(contest_id, round_number)` as the key — rather than `contest_id` alone —
/// allows area-level `ProcessBallotsAll` runs to produce independent resolutions for
/// different rounds of the same contest without silently dropping any of them.
pub fn pending_resolution_exists(
    existing: &[TallySessionResolution],
    contest_id: &str,
    tie_metadata: &TallySessionResolutionData,
) -> bool {
    existing.iter().any(|r| {
        r.contest_id.as_deref() == Some(contest_id)
            && r.resolution_type == TallySessionResolutionType::TieBreak
            && r.resolution_data.as_ref().map(|d| d.round_number) == Some(tie_metadata.round_number)
    })
}

/// Describes pending tie-breaks found in a set of results.
pub struct TieResolutionCheck {
    /// Pending ties: `(contest_id, tie_metadata)`.
    pub pending: Vec<(String, TallySessionResolutionData)>,
}

/// Scans `results_area_contest` rows for the given `results_event_id` and
/// returns any contests whose annotations contain a `pending_tie_resolution`.
pub async fn check_for_tie_resolutions(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<TieResolutionCheck> {
    // TODO Instead of checking for the annotations of results_contest in hasura check either in sqlite or add an output file for velvet with all resolutions
    let rows = hasura_transaction
        .query(
            r#"
                SELECT contest_id, annotations
                FROM sequent_backend.results_contest
                WHERE tenant_id = $1
                  AND election_event_id = $2
                  AND results_event_id = $3
            "#,
            &[
                &Uuid::parse_str(tenant_id)?,
                &Uuid::parse_str(election_event_id)?,
                &Uuid::parse_str(results_event_id)?,
            ],
        )
        .await?;

    let mut pending = Vec::new();
    for row in rows {
        let contest_id_uuid: Uuid = row.get(0);
        let annotations: Option<serde_json::Value> = row.get(1);

        let Some(annotations) = annotations else {
            continue;
        };
        if let Some(tie_metadata) = pending_tie_of(&annotations)? {
            pending.push((contest_id_uuid.to_string(), tie_metadata));
        }
    }

    Ok(TieResolutionCheck { pending })
}

/// The tie a stored contest result leaves to the external procedure: a full
/// instant-runoff tie (`process_results`) or a tie for the last seats of a
/// count (`tie_break`, velvet's `tie_break.rs`).
pub fn pending_tie_of(
    annotations: &serde_json::Value,
) -> Result<Option<TallySessionResolutionData>> {
    for key in [PROCESS_RESULTS, TIE_BREAK] {
        let Some(pending_tie) = annotations
            .get(key)
            .and_then(|value| value.get("pending_tie_resolution"))
            .filter(|value| !value.is_null())
        else {
            continue;
        };
        return Ok(Some(serde_json::from_value(pending_tie.clone())?));
    }
    Ok(None)
}

/// The ties the tally of `results_event_id` settled by lot, as a rerun of
/// the tally session carries them (velvet's `carried_ties`, `lot.rs`): the
/// `ties` of its `lot.json`, which the results event's annotations hold
/// ([`RESULTS_EVENT_LOT`]). A tie drawn by that tally is named as drawn by
/// `results_event_id`; a tie it carried keeps naming the results that drew
/// it. None for results recorded without their lots.
pub fn lot_ties_of(annotations: Option<&Value>, results_event_id: &str) -> Result<Vec<LotTie>> {
    let Some(ties) = annotations
        .and_then(|annotations| annotations.get(RESULTS_EVENT_LOT))
        .and_then(|lot| lot.get("ties"))
        .filter(|ties| !ties.is_null())
    else {
        return Ok(Vec::new());
    };
    let mut ties: Vec<LotTie> = serde_json::from_value(ties.clone())
        .with_context(|| format!("Unreadable lot ties of results event {results_event_id}"))?;
    for tie in &mut ties {
        tie.origin
            .results
            .get_or_insert_with(|| results_event_id.to_string());
    }
    Ok(ties)
}

/// A results event of a tally session with its annotations, which hold the
/// lots of the run that produced it ([`RESULTS_EVENT_LOT`]).
#[derive(Debug, Clone)]
pub struct SessionResultsLots {
    pub results_event_id: String,
    pub annotations: Option<Value>,
}

/// The procedure and seed the run that produced a results event drew from,
/// as its lots record them; None for results recorded without their lots.
fn recorded_seed(annotations: Option<&Value>) -> Option<(&str, &str)> {
    let lot = annotations?.get(RESULTS_EVENT_LOT)?;
    Some((lot.get("algorithm")?.as_str()?, lot.get("seed")?.as_str()?))
}

/// The ties a run of tally session `tally_session_id` carries (velvet's
/// `carried_ties`, `lot.rs`): every tie the session's results events
/// `results` (oldest first) settled by lot ([`lot_ties_of`]), not only the
/// newest one's. A tie that an earlier run drew, that a later run did not
/// meet (a tally sheet changed it, say) and that comes back keeps the
/// candidates drawn then, so nobody gets a fresh draw by making a tie
/// disappear and come back. Of the draws of one tie (the same result, round,
/// votes, seats and tied candidates) the newest results event's is carried.
///
/// Each tie names where it was drawn (`origin`): the results event and the
/// seed. That results event must be one of `results`, and its lots must
/// record the same procedure and seed; anything else is refused, so a tie
/// edited into a results event's annotations cannot be carried as a draw
/// of the session.
pub fn session_lot_ties(
    tally_session_id: &str,
    results: &[SessionResultsLots],
) -> Result<Vec<LotTie>> {
    let seeds: HashMap<&str, Option<(&str, &str)>> = results
        .iter()
        .map(|event| {
            (
                event.results_event_id.as_str(),
                recorded_seed(event.annotations.as_ref()),
            )
        })
        .collect();
    let mut carried: Vec<LotTie> = Vec::new();
    for event in results {
        for tie in lot_ties_of(event.annotations.as_ref(), &event.results_event_id)? {
            let drawn_by = tie.origin.results.as_deref().unwrap_or_default();
            let tie_of = || {
                format!(
                    "The lot tie of contest {} among {:?} in {}, carried by results event {}, \
                     names results event {drawn_by:?}",
                    tie.contest_id, tie.tied_candidate_ids, tie.result, event.results_event_id
                )
            };
            match seeds.get(drawn_by) {
                None => {
                    return Err(anyhow!(
                        "{}, which is not a results event of tally session {tally_session_id}",
                        tie_of()
                    ))
                }
                Some(None) => {
                    return Err(anyhow!("{}, which recorded no lots", tie_of()));
                }
                Some(Some((algorithm, seed)))
                    if *algorithm != tie.origin.algorithm || *seed != tie.origin.seed =>
                {
                    return Err(anyhow!(
                        "{} as drawn from seed {} by {}, but that results event drew from \
                         seed {seed} by {algorithm}",
                        tie_of(),
                        tie.origin.seed,
                        tie.origin.algorithm
                    ));
                }
                Some(Some(_)) => {}
            }
            match carried.iter_mut().find(|known| known.same_tie(&tie)) {
                Some(known) => *known = tie,
                None => carried.push(tie),
            }
        }
    }
    Ok(carried)
}

/// The results events of the tally session, oldest first: those its
/// executions name.
pub async fn session_results_event_ids(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<String>> {
    // Newest first.
    let executions = get_tally_session_executions(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    let mut ids: Vec<String> = Vec::new();
    for id in executions
        .into_iter()
        .rev()
        .filter_map(|execution| execution.results_event_id)
    {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

/// The ties a run of the tally session carries ([`session_lot_ties`]) from
/// the session's results events ([`session_results_event_ids`]). Every
/// other tie the run meets is drawn from a fresh seed: never from the seed
/// of results already published. The first run of a session carries none.
pub async fn session_carried_lot_ties(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<LotTie>> {
    let mut results = Vec::new();
    for results_event_id in session_results_event_ids(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?
    {
        let results_event = get_results_event_by_id(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &results_event_id,
        )
        .await?;
        results.push(SessionResultsLots {
            results_event_id,
            annotations: results_event.annotations,
        });
    }
    session_lot_ties(tally_session_id, &results)
}

/// Checks for pending tie-breaks (instant-runoff and count ties) in the
/// freshly-computed results, ensures a `tally_session_resolution` record
/// exists for each, and posts a
/// `tally_paused_pending_resolution` entry to the electoral log.
///
/// Returns the IDs of all pending resolution records (empty if no ties detected).
pub async fn handle_pending_irv_resolutions(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    tally_session_id: &str,
    bulletin_board_reference: Option<serde_json::Value>,
    tally_session_election_ids: Option<Vec<String>>,
) -> Result<Vec<String>> {
    let tie_resolutions = check_for_tie_resolutions(
        hasura_transaction,
        tenant_id,
        election_event_id,
        results_event_id,
    )
    .await?;

    if tie_resolutions.pending.is_empty() {
        return Ok(vec![]);
    }

    info!(
        "Detected {} pending tie resolution(s) in results - creating resolution records",
        tie_resolutions.pending.len()
    );

    let existing_pending_resolutions = get_pending_resolutions(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;

    let mut pending_resolution_ids: Vec<String> = vec![];
    for (contest_id, tie_metadata) in &tie_resolutions.pending {
        if !pending_resolution_exists(&existing_pending_resolutions, contest_id, tie_metadata) {
            let resolution_id = create_tally_session_resolution(
                hasura_transaction,
                tenant_id,
                election_event_id,
                tally_session_id,
                contest_id,
                TallySessionResolutionType::TieBreak,
                tie_metadata.clone(),
            )
            .await?;
            info!(
                "Created pending resolution {} for a tie-break in contest {}",
                resolution_id, contest_id
            );
            pending_resolution_ids.push(resolution_id);
        } else if let Some(existing) = existing_pending_resolutions
            .iter()
            .find(|r| r.contest_id.as_deref() == Some(contest_id.as_str()))
        {
            pending_resolution_ids.push(existing.id.clone());
        }
    }

    info!(
        "Tally paused - awaiting administrator tie-break decisions for {} contest(s)",
        pending_resolution_ids.len()
    );
    let board_name = get_election_event_board(bulletin_board_reference)
        .with_context(|| "missing bulletin board")?;
    let electoral_log = ElectoralLog::new(
        hasura_transaction,
        tenant_id,
        Some(election_event_id),
        board_name.as_str(),
    )
    .await?;
    electoral_log
        .post_tally_paused_pending_resolution(
            election_event_id.to_string(),
            tally_session_election_ids,
            pending_resolution_ids.clone(),
        )
        .await
        .with_context(|| "error posting tally paused to electoral log")?;

    Ok(pending_resolution_ids)
}

/// What submitting tie-break decisions does to the tally session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionSubmission {
    /// The tally is paused in `AWAITING_INPUT` and resumes with the decisions.
    ResumePausedTally,
    /// The tally has completed; changing a decision recounts it.
    RecountCompletedTally,
}

#[derive(Debug, Error)]
#[error("Tie-break submission {0:?} is not permitted for this user")]
pub struct ResolutionSubmissionNotPermitted(pub ResolutionSubmission);

/// Submit multiple tally resolutions for a paused tally (batch operation).
/// `permitted` lists the kinds of submission the caller is authorized for;
/// any other kind is rejected before anything is written.
/// Returns the number of resolutions processed.
pub async fn submit_tally_resolution(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    resolutions: &[TallyResolution],
    user_id: &str,
    username: Option<String>,
    permitted: &[ResolutionSubmission],
) -> Result<usize> {
    // Serialize with the tally task, recounts and other submissions, and read
    // the status only once the lock is held.
    lock_tally_session_for_update(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    let tally_session = get_tally_session_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;

    let execution_status = tally_session
        .execution_status
        .and_then(|s| s.parse::<TallyExecutionStatus>().ok())
        .ok_or_else(|| anyhow!("Missing execution status for tally session {tally_session_id}"))?;

    // Get all resolutions for this tally session (needed before status validation)
    let all_resolutions = get_resolution_by_tally_session(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;

    // A decision that names its record must name a tie-break of this session
    // and contest, and revises that record (`target_resolution`); one that
    // names none goes to the contest's pending record, else to its most recent
    // one.
    let input_contest_ids: Vec<&str> = resolutions
        .iter()
        .filter(|r| r.resolution_id.is_none())
        .map(|r| r.contest_id.as_str())
        .collect();
    let submission = classify_resolution_submission(
        &execution_status,
        tally_session.is_execution_completed,
        &input_contest_ids,
        &all_resolutions,
    )
    .map_err(|(_, msg)| TallyValidationError::new(msg))?;
    let targets = resolutions
        .iter()
        .map(|tie_resolution| target_resolution(&all_resolutions, tally_session_id, tie_resolution))
        .collect::<Result<Vec<_>>>()?;
    for (tie_resolution, target) in resolutions.iter().zip(&targets) {
        if tie_resolution.resolution_id.is_some() {
            validate_named_resolution_allowed(&execution_status, &submission, target)
                .map_err(|(_, msg)| TallyValidationError::new(msg))?;
        }
    }
    if !permitted.contains(&submission) {
        return Err(ResolutionSubmissionNotPermitted(submission).into());
    }

    let election_event =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    let board_name = get_election_event_board(election_event.bulletin_board_reference.clone())
        .with_context(|| "missing bulletin board")?;
    let electoral_log = ElectoralLog::for_admin_user(
        hasura_transaction,
        &board_name,
        tenant_id,
        election_event_id,
        user_id,
        username.clone(),
        tally_session.election_ids.clone(),
        None,
    )
    .await?;

    // Validate and submit each resolution
    let mut resolved_count = 0;

    for (tie_resolution, target) in resolutions.iter().zip(targets) {
        // Validate selected candidate is in tied candidates
        let tied_candidate_ids = extract_tied_candidate_ids(target, &tie_resolution.contest_id)
            .map_err(|(_, msg)| anyhow!(msg))?;

        if !tied_candidate_ids.contains(&tie_resolution.selected_candidate_id) {
            return Err(anyhow!(
                "Selected candidate {} is not in tied candidates for contest {} (resolution {}): \
                 {:?}",
                tie_resolution.selected_candidate_id,
                tie_resolution.contest_id,
                target.id,
                tied_candidate_ids
            ));
        }

        let pending_data = target.resolution_data.clone().ok_or_else(|| {
            anyhow!(
                "Missing resolution data for contest {}",
                tie_resolution.contest_id
            )
        })?;
        let resolution_value = TallySessionResolutionData {
            resolved_by_candidate_id: Some(tie_resolution.selected_candidate_id.clone()),
            ..pending_data
        };

        let resolution_id = target.id.clone();
        let resubmission = is_resubmission(target);

        if !resubmission {
            // First submission: resolve the existing pending record
            submit_resolution(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &resolution_id,
                resolution_value,
                user_id,
            )
            .await?;
            electoral_log
                .post_tally_tie_resolved(
                    election_event_id.to_string(),
                    tally_session.election_ids.clone(),
                    tie_resolution.contest_id.clone(),
                    resolution_id,
                    Some(user_id.to_string()),
                    username.clone(),
                )
                .await
                .with_context(|| "error posting tally tie resolved to electoral log")?;
        } else {
            // Re-submission: admin changed their mind — update the existing record
            info!(
                "Re-submission detected for contest {} - updating existing resolution",
                tie_resolution.contest_id
            );
            update_resolution(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &resolution_id,
                resolution_value,
                user_id,
            )
            .await?;
            electoral_log
                .post_tally_tie_resolution_updated(
                    election_event_id.to_string(),
                    tally_session.election_ids.clone(),
                    tie_resolution.contest_id.clone(),
                    resolution_id,
                    Some(user_id.to_string()),
                    username.clone(),
                )
                .await
                .with_context(|| "error posting tally tie resolution updated to electoral log")?;
        }

        resolved_count += 1;
    }

    // Resume the tally so it re-runs and produces intermediate results.
    // Windmill will pause again in AWAITING_INPUT if any new tie-breaks are
    // detected during the re-run.
    match submission {
        ResolutionSubmission::ResumePausedTally => {
            update_tally_session_status(
                hasura_transaction,
                tenant_id,
                election_event_id,
                tally_session_id,
                TallyExecutionStatus::IN_PROGRESS,
                false,
            )
            .await?;
        }
        ResolutionSubmission::RecountCompletedTally => {
            let election_ids = tally_session.election_ids.clone().unwrap_or_default();
            let recount_started = begin_tally_session_recount(
                hasura_transaction,
                tenant_id,
                election_event_id,
                tally_session_id,
                &election_ids,
            )
            .await?;
            if !recount_started {
                return Err(TallyValidationError::new(
                    "Only a completed tally session with execution history can be recounted",
                )
                .into());
            }
        }
    }

    info!(
        "Tally session set to {:?} after resolution submission ({:?})",
        TallyExecutionStatus::IN_PROGRESS,
        submission
    );

    Ok(resolved_count)
}

/// The tie-break record of tally session `tally_session_id` that
/// `tie_resolution` decides, among the session's records `all_resolutions`.
///
/// A decision that names its record (`resolution_id`) decides that record,
/// which must be a tie-break of the same session and contest: a tie for
/// several seats left to an external procedure has one record per seat, and
/// the administrator revises any of them. A decision that names none goes to
/// the contest's pending record (a first decision), else to its most recent
/// record (a revision of the latest decision). A named record that is not
/// such a tie-break is refused with a [`TallyValidationError`].
pub fn target_resolution<'a>(
    all_resolutions: &'a [TallySessionResolution],
    tally_session_id: &str,
    tie_resolution: &TallyResolution,
) -> Result<&'a TallySessionResolution> {
    let contest_id = &tie_resolution.contest_id;
    let is_contest_tie_break = |r: &TallySessionResolution| {
        r.resolution_type == TallySessionResolutionType::TieBreak
            && r.contest_id.as_ref() == Some(contest_id)
    };
    if let Some(resolution_id) = &tie_resolution.resolution_id {
        let named = all_resolutions
            .iter()
            .find(|r| r.id == *resolution_id && r.tally_session_id == tally_session_id)
            .ok_or_else(|| {
                TallyValidationError::new(format!(
                    "Resolution {resolution_id} is not a resolution of tally session \
                     {tally_session_id}"
                ))
            })?;
        if !is_contest_tie_break(named) {
            return Err(TallyValidationError::new(format!(
                "Resolution {resolution_id} is not a tie-break of contest {contest_id}: it \
                 belongs to contest {}",
                named.contest_id.as_deref().unwrap_or("none")
            ))
            .into());
        }
        return Ok(named);
    }
    all_resolutions
        .iter()
        .find(|r| is_contest_tie_break(r) && r.status == TallySessionResolutionStatus::Pending)
        .or_else(|| {
            all_resolutions
                .iter()
                .filter(|r| is_contest_tie_break(r))
                .max_by_key(|r| r.created_at)
        })
        .ok_or_else(|| anyhow!("No resolution found for contest {contest_id}"))
}

/// Returns `Err` unless the tally is paused or `target`, a record a decision
/// names, already has a decision: a completed tally accepts only revisions
/// (see [`classify_resolution_submission`]).
pub fn validate_named_resolution_allowed(
    execution_status: &TallyExecutionStatus,
    submission: &ResolutionSubmission,
    target: &TallySessionResolution,
) -> Result<(), (Status, String)> {
    if *submission != ResolutionSubmission::ResumePausedTally
        && target.status != TallySessionResolutionStatus::Resolved
    {
        return Err((
            Status::BadRequest,
            format!(
                "Tally session is not awaiting input. Current status: {}",
                execution_status
            ),
        ));
    }
    Ok(())
}

/// Decides what submitting decisions for `input_contest_ids` does to a tally
/// session. A paused tally accepts any decision; a completed tally accepts only
/// changes to contests that already have one. Every other status is rejected:
/// a running tally would finish with the decisions it read when it started, and
/// a cancelled one is final.
pub fn classify_resolution_submission(
    execution_status: &TallyExecutionStatus,
    is_execution_completed: bool,
    input_contest_ids: &[&str],
    all_resolutions: &[TallySessionResolution],
) -> Result<ResolutionSubmission, (Status, String)> {
    let all_are_resolved_updates = input_contest_ids.iter().all(|contest_id| {
        all_resolutions.iter().any(|r| {
            r.contest_id.as_deref() == Some(contest_id)
                && r.status == TallySessionResolutionStatus::Resolved
        })
    });
    match execution_status {
        TallyExecutionStatus::AWAITING_INPUT => Ok(ResolutionSubmission::ResumePausedTally),
        TallyExecutionStatus::SUCCESS if is_execution_completed && all_are_resolved_updates => {
            Ok(ResolutionSubmission::RecountCompletedTally)
        }
        _ => Err((
            Status::BadRequest,
            format!(
                "Tally session is not awaiting input. Current status: {}",
                execution_status
            ),
        )),
    }
}

/// Extracts the list of tied candidate IDs from a resolution's `resolution_data` field.
pub fn extract_tied_candidate_ids(
    resolution: &TallySessionResolution,
    contest_id: &str,
) -> Result<Vec<String>, (Status, String)> {
    resolution
        .resolution_data
        .as_ref()
        .map(|d| d.tied_candidate_ids.clone())
        .ok_or_else(|| {
            (
                Status::BadRequest,
                format!(
                    "Invalid resolution data for contest {}: missing tied_candidate_ids",
                    contest_id
                ),
            )
        })
}

/// Returns `true` when the resolution already has a decision recorded (i.e. this is
/// an admin changing their mind rather than the first submission).
pub fn is_resubmission(resolution: &TallySessionResolution) -> bool {
    resolution.status != TallySessionResolutionStatus::Pending
}

#[cfg(test)]
mod tally_resolution_tests {
    use super::{
        build_tie_resolutions_map, classify_resolution_submission, extract_tied_candidate_ids,
        is_resubmission, lot_ties_of, pending_resolution_exists, pending_tie_of, target_resolution,
        validate_named_resolution_allowed, ResolutionSubmission,
    };
    use crate::services::ceremonies::tally_validation::TallyValidationError;
    use rocket::http::Status;
    use sequent_core::types::ceremonies::{
        TallyExecutionStatus, TallyResolution, TallySessionResolution, TallySessionResolutionData,
        TallySessionResolutionStatus, TallySessionResolutionType, TieBreakingMethod,
    };

    fn make_resolution_tests(
        contest_id: &str,
        status: TallySessionResolutionStatus,
        tied_ids: &[&str],
    ) -> TallySessionResolution {
        TallySessionResolution {
            id: "1".to_string(),
            tenant_id: "2".to_string(),
            election_event_id: "3".to_string(),
            tally_session_id: "4".to_string(),
            contest_id: Some(contest_id.to_string()),
            created_at: None,
            last_updated_at: None,
            resolution_type: TallySessionResolutionType::TieBreak,
            status,
            resolution_data: Some(TallySessionResolutionData {
                round_number: Some(2),
                tied_candidate_ids: tied_ids.iter().map(|s| s.to_string()).collect(),
                vote_count: 10,
                method_used: TieBreakingMethod::ExternalProcedure,
                resolved_by_candidate_id: None,
            }),
            resolved_by_user: None,
            resolved_at: None,
            labels: None,
            annotations: None,
        }
    }

    /// One seat's record of a tie left to an external procedure: `id` of
    /// tally session `session`, created at minute `minute`, deciding
    /// `resolved_by` among `tied`, or still pending.
    fn seat_record(
        id: &str,
        session: &str,
        contest_id: &str,
        minute: u32,
        tied: &[&str],
        resolved_by: Option<&str>,
    ) -> TallySessionResolution {
        let mut record = make_resolution_tests(
            contest_id,
            if resolved_by.is_some() {
                TallySessionResolutionStatus::Resolved
            } else {
                TallySessionResolutionStatus::Pending
            },
            tied,
        );
        record.id = id.to_string();
        record.tally_session_id = session.to_string();
        record.created_at = chrono::DateTime::from_timestamp(i64::from(minute) * 60, 0);
        if let Some(data) = record.resolution_data.as_mut() {
            data.round_number = None;
            data.resolved_by_candidate_id = resolved_by.map(str::to_string);
        }
        record
    }

    fn decision(contest_id: &str, candidate: &str, resolution_id: Option<&str>) -> TallyResolution {
        TallyResolution {
            contest_id: contest_id.to_string(),
            selected_candidate_id: candidate.to_string(),
            resolution_id: resolution_id.map(str::to_string),
        }
    }

    /// Ada, Bo and Cy tie for two seats of contest-1: the first seat's record
    /// went to Ada, the second's (Bo and Cy left) to Bo.
    fn two_resolved_seats() -> Vec<TallySessionResolution> {
        vec![
            seat_record(
                "seat-1",
                "4",
                "contest-1",
                1,
                &["ada", "bo", "cy"],
                Some("ada"),
            ),
            seat_record("seat-2", "4", "contest-1", 2, &["bo", "cy"], Some("bo")),
        ]
    }

    #[test]
    fn a_decision_naming_the_first_of_two_resolved_seats_revises_that_seat() {
        let records = two_resolved_seats();
        let revision = decision("contest-1", "cy", Some("seat-1"));
        let target = target_resolution(&records, "4", &revision).expect("the first seat");
        assert_eq!(target.id, "seat-1");
        assert!(is_resubmission(target));
        let tied = extract_tied_candidate_ids(target, "contest-1").unwrap();
        assert!(tied.contains(&"cy".to_string()));
        // Naming the first seat lets the administrator give it back to Ada's
        // rivals or to Ada: without the name, only the latest seat is revised,
        // and Ada, not tied for it, is refused.
        let unnamed = target_resolution(&records, "4", &decision("contest-1", "ada", None))
            .expect("the latest seat");
        assert_eq!(unnamed.id, "seat-2");
        let latest_tied = extract_tied_candidate_ids(unnamed, "contest-1").unwrap();
        assert!(!latest_tied.contains(&"ada".to_string()));
        let named = target_resolution(&records, "4", &decision("contest-1", "ada", Some("seat-1")))
            .expect("the first seat");
        assert_eq!(named.id, "seat-1");
    }

    #[test]
    fn a_decision_naming_a_record_of_another_session_or_contest_is_refused() {
        let mut records = two_resolved_seats();
        records.push(seat_record(
            "other-session",
            "5",
            "contest-1",
            3,
            &["ada", "bo", "cy"],
            Some("ada"),
        ));
        records.push(seat_record(
            "other-contest",
            "4",
            "contest-2",
            4,
            &["di", "ed"],
            Some("di"),
        ));
        for (named, reason) in [
            ("other-session", "is not a resolution of tally session 4"),
            ("unknown", "is not a resolution of tally session 4"),
            (
                "other-contest",
                "is not a tie-break of contest contest-1: it belongs to contest contest-2",
            ),
        ] {
            let refused =
                target_resolution(&records, "4", &decision("contest-1", "cy", Some(named)))
                    .expect_err(named);
            assert!(refused.to_string().contains(reason), "{named}: {refused}");
            // Harvest answers it as a bad request.
            assert!(
                refused.downcast_ref::<TallyValidationError>().is_some(),
                "{named}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_decision_naming_no_record_goes_to_the_pending_one_else_the_latest() {
        let mut records = two_resolved_seats();
        // No pending record: the most recent one, whatever the list's order.
        records.reverse();
        let latest = target_resolution(&records, "4", &decision("contest-1", "cy", None)).unwrap();
        assert_eq!(latest.id, "seat-2");
        // A pending record comes first, even an older one.
        records.push(seat_record(
            "seat-0",
            "4",
            "contest-1",
            0,
            &["bo", "cy"],
            None,
        ));
        let pending = target_resolution(&records, "4", &decision("contest-1", "cy", None)).unwrap();
        assert_eq!(pending.id, "seat-0");
        assert!(!is_resubmission(pending));
        // A contest without records has none to decide.
        let none = target_resolution(&records, "4", &decision("contest-9", "cy", None))
            .expect_err("no record");
        assert!(none
            .to_string()
            .contains("No resolution found for contest contest-9"));
    }

    #[test]
    fn a_named_record_without_a_decision_waits_for_a_paused_tally() {
        let pending = seat_record("seat-3", "4", "contest-1", 3, &["bo", "cy"], None);
        let resolved = seat_record("seat-1", "4", "contest-1", 1, &["bo", "cy"], Some("bo"));
        assert!(validate_named_resolution_allowed(
            &TallyExecutionStatus::AWAITING_INPUT,
            &ResolutionSubmission::ResumePausedTally,
            &pending
        )
        .is_ok());
        assert!(validate_named_resolution_allowed(
            &TallyExecutionStatus::SUCCESS,
            &ResolutionSubmission::RecountCompletedTally,
            &resolved
        )
        .is_ok());
        let (status, message) = validate_named_resolution_allowed(
            &TallyExecutionStatus::SUCCESS,
            &ResolutionSubmission::RecountCompletedTally,
            &pending,
        )
        .expect_err("a first decision after the tally ended");
        assert_eq!(status, Status::BadRequest);
        assert!(message.contains("not awaiting input"), "{message}");
    }

    /// A completed tally whose decisions all name resolved records is
    /// recounted: no contest is left to classify by its records.
    #[test]
    fn a_completed_tally_recounts_when_every_decision_names_its_record() {
        assert_eq!(
            classify_resolution_submission(&TallyExecutionStatus::SUCCESS, true, &[], &[]),
            Ok(ResolutionSubmission::RecountCompletedTally)
        );
    }

    #[test]
    fn test_submit_resolution_fails_if_not_awaiting_input() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Pending,
            &["c-1", "c-2"],
        );
        let result = classify_resolution_submission(
            &TallyExecutionStatus::IN_PROGRESS,
            false,
            &["contest-1"],
            &[resolution],
        );
        assert!(result.is_err());
        let (status, msg) = result.unwrap_err();
        assert_eq!(status, Status::BadRequest);
        assert!(
            msg.contains("not awaiting input"),
            "Expected 'not awaiting input' in: {msg}"
        );
    }

    #[test]
    fn test_submit_resolution_fails_if_candidate_not_tied() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Pending,
            &["c-1", "c-2"],
        );
        let tied_ids = extract_tied_candidate_ids(&resolution, "contest-1")
            .expect("tied_candidate_ids should parse");
        assert!(!tied_ids.contains(&"c-99".to_string()));
        assert!(tied_ids.contains(&"c-1".to_string()));
        assert!(tied_ids.contains(&"c-2".to_string()));
    }

    #[test]
    fn test_submit_resolution_success_updates_status() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Pending,
            &["c-1", "c-2"],
        );
        let result = classify_resolution_submission(
            &TallyExecutionStatus::AWAITING_INPUT,
            false,
            &["contest-1"],
            &[resolution.clone()],
        );
        assert_eq!(result, Ok(ResolutionSubmission::ResumePausedTally));
        assert!(
            !is_resubmission(&resolution),
            "Pending resolution should not be treated as a re-submission"
        );
    }

    #[test]
    fn test_resubmit_resolution_updates_existing_record() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Resolved,
            &["c-1", "c-2"],
        );
        assert!(
            is_resubmission(&resolution),
            "Resolved resolution should be treated as a re-submission"
        );
        let result = classify_resolution_submission(
            &TallyExecutionStatus::SUCCESS,
            true,
            &["contest-1"],
            &[resolution],
        );
        assert_eq!(result, Ok(ResolutionSubmission::RecountCompletedTally));
    }

    #[test]
    fn test_resubmit_resolution_rejected_when_success_not_completed() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Resolved,
            &["c-1", "c-2"],
        );
        let result = classify_resolution_submission(
            &TallyExecutionStatus::SUCCESS,
            false,
            &["contest-1"],
            &[resolution],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_submit_pending_resolution_rejected_after_completion() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Pending,
            &["c-1", "c-2"],
        );
        let result = classify_resolution_submission(
            &TallyExecutionStatus::SUCCESS,
            true,
            &["contest-1"],
            &[resolution],
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_resubmit_resolution_rejected_unless_paused_or_completed() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Resolved,
            &["c-1", "c-2"],
        );
        let accepted: Vec<(TallyExecutionStatus, bool)> = [
            TallyExecutionStatus::STARTED,
            TallyExecutionStatus::CONNECTED,
            TallyExecutionStatus::IN_PROGRESS,
            TallyExecutionStatus::CANCELLED,
        ]
        .into_iter()
        .flat_map(|status| [(status.clone(), false), (status, true)])
        .filter(|(status, is_completed)| {
            classify_resolution_submission(
                status,
                *is_completed,
                &["contest-1"],
                &[resolution.clone()],
            )
            .is_ok()
        })
        .collect();
        assert!(accepted.is_empty(), "Resubmission accepted in {accepted:?}");
    }

    fn make_resolution(
        contest_id: &str,
        round_number: u64,
        candidate_id: &str,
        resolution_type: TallySessionResolutionType,
    ) -> TallySessionResolution {
        TallySessionResolution {
            id: uuid::Uuid::new_v4().to_string(),
            tenant_id: "tenant-1".to_string(),
            election_event_id: "event-1".to_string(),
            tally_session_id: "session-1".to_string(),
            contest_id: Some(contest_id.to_string()),
            created_at: None,
            last_updated_at: None,
            resolution_type,
            status: TallySessionResolutionStatus::Resolved,
            resolution_data: Some(TallySessionResolutionData {
                round_number: Some(round_number),
                tied_candidate_ids: vec![],
                vote_count: 0,
                method_used: TieBreakingMethod::ExternalProcedure,
                resolved_by_candidate_id: Some(candidate_id.to_string()),
            }),
            resolved_by_user: None,
            resolved_at: None,
            labels: None,
            annotations: None,
        }
    }

    /// Multiple resolved rows for the same contest_id (different rounds) must
    /// all be preserved under the single contest key, not overwritten.
    #[test]
    fn test_build_tie_resolutions_map_groups_by_contest() {
        let rows = vec![
            make_resolution(
                "contest-1",
                1,
                "candidate-a",
                TallySessionResolutionType::TieBreak,
            ),
            make_resolution(
                "contest-1",
                3,
                "candidate-c",
                TallySessionResolutionType::TieBreak,
            ),
            make_resolution(
                "contest-2",
                2,
                "candidate-b",
                TallySessionResolutionType::TieBreak,
            ),
        ];
        let map = build_tie_resolutions_map(&rows);

        assert_eq!(map.len(), 2, "Two distinct contest IDs expected");

        let contest1 = map.get("contest-1").unwrap();
        assert_eq!(
            contest1.len(),
            2,
            "Both round-1 and round-3 entries must be present"
        );
        let rounds: Vec<Option<u64>> = contest1.iter().map(|d| d.round_number).collect();
        assert!(rounds.contains(&Some(1)));
        assert!(rounds.contains(&Some(3)));

        let contest2 = map.get("contest-2").unwrap();
        assert_eq!(contest2.len(), 1);
        assert_eq!(
            contest2[0].resolved_by_candidate_id.as_deref(),
            Some("candidate-b")
        );
    }

    /// Rows with a missing contest_id or no resolution_data must be skipped.
    #[test]
    fn test_build_tie_resolutions_map_skips_incomplete_rows() {
        let mut no_contest_id = make_resolution(
            "contest-1",
            1,
            "candidate-a",
            TallySessionResolutionType::TieBreak,
        );
        no_contest_id.contest_id = None;

        let mut no_resolution = make_resolution(
            "contest-1",
            2,
            "candidate-a",
            TallySessionResolutionType::TieBreak,
        );
        no_resolution.resolution_data = None;

        let map = build_tie_resolutions_map(&[no_contest_id, no_resolution]);
        assert!(map.is_empty(), "Incomplete rows must produce an empty map");
    }

    /// An empty slice must produce an empty map (no panics).
    #[test]
    fn test_build_tie_resolutions_map_empty_input() {
        let map = build_tie_resolutions_map(&[]);
        assert!(map.is_empty());
    }

    // -------------------------------------------------------------------------
    // Tests for pending_resolution_exists
    // These cover the (contest_id, round_number) uniqueness key used when
    // ProcessBallotsAll is set at area level and the same contest can tie in
    // different rounds across areas within a single tally run.
    // -------------------------------------------------------------------------

    fn make_pending_resolution(contest_id: &str, round_number: u64) -> TallySessionResolution {
        TallySessionResolution {
            id: uuid::Uuid::new_v4().to_string(),
            tenant_id: "tenant-1".to_string(),
            election_event_id: "event-1".to_string(),
            tally_session_id: "session-1".to_string(),
            contest_id: Some(contest_id.to_string()),
            created_at: None,
            last_updated_at: None,
            resolution_type: TallySessionResolutionType::TieBreak,
            status: TallySessionResolutionStatus::Pending,
            resolution_data: Some(TallySessionResolutionData {
                round_number: Some(round_number),
                tied_candidate_ids: vec![],
                vote_count: 0,
                method_used: TieBreakingMethod::ExternalProcedure,
                resolved_by_candidate_id: None,
            }),
            resolved_by_user: None,
            resolved_at: None,
            labels: None,
            annotations: None,
        }
    }

    fn make_irv_metadata(round_number: u64) -> TallySessionResolutionData {
        TallySessionResolutionData {
            round_number: Some(round_number),
            tied_candidate_ids: vec![],
            vote_count: 0,
            method_used: TieBreakingMethod::ExternalProcedure,
            resolved_by_candidate_id: None,
        }
    }

    /// Empty list must never report an existing resolution (default SkipCandidateResults path).
    #[test]
    fn test_pending_resolution_exists_false_when_list_empty() {
        let tie_metadata = make_irv_metadata(2);
        assert!(!pending_resolution_exists(&[], "contest-x", &tie_metadata));
    }

    /// Same contest and same round — the existing pending record must be found.
    #[test]
    fn test_pending_resolution_exists_true_for_same_contest_and_round() {
        let existing = vec![make_pending_resolution("contest-x", 2)];
        let tie_metadata = make_irv_metadata(2);
        assert!(pending_resolution_exists(
            &existing,
            "contest-x",
            &tie_metadata
        ));
    }

    /// Same contest but different round — area-level ProcessBallotsAll can produce
    /// independent ties per round; they must be treated as distinct and both created.
    #[test]
    fn test_pending_resolution_exists_false_for_same_contest_different_round() {
        let existing = vec![make_pending_resolution("contest-x", 2)];
        let tie_metadata = make_irv_metadata(3);
        assert!(!pending_resolution_exists(
            &existing,
            "contest-x",
            &tie_metadata
        ));
    }

    /// Different contest, same round — must not collide.
    #[test]
    fn test_pending_resolution_exists_false_for_different_contest() {
        let existing = vec![make_pending_resolution("contest-x", 2)];
        let tie_metadata = make_irv_metadata(2);
        assert!(!pending_resolution_exists(
            &existing,
            "contest-y",
            &tie_metadata
        ));
    }

    /// Two areas produce ties for the same contest in different rounds
    /// (ProcessBallotsAll at area level). Both rounds must be independently
    /// detectable — neither should suppress the other.
    #[test]
    fn test_pending_resolution_exists_area_level_different_rounds_are_independent() {
        let round2 = make_pending_resolution("contest-x", 2);
        let round3 = make_pending_resolution("contest-x", 3);
        let existing = vec![round2, round3];

        // Querying for round 2 finds it.
        assert!(pending_resolution_exists(
            &existing,
            "contest-x",
            &make_irv_metadata(2)
        ));

        // Querying for round 3 finds it.
        assert!(pending_resolution_exists(
            &existing,
            "contest-x",
            &make_irv_metadata(3)
        ));

        // Round 4 has no record yet.
        assert!(!pending_resolution_exists(
            &existing,
            "contest-x",
            &make_irv_metadata(4)
        ));
    }

    #[test]
    fn a_pending_tie_is_read_from_the_runoff_or_from_the_tie_break() {
        let pending = serde_json::json!({
            "round_number": null, "tied_candidate_ids": ["a", "b"], "vote_count": 3,
            "method_used": "ExternalProcedure", "resolved_by_candidate_id": null
        });
        let runoff = serde_json::json!({"process_results": {"pending_tie_resolution": pending}});
        let count = serde_json::json!({"tie_break": {"pending_tie_resolution": pending}});
        for annotations in [runoff, count] {
            let tie = pending_tie_of(&annotations)
                .unwrap()
                .expect("a pending tie");
            assert_eq!(tie.tied_candidate_ids, vec!["a", "b"]);
            assert_eq!(tie.method_used, TieBreakingMethod::ExternalProcedure);
        }
        let settled = serde_json::json!({
            "process_results": {"pending_tie_resolution": null},
            "tie_break": {"pending_tie_resolution": null}
        });
        assert!(pending_tie_of(&settled).unwrap().is_none());
        assert!(pending_tie_of(&serde_json::json!({})).unwrap().is_none());
    }

    #[test]
    fn a_rerun_carries_the_ties_the_results_event_recorded() {
        let tie = |results: Option<&str>| {
            let mut origin = serde_json::json!({
                "algorithm": "velvet-lot-v1:sha256-chacha20-rejection",
                "seed": "ab".repeat(32),
            });
            if let Some(results) = results {
                origin["results"] = serde_json::json!(results);
            }
            serde_json::json!({
                "scope": "election__e/contest__c", "result": "election__e/contest__c",
                "contest_id": "c", "round": null, "vote_count": 2, "seats": 1,
                "tied_candidate_ids": ["a", "b"], "chosen_candidate_ids": ["b"],
                "origin": origin,
            })
        };
        let annotations = serde_json::json!({"lot": {"ties": [tie(None), tie(Some("older"))]}});
        let ties = lot_ties_of(Some(&annotations), "latest").unwrap();
        // Drawn by the results read; carried by them from older results.
        assert_eq!(ties[0].origin.results.as_deref(), Some("latest"));
        assert_eq!(ties[1].origin.results.as_deref(), Some("older"));
        assert!(lot_ties_of(None, "latest").unwrap().is_empty());
        assert!(lot_ties_of(Some(&serde_json::json!({"lot": {}})), "latest")
            .unwrap()
            .is_empty());
        assert!(lot_ties_of(Some(&serde_json::json!({"lot": {"ties": [1]}})), "latest").is_err());
    }

    /// Ties of any count pause the tally under this type; the stored and
    /// GraphQL value stays the one the database constraint allows.
    #[test]
    fn the_tie_break_resolution_type_keeps_its_stored_value() {
        let stored = "irv_tie_break";
        assert_eq!(TallySessionResolutionType::TieBreak.to_string(), stored);
        assert_eq!(
            stored.parse::<TallySessionResolutionType>().unwrap(),
            TallySessionResolutionType::TieBreak
        );
        assert_eq!(
            serde_json::to_value(TallySessionResolutionType::TieBreak).unwrap(),
            serde_json::json!(stored)
        );
    }
}

#[cfg(test)]
#[path = "tally_lot_tests.rs"]
mod lot_tests;
