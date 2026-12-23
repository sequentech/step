// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::election_event::delete_election_event as delete_election_event_postgres;
use crate::services::audit_log::AuditActor;
use crate::services::ballot_box_seal::refuse_sealed_event_delete;
use crate::services::custom_url::delete_election_event_custom_urls;
use crate::services::database::get_hasura_pool;
use crate::services::tasks_execution::{update_complete, update_fail};
use crate::tasks::audit_log_outbox::kick_audit_log_outbox;
use crate::types::error::Error;
use crate::{
    services::{
        delete_election_event::{
            archive_protocol_boards, delete_election_event_related_documents,
            delete_keycloak_realm, find_election_event_deletion_refusal,
            retire_election_event_electoral_log, stage_election_event_deletion,
        },
        providers::transactions_provider::provide_hasura_transaction,
    },
    types::error::Result,
};
use anyhow::{anyhow, Context, Result as AnyhowResult};
use celery::error::TaskError;
use celery::task::Task;
use deadpool_postgres::Transaction;
use futures::join;
use sequent_core::types::hasura::core::TasksExecution;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;
use tracing::instrument;
use uuid::Uuid;

/// What the deletion of an election event still has to do once its row is
/// gone, in its task's annotations. It is written in the transaction that
/// deletes the row, so it is there exactly when the event can't be found
/// any more, and a later run of the task finishes it.
pub const PENDING_CLEANUP_ANNOTATION: &str = "pending_cleanup";

/// A step of the cleanup after the event's deletion committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupStep {
    Files,
    Realm,
    CustomUrls,
    ElectoralLog,
}

impl CleanupStep {
    pub const ALL: [CleanupStep; 4] = [
        CleanupStep::Files,
        CleanupStep::Realm,
        CleanupStep::CustomUrls,
        CleanupStep::ElectoralLog,
    ];

    fn name(self) -> &'static str {
        match self {
            CleanupStep::Files => "files",
            CleanupStep::Realm => "realm",
            CleanupStep::CustomUrls => "custom URLs",
            CleanupStep::ElectoralLog => "electoral-log database",
        }
    }
}

/// The cleanup a deleted event still needs, and what it needs to do it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingCleanup {
    pub realm: String,
    /// Names the retired log database.
    pub retired_at: u64,
    pub steps: Vec<CleanupStep>,
}

/// Why a deletion did not finish.
#[derive(Debug)]
enum DeletionFailure {
    /// Refused or rolled back: the event is as it was.
    NotDeleted(anyhow::Error),
    /// The event is gone, or may be: a later run of the task finishes what
    /// the task's annotation says is left.
    Unfinished(anyhow::Error),
}

/// How the task ends after `failure`: its log line, and whether it runs
/// again (`exhausted` when no retry is left).
fn outcome(failure: &DeletionFailure, exhausted: bool) -> (String, bool) {
    match failure {
        DeletionFailure::NotDeleted(err) => {
            (format!("Error deleting election event: {err:#}"), false)
        }
        DeletionFailure::Unfinished(err) if !exhausted => (
            format!(
                "The election event's deletion did not finish; it is tried \
                 again in {RETRY_MINUTES} minutes: {err:#}"
            ),
            true,
        ),
        DeletionFailure::Unfinished(err) => (
            format!(
                "The election event's deletion did not finish (what is left \
                 is in this task's annotations): {err:#}"
            ),
            false,
        ),
    }
}

/// Minutes between runs of a deletion that did not finish: the task's
/// `min_retry_delay` and `max_retry_delay`, with 6 retries, an hour in all.
const RETRY_MINUTES: u32 = 10;

/// Runs the cleanup `pending` lists: the event's files, realm and custom URLs
/// side by side, then its electoral-log database. Retiring a database can't
/// be rolled back, so it runs once the event's deletion is committed; the
/// database is kept, closed to connections, until it is erased under the
/// retention policy. Returns each step with how it ended.
async fn run_cleanup(
    tenant_id: &str,
    election_event_id: &str,
    pending: &PendingCleanup,
) -> Vec<(CleanupStep, AnyhowResult<()>)> {
    let wanted = |step| pending.steps.contains(&step);
    let realm = pending.realm.as_str();
    let (documents, keycloak, custom_urls) = join!(
        run_if(wanted(CleanupStep::Files), || {
            delete_election_event_related_documents(tenant_id, election_event_id)
        }),
        run_if(wanted(CleanupStep::Realm), || delete_keycloak_realm(realm)),
        run_if(wanted(CleanupStep::CustomUrls), || async move {
            delete_election_event_custom_urls(tenant_id, election_event_id)
                .await
                .map(|_| ())
        }),
    );
    let retired = run_if(wanted(CleanupStep::ElectoralLog), || {
        retire_election_event_electoral_log(tenant_id, election_event_id, pending.retired_at)
    })
    .await;
    vec![
        (CleanupStep::Files, documents),
        (CleanupStep::Realm, keycloak),
        (CleanupStep::CustomUrls, custom_urls),
        (CleanupStep::ElectoralLog, retired),
    ]
}

/// `step` with retries when `wanted`, else nothing to do.
async fn run_if<F, Fut>(wanted: bool, step: F) -> AnyhowResult<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = AnyhowResult<()>>,
{
    if wanted {
        with_retries(step).await
    } else {
        Ok(())
    }
}

/// The steps that failed, which the cleanup still has to do.
fn steps_left(results: &[(CleanupStep, AnyhowResult<()>)]) -> Vec<CleanupStep> {
    results
        .iter()
        .filter(|(_, result)| result.is_err())
        .map(|(step, _)| *step)
        .collect()
}

async fn hasura_client() -> AnyhowResult<deadpool_postgres::Object> {
    get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| anyhow!("Error getting hasura client: {err}"))
}

/// The cleanup an earlier run of the task left, if it deleted the event.
async fn read_pending_cleanup(
    tx: &Transaction<'_>,
    task_id: &Uuid,
) -> AnyhowResult<Option<PendingCleanup>> {
    let value: Option<Value> = tx
        .query_opt(
            "SELECT annotations -> $2 FROM sequent_backend.tasks_execution WHERE id = $1",
            &[task_id, &PENDING_CLEANUP_ANNOTATION],
        )
        .await?
        .and_then(|row| row.get(0));
    value
        .map(serde_json::from_value)
        .transpose()
        .context("Unreadable cleanup left by the election event's deletion")
}

/// Saves what the cleanup still has to do, or clears it when nothing is left.
async fn save_pending_cleanup(
    tx: &Transaction<'_>,
    task_id: &Uuid,
    pending: &PendingCleanup,
) -> AnyhowResult<()> {
    let updated = if pending.steps.is_empty() {
        tx.execute(
            "UPDATE sequent_backend.tasks_execution SET annotations = annotations - $2 \
             WHERE id = $1",
            &[task_id, &PENDING_CLEANUP_ANNOTATION],
        )
        .await?
    } else {
        tx.execute(
            "UPDATE sequent_backend.tasks_execution \
             SET annotations = coalesce(annotations, '{}'::jsonb) || jsonb_build_object($2::text, $3::jsonb) \
             WHERE id = $1",
            &[task_id, &PENDING_CLEANUP_ANNOTATION, &serde_json::to_value(pending)?],
        )
        .await?
    };
    // Without its task row, a deletion would leave nothing to finish its
    // cleanup: it rolls back instead.
    if updated != 1 {
        return Err(anyhow!(
            "The task {task_id} to record the election event's cleanup in was not found"
        ));
    }
    Ok(())
}

/// Waits between attempts of a step after the event's deletion committed:
/// the event can't be deleted again, so a passing outage of S3, Keycloak or
/// Cloudflare must not leave its data behind.
const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(10)];

/// Runs `step`, again after each of `RETRY_DELAYS` while it fails. Every
/// step is idempotent.
async fn with_retries<F, Fut>(step: F) -> AnyhowResult<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = AnyhowResult<()>>,
{
    retry_after(&RETRY_DELAYS, step).await
}

/// Runs `step`, again after each of `delays` while it fails.
async fn retry_after<F, Fut>(delays: &[Duration], mut step: F) -> AnyhowResult<()>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = AnyhowResult<()>>,
{
    for delay in delays {
        match step().await {
            Ok(()) => return Ok(()),
            Err(error) => {
                tracing::warn!("Retrying after a failed cleanup step: {error:#}");
                tokio::time::sleep(*delay).await;
            }
        }
    }
    step().await
}

/// Ok when every step succeeded, else one error naming each step that failed.
fn all_done(steps: Vec<(&str, AnyhowResult<()>)>) -> AnyhowResult<()> {
    let failures: Vec<String> = steps
        .into_iter()
        .filter_map(|(step, result)| result.err().map(|err| format!("{step}: {err:#}")))
        .collect();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(anyhow!(failures.join("; ")))
    }
}

/// Deletes the election event, then what it has outside the database. A
/// run that finds the cleanup an earlier run of the same task left (the
/// event is already gone) only finishes that cleanup.
#[instrument(err(Debug))]
async fn delete_election_event(
    tenant_id: String,
    election_event_id: String,
    realm: String,
    permission_labels: Vec<String>,
    deleted_by: Option<AuditActor>,
    task_id: String,
) -> Result<(), DeletionFailure> {
    let task = Uuid::parse_str(&task_id)
        .context("Invalid task id")
        .map_err(DeletionFailure::NotDeleted)?;
    // Not knowing whether an earlier run deleted the event is retried.
    let left = pending_cleanup_of(&task)
        .await
        .map_err(DeletionFailure::Unfinished)?;
    let pending = match left {
        Some(pending) => pending,
        None => match delete_event_row(
            &tenant_id,
            &election_event_id,
            realm,
            permission_labels,
            deleted_by,
            &task,
        )
        .await
        {
            Ok(pending) => pending,
            // A commit whose answer was lost: its record says so.
            Err(err) => match pending_cleanup_of(&task).await {
                Ok(Some(pending)) => pending,
                Ok(None) => return Err(DeletionFailure::NotDeleted(err)),
                Err(_) => return Err(DeletionFailure::Unfinished(err)),
            },
        },
    };

    // The event is gone and can't be deleted again, so each step runs
    // whatever happens to the others, and the task reports every failure.
    let results = run_cleanup(&tenant_id, &election_event_id, &pending).await;
    let left = PendingCleanup {
        steps: steps_left(&results),
        ..pending
    };
    let saved = async {
        let mut client = hasura_client().await?;
        let tx = client.transaction().await?;
        save_pending_cleanup(&tx, &task, &left).await?;
        tx.commit().await?;
        AnyhowResult::Ok(())
    }
    .await;
    all_done(
        results
            .into_iter()
            .map(|(step, result)| (step.name(), result))
            .chain([("recording what is left", saved)])
            .collect(),
    )
    .map_err(DeletionFailure::Unfinished)
}

/// The cleanup an earlier run of the task left, read in its own transaction.
async fn pending_cleanup_of(task: &Uuid) -> AnyhowResult<Option<PendingCleanup>> {
    let mut client = hasura_client().await?;
    let tx = client.transaction().await?;
    let left = read_pending_cleanup(&tx, task).await?;
    tx.commit().await?;
    Ok(left)
}

/// Deletes the event's row and what is in the database with it, and records
/// in the task the cleanup that follows, in one transaction.
async fn delete_event_row(
    tenant_id: &str,
    election_event_id: &str,
    realm: String,
    permission_labels: Vec<String>,
    deleted_by: Option<AuditActor>,
    task: &Uuid,
) -> AnyhowResult<PendingCleanup> {
    let tenant_id_cloned = tenant_id.to_string();
    let election_event_id_cloned = election_event_id.to_string();
    let task_id = task.to_string();
    let task = *task;
    // Names the retired log database, in the tenant log's entry and on the server.
    let retired_at = electoral_log::timestamp();
    let pending = PendingCleanup {
        realm,
        retired_at,
        steps: CleanupStep::ALL.to_vec(),
    };
    let recorded = pending.clone();
    provide_hasura_transaction(|hasura_transaction| {
        let recorded = recorded.clone();
        Box::pin(async move {
            if let Some(refusal) = find_election_event_deletion_refusal(
                hasura_transaction,
                &tenant_id_cloned,
                &election_event_id_cloned,
                &permission_labels,
            )
            .await?
            {
                return Err(refusal.into());
            }

            // The tenant log's entry is queued before anything is removed.
            stage_election_event_deletion(
                hasura_transaction,
                &tenant_id_cloned,
                &election_event_id_cloned,
                deleted_by.as_ref(),
                Some(&task_id),
                retired_at,
            )
            .await?;

            delete_election_event_in(
                hasura_transaction,
                &tenant_id_cloned,
                &election_event_id_cloned,
            )
            .await?;
            save_pending_cleanup(hasura_transaction, &task, &recorded).await?;
            Ok(())
        })
    })
    .await?;

    kick_audit_log_outbox();
    Ok(pending)
}

/// Deletes the election event in `hasura_transaction`, and archives its
/// boards. An event with ballot box seals is refused first, before anything
/// is deleted (VOTE-FREEZE). Its files, realm and custom URLs go once the
/// transaction commits (`run_cleanup`).
#[instrument(skip(hasura_transaction), err)]
pub async fn delete_election_event_in(
    hasura_transaction: &deadpool_postgres::Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> AnyhowResult<()> {
    // Hold the parent row so a concurrent ceremony cannot add metadata between
    // archival and the explicit child cleanup (foreign keys take KEY SHARE).
    hasura_transaction.query_one("SELECT id FROM sequent_backend.election_event WHERE tenant_id=$1::text::uuid AND id=$2::text::uuid FOR UPDATE", &[&tenant_id,&election_event_id]).await?;
    refuse_sealed_event_delete(hasura_transaction, tenant_id, election_event_id).await?;

    archive_protocol_boards(hasura_transaction, tenant_id, election_event_id)
        .await
        .map_err(|err| anyhow!("Error deleting election event from hasura db: {err}"))?;

    delete_election_event_postgres(hasura_transaction, tenant_id, election_event_id)
        .await
        .map_err(|err| anyhow!("Error deleting election event from postgres db: {err}"))?;

    Ok(())
}

/// Whether the task has no retry left.
fn retries_exhausted(retries: u32, max_retries: Option<u32>) -> bool {
    max_retries.is_some_and(|max| retries >= max)
}

/// A deletion that did not finish is run again every `RETRY_MINUTES` for an
/// hour (celery waits `max(min(2^retries, max), min)` seconds); each run
/// does only what the task's annotation still lists. After the last one,
/// the task stays failed with it.
#[instrument(skip(task), err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(
    bind = true,
    max_retries = 6,
    min_retry_delay = 600,
    max_retry_delay = 600,
    retry_for_unexpected = true
)]
pub async fn delete_election_event_t(
    task: &Self,
    tenant_id: String,
    election_event_id: String,
    realm: String,
    task_execution: TasksExecution,
    permission_labels: Vec<String>,
    deleted_by: Option<AuditActor>,
) -> Result<()> {
    let res = delete_election_event(
        tenant_id,
        election_event_id,
        realm,
        permission_labels,
        deleted_by,
        task_execution.id.clone(),
    )
    .await;

    match res {
        Ok(()) => update_complete(&task_execution, None).await?,
        Err(failure) => {
            let exhausted = retries_exhausted(task.request().retries, task.max_retries());
            let (error, again) = outcome(&failure, exhausted);
            update_fail(&task_execution, &error).await?;
            if again {
                return Err(Error::String(error));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_WAIT: [Duration; 2] = [Duration::ZERO; 2];
    /// The task's `max_retries`.
    const RETRIES: u32 = 6;

    #[tokio::test]
    async fn a_cleanup_step_is_tried_again_after_a_passing_failure() {
        let mut calls = 0;
        let result = retry_after(&NO_WAIT, || {
            calls += 1;
            let attempt = calls;
            async move {
                if attempt < 3 {
                    Err(anyhow!("Cloudflare 503"))
                } else {
                    Ok(())
                }
            }
        })
        .await;
        assert!(result.is_ok());
        assert_eq!(calls, 3);

        let mut calls = 0;
        let result = retry_after(&NO_WAIT, || {
            calls += 1;
            async { Err::<(), _>(anyhow!("still down")) }
        })
        .await;
        assert_eq!(result.unwrap_err().to_string(), "still down");
        assert_eq!(calls, 3);
    }

    #[test]
    fn the_cleanup_left_is_what_failed_and_reads_back() {
        let results = vec![
            (CleanupStep::Files, Ok(())),
            (CleanupStep::Realm, Err(anyhow!("Keycloak down"))),
            (CleanupStep::CustomUrls, Err(anyhow!("Cloudflare 503"))),
            (CleanupStep::ElectoralLog, Ok(())),
        ];
        assert_eq!(
            steps_left(&results),
            [CleanupStep::Realm, CleanupStep::CustomUrls]
        );
        let pending = PendingCleanup {
            realm: "event-realm".to_string(),
            retired_at: 1_800_000_000_000,
            steps: steps_left(&results),
        };
        let value = serde_json::to_value(&pending).unwrap();
        assert_eq!(value["steps"], serde_json::json!(["realm", "custom_urls"]));
        assert_eq!(
            serde_json::from_value::<PendingCleanup>(value).unwrap(),
            pending
        );
    }

    #[tokio::test]
    async fn a_step_not_left_is_not_run_again() {
        let mut calls = 0;
        let result = run_if(false, || {
            calls += 1;
            async { Err::<(), _>(anyhow!("must not run")) }
        })
        .await;
        assert!(result.is_ok());
        assert_eq!(calls, 0);
    }

    #[test]
    fn a_deletion_that_did_not_finish_runs_again_every_ten_minutes_for_an_hour() {
        let defaults = delete_election_event_t::DEFAULTS;
        assert_eq!(defaults.max_retries, Some(RETRIES));
        assert_eq!(defaults.min_retry_delay, Some(RETRY_MINUTES * 60));
        assert_eq!(defaults.max_retry_delay, Some(RETRY_MINUTES * 60));
        assert_eq!(defaults.retry_for_unexpected, Some(true));
        assert!(!retries_exhausted(0, Some(RETRIES)));
        assert!(!retries_exhausted(RETRIES - 1, Some(RETRIES)));
        assert!(retries_exhausted(RETRIES, Some(RETRIES)));
        assert!(!retries_exhausted(9, None));
    }

    #[test]
    fn only_a_deletion_that_may_have_happened_runs_again() {
        let refused = DeletionFailure::NotDeleted(anyhow!("voting is open"));
        let (log, again) = outcome(&refused, false);
        assert!(!again);
        assert_eq!(log, "Error deleting election event: voting is open");

        let left = || DeletionFailure::Unfinished(anyhow!("realm: Keycloak down"));
        let (log, again) = outcome(&left(), false);
        assert!(again);
        assert!(log.contains("tried again in 10 minutes"), "{log}");
        let (log, again) = outcome(&left(), true);
        assert!(!again);
        assert!(log.contains("in this task's annotations"), "{log}");
    }

    #[test]
    fn every_failed_step_is_reported_and_none_hides_another() {
        assert!(all_done(vec![("files", Ok(())), ("realm", Ok(()))]).is_ok());
        let error = all_done(vec![
            ("files", Err(anyhow!("S3 down"))),
            ("realm", Ok(())),
            ("custom URLs", Err(anyhow!("Cloudflare 503"))),
        ])
        .unwrap_err()
        .to_string();
        assert_eq!(error, "files: S3 down; custom URLs: Cloudflare 503");
    }
}
