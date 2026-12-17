// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::encrypter::{
    encrypt_directory_contents_sql, encrypted_file_path, get_file_report_type,
    traversal_find_secrets_for_files, RenamedFileEncryption,
};
use super::renamer::FolderRenamer;
use crate::postgres::document::get_document;
use crate::postgres::reports::Report;
use crate::postgres::reports::{get_reports_by_election_event_id, ReportType};
use crate::postgres::results_election_area::insert_results_election_area_documents;
use crate::services::ceremonies::renamer::*;
use crate::{
    postgres::{
        results_area_contest::update_results_area_contest_documents,
        results_contest::update_results_contest_documents,
        results_election::update_results_election_documents,
        results_event::update_results_event_documents,
    },
    services::{
        compress::{
            create_archive_from_folder, create_mapped_archive_from_folder, ArchiveEntryPlan,
        },
        documents::upload_and_return_document,
        folders::RemoveFileOnDrop,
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
use sequent_core::types::ceremonies::TallyType;
use sequent_core::types::hasura::core::Area;
use sequent_core::types::results::ResultDocuments;
use sequent_core::util::temp_path::get_file_size;
use std::{
    cmp,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};
use strand::hash::hash_b64;
use tokio::task;
use tracing::instrument;
use velvet::pipes::do_tally::stored_count;
use velvet::pipes::generate_reports::{
    BasicArea, ElectionReportDataComputed, ReportDataComputed, OUTPUT_ALL_AREAS_HTML,
    OUTPUT_ALL_AREAS_JSON, OUTPUT_HTML, OUTPUT_JSON, OUTPUT_PDF,
};
use velvet::pipes::pipe_inputs::{PREFIX_ALL_AREAS, PREFIX_CONTEST, PREFIX_ELECTION};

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

        let document = upload_and_return_document(
            hasura_transaction,
            &path,
            file_size,
            mime_type,
            tenant_id,
            Some(election_event_id.to_string()),
            output_type,
            None,
            false,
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
                create_archive_from_folder(&path, false)
            });

            // Await the result
            let original_result = original_handle.await??;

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
            let original_encrypted_copy =
                RemoveFileOnDrop::unless_same(&upload_path, &original_tarfile_path);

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
            // Uploaded: free the disk before the renamed copy is made.
            drop(original_encrypted_copy);
            drop(_original_tarfile_temp_path);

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
                let renames = rename_map.unwrap_or_default();
                create_renamed_archive(
                    Path::new(&tar_gz_path),
                    &renames,
                    &report_secrets_map,
                    &all_reports_clone,
                )
            });

            // Await the result
            let result = handle.await??;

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
            let _encrypted_copy = RemoveFileOnDrop::unless_same(&upload_path, &tarfile_path);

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

/// Archives the tally folder with its folders renamed by `renames` and the
/// files that reports configure with a password encrypted, in one pass over
/// the folder.
fn create_renamed_archive(
    folder_path: &Path,
    renames: &HashMap<String, String>,
    report_secrets_map: &HashMap<String, String>,
    all_reports: &[Report],
) -> Result<(tempfile::TempPath, String, u64)> {
    let renamer = FolderRenamer::new(renames);
    let encryption = RenamedFileEncryption::new(report_secrets_map, all_reports);
    let archive = create_mapped_archive_from_folder(folder_path, false, |relative, is_dir| {
        let name = renamer.rename_relative_path(relative, is_dir);
        if is_dir {
            return Ok(ArchiveEntryPlan {
                name,
                encryption_password: None,
            });
        }
        match encryption.password_for(&name)? {
            Some(password) => Ok(ArchiveEntryPlan {
                name: PathBuf::from(encrypted_file_path(&name.to_string_lossy())),
                encryption_password: Some(password),
            }),
            None => Ok(ArchiveEntryPlan {
                name,
                encryption_password: None,
            }),
        }
    })?;
    Ok(archive)
}

#[instrument(skip(results, areas), err)]
pub fn generate_ids_map(
    results: &Vec<ElectionReportDataComputed>,
    areas: &Vec<Area>,
    default_language: &str,
) -> Result<HashMap<String, String>> {
    let mut rename_map: HashMap<String, String> = HashMap::new();
    let election_reports = results.iter().flat_map(|result| result.reports.iter());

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

        if let Some(contest) = election_report.contest.as_ref() {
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

#[instrument(skip(hasura_transaction, results, areas), err)]
pub async fn save_result_documents(
    hasura_transaction: &Transaction<'_>,
    results: Vec<ElectionReportDataComputed>,
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    base_tally_path: &PathBuf,
    areas: &Vec<Area>,
    default_language: &str,
    tally_type_enum: TallyType,
    sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
) -> Result<()> {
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

            // election_report.blank_ballots is None when the policy is
            // disabled, or Some when enabled (already resolved by
            // generate_reports.rs against the tally session
            // configuration) -- reuse that gate rather than re-deriving
            // the policy check here. Matched by area id, not the first
            // report found: a MULTIPLE_CONTESTS election's contests can
            // have non-identical area coverage.
            let area_blank_ballots = election_report.blank_ballots.and_then(|_| {
                election_report
                    .reports
                    .iter()
                    .find(|report| {
                        report.area.as_ref().map(|report_area| &report_area.id) == Some(&area.id)
                    })
                    .and_then(|report| report.contest_result.as_ref())
                    .and_then(|contest_result| {
                        contest_result.extended_metrics.as_ref().map(|metrics| {
                            (metrics.total_blank_ballots, contest_result.total_votes)
                        })
                    })
            });
            let area_blank_ballots_count = area_blank_ballots
                .map(|(count, _)| stored_count(count, "blank ballots"))
                .transpose()
                .with_context(|| format!("Area {}", area.id))?;
            // Percentage over total votes cast, not census: a blank ballot
            // is a valid cast ballot, matching results.rs/generate_db.rs.
            let area_blank_ballots_percent = area_blank_ballots
                .map(|(count, total_votes)| (count as f64) / (cmp::max(total_votes, 1) as f64));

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
    blank_ballots: Option<i64>,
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
            blank_ballots,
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

    mod renamed_archive {
        use super::super::*;
        use crate::postgres::reports::Report;
        use crate::services::ceremonies::encrypter::traversal_encrypt_files;
        use crate::services::consolidation::aes_256_cbc_encrypt::decrypt_file_aes_256_cbc;
        use crate::services::folders::copy_to_temp_dir;
        use crate::services::reports::template_renderer::EReportEncryption;
        use std::collections::BTreeMap;
        use std::io::Read;
        use walkdir::WalkDir;

        const ELECTION: &str = "00000001-0000-4000-8000-000000000001";
        const CONTEST: &str = "00000002-0000-4000-8000-000000000001";
        const AREA_1: &str = "00000003-0000-4000-8000-000000000001";
        const AREA_2: &str = "00000003-0000-4000-8000-000000000002";
        const PASSWORD: &str = "test-password";

        fn tally_folder() -> tempfile::TempDir {
            let root = tempfile::tempdir().unwrap();
            let write = |relative: &str, content: &str| {
                let path = root.path().join(relative);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, content).unwrap();
            };
            write("velvet-config.json", "{}");
            let reports = format!("output/velvet-generate-reports/election__{ELECTION}");
            write(&format!("{reports}/report.json"), "election json");
            write(&format!("{reports}/report.html"), "election html");
            write(&format!("{reports}/all_areas/all_areas_results.json"), "[]");
            for area in [AREA_1, AREA_2] {
                write(&format!("{reports}/area__{area}/report.json"), area);
                write(
                    &format!("{reports}/contest__{CONTEST}/area__{area}/report.json"),
                    &format!("{CONTEST} {area}"),
                );
                write(
                    &format!("{reports}/contest__{CONTEST}/area__{area}/ballot_images.html"),
                    &format!("images {area}"),
                );
            }
            write(&format!("{reports}/contest__{CONTEST}/report.pdf"), "pdf");
            write(
                &format!("output/velvet-decode-ballots/election__{ELECTION}/contest__{CONTEST}/area__{AREA_1}/decoded_ballots.json"),
                "[]",
            );
            fs::create_dir_all(root.path().join("output/empty-folder")).unwrap();
            root
        }

        fn rename_map() -> HashMap<String, String> {
            HashMap::from([
                (
                    ELECTION.to_string(),
                    format!("General Election__{ELECTION}"),
                ),
                (CONTEST.to_string(), format!("Mayor (Round 1)__{CONTEST}")),
                (
                    AREA_1.to_string(),
                    format!("{:.30}__{AREA_1}", "North District"),
                ),
            ])
        }

        fn reports() -> Vec<Report> {
            vec![Report {
                id: "report-1".to_string(),
                election_event_id: String::new(),
                tenant_id: String::new(),
                election_id: Some(ELECTION.to_string()),
                report_type: ReportType::BALLOT_IMAGES.to_string(),
                template_alias: None,
                encryption_policy: EReportEncryption::ConfiguredPassword,
                cron_config: None,
                created_at: Default::default(),
                permission_label: None,
            }]
        }

        /// The folder renaming as it was: every directory, deepest first,
        /// renamed on disk with every key of the map.
        fn rename_folders_reference(replacements: &HashMap<String, String>, folder: &Path) {
            let mut directories: Vec<_> = WalkDir::new(folder)
                .min_depth(1)
                .into_iter()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_dir())
                .collect();
            directories.sort_by(|a, b| b.depth().cmp(&a.depth()));
            for entry in directories {
                let dir_name = entry.file_name().to_string_lossy().into_owned();
                let mut new_dir_name = dir_name.clone();
                for (from, to) in replacements {
                    new_dir_name = new_dir_name.replace(from, to);
                }
                let new_dir_name = FolderRenamer::new(&HashMap::new()).rename(&new_dir_name);
                if new_dir_name != dir_name {
                    fs::rename(entry.path(), entry.path().with_file_name(new_dir_name)).unwrap();
                }
            }
        }

        /// Entry names in archive order, and each entry's kind and content
        /// (decrypted for `.enc` files).
        fn read_archive(path: &Path) -> (Vec<String>, BTreeMap<String, (bool, Vec<u8>)>) {
            let scratch = tempfile::tempdir().unwrap();
            let mut archive = tar::Archive::new(fs::File::open(path).unwrap());
            let mut order = vec![];
            let mut entries = BTreeMap::new();
            for entry in archive.entries().unwrap() {
                let mut entry = entry.unwrap();
                let name = entry.path().unwrap().display().to_string();
                let is_dir = entry.header().entry_type().is_dir();
                let mut content = vec![];
                entry.read_to_end(&mut content).unwrap();
                if name.ends_with(".enc") {
                    let encrypted = scratch.path().join("in.enc");
                    let decrypted = scratch.path().join("out");
                    fs::write(&encrypted, &content).unwrap();
                    decrypt_file_aes_256_cbc(
                        &encrypted.to_string_lossy(),
                        &decrypted.to_string_lossy(),
                        PASSWORD,
                    )
                    .unwrap();
                    content = fs::read(&decrypted).unwrap();
                }
                order.push(name.clone());
                entries.insert(name, (is_dir, content));
            }
            (order, entries)
        }

        #[tokio::test]
        async fn renamed_archive_has_the_entries_of_the_copy_rename_and_encrypt_pipeline() {
            let folder = tally_folder();
            let renames = rename_map();
            let secrets = HashMap::from([("report-1".to_string(), PASSWORD.to_string())]);
            let all_reports = reports();

            let copy = copy_to_temp_dir(&folder.path().to_path_buf()).unwrap();
            rename_folders_reference(&renames, copy.path());
            traversal_encrypt_files(secrets.clone(), copy.path(), &all_reports)
                .await
                .unwrap();
            let (reference_path, _, _) = create_archive_from_folder(copy.path(), false).unwrap();

            let (new_path, _, _) =
                create_renamed_archive(folder.path(), &renames, &secrets, &all_reports).unwrap();

            let (_, reference) = read_archive(&reference_path);
            let (new_order, new) = read_archive(&new_path);
            assert_eq!(
                reference.keys().collect::<Vec<_>>(),
                new.keys().collect::<Vec<_>>()
            );
            assert_eq!(reference, new);
            let encrypted: Vec<_> = new.keys().filter(|name| name.ends_with(".enc")).collect();
            assert_eq!(encrypted.len(), 2, "{encrypted:?}");
            assert!(encrypted
                .iter()
                .any(|name| name.contains("area__North_District__")));

            // Same order as an archive of the original folder.
            let (original_path, _, _) = create_archive_from_folder(folder.path(), false).unwrap();
            let (original_order, _) = read_archive(&original_path);
            let renamer = FolderRenamer::new(&renames);
            let encryption = RenamedFileEncryption::new(&secrets, &all_reports);
            let expected_order: Vec<String> = original_order
                .iter()
                .map(|name| {
                    let is_dir = folder.path().join(name).is_dir();
                    let renamed = renamer.rename_relative_path(Path::new(name), is_dir);
                    let renamed = renamed.display().to_string();
                    match (
                        is_dir,
                        encryption.password_for(Path::new(&renamed)).unwrap(),
                    ) {
                        (false, Some(_)) => encrypted_file_path(&renamed),
                        _ => renamed,
                    }
                })
                .collect();
            let new_order_without_slashes: Vec<String> = new_order
                .iter()
                .map(|name| name.trim_end_matches('/').to_string())
                .collect();
            let expected_order: Vec<String> = expected_order
                .iter()
                .map(|name| name.trim_end_matches('/').to_string())
                .collect();
            assert_eq!(new_order_without_slashes, expected_order);

            // The tally folder itself is left as it was.
            assert!(folder
                .path()
                .join(format!("output/velvet-generate-reports/election__{ELECTION}/contest__{CONTEST}/area__{AREA_1}/ballot_images.html"))
                .is_file());
        }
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
