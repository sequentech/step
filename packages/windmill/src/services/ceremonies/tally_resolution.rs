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

use super::tally_ceremony::begin_tally_session_recount_with;
use super::tally_validation::TallyValidationError;
use crate::adapters::tally_ceremony::PgTallySessions;
use crate::ports::tally_ceremony::TallySessions;
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::results_event::{get_results_event_by_id, RESULTS_EVENT_LOT};
use crate::postgres::tally_provenance::session_results_events;
use crate::postgres::tally_session_execution::get_tally_session_executions;
use crate::postgres::tally_session_resolution::{
    create_tally_session_resolution, get_pending_resolutions, get_resolution_by_tally_session,
    submit_resolution, supersede_resolutions, update_resolution,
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

/// Whether a record's tie `record` is the tie `tie` a run waits for: the
/// same round (none for a tie for the last seats of a count), the same tied
/// candidates (compared as sorted ids) and the same votes. A tie for several
/// seats left to an external procedure has one record per seat, each for the
/// candidates the earlier seats left, so the tied candidates tell its seats
/// apart: a record for another seat, or for the same seat after an earlier
/// seat's decision changed, is another tie.
pub fn same_pending_tie(
    record: &TallySessionResolutionData,
    tie: &TallySessionResolutionData,
) -> bool {
    let sorted = |ids: &[String]| {
        let mut ids = ids.to_vec();
        ids.sort();
        ids
    };
    record.round_number == tie.round_number
        && record.vote_count == tie.vote_count
        && sorted(&record.tied_candidate_ids) == sorted(&tie.tied_candidate_ids)
}

/// Whether `record` is a pending tie-break record of `contest_id` that waits
/// for the tie `tie_metadata` ([`same_pending_tie`]).
fn waits_for(
    record: &TallySessionResolution,
    contest_id: &str,
    tie_metadata: &TallySessionResolutionData,
) -> bool {
    record.contest_id.as_deref() == Some(contest_id)
        && record.resolution_type == TallySessionResolutionType::TieBreak
        && record.status == TallySessionResolutionStatus::Pending
        && record
            .resolution_data
            .as_ref()
            .is_some_and(|data| same_pending_tie(data, tie_metadata))
}

/// Returns true if `existing` already contains a pending tie-break resolution
/// of `contest_id` for the tie in `tie_metadata`: the same round, tied
/// candidates and votes ([`same_pending_tie`]).
///
/// The round keeps area-level `ProcessBallotsAll` runs' ties of different
/// rounds of the same contest apart; the tied candidates keep the seats of a
/// tie for several seats apart.
pub fn pending_resolution_exists(
    existing: &[TallySessionResolution],
    contest_id: &str,
    tie_metadata: &TallySessionResolutionData,
) -> bool {
    existing
        .iter()
        .any(|r| waits_for(r, contest_id, tie_metadata))
}

/// What a run that waits for `pending` ties does with the session's pending
/// records ([`plan_pending_records`]).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PendingRecordPlan {
    /// For each pending tie, in order: the pending record that already waits
    /// for it, or None to create one.
    pub records: Vec<Option<String>>,
    /// The pending records of the contests the run counted whose tie the run
    /// no longer meets: they are set aside (superseded), never offered.
    pub superseded: Vec<String>,
}

/// Matches the ties a run waits for, `pending` (`(contest_id, tie)`), with
/// the session's pending records `existing`: a tie keeps the record that
/// waits for the same tie ([`pending_resolution_exists`]), else gets a new
/// one. A pending record of a contest the run counted (`contests`) that no
/// tie of the run keeps waits for a tie that is gone (an earlier seat's
/// decision changed, say, and the seat is now tied among other candidates):
/// it is superseded. Records of contests the run did not count stay as they
/// are.
pub fn plan_pending_records(
    existing: &[TallySessionResolution],
    contests: &[String],
    pending: &[(String, TallySessionResolutionData)],
) -> PendingRecordPlan {
    let mut kept: Vec<&str> = Vec::new();
    let records = pending
        .iter()
        .map(|(contest_id, tie)| {
            let found = existing
                .iter()
                .find(|r| !kept.contains(&r.id.as_str()) && waits_for(r, contest_id, tie))?;
            kept.push(&found.id);
            Some(found.id.clone())
        })
        .collect();
    let superseded = existing
        .iter()
        .filter(|r| {
            r.status == TallySessionResolutionStatus::Pending
                && r.resolution_type == TallySessionResolutionType::TieBreak
                && !kept.contains(&r.id.as_str())
                && r.contest_id
                    .as_ref()
                    .is_some_and(|contest_id| contests.contains(contest_id))
        })
        .map(|r| r.id.clone())
        .collect();
    PendingRecordPlan {
        records,
        superseded,
    }
}

/// Describes pending tie-breaks found in a set of results.
pub struct TieResolutionCheck {
    /// Pending ties: `(contest_id, tie_metadata)`.
    pub pending: Vec<(String, TallySessionResolutionData)>,
    /// Every contest the results hold, with or without a pending tie.
    pub contests: Vec<String>,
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
    let mut contests = Vec::new();
    for row in rows {
        let contest_id_uuid: Uuid = row.get(0);
        let annotations: Option<serde_json::Value> = row.get(1);
        let contest_id = contest_id_uuid.to_string();
        if !contests.contains(&contest_id) {
            contests.push(contest_id.clone());
        }

        let Some(annotations) = annotations else {
            continue;
        };
        if let Some(tie_metadata) = pending_tie_of(&annotations)? {
            pending.push((contest_id, tie_metadata));
        }
    }

    Ok(TieResolutionCheck { pending, contests })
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

/// The results events of the tally session, oldest first: those the tally
/// worker recorded for it (`tally_results_provenance`), or, in a session
/// with none recorded (a legacy one), those its executions name.
pub async fn session_results_event_ids(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<Vec<String>> {
    let recorded = session_results_events(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    if !recorded.is_empty() {
        return Ok(recorded);
    }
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
///
/// A results event the session names that is gone fails the run: nothing
/// but the deletion of the whole election event (which takes its tally
/// sessions too) deletes results events, and the stored results reference
/// them (`ON DELETE RESTRICT`), so a missing one was removed by hand and its
/// draws must not be drawn again.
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
/// `tally_paused_pending_resolution` entry to the electoral log. A pending
/// record of a contest of the results that waits for a tie the run no longer
/// meets is superseded ([`plan_pending_records`]), so it is never offered.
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

    let existing_pending_resolutions = get_pending_resolutions(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    let plan = plan_pending_records(
        &existing_pending_resolutions,
        &tie_resolutions.contests,
        &tie_resolutions.pending,
    );
    if !plan.superseded.is_empty() {
        info!(
            "Superseding pending resolution(s) {:?}: results event {} no longer waits for their \
             ties",
            plan.superseded, results_event_id
        );
        supersede_resolutions(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &plan.superseded,
            serde_json::json!({
                "reason": "tie_no_longer_pending",
                "results_event_id": results_event_id,
            }),
        )
        .await?;
        // In the electoral log, per contest: set aside by no revision, since
        // the rerun no longer comes to their ties.
        let electoral_log = ElectoralLog::new(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            get_election_event_board(bulletin_board_reference.clone())
                .with_context(|| "missing bulletin board")?
                .as_str(),
        )
        .await?;
        for (contest_id, ids) in by_contest(&existing_pending_resolutions, &plan.superseded) {
            electoral_log
                .post_tally_tie_resolutions_superseded(
                    election_event_id.to_string(),
                    tally_session_election_ids.clone(),
                    contest_id,
                    ids,
                    vec![],
                    None,
                    None,
                )
                .await
                .with_context(|| "error posting superseded tie-break records to electoral log")?;
        }
    }

    if tie_resolutions.pending.is_empty() {
        return Ok(vec![]);
    }

    info!(
        "Detected {} pending tie resolution(s) in results - creating resolution records",
        tie_resolutions.pending.len()
    );

    let mut pending_resolution_ids: Vec<String> = vec![];
    for ((contest_id, tie_metadata), existing) in tie_resolutions.pending.iter().zip(plan.records) {
        if let Some(existing) = existing {
            pending_resolution_ids.push(existing);
        } else {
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
    require_decisions(resolutions).map_err(|(_, msg)| TallyValidationError::new(msg))?;
    // Serialize with the tally task, recounts and other submissions, and read
    // the status only once the lock is held.
    let sessions = PgTallySessions::new(hasura_transaction);
    sessions
        .lock_for_update(tenant_id, election_event_id, tally_session_id)
        .await?;
    let tally_session = sessions
        .get(tenant_id, election_event_id, tally_session_id)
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
    let input_contest_ids: Vec<&str> = resolutions.iter().map(|r| r.contest_id.as_str()).collect();
    let submission = permitted_resolution_submission(
        &execution_status,
        tally_session.is_execution_completed,
        &input_contest_ids,
        &all_resolutions,
        permitted,
    )?;
    let targets = resolutions
        .iter()
        .map(|tie_resolution| target_resolution(&all_resolutions, tally_session_id, tie_resolution))
        .collect::<Result<Vec<_>>>()?;
    for (tie_resolution, target) in resolutions.iter().zip(&targets) {
        if tie_resolution.resolution_id.is_some() {
            validate_named_resolution_allowed(&execution_status, target)
                .map_err(|(_, msg)| TallyValidationError::new(msg))?;
        }
    }
    // A changed decision sets aside the decisions and waiting records of the
    // contest's later seats or rounds, which it shaped.
    let superseded = superseded_by_decisions(&all_resolutions, resolutions, &targets)
        .map_err(|(_, msg)| TallyValidationError::new(msg))?;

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

    for (revised, later) in &superseded {
        info!(
            "Revision of resolution {revised} supersedes the later resolution(s) {later:?} of its \
             contest"
        );
        supersede_resolutions(
            hasura_transaction,
            tenant_id,
            election_event_id,
            later,
            serde_json::json!({
                "reason": "earlier_decision_changed",
                "resolution_id": revised,
            }),
        )
        .await?;
        // Logged as the revision itself is: the administrator's act.
        let contest_id = all_resolutions
            .iter()
            .find(|r| r.id == *revised)
            .and_then(|r| r.contest_id.clone())
            .unwrap_or_default();
        electoral_log
            .post_tally_tie_resolutions_superseded(
                election_event_id.to_string(),
                tally_session.election_ids.clone(),
                contest_id,
                later.clone(),
                vec![revised.clone()],
                Some(user_id.to_string()),
                username.clone(),
            )
            .await
            .with_context(|| "error posting superseded tie-break records to electoral log")?;
    }

    let election_ids = tally_session.election_ids.clone().unwrap_or_default();
    resume_tally_after_resolution_with(
        &sessions,
        tenant_id,
        election_event_id,
        tally_session_id,
        &election_ids,
        submission,
    )
    .await?;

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
/// record (a revision of the latest decision).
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
        if named.status == TallySessionResolutionStatus::Superseded {
            return Err(TallyValidationError::new(format!(
                "Resolution {resolution_id} was superseded: an earlier decision of contest \
                 {contest_id} changed or its tie no longer comes up, and the tally asks for the \
                 seat again in a new record"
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
                .filter(|r| {
                    is_contest_tie_break(r) && r.status == TallySessionResolutionStatus::Resolved
                })
                .max_by_key(|r| r.created_at)
        })
        .ok_or_else(|| {
            TallyValidationError::new(format!("No resolution found for contest {contest_id}"))
                .into()
        })
}

/// Returns `Err` for a submission without any decision: it would change
/// nothing, yet resume or recount the tally.
pub fn require_decisions(resolutions: &[TallyResolution]) -> Result<(), (Status, String)> {
    if resolutions.is_empty() {
        return Err((
            Status::BadRequest,
            "No tie-break decision was submitted: name at least one contest and the candidate \
             chosen"
                .to_string(),
        ));
    }
    Ok(())
}

/// The records a decision on `target` choosing `selected` sets aside: when
/// it changes `target`'s recorded decision, every other pending or resolved
/// tie-break record of the contest that comes after `target`
/// ([`created_after`]: the later seats of a tie for several seats, the later
/// rounds of a runoff), which that decision shaped. The rerun waits for those
/// seats or rounds again, in new records; a set-aside decision is never
/// applied, even when an earlier decision changes back. A first decision, or
/// one that keeps the recorded candidate, sets nothing aside.
///
/// Every later record goes, whether or not the latest results still apply
/// `target`: the stored results do not say which recorded decisions a count
/// applied (an instant-runoff result lists the decisions it was given), so
/// the tie lineage is not known here. Each revision sets aside every record
/// after it and each rerun the waiting records it no longer comes to, so with
/// the same ballots a record that is not set aside is one the latest results
/// apply; only a record left from before superseding existed, or a tie the
/// ballots no longer produce, can be one they do not. Revising such a record
/// changes no seat yet makes the tally ask again for the later ones: it
/// costs decisions, never a wrong result.
pub fn superseded_by_revision<'a>(
    all_resolutions: &'a [TallySessionResolution],
    target: &TallySessionResolution,
    selected: &str,
) -> Vec<&'a TallySessionResolution> {
    let recorded = target
        .resolution_data
        .as_ref()
        .and_then(|data| data.resolved_by_candidate_id.as_deref());
    if target.status != TallySessionResolutionStatus::Resolved || recorded == Some(selected) {
        return Vec::new();
    }
    all_resolutions
        .iter()
        .filter(|r| {
            r.id != target.id
                && r.tally_session_id == target.tally_session_id
                && r.contest_id == target.contest_id
                && r.resolution_type == TallySessionResolutionType::TieBreak
                && matches!(
                    r.status,
                    TallySessionResolutionStatus::Pending | TallySessionResolutionStatus::Resolved
                )
                && created_after(r, target)
        })
        .collect()
}

/// Whether tie-break record `record` comes after `earlier` in its contest:
/// created later. When the two were created at the same instant or either
/// time is missing, the ties' order in the count decides: a later round
/// after an earlier one, the last seats of a count (no round) after every
/// round, and for the seats of one tie the later seat, which ties fewer
/// candidates (those the earlier seats left); then the ids, so that the
/// order is total and the same in every run.
pub fn created_after(record: &TallySessionResolution, earlier: &TallySessionResolution) -> bool {
    match (record.created_at, earlier.created_at) {
        (Some(at), Some(before)) if at != before => at > before,
        _ => count_order(record) > count_order(earlier),
    }
}

/// The place of a record's tie in the count ([`created_after`]).
fn count_order(record: &TallySessionResolution) -> (u64, u64, std::cmp::Reverse<usize>, &str) {
    let data = record.resolution_data.as_ref();
    let (stage, round) = match data.and_then(|data| data.round_number) {
        Some(round) => (0, round),
        None => (1, 0),
    };
    let tied = data.map_or(0, |data| data.tied_candidate_ids.len());
    (stage, round, std::cmp::Reverse(tied), record.id.as_str())
}

/// The records `ids`, among `records`, grouped by contest in the order of
/// their first appearance in `ids`: one electoral-log statement per contest.
pub fn by_contest(
    records: &[TallySessionResolution],
    ids: &[String],
) -> Vec<(String, Vec<String>)> {
    let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
    for id in ids {
        let contest = records
            .iter()
            .find(|r| r.id == *id)
            .and_then(|r| r.contest_id.clone())
            .unwrap_or_default();
        match grouped.iter_mut().find(|(c, _)| *c == contest) {
            Some((_, group)) => group.push(id.clone()),
            None => grouped.push((contest, vec![id.clone()])),
        }
    }
    grouped
}

/// A revised record's id and the ids of the records its revision sets aside.
pub type Supersession = (String, Vec<String>);

/// For each decision of a submission (`resolutions`, deciding `targets`)
/// that changes a recorded decision, the revised record's id and the records
/// it sets aside ([`superseded_by_revision`]). A submission that also decides
/// one of those records is refused: that decision was made for a seat the
/// revision reopens.
pub fn superseded_by_decisions(
    all_resolutions: &[TallySessionResolution],
    resolutions: &[TallyResolution],
    targets: &[&TallySessionResolution],
) -> Result<Vec<Supersession>, (Status, String)> {
    let mut superseded = Vec::new();
    for (tie_resolution, target) in resolutions.iter().zip(targets) {
        let later: Vec<String> = superseded_by_revision(
            all_resolutions,
            target,
            &tie_resolution.selected_candidate_id,
        )
        .into_iter()
        .map(|r| r.id.clone())
        .collect();
        if let Some(decided) = targets.iter().find(|other| later.contains(&other.id)) {
            return Err((
                Status::BadRequest,
                format!(
                    "The revision of resolution {} reopens the later seats of contest {}, yet \
                     the same submission decides resolution {}, one of them: submit the \
                     revision alone and decide the seats the tally then asks for",
                    target.id, tie_resolution.contest_id, decided.id
                ),
            ));
        }
        if !later.is_empty() {
            superseded.push((target.id.clone(), later));
        }
    }
    Ok(superseded)
}

/// Returns `Err` if the tally is not awaiting input and `target`, a record a
/// decision names, has no decision yet: only a revision is accepted then.
pub fn validate_named_resolution_allowed(
    execution_status: &TallyExecutionStatus,
    target: &TallySessionResolution,
) -> Result<(), (Status, String)> {
    if *execution_status != TallyExecutionStatus::AWAITING_INPUT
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

/// Sets the tally running again with the submitted decisions, so it re-runs
/// and produces intermediate results. Windmill pauses it again in
/// `AWAITING_INPUT` if the re-run detects new tie-breaks. A completed tally is
/// reopened through the recount path, which records a `RECOUNT` execution.
pub async fn resume_tally_after_resolution_with(
    sessions: &impl TallySessions,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    election_ids: &[String],
    submission: ResolutionSubmission,
) -> Result<()> {
    match submission {
        ResolutionSubmission::ResumePausedTally => {
            sessions
                .set_status(
                    tenant_id,
                    election_event_id,
                    tally_session_id,
                    TallyExecutionStatus::IN_PROGRESS,
                    false,
                )
                .await
        }
        ResolutionSubmission::RecountCompletedTally => {
            let recount_started = begin_tally_session_recount_with(
                sessions,
                tenant_id,
                election_event_id,
                tally_session_id,
                election_ids,
            )
            .await?;
            if recount_started {
                Ok(())
            } else {
                Err(TallyValidationError::new(
                    "Only a completed tally session with execution history can be recounted",
                )
                .into())
            }
        }
    }
}

/// Classifies the submission and checks that it is one of the `permitted`
/// kinds. A refused classification is a `TallyValidationError`; a kind the
/// caller may not make is a `ResolutionSubmissionNotPermitted`.
pub fn permitted_resolution_submission(
    execution_status: &TallyExecutionStatus,
    is_execution_completed: bool,
    input_contest_ids: &[&str],
    all_resolutions: &[TallySessionResolution],
    permitted: &[ResolutionSubmission],
) -> Result<ResolutionSubmission> {
    let submission = classify_resolution_submission(
        execution_status,
        is_execution_completed,
        input_contest_ids,
        all_resolutions,
    )
    .map_err(|(_, message)| TallyValidationError::new(message))?;
    if permitted.contains(&submission) {
        Ok(submission)
    } else {
        Err(ResolutionSubmissionNotPermitted(submission).into())
    }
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
        build_tie_resolutions_map, by_contest, classify_resolution_submission, created_after,
        extract_tied_candidate_ids, is_resubmission, lot_ties_of, pending_resolution_exists,
        pending_tie_of, permitted_resolution_submission, plan_pending_records, require_decisions,
        resume_tally_after_resolution_with, superseded_by_decisions, superseded_by_revision,
        target_resolution, validate_named_resolution_allowed, PendingRecordPlan,
        ResolutionSubmission, ResolutionSubmissionNotPermitted,
    };
    use crate::adapters::memory::tally_ceremony::{InMemoryTallyCeremony, TallyCall};
    use crate::services::ceremonies::tally_validation::TallyValidationError;
    use rocket::http::Status;
    use sequent_core::types::ceremonies::{
        TallyExecutionStatus, TallyResolution, TallySessionResolution, TallySessionResolutionData,
        TallySessionResolutionStatus, TallySessionResolutionType, TieBreakingMethod,
    };
    use sequent_core::types::hasura::core::{TallySession, TallySessionExecution};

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

    /// The tie a run waits for: `tied` for a seat of contest-1, ten votes each.
    fn seat_tie(tied: &[&str]) -> TallySessionResolutionData {
        TallySessionResolutionData {
            round_number: None,
            tied_candidate_ids: tied.iter().map(|s| s.to_string()).collect(),
            vote_count: 10,
            method_used: TieBreakingMethod::ExternalProcedure,
            resolved_by_candidate_id: None,
        }
    }

    /// `records` with each named record set aside, as the database does.
    fn set_aside(records: &mut [TallySessionResolution], ids: &[String]) {
        for record in records.iter_mut().filter(|r| ids.contains(&r.id)) {
            record.status = TallySessionResolutionStatus::Superseded;
        }
    }

    /// Review round 6, finding 1: Ada, Bo and Cy tie for two seats; the first
    /// went to Ada and the second waits for Bo or Cy. The first seat is
    /// revised for Cy while the second waits, and the rerun waits for Ada or
    /// Bo. The record waiting for Bo or Cy (a seat tie has no round) must not
    /// be reused, which would offer Cy, already elected: the rerun gets a new
    /// record and the old one is set aside.
    #[test]
    fn a_rerun_after_revising_the_first_seat_does_not_reuse_the_stale_waiting_record() {
        let mut first = seat_record("seat-1", "4", "contest-1", 1, &["ada", "bo", "cy"], None);
        first.status = TallySessionResolutionStatus::Resolved;
        if let Some(data) = first.resolution_data.as_mut() {
            data.resolved_by_candidate_id = Some("cy".to_string());
        }
        let stale = seat_record("seat-2", "4", "contest-1", 2, &["cy", "bo"], None);
        // The session's records as the rerun finds them.
        let records = [first, stale];
        let now_tied = seat_tie(&["bo", "ada"]);
        assert!(!pending_resolution_exists(&records, "contest-1", &now_tied));
        let plan = plan_pending_records(
            &records,
            &["contest-1".to_string()],
            &[("contest-1".to_string(), now_tied)],
        );
        assert_eq!(
            plan,
            PendingRecordPlan {
                records: vec![None],
                superseded: vec!["seat-2".to_string()],
            }
        );
        // The same tie, its candidates in another order, keeps its record.
        let same = plan_pending_records(
            &records,
            &["contest-1".to_string()],
            &[("contest-1".to_string(), seat_tie(&["bo", "cy"]))],
        );
        assert_eq!(same.records, vec![Some("seat-2".to_string())]);
        assert!(same.superseded.is_empty());
        // Other votes make another tie.
        let mut recounted = seat_tie(&["bo", "cy"]);
        recounted.vote_count = 11;
        assert!(!pending_resolution_exists(
            &records,
            "contest-1",
            &recounted
        ));
    }

    /// A pending record of a contest the run counted without a pending tie
    /// is set aside; one of a contest the run did not count is left alone.
    #[test]
    fn a_waiting_record_whose_tie_is_gone_is_set_aside_only_in_the_contests_counted() {
        let waiting = vec![
            seat_record("a", "4", "contest-1", 1, &["bo", "cy"], None),
            seat_record("b", "4", "contest-2", 1, &["di", "ed"], None),
        ];
        let plan = plan_pending_records(&waiting, &["contest-1".to_string()], &[]);
        assert_eq!(plan.superseded, vec!["a".to_string()]);
        assert!(plan.records.is_empty());
        // Two ties of one contest in different rounds keep a record each.
        let mut round2 = make_pending_resolution("contest-x", 2);
        round2.id = "r2".to_string();
        let mut round3 = make_pending_resolution("contest-x", 3);
        round3.id = "r3".to_string();
        let plan = plan_pending_records(
            &[round2, round3],
            &["contest-x".to_string()],
            &[
                ("contest-x".to_string(), make_irv_metadata(3)),
                ("contest-x".to_string(), make_irv_metadata(2)),
            ],
        );
        assert_eq!(
            plan.records,
            vec![Some("r3".to_string()), Some("r2".to_string())]
        );
        assert!(plan.superseded.is_empty());
    }

    /// Review round 6, finding 2: both seats were decided, Ada then Bo (of
    /// Bo and Cy). Revising the first seat for Cy sets the second seat's
    /// decision aside: it is not applied, the rerun asks for the seat again
    /// (now Ada or Bo), and changing the first seat back to Ada does not bring
    /// the old decision for Bo back without a pause.
    #[test]
    fn revising_an_earlier_seat_sets_the_later_seats_aside() {
        let mut records = two_resolved_seats();
        let first = records[0].clone();
        // The same candidate again changes nothing.
        assert!(superseded_by_revision(&records, &first, "ada").is_empty());
        let later: Vec<String> = superseded_by_revision(&records, &first, "cy")
            .into_iter()
            .map(|r| r.id.clone())
            .collect();
        assert_eq!(later, vec!["seat-2".to_string()]);
        // Revising the latest seat sets nothing aside.
        let second = records[1].clone();
        assert!(superseded_by_revision(&records, &second, "cy").is_empty());

        set_aside(&mut records, &later);
        if let Some(data) = records[0].resolution_data.as_mut() {
            data.resolved_by_candidate_id = Some("cy".to_string());
        }
        // Only the first seat's decision is applied: the rerun waits for the
        // second seat.
        let applied = build_tie_resolutions_map(&records);
        let decisions: Vec<Option<&str>> = applied["contest-1"]
            .iter()
            .map(|d| d.resolved_by_candidate_id.as_deref())
            .collect();
        assert_eq!(decisions, vec![Some("cy")]);
        // Back to Ada: the set-aside decision for Bo is still not applied.
        if let Some(data) = records[0].resolution_data.as_mut() {
            data.resolved_by_candidate_id = Some("ada".to_string());
        }
        let applied = build_tie_resolutions_map(&records);
        assert_eq!(applied["contest-1"].len(), 1);
        // A set-aside record is neither revised by name nor by contest.
        let named = target_resolution(&records, "4", &decision("contest-1", "bo", Some("seat-2")))
            .expect_err("a superseded record");
        assert!(named.to_string().contains("was superseded"), "{named}");
        let unnamed = target_resolution(&records, "4", &decision("contest-1", "bo", None))
            .expect("the latest live record");
        assert_eq!(unnamed.id, "seat-1");
    }

    /// Review round 7, item 2: records created at the same instant, or
    /// without a time, are ordered as their ties come in the count, so a
    /// revision still sets the later seat aside; and the order is total.
    #[test]
    fn records_of_the_same_instant_follow_the_count() {
        for created_at in [chrono::DateTime::from_timestamp(60, 0), None] {
            let mut records = two_resolved_seats();
            // The second seat's id sorts first: the ids do not decide here.
            records[1].id = "a-seat-2".to_string();
            for record in records.iter_mut() {
                record.created_at = created_at;
            }
            let (first, second) = (&records[0], &records[1]);
            assert!(created_after(second, first), "{created_at:?}");
            assert!(!created_after(first, second), "{created_at:?}");
            let later: Vec<&str> = superseded_by_revision(&records, first, "cy")
                .into_iter()
                .map(|r| r.id.as_str())
                .collect();
            assert_eq!(later, ["a-seat-2"], "{created_at:?}");
            assert!(superseded_by_revision(&records, second, "cy").is_empty());
        }
        // Rounds: a later round after an earlier one, the last seats after
        // every round; the ids break what the count leaves equal.
        let mut round_2 = seat_record("r2", "4", "contest-1", 1, &["ada", "bo"], Some("ada"));
        let mut round_3 = seat_record("r3", "4", "contest-1", 1, &["bo", "cy"], Some("bo"));
        let seats = seat_record("s", "4", "contest-1", 1, &["ada", "bo", "cy"], Some("cy"));
        for (record, round) in [(&mut round_2, 2), (&mut round_3, 3)] {
            if let Some(data) = record.resolution_data.as_mut() {
                data.round_number = Some(round);
            }
        }
        assert!(created_after(&round_3, &round_2));
        assert!(created_after(&seats, &round_3));
        assert!(!created_after(&round_2, &seats));
        let twin = seat_record("t", "4", "contest-1", 1, &["ada", "bo", "cy"], Some("cy"));
        assert!(created_after(&twin, &seats) != created_after(&seats, &twin));
        // A time, when both have one and they differ, decides first.
        let earlier = seat_record("x", "4", "contest-1", 0, &["bo", "cy"], Some("bo"));
        assert!(created_after(&seats, &earlier));
    }

    /// Review round 7, item 3: the electoral log gets one statement per
    /// contest, naming its records in the order they were set aside.
    #[test]
    fn set_aside_records_are_logged_per_contest() {
        let records = [
            seat_record("a", "4", "contest-1", 1, &["ada", "bo"], None),
            seat_record("b", "4", "contest-2", 1, &["ada", "bo"], None),
            seat_record("c", "4", "contest-1", 2, &["bo", "cy"], None),
        ];
        let ids = ["a", "b", "c"].map(str::to_string);
        assert_eq!(
            by_contest(&records, &ids),
            vec![
                (
                    "contest-1".to_string(),
                    vec!["a".to_string(), "c".to_string()]
                ),
                ("contest-2".to_string(), vec!["b".to_string()]),
            ]
        );
        assert!(by_contest(&records, &[]).is_empty());
    }

    /// A waiting later seat is set aside as well, and a submission may not
    /// both revise a seat and decide a later seat the revision reopens.
    #[test]
    fn a_revision_and_a_decision_on_a_seat_it_reopens_are_not_submitted_together() {
        let mut records = two_resolved_seats();
        records[1].status = TallySessionResolutionStatus::Pending;
        let decisions = vec![
            decision("contest-1", "cy", Some("seat-1")),
            decision("contest-1", "bo", Some("seat-2")),
        ];
        let targets: Vec<&_> = records.iter().collect();
        let (_, message) = superseded_by_decisions(&records, &decisions, &targets)
            .expect_err("the revision reopens seat 2");
        assert!(message.contains("submit the revision alone"), "{message}");
        let alone = superseded_by_decisions(&records, &decisions[..1], &targets[..1]).unwrap();
        assert_eq!(
            alone,
            vec![("seat-1".to_string(), vec!["seat-2".to_string()])]
        );
    }

    /// Review round 6, finding 3: a submission without decisions is refused.
    #[test]
    fn a_submission_without_decisions_is_refused() {
        let (status, message) = require_decisions(&[]).expect_err("no decision");
        assert_eq!(status, Status::BadRequest);
        assert!(message.contains("No tie-break decision"), "{message}");
        assert!(require_decisions(&[decision("contest-1", "ada", None)]).is_ok());
    }

    #[test]
    fn the_superseded_status_keeps_its_stored_value() {
        let stored = "superseded";
        assert_eq!(TallySessionResolutionStatus::Superseded.to_string(), stored);
        assert_eq!(
            serde_json::from_value::<TallySessionResolutionStatus>(serde_json::json!(stored))
                .unwrap(),
            TallySessionResolutionStatus::Superseded
        );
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
        assert!(
            validate_named_resolution_allowed(&TallyExecutionStatus::AWAITING_INPUT, &pending)
                .is_ok()
        );
        assert!(
            validate_named_resolution_allowed(&TallyExecutionStatus::SUCCESS, &resolved).is_ok()
        );
        let (status, message) =
            validate_named_resolution_allowed(&TallyExecutionStatus::SUCCESS, &pending)
                .expect_err("a first decision after the tally ended");
        assert_eq!(status, Status::BadRequest);
        assert!(message.contains("not awaiting input"), "{message}");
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

    const ALL_SUBMISSIONS: [ResolutionSubmission; 2] = [
        ResolutionSubmission::ResumePausedTally,
        ResolutionSubmission::RecountCompletedTally,
    ];

    #[test]
    fn test_permitted_submission_is_returned() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Resolved,
            &["c-1", "c-2"],
        );
        let paused = permitted_resolution_submission(
            &TallyExecutionStatus::AWAITING_INPUT,
            false,
            &["contest-1"],
            &[resolution.clone()],
            &[ResolutionSubmission::ResumePausedTally],
        )
        .expect("a paused tally accepts the decisions");
        assert_eq!(paused, ResolutionSubmission::ResumePausedTally);
        let completed = permitted_resolution_submission(
            &TallyExecutionStatus::SUCCESS,
            true,
            &["contest-1"],
            &[resolution],
            &ALL_SUBMISSIONS,
        )
        .expect("a completed tally accepts changed decisions from a recounter");
        assert_eq!(completed, ResolutionSubmission::RecountCompletedTally);
    }

    #[test]
    fn test_recount_submission_needs_its_permission() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Resolved,
            &["c-1", "c-2"],
        );
        let error = permitted_resolution_submission(
            &TallyExecutionStatus::SUCCESS,
            true,
            &["contest-1"],
            &[resolution],
            &[ResolutionSubmission::ResumePausedTally],
        )
        .expect_err("changing a completed tally's decision is a recount");
        let not_permitted = error
            .downcast_ref::<ResolutionSubmissionNotPermitted>()
            .expect("a submission the caller may not make");
        assert_eq!(not_permitted.0, ResolutionSubmission::RecountCompletedTally);
    }

    #[test]
    fn test_refused_submission_is_a_validation_error() {
        let resolution = make_resolution_tests(
            "contest-1",
            TallySessionResolutionStatus::Resolved,
            &["c-1", "c-2"],
        );
        let error = permitted_resolution_submission(
            &TallyExecutionStatus::CANCELLED,
            true,
            &["contest-1"],
            &[resolution],
            &ALL_SUBMISSIONS,
        )
        .expect_err("a cancelled tally is final");
        let validation = error
            .downcast_ref::<TallyValidationError>()
            .expect("a validation error");
        assert_eq!(
            validation.to_string(),
            "Tally session is not awaiting input. Current status: CANCELLED"
        );
    }

    const TENANT: &str = "tenant-1";
    const EVENT: &str = "event-1";
    const SESSION: &str = "session-1";
    const ELECTION: &str = "election-1";

    /// A session in `status`, with one execution when `executed`.
    fn tally_ceremony(
        status: TallyExecutionStatus,
        is_execution_completed: bool,
        executed: bool,
    ) -> InMemoryTallyCeremony {
        let ceremony = InMemoryTallyCeremony::default();
        ceremony.add_session(TallySession {
            id: SESSION.to_string(),
            tenant_id: TENANT.to_string(),
            election_event_id: EVENT.to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            election_ids: Some(vec![ELECTION.to_string()]),
            area_ids: None,
            is_execution_completed,
            keys_ceremony_id: "keys-ceremony".to_string(),
            execution_status: Some(status.to_string()),
            threshold: 1,
            configuration: None,
            tally_type: None,
            permission_label: None,
        });
        if executed {
            ceremony.add_execution(TallySessionExecution {
                id: "execution-1".to_string(),
                tenant_id: TENANT.to_string(),
                election_event_id: EVENT.to_string(),
                created_at: None,
                last_updated_at: None,
                labels: None,
                annotations: None,
                current_message_id: 1,
                tally_session_id: SESSION.to_string(),
                session_ids: None,
                status: Some(serde_json::json!({
                    "logs": [], "trustees": [], "elections_status": []
                })),
                results_event_id: None,
                documents: None,
                run_reason: None,
            });
        }
        ceremony
    }

    async fn resume(
        ceremony: &InMemoryTallyCeremony,
        submission: ResolutionSubmission,
    ) -> anyhow::Result<()> {
        resume_tally_after_resolution_with(
            ceremony,
            TENANT,
            EVENT,
            SESSION,
            &[ELECTION.to_string()],
            submission,
        )
        .await
    }

    fn session_state(ceremony: &InMemoryTallyCeremony) -> (Option<String>, bool, usize) {
        let session = ceremony.session(SESSION);
        (
            session.execution_status,
            session.is_execution_completed,
            ceremony.executions(SESSION).len(),
        )
    }

    #[tokio::test]
    async fn test_paused_tally_resumes_without_a_recount() {
        let ceremony = tally_ceremony(TallyExecutionStatus::AWAITING_INPUT, false, true);
        resume(&ceremony, ResolutionSubmission::ResumePausedTally)
            .await
            .expect("the paused tally resumes");
        assert_eq!(
            session_state(&ceremony),
            (Some("IN_PROGRESS".to_string()), false, 1)
        );
    }

    #[tokio::test]
    async fn test_changed_decision_on_completed_tally_records_a_recount() {
        let ceremony = tally_ceremony(TallyExecutionStatus::SUCCESS, true, true);
        resume(&ceremony, ResolutionSubmission::RecountCompletedTally)
            .await
            .expect("the completed tally is recounted");
        assert_eq!(
            session_state(&ceremony),
            (Some("IN_PROGRESS".to_string()), false, 2)
        );
        let executions = ceremony.executions(SESSION);
        assert_eq!(
            executions
                .last()
                .expect("the recount execution")
                .run_reason
                .as_deref(),
            Some("RECOUNT")
        );
    }

    #[tokio::test]
    async fn test_completed_tally_without_execution_history_is_not_recounted() {
        let ceremony = tally_ceremony(TallyExecutionStatus::SUCCESS, true, false);
        let error = resume(&ceremony, ResolutionSubmission::RecountCompletedTally)
            .await
            .expect_err("nothing to recount");
        let validation = error
            .downcast_ref::<TallyValidationError>()
            .expect("a validation error");
        assert_eq!(
            validation.to_string(),
            "Only a completed tally session with execution history can be recounted"
        );
        assert_eq!(
            session_state(&ceremony),
            (Some("SUCCESS".to_string()), true, 0)
        );
    }

    #[tokio::test]
    async fn test_recount_that_cannot_lock_the_session_fails() {
        let ceremony = tally_ceremony(TallyExecutionStatus::SUCCESS, true, true);
        ceremony.fail(TallyCall::LockSession, "lock timeout");
        let error = resume(&ceremony, ResolutionSubmission::RecountCompletedTally)
            .await
            .expect_err("the lock is required");
        assert_eq!(error.to_string(), "lock timeout");
        assert_eq!(
            session_state(&ceremony),
            (Some("SUCCESS".to_string()), true, 1)
        );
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
