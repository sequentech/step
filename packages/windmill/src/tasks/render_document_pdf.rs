// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::postgres::document::{get_document, get_document_post_scope};
use crate::postgres::rendered_document_source::record_rendered_document_source;
use crate::postgres::tally_provenance::{
    bound_tally, get_document_tally_bindings, LEGACY_TALLY_POLICY,
};
use crate::services::ceremonies::velvet_tally::generate_initial_state;
use crate::services::compress::extract_archive_to_temp_dir;
use crate::services::consolidation::create_transmission_package_service::download_results_event_tar_gz_to_file;
use crate::services::database::get_hasura_pool;
use crate::services::documents::{
    get_document_as_temp_file, upload_and_return_document_with_annotations,
};
use crate::services::reports::generation::{
    attach_report_manifest, manifest_of, manifest_of_document, ReportRequester, WrittenManifest,
};
use crate::services::tasks_execution::{update_complete, update_fail};
use crate::services::tasks_semaphore::acquire_semaphore;
use crate::tasks::audit_log_outbox::kick_audit_log_outbox;
use crate::types::error::{Error as WrapError, Result as WrapResult};
use anyhow::{anyhow, Context, Result};
use celery::error::TaskError;
use deadpool_postgres::Client as DbClient;
use deadpool_postgres::Transaction;
use sequent_core::election_config::archive::Artifact;
use sequent_core::election_config::manifest::ReportManifest;
use sequent_core::serialization::deserialize_with_path::deserialize_value;
use sequent_core::services::pdf::{PdfRenderer, PrintToPdfOptions};
use sequent_core::temp_path::write_into_named_temp_file;
use sequent_core::types::hasura::core::{DocumentAnnotations, TasksExecution};
use sequent_core::util::path::change_file_extension;
use std::io::{Read, Seek};
use tracing::instrument;
use velvet::config::generate_reports::PipeConfigGenerateReports;
use velvet::pipes::pipe_name::PipeName;

/// The PDF options of the tally that created results event
/// `results_event_id`, from that results event's own archive: never from a
/// tally session's executions, which admin-user may edit.
#[instrument(err, skip(hasura_transaction))]
pub async fn get_results_event_pdf_config(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
) -> Result<Option<PrintToPdfOptions>> {
    let tar_gz_file = download_results_event_tar_gz_to_file(
        hasura_transaction,
        tenant_id,
        election_event_id,
        results_event_id,
    )
    .await?;

    let tally_path = extract_archive_to_temp_dir(tar_gz_file.path(), false)?;

    tally_pdf_options(&tally_path.into_path())
}

/// The PDF options of the tally whose working folder is `tally_path`.
pub fn tally_pdf_options(tally_path: &std::path::Path) -> Result<Option<PrintToPdfOptions>> {
    let state = generate_initial_state(&tally_path.to_path_buf(), "decode-ballots")?;

    let pipe = state
        .stages
        .iter()
        .find_map(|stage| {
            stage
                .pipeline
                .iter()
                .find(|pipeline| pipeline.pipe == PipeName::GenerateReports)
        })
        .ok_or(anyhow!("Can't find pipe"))?;

    let config: PipeConfigGenerateReports =
        deserialize_value(pipe.config.clone().ok_or(anyhow!("Missing pipe config"))?)?;

    Ok(config
        .pdf_options
        .map(|option| option.to_print_to_pdf_options()))
}

/// The hash manifest of a PDF rendered from a document that was stored
/// with one: the PDF, under the configuration the document's names.
pub fn rendered_pdf_manifest(
    source: &ReportManifest,
    name: &str,
    pdf: &[u8],
) -> Result<WrittenManifest> {
    manifest_of(
        &source.report_type,
        &source.configuration,
        &[Artifact {
            name: name.to_string(),
            bytes: pdf.to_vec(),
        }],
    )
}

#[instrument(err)]
pub async fn render_document_pdf_wrap(
    tenant_id: String,
    document_id: String,
    election_event_id: Option<String>,
    executer_username: Option<String>,
    output_document_id: String,
    tally_id: Option<String>,
) -> Result<()> {
    let mut db_client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .map_err(|err| anyhow!("{:?}", err))?;
    let hasura_transaction = db_client.transaction().await?;

    let Some(document) = get_document(
        &hasura_transaction,
        &tenant_id,
        election_event_id.clone(),
        &document_id,
    )
    .await?
    else {
        return Err(anyhow!("Document not found: {}", document_id));
    };
    // The PDF is stored in its source's own event, from the source's row,
    // never from the task's arguments.
    let source_id = document.id.clone();
    let event_id = document.election_event_id.clone();
    if election_event_id.is_some() && election_event_id != event_id {
        return Err(anyhow!(
            "Document {document_id} is not of the requested event"
        ));
    }
    if document.media_type.as_deref() != Some("text/html") {
        return Err(anyhow!("Document {document_id} is not an HTML document"));
    }
    // The rows that list the source are read by tenant and id, in every
    // event, and must all be of the source row's event; a source of no event
    // is rendered only when no such row lists it.
    get_document_post_scope(
        &hasura_transaction,
        &tenant_id,
        &source_id,
        event_id.as_deref(),
    )
    .await??;
    // The render takes its options from the one results event that lists
    // the source, and only when the tally worker recorded the requested
    // session for it, checked again before anything is read from it: never
    // a tally session's newest results or last execution. A legacy document
    // follows LEGACY_TALLY_POLICY.
    let listed = get_document_tally_bindings(&hasura_transaction, &tenant_id, &source_id).await?;
    let tally = bound_tally(
        tally_id.as_deref(),
        event_id.as_deref(),
        &listed,
        LEGACY_TALLY_POLICY,
    )?;

    let pdf_options = match (event_id.as_deref(), tally.as_ref()) {
        (Some(event_id), Some(tally)) => {
            get_results_event_pdf_config(
                &hasura_transaction,
                &tenant_id,
                event_id,
                &tally.results_event_id,
            )
            .await?
        }
        _ => None,
    };

    let mut temp_document = get_document_as_temp_file(&tenant_id, &document).await?;
    temp_document.rewind()?;
    let mut render = String::new();
    temp_document.read_to_string(&mut render)?;

    let bytes = PdfRenderer::render_pdf(render, pdf_options)
        .await
        .with_context(|| "Error converting html to pdf format")?;
    let (_temp_path, temp_path_string, file_size) =
        write_into_named_temp_file(&bytes, "reports-", ".html")
            .with_context(|| "Error writing to file")?;

    let document_name = change_file_extension(
        &document.name.ok_or(anyhow!("Missing document name"))?,
        "pdf",
    )
    .ok_or(anyhow!("Error changing file extension"))?;

    // A rendering of a report of a signed configuration is a file of that
    // report: it gets its hash manifest, stored and logged with it.
    let mut annotations = DocumentAnnotations::default();
    let mut stored_manifest = None;
    if let (Some(source), Some(event_id)) = (
        manifest_of_document(document.annotations.as_ref())?,
        event_id.as_deref(),
    ) {
        stored_manifest = Some(
            attach_report_manifest(
                &hasura_transaction,
                &tenant_id,
                event_id,
                &rendered_pdf_manifest(&source, &document_name, &bytes)?,
                &mut annotations,
            )
            .await?,
        );
    }

    let _document = upload_and_return_document_with_annotations(
        &hasura_transaction,
        &temp_path_string,
        file_size,
        "application/pdf",
        &tenant_id,
        event_id.clone(),
        &document_name,
        Some(output_document_id.clone()),
        false,
        &annotations,
    )
    .await?;

    // The PDF keeps its source's Posts: the access check reads them from
    // this server-written row, committed with the PDF.
    if let Some(event_id) = event_id.as_deref() {
        record_rendered_document_source(
            &hasura_transaction,
            &tenant_id,
            event_id,
            &output_document_id,
            &source_id,
            tally.as_ref(),
        )
        .await?;
    }

    let logged = stored_manifest.is_some();
    if let Some(stored) = stored_manifest {
        stored
            .log(
                &hasura_transaction,
                &ReportRequester::named(executer_username.clone()),
            )
            .await?;
    }

    hasura_transaction.commit().await?;
    if logged {
        kick_audit_log_outbox();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::election_config::manifest::{
        sha256_hex, ConfigurationStamp, ReportManifestFormat,
    };

    #[test]
    fn a_rendered_pdf_is_listed_under_the_configuration_of_what_it_was_rendered_from() {
        let source = ReportManifest {
            format: ReportManifestFormat::V1,
            report_type: "ELECTORAL_RESULTS".to_string(),
            configuration: ConfigurationStamp {
                external_id: "ov-2028".to_string(),
                revision: 3,
                manifest_sha256: "ab".repeat(32),
                template_sha256: "cd".repeat(32),
            },
            files: Vec::new(),
        };

        let written = rendered_pdf_manifest(&source, "report.pdf", b"%PDF-1.5").unwrap();

        assert_eq!(written.manifest.report_type, "ELECTORAL_RESULTS");
        assert_eq!(written.manifest.configuration, source.configuration);
        assert_eq!(written.manifest.files.len(), 1);
        assert_eq!(written.manifest.files[0].path, "report.pdf");
        assert_eq!(written.manifest.files[0].size, 8);
        assert_eq!(written.manifest.files[0].sha256, sha256_hex(b"%PDF-1.5"));
        assert_eq!(written.sha256, sha256_hex(&written.bytes));
    }
}

#[instrument(err)]
pub async fn render_document_pdf_task_wrap(
    tenant_id: String,
    document_id: String,
    election_event_id: Option<String>,
    task_execution: TasksExecution,
    executer_username: Option<String>,
    output_document_id: String,
    tally_session_id: Option<String>,
) -> Result<()> {
    match render_document_pdf_wrap(
        tenant_id,
        document_id,
        election_event_id,
        executer_username,
        output_document_id.clone(),
        tally_session_id,
    )
    .await
    {
        Ok(_) => {
            update_complete(&task_execution, Some(output_document_id.clone())).await?;
        }
        Err(err) => {
            update_fail(&task_execution, format!("{:?}", err).as_str()).await?;
            return Err(err);
        }
    };

    Ok(())
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(time_limit = 60000, max_retries = 2)]
pub async fn render_document_pdf(
    tenant_id: String,
    document_id: String,
    election_event_id: Option<String>,
    task_execution: TasksExecution,
    executer_username: Option<String>,
    output_document_id: String,
    tally_session_id: Option<String>,
) -> WrapResult<()> {
    let _permit = acquire_semaphore().await?;
    // Note, put this in a thread?
    render_document_pdf_task_wrap(
        tenant_id,
        document_id,
        election_event_id,
        task_execution,
        executer_username,
        output_document_id,
        tally_session_id,
    )
    .await
    .map_err(|err| WrapError::from(anyhow!("Task panicked: {}", err)))
}
