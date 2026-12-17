// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::ceremonies::result_readiness::{
    require_complete_result_document, uses_readiness_policy, write_execution_readiness,
    write_origin, ResultOrigin,
};
use sequent_core::ballot::TallyPdfPolicy;
use sequent_core::types::hasura::core::Document;

use crate::postgres::document::get_document;
use crate::services::documents::upload_and_return_document;
use crate::types::error::{Error, Result};
use anyhow::{anyhow, Context, Result as AnyhowResult};
use celery::error::TaskError;
use deadpool_postgres::{Client as DbClient, Transaction as DbTransaction};
use sequent_core::services::date::ISO8601;
use sequent_core::temp_path::get_file_size;
use sequent_core::types::hasura::core::TallySessionExecution;
use tracing::{info, instrument};
use uuid::Uuid;

use crate::postgres::tally_session_execution::get_last_tally_session_execution;
use crate::postgres::tally_session_execution::insert_tally_session_execution;
use crate::services::compress::create_archive_from_folder;
use crate::services::compress::extract_archive_to_temp_dir;
use crate::services::database::get_hasura_pool;
use crate::tasks::render_document_pdf::get_tally_pdf_config;

use rusqlite::Connection as SqliteConnection;
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::services::pdf::sync::PdfRenderer;
use sequent_core::sqlite::results_event::find_results_event_sqlite;
use sequent_core::sqlite::results_event::update_results_event_documents_sqlite;
use sequent_core::types::ceremonies::TallyRunReason;
use sequent_core::types::ceremonies::TallySessionDocuments;
use sequent_core::types::results::ResultsEvent;
use sequent_core::types::templates::PrintToPdfOptionsLocal;
use sequent_core::util::path::change_file_extension;
use sequent_core::util::temp_path::write_into_named_temp_file;
use std::fs;
use std::path::Path;
use tempfile::NamedTempFile;
use tokio::task;
use walkdir::WalkDir;

use crate::services::pg_lock::{
    run_while_held, LeaseKeeper, LeaseOutcome, PgLock, DEFAULT_LEASE_SECONDS,
};
use crate::services::tasks_semaphore::acquire_semaphore;
use chrono::Duration;

use crate::postgres::results_event::{get_results_event_by_id, update_results_event_documents};
use crate::postgres::tally_session::{
    get_tally_session_by_id, lock_tally_session_for_update, set_post_tally_task_completed,
};
use crate::services::documents::get_document_as_temp_file;

use crate::services::rayon_pools::pdf_render_pool;
use rayon::iter::IntoParallelIterator;
use rayon::iter::ParallelIterator;
use rayon::ThreadPool;
use std::path::PathBuf;

#[instrument(skip(hasura_transaction), err)]
pub async fn download_sqlite_database(
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    hasura_transaction: &DbTransaction<'_>,
    tally_session_execution: &TallySessionExecution,
) -> AnyhowResult<NamedTempFile> {
    // Recover sqlite database
    let documents: TallySessionDocuments =
        if let Some(documents) = &tally_session_execution.documents {
            let documents = serde_json::to_string(documents)?;
            deserialize_str::<TallySessionDocuments>(&documents)?
        } else {
            return Err(anyhow!(
            "Could not recover documents from tally session execution with id {tally_session_id}"
        )
            .into());
        };

    let sqlite_database_document_id = if let Some(id) = documents.sqlite {
        id
    } else {
        return Err(anyhow!(
            "Could not recover sqlite database from tally session execution with id {tally_session_id}"
        )
        .into());
    };

    let document = get_document(
        &hasura_transaction,
        &tenant_id,
        Some(election_event_id.to_string()),
        &sqlite_database_document_id,
    )
    .await?
    .ok_or_else(|| anyhow!("Can't find document {}", sqlite_database_document_id))?;

    let sqlite_database = get_document_as_temp_file(&tenant_id, &document).await?;

    Ok(sqlite_database)
}

pub fn find_and_process_html_reports_parallel(
    root_path: &Path,
    pdf_options: PrintToPdfOptionsLocal,
) -> Result<()> {
    // Rendering runs a browser per file, so it gets its own pool: on the
    // global one it would starve every other caller of rayon.
    for_each_html_report(root_path, pdf_render_pool()?, |path| -> Result<()> {
        // The processing logic for a single file is almost identical.
        let render = fs::read_to_string(&path)?;

        let bytes = PdfRenderer::render_pdf(render, Some(pdf_options.to_print_to_pdf_options()))
            .with_context(|| "Error converting html to pdf format")?;

        // Note: Creating temp files in parallel needs care, but `write_into_named_temp_file`
        // should be fine as it creates unique files.
        let (temp_path, _, _) = write_into_named_temp_file(&bytes, "reports-", ".pdf") // Changed extension to pdf for clarity
            .with_context(|| "Error writing to temp file")?;

        let filename: String = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(anyhow!("Could not get filename"))?
            .to_string();

        let document_name = change_file_extension(&filename, "pdf")
            .ok_or(anyhow!("Error changing file extension"))?;

        let parent_dir = path
            .parent()
            .ok_or_else(|| anyhow!("Could not get parent directory for '{}'", path.display()))?;

        let dest_path = parent_dir.join(&document_name);

        fs::copy(&temp_path, &dest_path)
            .with_context(|| format!("Failed to copy PDF to '{}'", dest_path.display()))?;

        // The temp file will be automatically deleted when `temp_path` goes out of scope.

        Ok(())
    })
}

/// Runs `process` on every HTML file under `root_path`, in parallel on
/// `pool`, stopping at the first error.
fn for_each_html_report<F>(root_path: &Path, pool: &ThreadPool, process: F) -> Result<()>
where
    F: Fn(PathBuf) -> Result<()> + Send + Sync,
{
    // Walk the directory and collect all valid HTML file paths first.
    // We filter and collect upfront to create a work queue.
    let html_files: Vec<PathBuf> = WalkDir::new(root_path)
        .into_iter()
        .filter_map(|e| e.ok()) // Filter out directory read errors
        .filter(|e| e.file_type().is_file()) // Keep only files
        .filter(|e| e.path().extension().and_then(std::ffi::OsStr::to_str) == Some("html"))
        .map(|e| e.into_path()) // Convert to PathBuf
        .collect();

    // `try_for_each` will process items in parallel and stop on the first error.
    pool.install(|| html_files.into_par_iter().try_for_each(process))
}

/// Converts every HTML report in the tally archive to PDF and uploads the
/// archive with them, returning the new document's id.
async fn render_tally_pdfs(
    hasura_transaction: &DbTransaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    tar_gz_document: &Document,
    result_origin: Option<ResultOrigin>,
) -> Result<String> {
    let tar_gz_file = get_document_as_temp_file(tenant_id, tar_gz_document).await?;

    // Unpack targz

    let tally_path: tempfile::TempDir = extract_archive_to_temp_dir(tar_gz_file.path(), false)?;
    drop(tar_gz_file);

    let pdf_options = get_tally_pdf_config(
        hasura_transaction,
        tenant_id,
        Some(election_event_id.to_string()),
        Some(tally_session_id.to_string()),
    )
    .await?;
    let pdf_options = match pdf_options {
        Some(options) => options,
        None if result_origin.is_some() => Default::default(),
        None => return Err(anyhow!("Could not find options.").into()),
    };

    let pdf_options = PrintToPdfOptionsLocal::from_pdf_options(pdf_options);

    // Search for all html reports that do not have pdf and generate it
    find_and_process_html_reports_parallel(tally_path.path(), pdf_options)?;

    // Create the archive again
    let (_tar_file_temp_path, tar_file_str, file_size) =
        create_archive_from_folder(tally_path.path(), false)?;
    drop(tally_path);

    let tar_document_id = Uuid::new_v4().to_string();
    let updated_targz_document = upload_and_return_document(
        hasura_transaction,
        &tar_file_str,
        file_size,
        "application/gzip",
        tenant_id,
        Some(election_event_id.to_string()),
        "tally.tar.gz",
        Some(tar_document_id.to_string()),
        false,
    )
    .await?;
    drop(_tar_file_temp_path);
    if let Some(origin) = result_origin {
        write_origin(
            hasura_transaction,
            tenant_id,
            &updated_targz_document.id,
            &origin,
        )
        .await?;
    }

    Ok(updated_targz_document.id)
}

#[instrument(err)]
pub async fn post_tally_task_impl(
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    lock: PgLock,
) -> Result<()> {
    let mut hasura_db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|error| anyhow!("Error getting client: {error}"))?;
    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .map_err(|err| format!("Error starting hasura transaction: {err}"))?;

    let session_at_start = get_tally_session_by_id(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;
    if post_task_already_completed(session_at_start.annotations.as_ref()) {
        info!(
            "Skipping: post tally already completed for event {} and session id {}",
            election_event_id, tally_session_id
        );
        return Ok(());
    }

    let tally_session_execution = get_last_tally_session_execution(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?
    .ok_or(anyhow!("Could not find last tally session execution."))?;
    let starting_execution_id = tally_session_execution.id.clone();

    let sqlite_file: NamedTempFile = download_sqlite_database(
        &tenant_id,
        &election_event_id,
        &tally_session_id,
        &hasura_transaction,
        &tally_session_execution,
    )
    .await?;

    let results_event_id = tally_session_execution
        .results_event_id
        .clone()
        .ok_or(anyhow!(
            "No results event id set in tally session execution"
        ))?;
    let persisted_results_event = get_results_event_by_id(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &results_event_id,
    )
    .await?;

    let database_path_clone = sqlite_file.path().to_path_buf();

    let election_event_id_clone = election_event_id.clone();
    let tenant_id_clone = tenant_id.clone();
    let results_event: ResultsEvent = task::spawn_blocking(move || -> Result<ResultsEvent> {
        let mut sqlite_connection = SqliteConnection::open(&database_path_clone)
            .map_err(|error| anyhow!("Error opening sqlite database: {error}"))?;
        let sqlite_transaction = sqlite_connection
            .transaction()
            .map_err(|error| anyhow!("Error starting sqlite database transaction: {error}"))?;

        // Get the tar.gz from the latest results
        let results_event = find_results_event_sqlite(
            &sqlite_transaction,
            &tenant_id_clone,
            &election_event_id_clone,
        )?;
        Ok(results_event)
    })
    .await
    .map_err(|e| anyhow!("{e}"))?
    .map_err(|e| anyhow!("{e}"))?;

    if results_event.id != results_event_id {
        return Err(anyhow!(
            "SQLite results event id {} does not match tally execution results event id {}",
            results_event.id,
            results_event_id
        )
        .into());
    }

    let results_event_documents = results_event
        .documents
        .or(persisted_results_event.documents)
        .ok_or(anyhow!("Could not find results event documents"))?;
    let tar_gz_document_id = results_event_documents
        .tar_gz
        .clone()
        .ok_or(anyhow!("No tar gz in results event"))?;

    let tar_gz_document = get_document(
        &hasura_transaction,
        &tenant_id.clone(),
        Some(election_event_id.to_string()),
        &tar_gz_document_id,
    )
    .await?
    .ok_or_else(|| anyhow!("Can't find document {}", tar_gz_document_id))?;

    let result_origin = require_complete_result_document(
        &hasura_transaction,
        &tenant_id,
        &tar_gz_document,
        Some(&tally_session_id),
    )
    .await?;
    let tally_session = get_tally_session_by_id(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;
    let tally_pdf_policy = tally_session
        .configuration
        .as_ref()
        .map(|configuration| configuration.get_tally_pdf_policy())
        .unwrap_or_default();
    let tar_gz_pdfs_document_id = match tally_pdf_policy {
        TallyPdfPolicy::ENABLED => Some(
            render_tally_pdfs(
                &hasura_transaction,
                &tenant_id,
                &election_event_id,
                &tally_session_id,
                &tar_gz_document,
                result_origin,
            )
            .await?,
        ),
        TallyPdfPolicy::DISABLED => {
            info!(
                "Not rendering tally PDFs for event {} and session {}: the tally PDF policy is disabled",
                election_event_id, tally_session_id
            );
            None
        }
    };

    let election_event_id_clone = election_event_id.clone();
    let tenant_id_clone = tenant_id.clone();
    let results_event_id_clone = results_event_id.clone();
    let database_path_clone = sqlite_file.path().to_path_buf();

    let mut documents = results_event_documents.clone();
    if tar_gz_pdfs_document_id.is_some() {
        documents.tar_gz_pdfs = tar_gz_pdfs_document_id;
    }

    // Update the documents in hasura database
    update_results_event_documents(
        &hasura_transaction,
        &tenant_id_clone,
        &results_event_id_clone,
        &election_event_id_clone,
        &documents,
    )
    .await?;

    // Update the documents in sqlite database
    let _ = task::spawn_blocking(move || -> Result<()> {
        let mut sqlite_connection = SqliteConnection::open(&database_path_clone)
            .map_err(|error| anyhow!("Error opening sqlite database: {error}"))?;
        let sqlite_transaction = sqlite_connection
            .transaction()
            .map_err(|error| anyhow!("Error starting sqlite database transaction: {error}"))?;

        update_results_event_documents_sqlite(
            &sqlite_transaction,
            &tenant_id_clone,
            &results_event_id_clone,
            &election_event_id_clone,
            &documents,
        )?;

        sqlite_transaction
            .commit()
            .map_err(|e| anyhow!("Error while commiting to sqlite database: {e}"))?;

        Ok(())
    })
    .await
    .map_err(|e| anyhow!("Error while updating sqlite database: {e}"))?;

    // Upload updated sqlite database
    let database_document_id = Uuid::new_v4().to_string();
    let file_name = format!("results-{}.db", results_event_id);
    let file_path = sqlite_file.path().to_string_lossy().to_string();
    let file_size = get_file_size(&file_path)?;

    let _document = upload_and_return_document(
        &hasura_transaction,
        &file_path,
        file_size,
        "application/vnd.sqlite3",
        &tenant_id,
        Some(election_event_id.to_string()),
        &file_name,
        Some(database_document_id.to_string()),
        false,
    )
    .await?;

    let previous_tally_session_documents: TallySessionDocuments = serde_json::from_value(
        tally_session_execution
            .documents
            .ok_or(anyhow!("No documents in tally session execution"))?,
    )?;

    let updated_documents = TallySessionDocuments {
        sqlite: Some(database_document_id.to_string()),
        xlsx: previous_tally_session_documents.xlsx.clone(),
    };

    let updated_status = serde_json::from_value(
        tally_session_execution
            .status
            .ok_or(anyhow!("No documents in tally session execution"))?,
    )?;

    // Recount creation takes the same row lock before appending its marker.
    // Re-read the head only after acquiring it: if this long-running task
    // started from an execution that is no longer current, committing its
    // NORMAL row would consume or hide the newer RECOUNT request.
    lock_tally_session_for_update(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;
    // Commit only while this run still owns the post-tally lock.
    lock.ensure_held(&hasura_transaction).await?;
    let latest_execution = get_last_tally_session_execution(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?
    .ok_or(anyhow!("Could not find last tally session execution."))?;

    let current_session = get_tally_session_by_id(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;
    if (uses_readiness_policy(current_session.annotations.as_ref())
        && (!current_session.is_execution_completed
            || !matches!(
                current_session.execution_status.as_deref(),
                Some("IN_PROGRESS" | "SUCCESS")
            )))
        || latest_execution.id != starting_execution_id
        || latest_execution.run_reason() == TallyRunReason::RECOUNT
    {
        info!(
            "Skipping stale post-tally finalization for event {} and session {}: \
             execution head changed from {} to {}",
            election_event_id, tally_session_id, starting_execution_id, latest_execution.id,
        );
        hasura_transaction
            .rollback()
            .await
            .with_context(|| "error rolling back stale post-tally transaction")?;
        return Ok(());
    }

    // Add a new tally session execution
    let final_execution = insert_tally_session_execution(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        tally_session_execution.current_message_id,
        &tally_session_id,
        Some(updated_status),
        Some(results_event_id),
        tally_session_execution.session_ids,
        Some(updated_documents),
        TallyRunReason::NORMAL,
    )
    .await?;

    if uses_readiness_policy(current_session.annotations.as_ref()) {
        let readiness = latest_execution
            .annotations
            .as_ref()
            .and_then(|a| a.get("result_readiness"))
            .ok_or(anyhow!(
                "Completed execution is missing its result readiness certificate"
            ))?;
        write_execution_readiness(&hasura_transaction, &final_execution, readiness).await?;
    }

    set_post_tally_task_completed(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;

    hasura_transaction
        .commit()
        .await
        .with_context(|| "error comitting transaction")?;

    Ok(())
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(time_limit = 1200000, max_retries = 0, expires = 15)]
pub async fn post_tally_task(
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
) -> Result<()> {
    let _permit = acquire_semaphore().await?;
    let Ok(lock) = PgLock::acquire(
        format!(
            "post-tally-task-{}-{}-{}",
            tenant_id, election_event_id, tally_session_id
        ),
        Uuid::new_v4().to_string(),
        ISO8601::now() + Duration::seconds(120),
    )
    .await
    else {
        info!(
            "Skipping: post tally in progress for event {} and session id {}",
            election_event_id, tally_session_id
        );
        return Ok(());
    };
    let keeper = LeaseKeeper::start(&lock, DEFAULT_LEASE_SECONDS);
    let current_task = tokio::spawn(post_tally_task_impl(
        tenant_id,
        election_event_id.clone(),
        tally_session_id.clone(),
        lock.clone(),
    ));
    let outcome = run_while_held(current_task, keeper.lost()).await;
    drop(keeper);
    lock.release().await?;

    match outcome {
        Ok(LeaseOutcome::Finished(result)) => result,
        Ok(LeaseOutcome::Lost) => Err(Error::String(format!(
            "Stopped post tally for event {election_event_id} and session id {tally_session_id}: \
             its lock was lost"
        ))),
        Err(err) => Err(Error::String(format!("Error executing loop: {:?}", err))),
    }
}

/// Whether a tally session's annotations say post-tally already finished.
/// `process_board` enqueues post_tally on every run while it is pending, so a
/// task that waited for a worker slot can start after another one finished.
fn post_task_already_completed(annotations: Option<&serde_json::Value>) -> bool {
    annotations
        .and_then(|annotations| annotations.get("is_post_task_completed"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::rayon_pools::tests::{run_with_timeout, GlobalPoolBlocker};
    use crate::services::rayon_pools::{build_pool, PDF_RENDER_THREAD_PREFIX};
    use serde_json::json;
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    #[test]
    fn only_a_completed_flag_means_post_tally_already_ran() {
        assert!(post_task_already_completed(Some(
            &json!({"is_post_task_completed": true, "other": 1})
        )));
        assert!(!post_task_already_completed(Some(
            &json!({"is_post_task_completed": false})
        )));
        assert!(!post_task_already_completed(Some(&json!({}))));
        assert!(!post_task_already_completed(Some(
            &json!({"is_post_task_completed": "true"})
        )));
        assert!(!post_task_already_completed(None));
    }

    /// HTML reports are processed on the given pool, never on the global
    /// one, so they finish while the global pool is fully busy.
    #[test]
    fn html_reports_run_on_the_given_pool() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("election/contest/area");
        fs::create_dir_all(&nested).unwrap();
        let mut expected = BTreeSet::new();
        for (dir, name) in [
            (root.path(), "a.html"),
            (nested.as_path(), "b.html"),
            (nested.as_path(), "c.html"),
        ] {
            let path = dir.join(name);
            fs::write(&path, "<html></html>").unwrap();
            expected.insert(path);
        }
        fs::write(nested.join("report.json"), "{}").unwrap();

        let pool = build_pool(PDF_RENDER_THREAD_PREFIX, 2).unwrap();
        let root_path = root.path().to_path_buf();

        let blocker = GlobalPoolBlocker::occupy();
        let visited = run_with_timeout(move || {
            let visited = Mutex::new(Vec::new());
            for_each_html_report(&root_path, &pool, |path| {
                let thread = std::thread::current().name().map(str::to_string);
                visited.lock().unwrap().push((path, thread));
                Ok(())
            })
            .map(|_| visited.into_inner().unwrap())
            .map_err(|err| err.to_string())
        });
        drop(blocker);

        let visited = visited
            .expect("processing HTML reports blocked on the busy global rayon pool")
            .unwrap();
        let paths: BTreeSet<PathBuf> = visited.iter().map(|(path, _)| path.clone()).collect();
        assert_eq!(paths, expected);
        assert_eq!(visited.len(), expected.len());
        for (path, thread) in visited {
            let thread = thread.unwrap_or_default();
            assert!(
                thread.starts_with(PDF_RENDER_THREAD_PREFIX),
                "{} was processed on thread {thread:?}",
                path.display()
            );
        }
    }

    #[test]
    fn html_reports_stop_at_the_first_error() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.html"), "<html></html>").unwrap();
        let pool = build_pool(PDF_RENDER_THREAD_PREFIX, 1).unwrap();

        let result =
            for_each_html_report(root.path(), &pool, |_| Err(anyhow!("render failed").into()));
        assert!(result.is_err());
    }
}
