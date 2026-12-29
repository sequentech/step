// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::document::get_document;
use crate::services::documents::upload_and_return_document;
use crate::types::error::{Error, Result};
use anyhow::{anyhow, Context, Result as AnyhowResult};
use celery::error::TaskError;
use deadpool_postgres::{Client as DbClient, Transaction as DbTransaction};
use sequent_core::services::date::ISO8601;
use sequent_core::temp_path::get_file_size;
use tracing::{info, instrument};
use uuid::Uuid;

use crate::postgres::tally_provenance::{
    get_post_tally_run, record_results_documents_provenance, record_tally_document_provenance,
    PostTallyRun, TallyDocumentProvenance, TallyFileKind,
};
use crate::postgres::tally_session_execution::get_last_tally_session_execution;
use crate::postgres::tally_session_execution::insert_tally_session_execution;
use crate::services::compress::create_archive_from_folder;
use crate::services::compress::extract_archive_to_temp_dir;
use crate::services::database::get_hasura_pool;
use crate::services::reports::generation::{
    log_sealed_manifests, seal_tally_outputs, ReportRequester,
};
use crate::tasks::audit_log_outbox::kick_audit_log_outbox;
use crate::tasks::render_document_pdf::get_results_event_pdf_config;

use rusqlite::Connection as SqliteConnection;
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

use crate::services::pg_lock::PgLock;
use crate::services::tasks_semaphore::acquire_semaphore;
use chrono::Duration;

use crate::postgres::results_event::{get_results_event_by_id, set_results_event_tar_gz_pdfs};
use crate::postgres::tally_session::{
    lock_tally_session_for_update, set_post_tally_task_completed,
};
use crate::services::documents::get_document_as_temp_file;
use tokio::time::Duration as ChronoDuration;

use rayon::iter::IntoParallelIterator;
use rayon::iter::ParallelIterator;

/// Downloads the SQLite `sqlite_document_id`, the one
/// `tally_provenance::get_post_tally_run` found recorded as a file of the
/// task's results event: never one a tally session execution names.
#[instrument(skip(hasura_transaction), err)]
pub async fn download_recorded_sqlite(
    tenant_id: &str,
    election_event_id: &str,
    sqlite_document_id: &str,
    hasura_transaction: &DbTransaction<'_>,
) -> AnyhowResult<NamedTempFile> {
    let document = get_document(
        hasura_transaction,
        tenant_id,
        Some(election_event_id.to_string()),
        sqlite_document_id,
    )
    .await?
    .ok_or_else(|| anyhow!("Can't find document {}", sqlite_document_id))?;
    if document.id != sqlite_document_id {
        return Err(anyhow!(
            "Document {} is not the recorded SQLite",
            document.id
        ));
    }

    get_document_as_temp_file(tenant_id, &document).await
}

pub fn find_and_process_html_reports_parallel(
    root_path: &Path,
    pdf_options: PrintToPdfOptionsLocal,
) -> Result<()> {
    // Walk the directory and collect all valid HTML file paths first.
    // We filter and collect upfront to create a work queue.
    let html_files: Vec<_> = WalkDir::new(root_path)
        .into_iter()
        .filter_map(|e| e.ok()) // Filter out directory read errors
        .filter(|e| e.file_type().is_file()) // Keep only files
        .filter(|e| e.path().extension().and_then(std::ffi::OsStr::to_str) == Some("html"))
        .map(|e| e.into_path()) // Convert to PathBuf
        .collect();

    // Use `par_iter` to process the collected paths in parallel.
    // `try_for_each` will process items in parallel and stop on the first error.
    html_files
        .into_par_iter()
        .try_for_each(|path| -> Result<()> {
            // The processing logic for a single file is almost identical.
            let render = fs::read_to_string(&path)?;

            let bytes =
                PdfRenderer::render_pdf(render, Some(pdf_options.to_print_to_pdf_options()))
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

            let parent_dir = path.parent().ok_or_else(|| {
                anyhow!("Could not get parent directory for '{}'", path.display())
            })?;

            let dest_path = parent_dir.join(&document_name);

            fs::copy(&temp_path, &dest_path)
                .with_context(|| format!("Failed to copy PDF to '{}'", dest_path.display()))?;

            // The temp file will be automatically deleted when `temp_path` goes out of scope.

            Ok(())
        })?;

    Ok(())
}

#[instrument(err)]
pub async fn post_tally_task_impl(
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    results_event_id: Option<String>,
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

    // The results event and SQLite this run reads come only from the
    // server's records: the results event the task names, which must be
    // recorded for this tally session in tally_results_provenance, and the
    // newest SQLite recorded as its file. A tally session execution (which
    // admin-user may insert and edit) never redirects them.
    let source = match get_post_tally_run(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
        results_event_id.as_deref(),
    )
    .await?
    {
        Ok(PostTallyRun::Run(source)) => source,
        Ok(PostTallyRun::Superseded {
            latest_results_event_id,
        }) => {
            info!(
                "Skipping post-tally of results event {:?} of session {}: its latest \
                 recorded results event is {}",
                results_event_id, tally_session_id, latest_results_event_id,
            );
            hasura_transaction
                .rollback()
                .await
                .with_context(|| "error rolling back superseded post-tally transaction")?;
            return Ok(());
        }
        Err(refusal) => return Err(anyhow::Error::new(refusal).into()),
    };
    let results_event_id = source.results_event_id.clone();

    // The execution is read only to finalize this run (see below) and for
    // the editable fields its new execution copies; never for the results
    // event or the files this run reads.
    let tally_session_execution = get_last_tally_session_execution(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?
    .ok_or(anyhow!("Could not find last tally session execution."))?;
    let starting_execution_id = tally_session_execution.id.clone();

    let sqlite_file: NamedTempFile = download_recorded_sqlite(
        &tenant_id,
        &election_event_id,
        &source.sqlite_document_id,
        &hasura_transaction,
    )
    .await?;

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
            "SQLite results event id {} does not match the recorded results event id {}",
            results_event.id,
            results_event_id
        )
        .into());
    }

    // The results event's own row is the authoritative list of its files:
    // the tally archive is read from it, never from the copy of the list
    // inside the SQLite.
    let tar_gz_document_id = persisted_results_event
        .documents
        .as_ref()
        .and_then(|documents| documents.tar_gz.clone())
        .ok_or(anyhow!("No tar gz in the recorded results event"))?;
    // The SQLite keeps its own copy of the list, updated below.
    let sqlite_documents = results_event
        .documents
        .or(persisted_results_event.documents)
        .ok_or(anyhow!("Could not find results event documents"))?;

    let tar_gz_document = get_document(
        &hasura_transaction,
        &tenant_id.clone(),
        Some(election_event_id.to_string()),
        &tar_gz_document_id,
    )
    .await?
    .ok_or_else(|| anyhow!("Can't find document {}", tar_gz_document_id))?;

    let tar_gz_file = get_document_as_temp_file(&tenant_id, &tar_gz_document).await?;

    // Unpack targz

    let tally_path: tempfile::TempDir = extract_archive_to_temp_dir(tar_gz_file.path(), false)?;

    // The options of the results event this run holds: the one its task
    // names, recorded for this tally session, and its recorded SQLite says.
    let pdf_options = get_results_event_pdf_config(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &results_event_id,
    )
    .await?
    .ok_or(anyhow!("Could not find options."))?;

    let pdf_options = PrintToPdfOptionsLocal::from_pdf_options(pdf_options);

    // Search for all html reports that do not have pdf and generate it
    // The rayon renders block this thread until every PDF is done: hand this
    // worker's queue to another thread first, so the runtime keeps running
    // (meta#15652).
    tokio::task::block_in_place(|| {
        find_and_process_html_reports_parallel(tally_path.path(), pdf_options)
    })?;

    // The archive with the PDFs is a delivery of its own: its hash
    // manifests list them.
    let sealed = seal_tally_outputs(tally_path.path())?;

    // Create the archive again
    let (_tar_file_temp_path, tar_file_str, file_size) =
        create_archive_from_folder(tally_path.path(), false)?;

    let tar_document_id = Uuid::new_v4().to_string();
    let updated_targz_document = upload_and_return_document(
        &hasura_transaction,
        &tar_file_str,
        file_size,
        "application/gzip",
        &tenant_id,
        Some(election_event_id.to_string()),
        "tally.tar.gz",
        Some(tar_document_id.to_string()),
        false,
    )
    .await?;

    let election_event_id_clone = election_event_id.clone();
    let tenant_id_clone = tenant_id.clone();
    let results_event_id_clone = results_event_id.clone();
    let database_path_clone = sqlite_file.path().to_path_buf();

    let mut documents = sqlite_documents;
    documents.tar_gz_pdfs = Some(updated_targz_document.id.clone());

    // Only the new archive's link changes in the results event's own row;
    // every other link stays as the row has it.
    set_results_event_tar_gz_pdfs(
        &hasura_transaction,
        &tenant_id_clone,
        &election_event_id_clone,
        &results_event_id_clone,
        &updated_targz_document.id,
    )
    .await?;
    // The new archive (with its PDFs) is recorded as a file of the whole
    // tally of this results event, in this transaction: its Posts come
    // from tally_results_provenance, not from the row that lists it. Files
    // already recorded (by the tally or an earlier run) keep their rows.
    record_results_documents_provenance(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &results_event_id,
        &tally_session_id,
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

    // The new SQLite is a file of the results event this run holds, which
    // is recorded for this tally session.
    let provenance = record_tally_document_provenance(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &database_document_id,
        &results_event_id,
        &tally_session_id,
        TallyFileKind::Sqlite,
    )
    .await?;
    if provenance != TallyDocumentProvenance::Recorded {
        return Err(anyhow!("SQLite of results event {results_event_id} not recorded").into());
    }

    // The XLSX the new execution lists is copied from the last one (an
    // editable row, as the new one is): it lists nothing this run reads.
    let previous_xlsx = match tally_session_execution.documents.clone() {
        Some(documents) => serde_json::from_value::<TallySessionDocuments>(documents)?.xlsx,
        None => None,
    };

    let updated_documents = TallySessionDocuments {
        sqlite: Some(database_document_id.to_string()),
        xlsx: previous_xlsx,
    };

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
    let latest_execution = get_last_tally_session_execution(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?
    .ok_or(anyhow!("Could not find last tally session execution."))?;

    if latest_execution.id != starting_execution_id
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
    // Copy the status read under the lock: it includes lines appended to this
    // execution's logs while post-tally was running.
    let updated_status = serde_json::from_value(
        latest_execution
            .status
            .ok_or(anyhow!("No status in tally session execution"))?,
    )?;

    // Add a new tally session execution
    insert_tally_session_execution(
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

    set_post_tally_task_completed(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &tally_session_id,
    )
    .await?;

    log_sealed_manifests(
        &hasura_transaction,
        &tenant_id,
        &election_event_id,
        &sealed,
        &ReportRequester::default(),
    )
    .await?;

    hasura_transaction
        .commit()
        .await
        .with_context(|| "error comitting transaction")?;
    kick_audit_log_outbox();

    Ok(())
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(time_limit = 1200000, max_retries = 0, expires = 15)]
pub async fn post_tally_task(
    tenant_id: String,
    election_event_id: String,
    tally_session_id: String,
    // The results event the board read from tally_results_provenance when it
    // queued the task. A task queued before this argument existed has none
    // and is refused without writing anything (it expires after 15 seconds
    // anyway): the board queues the session again, with it.
    results_event_id: Option<String>,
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
    let mut interval = tokio::time::interval(ChronoDuration::from_secs(30));
    let mut current_task = tokio::spawn(post_tally_task_impl(
        tenant_id,
        election_event_id,
        tally_session_id,
        results_event_id,
    ));
    let _res = loop {
        tokio::select! {
            _ = interval.tick() => {
                // Execute the callback function here
                lock.update_expiry().await?;
            }
            res = &mut current_task => {

                break res.map_err(|err| Error::String(format!("Error executing loop: {:?}", err))).flatten();
            }
        }
    };
    lock.release().await?;

    Ok(())
}
