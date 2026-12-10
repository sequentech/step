// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::encrypter::{
    encrypt_directory_contents, encrypt_directory_contents_sql, get_file_report_type,
    traversal_encrypt_files, traversal_find_secrets_for_files,
};
use super::renamer::rename_folders;
use crate::postgres::document::get_document;
use crate::postgres::keys_ceremony::get_keys_ceremony_by_id;
use crate::postgres::reports::Report;
use crate::postgres::reports::{get_reports_by_election_event_id, ReportType};
use crate::postgres::results_election_area::insert_results_election_area_documents;
use crate::postgres::signing::get_signing_rule;
use crate::services::ceremonies::renamer::*;
use crate::{
    postgres::{
        results_area_contest::update_results_area_contest_documents,
        results_contest::update_results_contest_documents,
        results_election::update_results_election_documents,
        results_event::update_results_event_documents,
    },
    services::{
        compress::create_archive_from_folder,
        documents::{upload_and_return_document, upload_and_return_document_with_annotations},
        folders::copy_to_temp_dir,
        reports::generation::{
            folder_annotations, log_sealed_manifests, seal_tally_outputs, ReportRequester,
        },
    },
};
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use rusqlite::Transaction as SqliteTransaction;
use sequent_core::services::translations::Name;
use sequent_core::sqlite::results_area_contest::update_results_area_contest_documents_sqlite;
use sequent_core::sqlite::results_contest::update_results_contest_documents_sqlite;
use sequent_core::sqlite::results_election::update_results_election_documents_sqlite;
use sequent_core::sqlite::results_election_area::create_results_election_area_sqlite;
use sequent_core::sqlite::results_event::update_results_event_documents_sqlite;
use sequent_core::types::ceremonies::{CeremoniesPolicy, KeysCeremonyExecutionStatus, TallyType};
use sequent_core::types::hasura::core::Area;
use sequent_core::types::results::ResultDocuments;
use sequent_core::util::temp_path::get_file_size;
use std::{
    cmp,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};
use tokio::task;
use tracing::instrument;
use velvet::pipes::generate_reports::{
    BasicArea, ElectionReportDataComputed, ReportDataComputed, OUTPUT_ALL_AREAS_HTML,
    OUTPUT_ALL_AREAS_JSON, OUTPUT_HTML, OUTPUT_JSON, OUTPUT_PDF,
};
use velvet::pipes::pipe_inputs::{PREFIX_ALL_AREAS, PREFIX_CONTEST, PREFIX_ELECTION};
use velvet::pipes::report_manifest::read_folder_manifest;
use voting_crypto::hash::hash_b64;

use crate::domain::tally_ceremony::{EXECUTER_USERNAME_ANNOTATION, EXECUTER_USER_ID_ANNOTATION};
use crate::postgres::tally_session::get_tally_session_by_id;
use crate::services::signing::actions::reports::{
    hold_tally_report, ChromiumReportRenderer, ReportRenderer, TallyReport, TallyRequester,
};
use crate::services::signing::guard::effective_rule;
use crate::services::signing::operational_policy::{
    direct_hsm_approval_build, verified_automated_zero_report,
};
use crate::services::signing::pdf::RevisionStore;
use crate::services::signing::pdf::{tally_signing_action, S3RevisionStore};
use crate::tasks::render_document_pdf::tally_pdf_options;
use sequent_core::signing::SigningAction;
use sequent_core::types::templates::PrintToPdfOptionsLocal;
use uuid::Uuid;

pub const MIME_PDF: &str = "application/pdf";
pub const MIME_JSON: &str = "application/json";
pub const MIME_HTML: &str = "text/html";

pub type ResultDocumentPaths = ResultDocuments;

#[instrument(err, skip_all)]
async fn generic_save_documents(
    document_paths: &ResultDocumentPaths,
    tenant_id: &str,
    election_event_id: &str,
    hasura_transaction: &Transaction<'_>,
    tally_type_enum: TallyType,
) -> Result<ResultDocuments> {
    let mut documents: ResultDocuments = Default::default();

    // Retrieve reports
    let all_reports =
        get_reports_by_election_event_id(hasura_transaction, tenant_id, election_event_id)
            .await
            .map_err(|err| anyhow!("Error getting reports: {err:?}"))?;

    let report_type = get_file_report_type(&tally_type_enum.to_string())
        .context("Error getting file report type")?;

    documents.pdf = process_and_upload_document(
        hasura_transaction,
        document_paths.pdf.clone(),
        MIME_PDF,
        OUTPUT_PDF,
        &all_reports,
        report_type.clone(),
        tenant_id,
        election_event_id,
    )
    .await?;

    documents.json = process_and_upload_document(
        hasura_transaction,
        document_paths.json.clone(),
        MIME_JSON,
        OUTPUT_JSON,
        &all_reports,
        report_type.clone(),
        tenant_id,
        election_event_id,
    )
    .await?;

    documents.html = process_and_upload_document(
        hasura_transaction,
        document_paths.html.clone(),
        MIME_HTML,
        OUTPUT_HTML,
        &all_reports,
        report_type.clone(),
        tenant_id,
        election_event_id,
    )
    .await?;

    if (document_paths.all_areas_html.is_some()) {
        documents.all_areas_html = process_and_upload_document(
            hasura_transaction,
            document_paths.all_areas_html.clone(),
            MIME_HTML,
            OUTPUT_ALL_AREAS_HTML,
            &all_reports,
            report_type.clone(),
            tenant_id,
            election_event_id,
        )
        .await?;
    }
    if (document_paths.all_areas_json.is_some()) {
        documents.all_areas_json = process_and_upload_document(
            hasura_transaction,
            document_paths.all_areas_json.clone(),
            MIME_HTML,
            OUTPUT_ALL_AREAS_JSON,
            &all_reports,
            report_type.clone(),
            tenant_id,
            election_event_id,
        )
        .await?;
    }

    Ok(documents)
}

// Helper function for processing and uploading a document
#[instrument(err, skip(hasura_transaction, all_reports))]
async fn process_and_upload_document(
    hasura_transaction: &Transaction<'_>,
    path_option: Option<String>,
    mime_type: &str,
    output_type: &str,
    all_reports: &Vec<Report>,
    report_type: Option<ReportType>,
    tenant_id: &str,
    election_event_id: &str,
) -> Result<Option<String>> {
    if let Some(mut path) = path_option {
        // A file stored as the tally wrote it says which hash manifest
        // lists it: a PDF rendered from it later is stamped with the same.
        let written = path.clone();
        // Encrypt the file if necessary before uploading
        if let Some(report_type) = report_type {
            path = encrypt_directory_contents_sql(
                hasura_transaction,
                tenant_id,
                election_event_id,
                None,
                report_type,
                &path,
                all_reports,
            )
            .await
            .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?;
        }

        let file_size = get_file_size(&path)?;
        let annotations = if path == written {
            folder_annotations(Path::new(&written))?
        } else {
            Default::default()
        };

        let document = upload_and_return_document_with_annotations(
            hasura_transaction,
            &path,
            file_size,
            mime_type,
            tenant_id,
            Some(election_event_id.to_string()),
            output_type,
            None,
            false,
            &annotations,
        )
        .await?;

        return Ok(Some(document.id));
    }
    Ok(None)
}

pub trait GenerateResultDocuments {
    fn get_document_paths(
        &self,
        area_id: Option<String>,
        base_path: &PathBuf,
    ) -> ResultDocumentPaths;
    async fn save_documents(
        &self,
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        document_paths: &ResultDocumentPaths,
        results_event_id: &str,
        rename_map: Option<HashMap<String, String>>,
        tally_type_enum: TallyType,
        sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    ) -> Result<ResultDocuments>;
}

impl GenerateResultDocuments for Vec<ElectionReportDataComputed> {
    #[instrument(skip_all, name = "Vec<ElectionReportDataComputed>::get_document_paths")]
    fn get_document_paths(
        &self,
        area_id: Option<String>,
        base_path: &PathBuf,
    ) -> ResultDocumentPaths {
        ResultDocumentPaths {
            json: None,
            pdf: None,
            html: None,
            tar_gz: Some(base_path.display().to_string()),
            tar_gz_original: None,
            tar_gz_pdfs: None,
            all_areas_html: None,
            all_areas_json: None,
        }
    }

    #[instrument(
        skip(self, rename_map),
        err,
        name = "Vec<ElectionReportDataComputed>::save_documents"
    )]
    async fn save_documents(
        &self,
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        document_paths: &ResultDocumentPaths,
        results_event_id: &str,
        rename_map: Option<HashMap<String, String>>,
        tally_type_enum: TallyType,
        sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    ) -> Result<ResultDocuments> {
        let tenant_id_clone = tenant_id.to_string();
        let election_event_id_clone = election_event_id.to_string();
        let elections_ids_clone = self
            .iter()
            .map(|el| el.election_id.clone())
            .collect::<Vec<_>>();

        let dir_report_type = get_file_report_type(&tally_type_enum.to_string())?
            .context("Error getting file report type")?;

        if let Some(tar_gz_path) = document_paths.clone().tar_gz {
            // compressed file with the tally
            // PART 1: original zip
            // Spawn the task
            let tar_gz_path_clone = tar_gz_path.clone();
            let original_handle = tokio::task::spawn_blocking(move || {
                let path = Path::new(&tar_gz_path_clone);
                // The hash manifests list what is archived: a report held
                // for its signatures is not.
                let sealed = seal_tally_outputs(path)?;
                create_archive_from_folder(&path, false).map(|archive| (archive, sealed))
            });

            // Await the result
            let (original_result, sealed) = original_handle.await??;
            log_sealed_manifests(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &sealed,
                &ReportRequester::default(),
            )
            .await?;

            let (_original_tarfile_temp_path, original_tarfile_path, original_tarfile_size) =
                original_result;

            let report_tenant_id = &self[0].reports[0].tenant_id;
            let report_election_event_id = &self[0].reports[0].election_event_id;

            let all_reports =
                get_reports_by_election_event_id(hasura_transaction, tenant_id, election_event_id)
                    .await?;
            let all_reports_clone = all_reports.clone();

            // Encrypt the tar.gz folder if necessary before uploading
            let mut upload_path = original_tarfile_path.clone();
            upload_path = encrypt_directory_contents_sql(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                Some(elections_ids_clone.clone()),
                dir_report_type.clone(),
                &original_tarfile_path,
                &all_reports,
            )
            .await
            .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?;

            // upload binary data into a document (s3 and hasura)
            let original_document = upload_and_return_document(
                hasura_transaction,
                &upload_path,
                original_tarfile_size,
                "application/gzip",
                &report_tenant_id,
                Some(report_election_event_id.to_string()),
                "tally.tar.gz",
                None,
                false,
            )
            .await?;

            // PART 2: renamed folders zip
            // Spawn the task
            let tgz_path = Path::new(&tar_gz_path);
            let report_secrets_map = traversal_find_secrets_for_files(
                hasura_transaction,
                tgz_path,
                &tenant_id_clone,
                &election_event_id_clone,
                &all_reports_clone,
            )
            .await
            .map_err(|_| anyhow!("Error encrypting file"))?;

            let handle = tokio::task::spawn_blocking(move || {
                let path = Path::new(&tar_gz_path);
                let temp_dir = copy_to_temp_dir(&path.to_path_buf())?;
                let mut temp_dir_path = temp_dir.path().to_path_buf();
                let renames = rename_map.unwrap_or(HashMap::new());
                let report_secrets_map = report_secrets_map.clone();
                rename_folders(&renames, &temp_dir_path)?;
                // Execute asynchronous encryption
                tokio::runtime::Handle::current().block_on(async {
                    traversal_encrypt_files(report_secrets_map, &temp_dir_path, &all_reports_clone)
                        .await
                        .map_err(|err| anyhow!("Error encrypting file"))?;

                    Ok::<_, anyhow::Error>(())
                })?;

                // The renamed folders and the encrypted files are another
                // delivery, with hash manifests of its own.
                let sealed = seal_tally_outputs(&temp_dir_path)?;
                create_archive_from_folder(&temp_dir_path, false).map(|archive| (archive, sealed))
            });

            // Await the result
            let (result, sealed) = handle.await??;
            log_sealed_manifests(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &sealed,
                &ReportRequester::default(),
            )
            .await?;

            let (_tarfile_temp_path, tarfile_path, tarfile_size) = result;

            let mut upload_path = tarfile_path.clone();

            // Encrypt the tar.gz folder if necessary before uploading
            upload_path = encrypt_directory_contents_sql(
                hasura_transaction,
                &tenant_id,
                &election_event_id,
                Some(elections_ids_clone),
                dir_report_type,
                &tarfile_path,
                &all_reports,
            )
            .await
            .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?;

            // upload binary data into a document (s3 and hasura)
            let document = upload_and_return_document(
                hasura_transaction,
                &upload_path,
                tarfile_size,
                "application/gzip",
                &report_tenant_id,
                Some(report_election_event_id.to_string()),
                "tally.tar.gz",
                None,
                false,
            )
            .await?;

            let documents = ResultDocuments {
                json: None,
                pdf: None,
                html: None,
                tar_gz: Some(document.id),
                tar_gz_original: Some(original_document.id),
                tar_gz_pdfs: None,
                all_areas_html: None,
                all_areas_json: None,
            };

            update_results_event_documents(
                hasura_transaction,
                &report_tenant_id,
                results_event_id,
                &report_election_event_id,
                &documents,
            )
            .await?;

            if let Some(sqlite_transaction) = sqlite_transaction_opt {
                update_results_event_documents_sqlite(
                    sqlite_transaction,
                    &report_tenant_id,
                    results_event_id,
                    &report_election_event_id,
                    &documents,
                )?;
            }

            Ok(documents)
        } else {
            Ok(ResultDocuments {
                json: None,
                pdf: None,
                html: None,
                tar_gz: None,
                tar_gz_original: None,
                tar_gz_pdfs: None,
                all_areas_html: None,
                all_areas_json: None,
            })
        }
    }
}

impl GenerateResultDocuments for ElectionReportDataComputed {
    fn get_document_paths(
        &self,
        _area_id: Option<String>,
        base_path: &PathBuf,
    ) -> ResultDocumentPaths {
        let folder_path = base_path.join(format!(
            "output/velvet-generate-reports/election__{}",
            self.election_id
        ));
        let json_path = folder_path.join(OUTPUT_JSON);
        let pdf_path = folder_path.join(OUTPUT_PDF);
        let html_path = folder_path.join(OUTPUT_HTML);

        let all_areas_folder_path = folder_path.join(PREFIX_ALL_AREAS);
        let all_areas_html_path = all_areas_folder_path.join(OUTPUT_ALL_AREAS_HTML);
        let all_areas_json_path = all_areas_folder_path.join(OUTPUT_ALL_AREAS_JSON);

        ResultDocumentPaths {
            json: if json_path.is_file() {
                Some(json_path.display().to_string())
            } else {
                None
            },
            pdf: if pdf_path.is_file() {
                Some(pdf_path.display().to_string())
            } else {
                None
            },
            html: if html_path.is_file() {
                Some(html_path.display().to_string())
            } else {
                None
            },
            tar_gz: None,
            tar_gz_original: None,
            tar_gz_pdfs: None,
            all_areas_html: if (all_areas_html_path.is_file()) {
                Some(all_areas_html_path.display().to_string())
            } else {
                None
            },
            all_areas_json: if (all_areas_json_path.is_file()) {
                Some(all_areas_json_path.display().to_string())
            } else {
                None
            },
        }
    }

    #[instrument(
        err,
        skip(self, hasura_transaction),
        name = "ElectionReportDataComputed::save_documents"
    )]
    async fn save_documents(
        &self,
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        document_paths: &ResultDocumentPaths,
        results_event_id: &str,
        rename_map: Option<HashMap<String, String>>,
        tally_type_enum: TallyType,
        sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    ) -> Result<ResultDocuments> {
        let tenant_id = self
            .reports
            .first()
            .context("Missing reports")?
            .tenant_id
            .clone();

        let election_event_id = self
            .reports
            .first()
            .context("Missing reports")?
            .election_event_id
            .clone();
        let election_id = self
            .reports
            .first()
            .context("Missing reports")?
            .election_id
            .clone();

        // Read the json file and hash it
        let file_path = document_paths
            .json
            .clone()
            .context("Missing json file path")?;
        let content = fs::read(file_path.clone())
            .with_context(|| format!("Failed to read the file at {}", file_path))?;
        let json_hash = hash_b64(&content).map_err(|err| anyhow!("Error hashing json: {err:?}"))?;

        // Save election results documents to S3 and Hasura
        let documents = generic_save_documents(
            document_paths,
            &tenant_id.to_string(),
            &election_event_id.to_string(),
            &hasura_transaction,
            tally_type_enum,
        )
        .await?;

        update_results_election_documents(
            hasura_transaction,
            &tenant_id,
            results_event_id,
            &election_event_id,
            &election_id,
            &documents,
            &json_hash,
        )
        .await?;

        if let Some(sqlite_transaction) = sqlite_transaction_opt {
            update_results_election_documents_sqlite(
                sqlite_transaction,
                &tenant_id,
                results_event_id,
                &election_event_id,
                &election_id,
                &documents,
                &json_hash,
            )
            .await?;
        }

        Ok(documents)
    }
}

impl GenerateResultDocuments for ReportDataComputed {
    fn get_document_paths(
        &self,
        area_id: Option<String>,
        base_path: &PathBuf,
    ) -> ResultDocumentPaths {
        let contest = self.contest.as_ref().expect("report is missing contest");

        let folder_path = match area_id.clone() {
            Some(area_id_str) => base_path.join(format!(
                "output/velvet-generate-reports/election__{}/contest__{}/area__{}",
                self.election_id, contest.id, area_id_str
            )),
            None => base_path.join(format!(
                "output/velvet-generate-reports/election__{}/contest__{}",
                self.election_id, contest.id
            )),
        };

        let json_path = folder_path.join(OUTPUT_JSON);
        let pdf_path = folder_path.join(OUTPUT_PDF);
        let html_path = folder_path.join(OUTPUT_HTML);

        ResultDocumentPaths {
            json: if json_path.is_file() {
                Some(json_path.display().to_string())
            } else {
                None
            },
            pdf: if pdf_path.is_file() {
                Some(pdf_path.display().to_string())
            } else {
                None
            },
            html: if html_path.is_file() {
                Some(html_path.display().to_string())
            } else {
                None
            },
            tar_gz: None,
            tar_gz_original: None,
            tar_gz_pdfs: None,
            all_areas_html: None,
            all_areas_json: None,
        }
    }

    #[instrument(err, skip(self), name = "ReportDataComputed::save_documents")]
    async fn save_documents(
        &self,
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        document_paths: &ResultDocumentPaths,
        results_event_id: &str,
        rename_map: Option<HashMap<String, String>>,
        tally_type_enum: TallyType,
        sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    ) -> Result<ResultDocuments> {
        let documents = generic_save_documents(
            document_paths,
            &self.tenant_id.to_string(),
            &self.election_event_id.to_string(),
            &hasura_transaction,
            tally_type_enum,
        )
        .await?;

        if let Some(contest) = self.contest.clone() {
            if let Some(area) = self.area.clone() {
                update_results_area_contest_documents(
                    hasura_transaction,
                    &self.tenant_id,
                    results_event_id,
                    &self.election_event_id,
                    &self.election_id,
                    &contest.id,
                    &area.id,
                    &documents,
                )
                .await?;

                if let Some(sqlite_transaction) = sqlite_transaction_opt.clone() {
                    update_results_area_contest_documents_sqlite(
                        sqlite_transaction,
                        &self.tenant_id,
                        results_event_id,
                        &self.election_event_id,
                        &self.election_id,
                        &contest.id,
                        &area.id,
                        &documents,
                    )
                    .await?;
                }
            } else {
                update_results_contest_documents(
                    hasura_transaction,
                    &self.tenant_id,
                    results_event_id,
                    &self.election_event_id,
                    &self.election_id,
                    &contest.id,
                    &documents,
                )
                .await?;

                if let Some(sqlite_transaction) = sqlite_transaction_opt {
                    update_results_contest_documents_sqlite(
                        sqlite_transaction,
                        &self.tenant_id,
                        results_event_id,
                        &self.election_event_id,
                        &self.election_id,
                        &contest.id,
                        &documents,
                    )
                    .await?;
                }
            }
        }

        Ok(documents)
    }
}

#[instrument(skip(results, areas), err)]
pub fn generate_ids_map(
    results: &Vec<ElectionReportDataComputed>,
    areas: &Vec<Area>,
    default_language: &str,
) -> Result<HashMap<String, String>> {
    let mut rename_map: HashMap<String, String> = HashMap::new();
    let election_reports = results
        .into_iter()
        .map(|result| result.reports.clone())
        .flat_map(|inner_vec| inner_vec)
        .collect::<Vec<ReportDataComputed>>();

    const UUID_LEN: usize = 36;
    // Account for each folder prefix so that prefix + name + __ + uuid <= FOLDER_MAX_CHARS
    const MAX_ELECTION_NAME_LEN: usize = FOLDER_MAX_CHARS - UUID_LEN - 2 - PREFIX_ELECTION.len();
    const MAX_CONTEST_NAME_LEN: usize = FOLDER_MAX_CHARS - UUID_LEN - 2 - PREFIX_CONTEST.len();

    for election_report in election_reports {
        let election_display_name = resolve_display_name(
            &election_report.election_name,
            &election_report.election_alias,
        );
        rename_map.insert(
            election_report.election_id.clone(),
            format!(
                "{}__{}",
                take_first_n_chars(&election_display_name, MAX_ELECTION_NAME_LEN),
                election_report.election_id
            ),
        );

        if let Some(contest) = election_report.contest.clone() {
            let contest_name = contest.get_name(default_language);
            rename_map.insert(
                contest.id.clone(),
                format!(
                    "{}__{}",
                    take_first_n_chars(&contest_name, MAX_CONTEST_NAME_LEN),
                    contest.id
                ),
            );
        }
    }

    for area in areas {
        let Some(name) = area.name.clone() else {
            continue;
        };
        rename_map.insert(area.id.clone(), format!("{:.30}__{}", name, area.id));
    }

    Ok(rename_map)
}

// Only the worker's internal initialization artifact can use the already
// approved zero tally. Other report routes still require their own action.
fn may_use_initialization_approval(
    dedicated: bool,
    kind: &TallyType,
    action: SigningAction,
    execution_complete: bool,
) -> bool {
    dedicated
        && *kind == TallyType::INITIALIZATION_REPORT
        && action == SigningAction::GenerateReports
        && execution_complete
}

fn is_exact_zero_initialization_result(
    results: &[ElectionReportDataComputed],
    tenant: &str,
    event: &str,
    post: &str,
) -> bool {
    let [result] = results else {
        return false;
    };
    result.election_id == post
        && result.area.is_none()
        && result.total_votes == 0
        && result.blank_ballots.unwrap_or(0) == 0
        && !result.reports.is_empty()
        && result.reports.iter().all(|report| {
            report.tenant_id == tenant
                && report.election_event_id == event
                && report.election_id == post
                && report.tally_sheet_id.is_none()
                && report.contest_result.as_ref().is_some_and(|contest| {
                    contest.total_votes == 0
                        && contest.total_valid_votes == 0
                        && contest.total_invalid_votes == 0
                        && contest.total_blank_votes == 0
                        && contest.extended_metrics.as_ref().is_none_or(|metrics| {
                            metrics.total_ballots == 0 && metrics.total_weight == 0
                        })
                })
        })
}

// No report-certification rule may be bypassed. For an existing, exact
// zero-initialization effect, a missing rule means no independent PDF
// certification was configured; the persisted Initialize proof authorizes
// the worker to store its ordinary initialization report, not a signed PDF.
#[allow(clippy::too_many_arguments)]
async fn tally_report_needs_approval(
    tx: &Transaction<'_>,
    tenant_id: &str,
    event_id: &str,
    session_id: &str,
    tally_type: &TallyType,
    action: SigningAction,
    results: &[ElectionReportDataComputed],
    execution_complete: bool,
) -> Result<bool> {
    let tenant = Uuid::parse_str(tenant_id).context("Invalid tenant id")?;
    let event = Uuid::parse_str(event_id).context("Invalid event id")?;
    if may_use_initialization_approval(
        direct_hsm_approval_build(),
        tally_type,
        action,
        execution_complete,
    ) && get_signing_rule(tx, tenant, event, action).await?.is_none()
    {
        let session = get_tally_session_by_id(tx, tenant_id, event_id, session_id).await?;
        let Some([post]) = session.election_ids.as_deref() else {
            anyhow::bail!("An automated initialization report must cover its one approved Post");
        };
        anyhow::ensure!(
            session.id == session_id
                && session.tenant_id == tenant_id
                && session.election_event_id == event_id
                && session
                    .tally_type
                    .as_deref()
                    .and_then(|kind| TallyType::try_from(kind).ok())
                    == Some(TallyType::INITIALIZATION_REPORT)
                && is_exact_zero_initialization_result(results, tenant_id, event_id, post),
            "The initialization report is not the exact authorized zero result"
        );
        let keys =
            get_keys_ceremony_by_id(tx, tenant_id, event_id, &session.keys_ceremony_id).await?;
        anyhow::ensure!(
            keys.id == session.keys_ceremony_id
                && keys.tenant_id == tenant_id
                && keys.election_event_id == event_id
                && keys.policy() == CeremoniesPolicy::AUTOMATED_CEREMONIES
                && keys.threshold > 0
                && keys.execution_status()? == KeysCeremonyExecutionStatus::SUCCESS,
            "An automated initialization report needs its exact successful keys ceremony"
        );
        anyhow::ensure!(
            verified_automated_zero_report(
                tx,
                tenant,
                event,
                Uuid::parse_str(post)?,
                Uuid::parse_str(session_id)?,
            )
            .await?,
            "Awaiting the exact executed HSM Initialize approval for this zero report"
        );
        // The proof check kept the shared event and policy locks. Recheck
        // absence under both so a newly configured certification rule is
        // never missed. Never wait on the event lock while holding tally rows.
        if get_signing_rule(tx, tenant, event, action).await?.is_none() {
            return Ok(false);
        }
    }
    Ok(effective_rule(tx, tenant, event, action)
        .await?
        .is_required())
}

#[instrument(skip(hasura_transaction, results, areas), err)]
pub async fn save_result_documents(
    hasura_transaction: &Transaction<'_>,
    results: Vec<ElectionReportDataComputed>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
    results_event_id: &str,
    base_tally_path: &PathBuf,
    areas: &Vec<Area>,
    default_language: &str,
    tally_type_enum: TallyType,
    sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    execution_complete: bool,
) -> Result<()> {
    // The area rows are written after the report documents are uploaded, so
    // check every area's blank-ballot count first: a count the results tables
    // cannot store must fail the export before any document is stored.
    for election_report in &results {
        for area in election_report
            .reports
            .iter()
            .filter_map(|report| report.area.as_ref())
        {
            area_blank_ballots(election_report, &area.id)?;
        }
    }

    // Reports that need signatures are held before anything is stored or
    // archived.
    if let Some(action) = get_file_report_type(&tally_type_enum.to_string())?
        .as_ref()
        .and_then(tally_signing_action)
    {
        if tally_report_needs_approval(
            hasura_transaction,
            tenant_id,
            election_event_id,
            tally_session_id,
            &tally_type_enum,
            action,
            &results,
            execution_complete,
        )
        .await?
        {
            let renderer = ChromiumReportRenderer {
                options: tally_pdf_options(base_tally_path)?
                    .map(PrintToPdfOptionsLocal::from_pdf_options),
            };
            let requester = tally_requester(
                hasura_transaction,
                tenant_id,
                election_event_id,
                tally_session_id,
            )
            .await?;
            hold_tally_reports(
                hasura_transaction,
                &TallyPost::of(&results),
                tenant_id,
                election_event_id,
                results_event_id,
                base_tally_path,
                &tally_type_enum,
                &S3RevisionStore,
                &renderer,
                &requester,
            )
            .await?;
        }
    }
    let rename_map = generate_ids_map(&results, areas, default_language)?;
    let event_document_paths = results.get_document_paths(None, base_tally_path);
    results
        .save_documents(
            hasura_transaction,
            tenant_id,
            election_event_id,
            &event_document_paths,
            results_event_id,
            Some(rename_map),
            tally_type_enum.clone(),
            sqlite_transaction_opt,
        )
        .await?;

    for election_report in results {
        let document_paths = election_report.get_document_paths(
            election_report.area.clone().map(|value| value.id),
            base_tally_path,
        );
        election_report
            .save_documents(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &document_paths,
                results_event_id,
                None,
                tally_type_enum.clone(),
                sqlite_transaction_opt,
            )
            .await?;
        let mut election_areas: HashMap<String, BasicArea> = HashMap::new();

        for contest_report in election_report.reports.clone() {
            let area = contest_report.area.clone();
            if let Some(area) = area {
                election_areas.insert(area.id.clone(), area);
            }
            let contest_document_paths = contest_report.get_document_paths(
                contest_report.area.clone().map(|value| value.id),
                base_tally_path,
            );
            contest_report
                .save_documents(
                    hasura_transaction,
                    tenant_id,
                    election_event_id,
                    &contest_document_paths,
                    results_event_id,
                    None,
                    tally_type_enum.clone(),
                    sqlite_transaction_opt,
                )
                .await?;
        }
        let areas: Vec<BasicArea> = election_areas.values().cloned().collect();

        let report_election_event_id = election_report.reports[0].election_event_id.clone();
        let report_tenant_id = election_report.reports[0].tenant_id.clone();
        let report_election_id = election_report.reports[0].election_id.clone();

        for area in areas {
            let documents = get_area_document_paths(
                area.id.clone(),
                report_election_id.to_string(),
                base_tally_path,
            );

            let blank_ballots = area_blank_ballots(&election_report, &area.id)?;
            let area_blank_ballots_count = blank_ballots.map(|(count, _)| count);
            let area_blank_ballots_percent = blank_ballots.map(|(_, percent)| percent);

            save_area_documents(
                hasura_transaction,
                &report_tenant_id,
                &report_election_event_id,
                &report_election_id,
                &documents,
                results_event_id,
                None,
                area,
                tally_type_enum.clone(),
                sqlite_transaction_opt,
                area_blank_ballots_count,
                area_blank_ballots_percent,
            )
            .await?;
        }
    }
    Ok(())
}

/// The folder of the tally's rendered reports.
fn reports_folder(base_path: &PathBuf) -> PathBuf {
    base_path.join("output/velvet-generate-reports")
}

/// When the tally's report (the election returns, the initialization
/// report) needs signatures: each Post's report, and for the election
/// returns each country's, is rendered from its HTML (the tally renders no
/// PDFs) and held, and no rendering of the tally's reports (HTML or PDF) is
/// stored, archived or rendered later unsigned: the event's and the
/// contests' ones are withheld, and the results' JSON stays. A held report
/// without a rendering, or whose hold fails, is logged as an error and
/// stays held; the others go on. Their signing requests start after the
/// tally commits (`hold_tally_report` explains the lock order); the signed
/// reports become their results rows' PDFs once those requests run. How
/// many were held.
#[instrument(err, skip_all)]
pub async fn hold_tally_reports(
    hasura_transaction: &Transaction<'_>,
    posts: &[TallyPost],
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    base_tally_path: &PathBuf,
    tally_type_enum: &TallyType,
    store: &dyn RevisionStore,
    renderer: &dyn ReportRenderer,
    requester: &TallyRequester,
) -> Result<usize> {
    let Some(report_type) = get_file_report_type(&tally_type_enum.to_string())? else {
        return Ok(0);
    };
    let Some(action) = tally_signing_action(&report_type) else {
        return Ok(0);
    };
    let tenant_uuid = Uuid::parse_str(tenant_id).context("Invalid tenant id")?;
    let event_uuid = Uuid::parse_str(election_event_id).context("Invalid event id")?;
    if !effective_rule(hasura_transaction, tenant_uuid, event_uuid, action)
        .await?
        .is_required()
    {
        return Ok(0);
    }
    let results_event_uuid = Uuid::parse_str(results_event_id).context("Invalid results id")?;
    let report_type_name = report_type.to_string();
    let folder = reports_folder(base_tally_path);
    let mut held = 0;
    for post in posts {
        let election_id = Uuid::parse_str(&post.election_id).context("Invalid election id")?;
        let post_folder = folder.join(format!("election__{}", post.election_id));
        let mut targets = vec![(None, post_folder.clone())];
        if action == SigningAction::GenerateElectionReturns {
            for area_id in &post.area_ids {
                targets.push((
                    Some(Uuid::parse_str(&area_id).context("Invalid area id")?),
                    post_folder.join(format!("area__{area_id}")),
                ));
            }
        }
        for (area_id, target_folder) in targets {
            let html = target_folder.join(OUTPUT_HTML);
            let outcome = async {
                let configuration =
                    read_folder_manifest(&target_folder).map_err(|error| anyhow!("{error}"))?;
                let rendering = fs::read_to_string(&html).with_context(|| {
                    format!("The held report {} has no rendering", html.display())
                })?;
                let pdf = renderer.render(rendering)?;
                hold_tally_report(
                    hasura_transaction,
                    store,
                    &TallyReport {
                        tenant_id: tenant_uuid,
                        election_event_id: event_uuid,
                        results_event_id: results_event_uuid,
                        action,
                        report_type: &report_type_name,
                        election_id,
                        area_id,
                        file_name: OUTPUT_PDF,
                        pdf: &pdf,
                        requester,
                        configuration: configuration.as_ref(),
                    },
                )
                .await
            }
            .await;
            match outcome {
                Ok(_) => held += 1,
                Err(error) => tracing::error!(
                    %election_id,
                    ?area_id,
                    "a report that needs signatures stays held without its request: {error:#}"
                ),
            }
        }
    }
    // Nothing unsigned leaves the tally: no rendering of its reports is
    // stored, archived or rendered later.
    for entry in walkdir::WalkDir::new(&folder) {
        let entry = entry.context("Error reading the tally's reports")?;
        let rendering = entry
            .path()
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension == "html" || extension == "pdf");
        if entry.file_type().is_file() && rendering {
            fs::remove_file(entry.path()).with_context(|| {
                format!(
                    "Error holding the tally's report {}",
                    entry.path().display()
                )
            })?;
        }
    }
    Ok(held)
}

/// A Post of a tally's results and the countries it was counted in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TallyPost {
    pub election_id: String,
    pub area_ids: Vec<String>,
}

impl TallyPost {
    fn of(results: &[ElectionReportDataComputed]) -> Vec<TallyPost> {
        results
            .iter()
            .map(|election_report| {
                let mut area_ids: Vec<String> = election_report
                    .reports
                    .iter()
                    .filter_map(|report| report.area.as_ref().map(|area| area.id.clone()))
                    .collect();
                area_ids.sort();
                area_ids.dedup();
                TallyPost {
                    election_id: election_report.election_id.clone(),
                    area_ids,
                }
            })
            .collect()
    }
}

/// Who started the tally: its executer, from the tally session.
async fn tally_requester(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    tally_session_id: &str,
) -> Result<TallyRequester> {
    let tally_session = get_tally_session_by_id(
        hasura_transaction,
        tenant_id,
        election_event_id,
        tally_session_id,
    )
    .await?;
    let annotation = |key: &str| {
        tally_session
            .annotations
            .as_ref()
            .and_then(|annotations| annotations.get(key))
            .and_then(|value| value.as_str())
            .map(str::to_owned)
    };
    let username = annotation(EXECUTER_USERNAME_ANNOTATION)
        .ok_or_else(|| anyhow!("The tally session names no executer"))?;
    Ok(TallyRequester {
        user_id: annotation(EXECUTER_USER_ID_ANNOTATION).unwrap_or_else(|| username.clone()),
        username,
    })
}

/// An area's blank-ballot count and its share of the votes cast, or None
/// when the blank-ballot policy is disabled. The results tables store the
/// count as a 32-bit integer, so a larger count is an error.
fn area_blank_ballots(
    election_report: &ElectionReportDataComputed,
    area_id: &str,
) -> Result<Option<(i32, f64)>> {
    // election_report.blank_ballots is None when the policy is disabled, or
    // Some when enabled (already resolved by generate_reports.rs against the
    // tally session configuration) -- reuse that gate rather than
    // re-deriving the policy check here. Matched by area id, not the first
    // report found: a MULTIPLE_CONTESTS election's contests can have
    // non-identical area coverage.
    if election_report.blank_ballots.is_none() {
        return Ok(None);
    }
    election_report
        .reports
        .iter()
        .find(|report| report.area.as_ref().map(|area| area.id.as_str()) == Some(area_id))
        .and_then(|report| report.contest_result.as_ref())
        .and_then(|contest_result| {
            contest_result
                .extended_metrics
                .as_ref()
                .map(|metrics| (metrics.total_blank_ballots, contest_result.total_votes))
        })
        .map(|(count, total_votes)| {
            let stored = i32::try_from(count).map_err(|_| {
                anyhow!("Area {area_id}: blank ballots ({count}) does not fit the results tables")
            })?;
            // Percentage over total votes cast, not census: a blank ballot
            // is a valid cast ballot, matching results.rs/generate_db.rs.
            Ok((stored, (count as f64) / (cmp::max(total_votes, 1) as f64)))
        })
        .transpose()
}

fn get_area_document_paths(
    area_id: String,
    election_id: String,
    base_path: &PathBuf,
) -> ResultDocumentPaths {
    let folder_path = base_path.join(format!(
        "output/velvet-generate-reports/election__{}/area__{}",
        election_id, area_id
    ));

    let json_path = folder_path.join(OUTPUT_JSON);
    let pdf_path = folder_path.join(OUTPUT_PDF);
    let html_path = folder_path.join(OUTPUT_HTML);

    ResultDocumentPaths {
        json: if json_path.is_file() {
            Some(json_path.display().to_string())
        } else {
            None
        },
        pdf: if pdf_path.is_file() {
            Some(pdf_path.display().to_string())
        } else {
            None
        },
        html: if html_path.is_file() {
            Some(html_path.display().to_string())
        } else {
            None
        },
        tar_gz: None,
        tar_gz_original: None,
        tar_gz_pdfs: None,
        all_areas_html: None,
        all_areas_json: None,
    }
}

#[instrument(err, skip(hasura_transaction))]
async fn save_area_documents(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    document_paths: &ResultDocumentPaths,
    results_event_id: &str,
    rename_map: Option<HashMap<String, String>>,
    area: BasicArea,
    tally_type_enum: TallyType,
    sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    blank_ballots: Option<i32>,
    blank_ballots_percent: Option<f64>,
) -> Result<ResultDocuments> {
    let documents = generic_save_documents(
        document_paths,
        &tenant_id.to_string(),
        &election_event_id.to_string(),
        &hasura_transaction,
        tally_type_enum.clone(),
    )
    .await?;

    insert_results_election_area_documents(
        &hasura_transaction,
        &tenant_id,
        &results_event_id,
        &election_event_id,
        &election_id,
        &area.id,
        &area.name,
        &documents,
        blank_ballots,
        blank_ballots_percent,
    )
    .await?;

    if let Some(sqlite_transaction) = sqlite_transaction_opt {
        create_results_election_area_sqlite(
            sqlite_transaction,
            &tenant_id,
            &results_event_id,
            &election_event_id,
            &election_id,
            &area.id,
            &area.name,
            &documents,
            blank_ballots.map(|v| v as i64),
            blank_ballots_percent
                .map(ordered_float::NotNan::new)
                .transpose()?,
        )
        .await?;
    }

    Ok(documents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::ballot::Contest;
    use velvet::pipes::do_tally::{ContestResult, ExtendedMetricsContest};

    fn make_test_result(
        election_name: &str,
        election_alias: &str,
        election_id: &str,
        contest_id: &str,
        contest_name: &str,
    ) -> ElectionReportDataComputed {
        make_test_result_with_alias(
            election_name,
            election_alias,
            election_id,
            contest_id,
            contest_name,
            None,
        )
    }

    fn make_test_result_with_alias(
        election_name: &str,
        election_alias: &str,
        election_id: &str,
        contest_id: &str,
        contest_name: &str,
        contest_alias: Option<&str>,
    ) -> ElectionReportDataComputed {
        let contest = Contest {
            id: contest_id.to_string(),
            election_id: election_id.to_string(),
            name: Some(contest_name.to_string()),
            name_i18n: Some(HashMap::from([(
                "en".to_string(),
                Some(contest_name.to_string()),
            )])),
            alias_i18n: contest_alias
                .map(|a| HashMap::from([("en".to_string(), Some(a.to_string()))])),
            ..Default::default()
        };
        let report = ReportDataComputed {
            election_name: election_name.to_string(),
            election_alias: election_alias.to_string(),
            election_id: election_id.to_string(),
            election_event_id: String::new(),
            tenant_id: String::new(),
            contest: Some(contest.clone()),
            contest_result: None,
            election_description: String::new(),
            election_dates: None,
            election_annotations: HashMap::new(),
            election_event_annotations: HashMap::new(),
            area: None,
            area_annotations: HashMap::new(),
            is_aggregate: false,
            tally_sheet_id: None,
            candidate_result: vec![],
            channel_type: None,
            election_results: None,
            participation_by_channel: vec![],
            show_candidate_results: false,
        };
        ElectionReportDataComputed {
            election_id: election_id.to_string(),
            area: None,
            census: 0,
            total_votes: 0,
            blank_ballots: None,
            reports: vec![report],
        }
    }

    // Verifies that the gate can only reuse authorization for the internal
    // zero report. An unfinished round and electoral returns stay separate.
    #[test]
    fn derived_zero_report_policy_only_applies_after_exact_tally_completion() {
        let zero = TallyType::INITIALIZATION_REPORT;
        let results = TallyType::ELECTORAL_RESULTS;
        assert!(may_use_initialization_approval(
            true,
            &zero,
            SigningAction::GenerateReports,
            true
        ));
        assert!(!may_use_initialization_approval(
            true,
            &zero,
            SigningAction::GenerateReports,
            false
        ));
        assert!(!may_use_initialization_approval(
            false,
            &zero,
            SigningAction::GenerateReports,
            true
        ));
        assert!(!may_use_initialization_approval(
            true,
            &results,
            SigningAction::GenerateReports,
            true
        ));
        assert!(!may_use_initialization_approval(
            true,
            &zero,
            SigningAction::GenerateElectionReturns,
            true
        ));
    }

    #[test]
    fn derived_zero_report_uses_one_exact_post_and_refuses_nonzero_or_manual_data() {
        let post = "post";
        let tenant = "tenant";
        let event = "event";
        let mut exact = make_test_result_with_alias("Post", "", post, "contest", "Contest", None);
        exact.reports[0].tenant_id = tenant.to_owned();
        exact.reports[0].election_event_id = event.to_owned();
        exact.reports[0].contest_result = Some(Default::default());
        let matches = |results: &[ElectionReportDataComputed]| {
            is_exact_zero_initialization_result(results, tenant, event, post)
        };
        assert!(matches(std::slice::from_ref(&exact)));
        assert!(!matches(&[]));
        let mut no_reports = exact.clone();
        no_reports.reports.clear();
        assert!(!matches(std::slice::from_ref(&no_reports)));
        assert!(!matches(&[exact.clone(), exact.clone()]));
        assert!(!is_exact_zero_initialization_result(
            std::slice::from_ref(&exact),
            tenant,
            "other-event",
            post
        ));
        assert!(!is_exact_zero_initialization_result(
            std::slice::from_ref(&exact),
            "other-tenant",
            event,
            post
        ));
        assert!(!is_exact_zero_initialization_result(
            std::slice::from_ref(&exact),
            tenant,
            event,
            "other-post"
        ));
        let mut wrong = exact.clone();
        wrong.total_votes = 1;
        assert!(!matches(std::slice::from_ref(&wrong)));
        let mut wrong = exact.clone();
        wrong.reports[0]
            .contest_result
            .as_mut()
            .unwrap()
            .total_votes = 1;
        assert!(!matches(std::slice::from_ref(&wrong)));
        let mut wrong = exact.clone();
        wrong.reports[0].tally_sheet_id = Some("manual".to_owned());
        assert!(!matches(std::slice::from_ref(&wrong)));
        exact.reports[0].contest_result = None;
        assert!(!matches(std::slice::from_ref(&exact)));
    }

    fn with_area_blank_ballots(total_blank_ballots: u64) -> ElectionReportDataComputed {
        let mut result = make_test_result("Election", "", "election-1", "contest-1", "Contest");
        result.blank_ballots = Some(total_blank_ballots);
        result.reports[0].area = Some(BasicArea {
            id: "area-1".to_string(),
            name: "Area 1".to_string(),
        });
        result.reports[0].contest_result = Some(ContestResult {
            total_votes: 4,
            extended_metrics: Some(ExtendedMetricsContest {
                total_blank_ballots,
                ..Default::default()
            }),
            ..Default::default()
        });
        result
    }

    #[test]
    fn area_blank_ballots_take_their_share_of_the_votes_cast() {
        let result = with_area_blank_ballots(1);

        assert_eq!(
            area_blank_ballots(&result, "area-1").unwrap(),
            Some((1, 0.25))
        );
        assert_eq!(area_blank_ballots(&result, "area-2").unwrap(), None);
    }

    #[test]
    fn area_blank_ballots_beyond_the_results_tables_fail() {
        let count = u64::try_from(i32::MAX).unwrap() + 1;
        let result = with_area_blank_ballots(count);

        let error = area_blank_ballots(&result, "area-1")
            .expect_err("the results tables store a 32-bit count");
        assert!(error.to_string().contains("area-1"), "{error}");
    }

    // Verifies the prefix-length math is correct and self-consistent.
    // If FOLDER_MAX_CHARS changes, this test flags whether the formula still holds.
    #[test]
    fn test_generate_ids_map_constants() {
        const UUID_LEN: usize = 36;
        const MAX_ELECTION_NAME_LEN: usize =
            FOLDER_MAX_CHARS - UUID_LEN - 2 - PREFIX_ELECTION.len();
        const MAX_CONTEST_NAME_LEN: usize = FOLDER_MAX_CHARS - UUID_LEN - 2 - PREFIX_CONTEST.len();

        assert_eq!(
            PREFIX_ELECTION.len() + MAX_ELECTION_NAME_LEN + 2 + UUID_LEN,
            FOLDER_MAX_CHARS
        );
        assert_eq!(
            PREFIX_CONTEST.len() + MAX_CONTEST_NAME_LEN + 2 + UUID_LEN,
            FOLDER_MAX_CHARS
        );
    }

    // Election and contest folder names must never exceed FOLDER_MAX_CHARS, even for very long names.
    #[test]
    fn test_generate_ids_map_long_name_is_truncated() {
        let long_name = "A".repeat(500);
        let election_id = "a1b2c3d4-0000-0000-0000-000000000000".to_string();
        let contest_id = "b2c3d4e5-0000-0000-0000-000000000001".to_string();
        let results = vec![make_test_result(
            &long_name,
            "",
            &election_id,
            &contest_id,
            &long_name,
        )];

        let map = generate_ids_map(&results, &vec![], "en").unwrap();

        let election_folder = map.get(&election_id).unwrap();
        let contest_folder = map.get(&contest_id).unwrap();

        assert!(
            PREFIX_ELECTION.len() + election_folder.len() <= FOLDER_MAX_CHARS,
            "prefixed election folder exceeds FOLDER_MAX_CHARS: {} chars",
            PREFIX_ELECTION.len() + election_folder.len()
        );
        assert!(
            PREFIX_CONTEST.len() + contest_folder.len() <= FOLDER_MAX_CHARS,
            "prefixed contest folder exceeds FOLDER_MAX_CHARS: {} chars",
            PREFIX_CONTEST.len() + contest_folder.len()
        );
    }

    // Names with special characters are passed through as-is into the map; sanitization happens
    // later in rename_folders via sanitize_filename.
    #[test]
    fn test_generate_ids_map_name_is_preserved_verbatim() {
        let election_id = "a1b2c3d4-0000-0000-0000-000000000000".to_string();
        let contest_id = "b2c3d4e5-0000-0000-0000-000000000001".to_string();
        let results = vec![make_test_result(
            "My Election 2024!",
            "",
            &election_id,
            &contest_id,
            "Contest (Round 1)",
        )];

        let map = generate_ids_map(&results, &vec![], "en").unwrap();

        let election_folder = map.get(&election_id).unwrap();
        let contest_folder = map.get(&contest_id).unwrap();

        assert!(
            election_folder.starts_with("My Election 2024!"),
            "expected election name verbatim in folder, got: {election_folder}"
        );
        assert!(
            contest_folder.starts_with("Contest (Round 1)"),
            "expected contest name verbatim in folder, got: {contest_folder}"
        );
    }

    // An empty election name must not panic and must produce a valid folder name.
    #[test]
    fn test_generate_ids_map_empty_election_name() {
        let election_id = "a1b2c3d4-0000-0000-0000-000000000000".to_string();
        let contest_id = "b2c3d4e5-0000-0000-0000-000000000001".to_string();
        let results = vec![make_test_result("", "", &election_id, &contest_id, "")];

        let map = generate_ids_map(&results, &vec![], "en").unwrap();

        assert!(map.contains_key(&election_id));
        assert!(map.contains_key(&contest_id));
    }

    // When a contest has an alias set (via alias_i18n), generate_ids_map must
    // use the alias as the folder component — not the name.  This mirrors the
    // election-level rule enforced by resolve_display_name.
    #[test]
    fn test_generate_ids_map_uses_contest_alias_when_set() {
        let election_id = "a1b2c3d4-0000-0000-0000-000000000000".to_string();
        let contest_id = "b2c3d4e5-0000-0000-0000-000000000001".to_string();
        let results = vec![make_test_result_with_alias(
            "My Election",
            "my-election",
            &election_id,
            &contest_id,
            "Contest Name",
            Some("Contest Alias"),
        )];

        let map = generate_ids_map(&results, &vec![], "en").unwrap();

        let contest_folder = map.get(&contest_id).unwrap();
        assert!(
            contest_folder.starts_with("Contest Alias"),
            "expected alias in contest folder, got: {contest_folder}"
        );
        assert!(
            !contest_folder.contains("Contest Name"),
            "expected name to be absent when alias is set, got: {contest_folder}"
        );
    }

    // When a contest has no alias, generate_ids_map must fall back to name.
    #[test]
    fn test_generate_ids_map_uses_contest_name_when_no_alias() {
        let election_id = "a1b2c3d4-0000-0000-0000-000000000000".to_string();
        let contest_id = "b2c3d4e5-0000-0000-0000-000000000001".to_string();
        let results = vec![make_test_result_with_alias(
            "My Election",
            "my-election",
            &election_id,
            &contest_id,
            "Contest Name",
            None,
        )];

        let map = generate_ids_map(&results, &vec![], "en").unwrap();

        let contest_folder = map.get(&contest_id).unwrap();
        assert!(
            contest_folder.starts_with("Contest Name"),
            "expected name in contest folder when no alias, got: {contest_folder}"
        );
    }
}
