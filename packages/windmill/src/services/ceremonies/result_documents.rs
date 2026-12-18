// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use super::encrypter::{
    encrypt_file_inner, encrypt_file_to_temp, encrypted_file_path, find_report_for_encryption,
    get_file_report_type, report_encryption_password, traversal_find_secrets_for_files,
    RenamedFileEncryption,
};
use super::renamer::FolderRenamer;
use crate::postgres::document::{insert_documents, NewDocument};
use crate::postgres::reports::Report;
use crate::postgres::reports::{get_reports_by_election_event_id, ReportType};
use crate::postgres::results_area_contest::{
    get_results_area_contest_ids, update_results_area_contest_documents_by_id, AreaContestKey,
    RESULTS_DOCUMENTS_BATCH_ROWS,
};
use crate::postgres::results_contest::{
    get_results_contest_ids, update_results_contest_documents_by_id, ContestKey,
};
use crate::postgres::results_election_area::{
    insert_results_election_areas_documents, ResultsElectionAreaDocuments,
};
use crate::services::ceremonies::renamer::*;
use crate::services::reports::template_renderer::EReportEncryption;
use crate::services::reports_vault::get_report_secret_key;
use crate::services::vault;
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
use sequent_core::ballot::Contest;
use sequent_core::ballot::TallyReportsPolicy;
use sequent_core::services::s3;
use sequent_core::services::translations::Name;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::sqlite::results_area_contest::{
    get_results_area_contest_rowids_sqlite, update_results_area_contest_documents_by_rowid_sqlite,
    update_results_area_contest_documents_sqlite, AreaContestRowKey,
};
use sequent_core::sqlite::results_contest::update_results_contest_documents_sqlite;
use sequent_core::sqlite::results_election::update_results_election_documents_sqlite;
use sequent_core::sqlite::results_election_area::{
    create_results_election_areas_sqlite, ResultsElectionAreaSqliteRow,
};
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
use tracing::instrument;
use uuid::Uuid;
use velvet::pipes::do_tally::stored_count;
use velvet::pipes::generate_reports::{
    BasicArea, ElectionReportDataComputed, ElectionResults, ReportDataComputed,
    OUTPUT_ALL_AREAS_HTML, OUTPUT_ALL_AREAS_JSON, OUTPUT_HTML, OUTPUT_JSON, OUTPUT_PDF,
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
    if let Some(path) = path_option {
        // Encrypt the file if necessary before uploading, into a copy: the
        // tally folder is archived at the same time.
        let password = match report_type {
            Some(report_type) => report_encryption_password(
                hasura_transaction,
                tenant_id,
                election_event_id,
                None,
                &report_type,
                all_reports,
            )
            .await
            .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?,
            None => None,
        };
        let encrypted = password
            .map(|password| encrypt_file_to_temp(&path, &password))
            .transpose()
            .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?;
        let path = match &encrypted {
            Some(encrypted) => encrypted.to_string_lossy().to_string(),
            None => path,
        };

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
        let Some(tar_gz_path) = document_paths.tar_gz.clone() else {
            return Ok(ResultDocuments::default());
        };
        TallyArchives::start(
            hasura_transaction,
            self,
            tenant_id,
            election_event_id,
            PathBuf::from(tar_gz_path),
            rename_map.unwrap_or_default(),
            tally_type_enum,
        )
        .await?
        .finish(hasura_transaction, results_event_id, sqlite_transaction_opt)
        .await
    }
}

/// Name and media type of both tally archives.
const TALLY_ARCHIVE_NAME: &str = "tally.tar.gz";
const TALLY_ARCHIVE_MEDIA_TYPE: &str = "application/gzip";

/// A task that is aborted when its handle is dropped, so a failed tally
/// doesn't leave it running.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> AbortOnDrop<T> {
    async fn join(mut self) -> Result<T> {
        (&mut self.0)
            .await
            .map_err(|err| anyhow!("Task failed: {err:?}"))
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// What the tally archives are built from and where they are uploaded.
struct TallyArchivesJob {
    folder: PathBuf,
    rename_map: HashMap<String, String>,
    report_secrets_map: HashMap<String, String>,
    all_reports: Vec<Report>,
    /// Password both archives are encrypted with, if the tally's report
    /// asks for it.
    password: Option<String>,
    original_key: String,
    renamed_key: String,
}

/// Sizes of the two archives before encryption, as recorded on their
/// document rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TallyArchiveSizes {
    original: u64,
    renamed: u64,
}

/// Builds the tally archive (`tally.tar.gz` as the folder is) and the
/// renamed one (folders named for people, report files encrypted when their
/// report asks for it), encrypts each when the tally's report asks for it
/// and hands it to `upload` with its S3 key. One archive is on disk at a
/// time, and each is removed once uploaded. The folder is only read.
async fn build_and_upload_tally_archives<U, F>(
    job: TallyArchivesJob,
    mut upload: U,
) -> Result<TallyArchiveSizes>
where
    U: FnMut(String, String) -> F,
    F: std::future::Future<Output = Result<()>>,
{
    let TallyArchivesJob {
        folder,
        rename_map,
        report_secrets_map,
        all_reports,
        password,
        original_key,
        renamed_key,
    } = job;

    let source = folder.clone();
    let original =
        tokio::task::spawn_blocking(move || create_archive_from_folder(&source, true)).await??;
    let original = upload_tally_archive(original, password.clone(), original_key, &mut upload)
        .await
        .context("Error uploading the tally archive")?;

    let renamed = tokio::task::spawn_blocking(move || {
        create_renamed_archive(&folder, &rename_map, &report_secrets_map, &all_reports)
    })
    .await??;
    let renamed = upload_tally_archive(renamed, password, renamed_key, &mut upload)
        .await
        .context("Error uploading the renamed tally archive")?;

    Ok(TallyArchiveSizes { original, renamed })
}

/// Encrypts the archive when there is a password, uploads it and removes
/// it. Returns its size before encryption.
async fn upload_tally_archive<U, F>(
    archive: (tempfile::TempPath, String, u64),
    password: Option<String>,
    key: String,
    upload: &mut U,
) -> Result<u64>
where
    U: FnMut(String, String) -> F,
    F: std::future::Future<Output = Result<()>>,
{
    let (archive_path, path, size) = archive;
    let upload_path = match password {
        Some(password) => {
            let plain = path.clone();
            tokio::task::spawn_blocking(move || encrypt_file_inner(&plain, &password))
                .await?
                .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?
        }
        None => path.clone(),
    };
    let _encrypted = RemoveFileOnDrop::unless_same(&upload_path, &path);
    upload(upload_path, key).await?;
    drop(archive_path);
    Ok(size)
}

/// The two tally archives, built and uploaded by a background task while
/// the result documents are saved. The tally folder must not change until
/// [`TallyArchives::finish`]: result documents are encrypted into copies and
/// the SQLite results database is written after it.
struct TallyArchives {
    tenant_id: String,
    election_event_id: String,
    original_id: Uuid,
    renamed_id: Uuid,
    task: AbortOnDrop<Result<TallyArchiveSizes>>,
}

impl TallyArchives {
    /// Reads what the archives need from the database and starts building
    /// them.
    async fn start(
        hasura_transaction: &Transaction<'_>,
        elections: &[ElectionReportDataComputed],
        tenant_id: &str,
        election_event_id: &str,
        folder: PathBuf,
        rename_map: HashMap<String, String>,
        tally_type_enum: TallyType,
    ) -> Result<Self> {
        let election_ids = elections
            .iter()
            .map(|election| election.election_id.clone())
            .collect::<Vec<_>>();
        let report_type = get_file_report_type(&tally_type_enum.to_string())?
            .context("Error getting file report type")?;
        let first_report = elections
            .first()
            .and_then(|election| election.reports.first())
            .context("Missing reports")?;
        let report_tenant_id = first_report.tenant_id.clone();
        let report_election_event_id = first_report.election_event_id.clone();

        let all_reports =
            get_reports_by_election_event_id(hasura_transaction, tenant_id, election_event_id)
                .await?;
        let password = report_encryption_password(
            hasura_transaction,
            tenant_id,
            election_event_id,
            Some(&election_ids),
            &report_type,
            &all_reports,
        )
        .await
        .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?;
        let report_secrets_map = traversal_find_secrets_for_files(
            hasura_transaction,
            &folder,
            tenant_id,
            election_event_id,
            &all_reports,
        )
        .await
        .map_err(|_| anyhow!("Error encrypting file"))?;

        let original_id = Uuid::new_v4();
        let renamed_id = Uuid::new_v4();
        let key = |id: &Uuid| {
            s3::get_document_key(
                &report_tenant_id,
                Some(&report_election_event_id),
                &id.to_string(),
                TALLY_ARCHIVE_NAME,
            )
        };
        let job = TallyArchivesJob {
            folder,
            rename_map,
            report_secrets_map,
            all_reports,
            password,
            original_key: key(&original_id),
            renamed_key: key(&renamed_id),
        };
        let bucket = s3::get_private_bucket()?;
        let task = tokio::spawn(build_and_upload_tally_archives(job, move |path, key| {
            let bucket = bucket.clone();
            async move {
                s3::upload_file_to_s3(
                    key,
                    false,
                    bucket,
                    TALLY_ARCHIVE_MEDIA_TYPE.to_string(),
                    path,
                    None,
                    Some(TALLY_ARCHIVE_NAME.to_string()),
                )
                .await
                .with_context(|| "Failed uploading file to s3")
            }
        }));

        Ok(TallyArchives {
            tenant_id: report_tenant_id,
            election_event_id: report_election_event_id,
            original_id,
            renamed_id,
            task: AbortOnDrop(task),
        })
    }

    /// Waits for the archives and records them: their document rows and the
    /// results event's documents, in Postgres and SQLite.
    async fn finish(
        self,
        hasura_transaction: &Transaction<'_>,
        results_event_id: &str,
        sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    ) -> Result<ResultDocuments> {
        let sizes = self.task.join().await??;
        let tenant_uuid = parse_uuid_v4(&self.tenant_id)?;
        let election_event_uuid = parse_uuid_v4(&self.election_event_id)?;
        let document = |id: Uuid, size: u64| -> Result<NewDocument> {
            Ok(NewDocument {
                id,
                tenant_id: tenant_uuid,
                election_event_id: Some(election_event_uuid),
                name: TALLY_ARCHIVE_NAME.to_string(),
                media_type: TALLY_ARCHIVE_MEDIA_TYPE.to_string(),
                size: size.try_into()?,
            })
        };
        insert_documents(
            hasura_transaction,
            &[
                document(self.original_id, sizes.original)?,
                document(self.renamed_id, sizes.renamed)?,
            ],
        )
        .await?;

        let documents = ResultDocuments {
            tar_gz: Some(self.renamed_id.to_string()),
            tar_gz_original: Some(self.original_id.to_string()),
            ..Default::default()
        };
        update_results_event_documents(
            hasura_transaction,
            &self.tenant_id,
            results_event_id,
            &self.election_event_id,
            &documents,
        )
        .await?;
        if let Some(sqlite_transaction) = sqlite_transaction_opt {
            update_results_event_documents_sqlite(
                sqlite_transaction,
                &self.tenant_id,
                results_event_id,
                &self.election_event_id,
                &documents,
            )?;
        }
        Ok(documents)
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

        let json_hash = election_json_hash(document_paths)?;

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

/// Hash of an election's results JSON, recorded with its documents.
fn election_json_hash(document_paths: &ResultDocumentPaths) -> Result<String> {
    let file_path = document_paths
        .json
        .clone()
        .context("Missing json file path")?;
    let content = fs::read(file_path.clone())
        .with_context(|| format!("Failed to read the file at {}", file_path))?;
    hash_b64(&content).map_err(|err| anyhow!("Error hashing json: {err:?}"))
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
    let archive = create_mapped_archive_from_folder(folder_path, true, |relative, is_dir| {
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
    let election_reports = results.iter().flat_map(|result| {
        result.reports.iter().map(|report| ReportNames {
            election_name: &report.election_name,
            election_alias: &report.election_alias,
            election_id: &report.election_id,
            contest: report.contest.as_ref(),
        })
    });
    ids_map(election_reports, areas, default_language)
}

/// [`generate_ids_map`] of the elections' reports, from the contests they
/// are reports of: each contest has a report, and its area-contest reports
/// name the same election and contest.
#[instrument(skip(elections, areas), err)]
pub fn generate_ids_map_for_elections(
    elections: &[ElectionResults<'_>],
    areas: &Vec<Area>,
    default_language: &str,
) -> Result<HashMap<String, String>> {
    let election_ids: Vec<String> = elections
        .iter()
        .map(|election| election.election().id.to_string())
        .collect();
    let election_reports =
        elections
            .iter()
            .zip(&election_ids)
            .flat_map(|(election, election_id)| {
                let input = election.election();
                election.contests().map(move |contest| ReportNames {
                    election_name: &input.name,
                    election_alias: &input.alias,
                    election_id,
                    contest: Some(&contest.contest),
                })
            });
    ids_map(election_reports, areas, default_language)
}

/// What a report's folders are renamed after.
struct ReportNames<'a> {
    election_name: &'a str,
    election_alias: &'a str,
    election_id: &'a str,
    contest: Option<&'a Contest>,
}

fn ids_map<'a>(
    election_reports: impl Iterator<Item = ReportNames<'a>>,
    areas: &Vec<Area>,
    default_language: &str,
) -> Result<HashMap<String, String>> {
    let mut rename_map: HashMap<String, String> = HashMap::new();

    const UUID_LEN: usize = 36;
    // Account for each folder prefix so that prefix + name + __ + uuid <= FOLDER_MAX_CHARS
    const MAX_ELECTION_NAME_LEN: usize = FOLDER_MAX_CHARS - UUID_LEN - 2 - PREFIX_ELECTION.len();
    const MAX_CONTEST_NAME_LEN: usize = FOLDER_MAX_CHARS - UUID_LEN - 2 - PREFIX_CONTEST.len();

    for election_report in election_reports {
        let election_display_name = resolve_display_name(
            election_report.election_name,
            election_report.election_alias,
        );
        rename_map.insert(
            election_report.election_id.to_string(),
            format!(
                "{}__{}",
                take_first_n_chars(&election_display_name, MAX_ELECTION_NAME_LEN),
                election_report.election_id
            ),
        );

        if let Some(contest) = election_report.contest {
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

#[instrument(skip(hasura_transaction, elections, areas), err)]
pub async fn save_result_documents(
    hasura_transaction: &Transaction<'_>,
    elections: &[ElectionResults<'_>],
    tenant_id: &str,
    election_event_id: &str,
    results_event_id: &str,
    base_tally_path: &PathBuf,
    areas: &Vec<Area>,
    default_language: &str,
    tally_type_enum: TallyType,
    sqlite_transaction_opt: Option<&SqliteTransaction<'_>>,
    tally_reports_policy: TallyReportsPolicy,
) -> Result<()> {
    let rename_map = generate_ids_map_for_elections(elections, areas, default_language)?;
    // The tally's documents read only the elections' ids and their first
    // reports.
    let first_reports = elections
        .iter()
        .map(|election| {
            let mut election_report = election.summary();
            election_report.reports = election.first_report()?.into_iter().collect();
            Ok(election_report)
        })
        .collect::<Result<Vec<ElectionReportDataComputed>>>()?;
    // Read before the archives start: the SQLite results database is in the
    // tally folder, so it is only written once they are done.
    let sqlite_area_contest_rowids = sqlite_transaction_opt
        .map(|sqlite_transaction| {
            get_results_area_contest_rowids_sqlite(sqlite_transaction, results_event_id)
        })
        .transpose()?;
    let event_document_paths = first_reports.get_document_paths(None, base_tally_path);
    let archives = match event_document_paths.tar_gz.clone() {
        Some(folder) => Some(
            TallyArchives::start(
                hasura_transaction,
                &first_reports,
                tenant_id,
                election_event_id,
                PathBuf::from(folder),
                rename_map,
                tally_type_enum.clone(),
            )
            .await?,
        ),
        None => None,
    };

    let all_reports =
        get_reports_by_election_event_id(hasura_transaction, tenant_id, election_event_id)
            .await
            .map_err(|err| anyhow!("Error getting reports: {err:?}"))?;
    let mut writer = ResultDocumentsWriter::new(
        hasura_transaction,
        sqlite_transaction_opt,
        results_event_id,
        tally_type_enum.clone(),
        all_reports,
        upload_concurrency_from(
            std::env::var(RESULT_DOCUMENTS_UPLOAD_CONCURRENCY_ENV)
                .ok()
                .as_deref(),
        ),
        sqlite_area_contest_rowids,
    );

    for (election_index, election) in elections.iter().enumerate() {
        // The election report's documents read only its first report.
        let election_report = first_reports
            .get(election_index)
            .context("Missing election report")?;
        let document_paths = election_report.get_document_paths(
            election_report.area.clone().map(|value| value.id),
            base_tally_path,
        );
        let election_documents = election_report
            .save_documents(
                hasura_transaction,
                tenant_id,
                election_event_id,
                &document_paths,
                results_event_id,
                None,
                tally_type_enum.clone(),
                None,
            )
            .await?;
        if sqlite_transaction_opt.is_some() {
            let first_report = election_report.reports.first().context("Missing reports")?;
            writer
                .sqlite_writes
                .elections
                .push(SqliteElectionDocuments {
                    tenant_id: first_report.tenant_id.clone(),
                    election_event_id: first_report.election_event_id.clone(),
                    election_id: first_report.election_id.clone(),
                    documents: election_documents,
                    json_hash: election_json_hash(&document_paths)?,
                });
        }
        let mut election_areas: HashMap<String, BasicArea> = HashMap::new();
        // The blank ballots and total votes of the first report of each
        // area, looked up below. Kept only when the blank ballots policy is
        // enabled.
        let mut area_blank_ballots_by_area: HashMap<String, Option<(u64, u64)>> = HashMap::new();

        // Area-contest (and contest) documents. The writer saves them in
        // batches: see ResultDocumentsWriter.
        for chunk in election.chunks() {
            let chunk = chunk?;
            if election_report.blank_ballots.is_some() {
                for (area_id, report) in first_report_by_area(&chunk) {
                    area_blank_ballots_by_area
                        .entry(area_id.to_string())
                        .or_insert_with(|| report_blank_ballots(report));
                }
            }
            for contest_report in chunk.iter() {
                let area = contest_report.area.clone();
                if let Some(area) = area {
                    election_areas.insert(area.id.clone(), area);
                }
                if !saves_report_documents(&tally_reports_policy, contest_report) {
                    continue;
                }
                let contest_document_paths = contest_report.get_document_paths(
                    contest_report.area.clone().map(|value| value.id),
                    base_tally_path,
                );
                writer
                    .push(PendingResultDocuments::for_report(
                        contest_report,
                        contest_document_paths,
                    ))
                    .await?;
            }
        }
        let areas: Vec<BasicArea> = election_areas.into_values().collect();

        let first_report = election_report.reports.first().context("Missing reports")?;
        let report_election_event_id = first_report.election_event_id.clone();
        let report_tenant_id = first_report.tenant_id.clone();
        let report_election_id = first_report.election_id.clone();

        // Area documents.
        for area in areas {
            let documents = area_document_paths(
                &tally_reports_policy,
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
                area_blank_ballots_by_area
                    .get(area.id.as_str())
                    .copied()
                    .flatten()
            });
            let area_blank_ballots_count = area_blank_ballots
                .map(|(count, _)| stored_count(count, "blank ballots"))
                .transpose()
                .with_context(|| format!("Area {}", area.id))?;
            // Percentage over total votes cast, not census: a blank ballot
            // is a valid cast ballot, matching results.rs/generate_db.rs.
            let area_blank_ballots_percent = area_blank_ballots
                .map(|(count, total_votes)| (count as f64) / (cmp::max(total_votes, 1) as f64));

            writer
                .push(PendingResultDocuments {
                    tenant_id: report_tenant_id.clone(),
                    election_event_id: report_election_event_id.clone(),
                    row: Some(ResultsRow::ElectionArea {
                        election_id: report_election_id.clone(),
                        area,
                        blank_ballots: area_blank_ballots_count,
                        blank_ballots_percent: area_blank_ballots_percent,
                    }),
                    paths: documents,
                })
                .await?;
        }
    }
    writer.flush().await?;
    writer.uploads.join_all().await?;
    if let Some(archives) = archives {
        archives
            .finish(hasura_transaction, results_event_id, sqlite_transaction_opt)
            .await?;
    }
    writer.write_sqlite().await
}

/// The blank ballots and total votes a report's result counts.
fn report_blank_ballots(report: &ReportDataComputed) -> Option<(u64, u64)> {
    report.contest_result.as_ref().and_then(|contest_result| {
        contest_result
            .extended_metrics
            .as_ref()
            .map(|metrics| (metrics.total_blank_ballots, contest_result.total_votes))
    })
}

/// The first report of each area, as a linear search through `reports` for
/// the area's id would find it.
fn first_report_by_area(reports: &[ReportDataComputed]) -> HashMap<&str, &ReportDataComputed> {
    let mut first_reports = HashMap::new();
    for report in reports {
        if let Some(area) = &report.area {
            first_reports.entry(area.id.as_str()).or_insert(report);
        }
    }
    first_reports
}

/// Environment variable with the number of result documents uploaded to S3
/// at the same time.
pub const RESULT_DOCUMENTS_UPLOAD_CONCURRENCY_ENV: &str =
    "WINDMILL_RESULT_DOCUMENTS_UPLOAD_CONCURRENCY";
const DEFAULT_RESULT_DOCUMENTS_UPLOAD_CONCURRENCY: usize = 16;
/// Results rows whose documents are written to the database and S3 together.
const RESULT_DOCUMENTS_FLUSH_ROWS: usize = 500;

/// A positive number from the environment variable, or the default.
fn upload_concurrency_from(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|concurrency| *concurrency > 0)
        .unwrap_or(DEFAULT_RESULT_DOCUMENTS_UPLOAD_CONCURRENCY)
}

/// The kinds of result document, in the order generic_save_documents
/// uploads them, with the document name and media type each is saved with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResultDocumentKind {
    Pdf,
    Json,
    Html,
    AllAreasHtml,
    AllAreasJson,
}

impl ResultDocumentKind {
    const ALL: [ResultDocumentKind; 5] = [
        ResultDocumentKind::Pdf,
        ResultDocumentKind::Json,
        ResultDocumentKind::Html,
        ResultDocumentKind::AllAreasHtml,
        ResultDocumentKind::AllAreasJson,
    ];

    fn path(self, paths: &ResultDocumentPaths) -> Option<&String> {
        match self {
            ResultDocumentKind::Pdf => paths.pdf.as_ref(),
            ResultDocumentKind::Json => paths.json.as_ref(),
            ResultDocumentKind::Html => paths.html.as_ref(),
            ResultDocumentKind::AllAreasHtml => paths.all_areas_html.as_ref(),
            ResultDocumentKind::AllAreasJson => paths.all_areas_json.as_ref(),
        }
    }

    fn id(self, documents: &ResultDocuments) -> Option<&String> {
        self.path(documents)
    }

    fn set(self, documents: &mut ResultDocuments, document_id: String) {
        let field = match self {
            ResultDocumentKind::Pdf => &mut documents.pdf,
            ResultDocumentKind::Json => &mut documents.json,
            ResultDocumentKind::Html => &mut documents.html,
            ResultDocumentKind::AllAreasHtml => &mut documents.all_areas_html,
            ResultDocumentKind::AllAreasJson => &mut documents.all_areas_json,
        };
        *field = Some(document_id);
    }

    fn name(self) -> &'static str {
        match self {
            ResultDocumentKind::Pdf => OUTPUT_PDF,
            ResultDocumentKind::Json => OUTPUT_JSON,
            ResultDocumentKind::Html => OUTPUT_HTML,
            ResultDocumentKind::AllAreasHtml => OUTPUT_ALL_AREAS_HTML,
            ResultDocumentKind::AllAreasJson => OUTPUT_ALL_AREAS_JSON,
        }
    }

    fn media_type(self) -> &'static str {
        match self {
            ResultDocumentKind::Pdf => MIME_PDF,
            ResultDocumentKind::Json => MIME_JSON,
            // generic_save_documents saves the all-areas JSON as HTML too.
            ResultDocumentKind::Html
            | ResultDocumentKind::AllAreasHtml
            | ResultDocumentKind::AllAreasJson => MIME_HTML,
        }
    }
}

/// The results row a set of documents is recorded on.
#[derive(Debug, Clone)]
enum ResultsRow {
    AreaContest {
        election_id: String,
        contest_id: String,
        area_id: String,
    },
    Contest {
        election_id: String,
        contest_id: String,
    },
    ElectionArea {
        election_id: String,
        area: BasicArea,
        blank_ballots: Option<i64>,
        blank_ballots_percent: Option<f64>,
    },
}

/// Documents of one report (or area) waiting to be saved.
#[derive(Debug, Clone)]
struct PendingResultDocuments {
    tenant_id: String,
    election_event_id: String,
    /// None for a report without a contest: its documents are saved but no
    /// results row points at them.
    row: Option<ResultsRow>,
    /// None when the tally reports policy rendered no report for the row:
    /// nothing is saved and its `documents` column is left SQL NULL.
    paths: Option<ResultDocumentPaths>,
}

impl PendingResultDocuments {
    fn path(&self, kind: ResultDocumentKind) -> Option<&String> {
        self.paths.as_ref().and_then(|paths| kind.path(paths))
    }

    /// The documents of a contest report, recorded on its area-contest row
    /// when it has an area and on its contest row otherwise, as
    /// `ReportDataComputed::save_documents` does.
    fn for_report(report: &ReportDataComputed, paths: ResultDocumentPaths) -> Self {
        let row = report.contest.as_ref().map(|contest| match &report.area {
            Some(area) => ResultsRow::AreaContest {
                election_id: report.election_id.clone(),
                contest_id: contest.id.clone(),
                area_id: area.id.clone(),
            },
            None => ResultsRow::Contest {
                election_id: report.election_id.clone(),
                contest_id: contest.id.clone(),
            },
        });
        PendingResultDocuments {
            tenant_id: report.tenant_id.clone(),
            election_event_id: report.election_event_id.clone(),
            row,
            paths: Some(paths),
        }
    }
}

/// One file to upload to the private bucket.
struct DocumentUpload {
    key: String,
    name: &'static str,
    media_type: &'static str,
    path: String,
    /// The encrypted copy uploaded instead of the file, removed once
    /// uploaded.
    encrypted_copy: Option<tempfile::TempPath>,
}

/// Spawned tasks, at most `limit` of them running at a time. Dropping it
/// aborts the tasks still running.
struct BoundedTasks {
    tasks: tokio::task::JoinSet<Result<()>>,
    limit: usize,
}

impl BoundedTasks {
    fn new(limit: usize) -> Self {
        BoundedTasks {
            tasks: tokio::task::JoinSet::new(),
            limit: limit.max(1),
        }
    }

    /// Spawns `task` once fewer than `limit` tasks are running, failing if
    /// one that finished in the meantime failed.
    async fn spawn<F>(&mut self, task: F) -> Result<()>
    where
        F: std::future::Future<Output = Result<()>> + Send + 'static,
    {
        while self.tasks.len() >= self.limit {
            self.join_next().await?;
        }
        self.tasks.spawn(task);
        Ok(())
    }

    async fn join_next(&mut self) -> Result<()> {
        match self.tasks.join_next().await {
            Some(result) => result.map_err(|err| anyhow!("Task failed: {err:?}"))?,
            None => Ok(()),
        }
    }

    /// Waits for every task, failing on the first one that fails.
    async fn join_all(&mut self) -> Result<()> {
        while !self.tasks.is_empty() {
            self.join_next().await?;
        }
        Ok(())
    }
}

/// Document ids of one results row, in [`ResultDocumentKind::ALL`] order: a
/// compact [`ResultDocuments`] with only the kinds the writer saves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DocumentIds([Option<Uuid>; 5]);

impl DocumentIds {
    fn from_documents(documents: &ResultDocuments) -> Result<Self> {
        let mut ids = DocumentIds::default();
        for (index, kind) in ResultDocumentKind::ALL.iter().enumerate() {
            ids.0[index] = kind
                .id(documents)
                .map(|id| Uuid::parse_str(id))
                .transpose()?;
        }
        Ok(ids)
    }

    fn to_documents(self) -> ResultDocuments {
        let mut documents = ResultDocuments::default();
        for (kind, id) in ResultDocumentKind::ALL.iter().zip(self.0) {
            if let Some(id) = id {
                kind.set(&mut documents, id.to_string());
            }
        }
        documents
    }
}

/// An area row inserted in the SQLite results database.
#[derive(Debug, Clone)]
struct SqliteElectionArea {
    tenant_id: String,
    election_event_id: String,
    election_id: String,
    area: BasicArea,
    documents: Option<DocumentIds>,
    blank_ballots: Option<i64>,
    blank_ballots_percent: Option<ordered_float::NotNan<f64>>,
}

/// A contest row's documents in the SQLite results database.
#[derive(Debug, Clone)]
struct SqliteContestDocuments {
    tenant_id: String,
    election_event_id: String,
    election_id: String,
    contest_id: String,
    documents: ResultDocuments,
}

/// An election row's documents in the SQLite results database.
#[derive(Debug, Clone)]
struct SqliteElectionDocuments {
    tenant_id: String,
    election_event_id: String,
    election_id: String,
    documents: ResultDocuments,
    json_hash: String,
}

/// Rows of area-contest documents written to SQLite by one statement.
const SQLITE_DOCUMENTS_CHUNK_ROWS: usize = 5_000;

/// The SQLite results database writes of the result documents, kept until
/// the tally archives, which contain the database, are built.
#[derive(Debug, Default)]
struct SqliteDocumentWrites {
    area_contests: Vec<(i64, DocumentIds)>,
    contests: Vec<SqliteContestDocuments>,
    election_areas: Vec<SqliteElectionArea>,
    elections: Vec<SqliteElectionDocuments>,
}

impl SqliteDocumentWrites {
    async fn write(
        self,
        sqlite_transaction: &SqliteTransaction<'_>,
        results_event_id: &str,
    ) -> Result<()> {
        for chunk in self.area_contests.chunks(SQLITE_DOCUMENTS_CHUNK_ROWS) {
            let documents: Vec<(i64, ResultDocuments)> = chunk
                .iter()
                .map(|(rowid, ids)| (*rowid, ids.to_documents()))
                .collect();
            let updates: Vec<(i64, &ResultDocuments)> = documents
                .iter()
                .map(|(rowid, documents)| (*rowid, documents))
                .collect();
            update_results_area_contest_documents_by_rowid_sqlite(sqlite_transaction, &updates)?;
        }
        for contest in &self.contests {
            update_results_contest_documents_sqlite(
                sqlite_transaction,
                &contest.tenant_id,
                results_event_id,
                &contest.election_event_id,
                &contest.election_id,
                &contest.contest_id,
                &contest.documents,
            )
            .await?;
        }
        for chunk in self.election_areas.chunks(SQLITE_DOCUMENTS_CHUNK_ROWS) {
            let documents: Vec<Option<ResultDocuments>> = chunk
                .iter()
                .map(|area| area.documents.map(DocumentIds::to_documents))
                .collect();
            let rows = chunk
                .iter()
                .zip(&documents)
                .map(|(area, documents)| ResultsElectionAreaSqliteRow {
                    tenant_id: &area.tenant_id,
                    results_event_id,
                    election_event_id: &area.election_event_id,
                    election_id: &area.election_id,
                    area_id: &area.area.id,
                    area_name: &area.area.name,
                    documents: documents.as_ref(),
                    blank_ballots: area.blank_ballots,
                    blank_ballots_percent: area.blank_ballots_percent,
                })
                .collect::<Vec<_>>();
            create_results_election_areas_sqlite(sqlite_transaction, &rows)?;
        }
        for election in &self.elections {
            update_results_election_documents_sqlite(
                sqlite_transaction,
                &election.tenant_id,
                results_event_id,
                &election.election_event_id,
                &election.election_id,
                &election.documents,
                &election.json_hash,
            )
            .await?;
        }
        Ok(())
    }
}

/// The id of the one row with `key`, failing as the per-row UPDATEs did
/// when there is none or more than one.
fn single_row_id<K, I>(ids: &HashMap<K, Vec<I>>, key: &K, table: &str) -> Result<I>
where
    K: std::hash::Hash + Eq,
    I: Copy,
{
    match ids.get(key).map(Vec::as_slice) {
        Some([id]) => Ok(*id),
        Some(found) if found.len() > 1 => Err(anyhow!(
            "Too many affected rows in table {}: {}",
            table,
            found.len()
        )),
        _ => Err(anyhow!("Rows not found in table {}", table)),
    }
}

/// Saves the documents of a tally's contests, area-contests and areas.
///
/// For each report it does what generic_save_documents and the per-row
/// updates did (encrypt when the tally's report asks for it, insert a
/// document, upload the file, record the document ids on the results row),
/// in batches of [`RESULT_DOCUMENTS_FLUSH_ROWS`] rows: the document rows are
/// inserted with one statement and the results rows updated by primary key
/// in batches. Database writes stay sequential on the transaction. Files are
/// uploaded by spawned tasks, [`RESULT_DOCUMENTS_UPLOAD_CONCURRENCY_ENV`] at
/// a time, while the following batches are written; [`BoundedTasks::join_all`]
/// on `uploads` waits for them. The SQLite writes are kept in `sqlite_writes`
/// and done by [`ResultDocumentsWriter::write_sqlite`].
struct ResultDocumentsWriter<'a, 't, 's> {
    hasura_transaction: &'a Transaction<'t>,
    sqlite_transaction: Option<&'a SqliteTransaction<'s>>,
    results_event_id: &'a str,
    tally_type: TallyType,
    all_reports: Vec<Report>,
    uploads: BoundedTasks,
    pending: Vec<PendingResultDocuments>,
    /// Encryption password by tenant and election event, read once.
    passwords: HashMap<(String, String), Option<String>>,
    area_contest_ids: Option<HashMap<AreaContestKey, Vec<Uuid>>>,
    contest_ids: Option<HashMap<ContestKey, Vec<Uuid>>>,
    sqlite_area_contest_rowids: Option<HashMap<AreaContestRowKey, Vec<i64>>>,
    sqlite_writes: SqliteDocumentWrites,
}

impl<'a, 't, 's> ResultDocumentsWriter<'a, 't, 's> {
    fn new(
        hasura_transaction: &'a Transaction<'t>,
        sqlite_transaction: Option<&'a SqliteTransaction<'s>>,
        results_event_id: &'a str,
        tally_type: TallyType,
        all_reports: Vec<Report>,
        upload_concurrency: usize,
        sqlite_area_contest_rowids: Option<HashMap<AreaContestRowKey, Vec<i64>>>,
    ) -> Self {
        ResultDocumentsWriter {
            hasura_transaction,
            sqlite_transaction,
            results_event_id,
            tally_type,
            all_reports,
            uploads: BoundedTasks::new(upload_concurrency),
            pending: vec![],
            passwords: HashMap::new(),
            area_contest_ids: None,
            contest_ids: None,
            sqlite_area_contest_rowids,
            sqlite_writes: SqliteDocumentWrites::default(),
        }
    }

    /// Writes the documents' SQLite rows. Call it once the tally archives,
    /// which hold the SQLite file, are built.
    async fn write_sqlite(&mut self) -> Result<()> {
        let writes = std::mem::take(&mut self.sqlite_writes);
        match self.sqlite_transaction {
            Some(sqlite_transaction) => {
                writes
                    .write(sqlite_transaction, self.results_event_id)
                    .await
            }
            None => Ok(()),
        }
    }

    async fn push(&mut self, documents: PendingResultDocuments) -> Result<()> {
        self.pending.push(documents);
        if self.pending.len() >= RESULT_DOCUMENTS_FLUSH_ROWS {
            self.flush().await?;
        }
        Ok(())
    }

    /// The password that generic_save_documents encrypts this tally's
    /// documents with, if any.
    async fn encryption_password(
        &mut self,
        tenant_id: &str,
        election_event_id: &str,
    ) -> Result<Option<String>> {
        let cache_key = (tenant_id.to_string(), election_event_id.to_string());
        if let Some(password) = self.passwords.get(&cache_key) {
            return Ok(password.clone());
        }
        let report_type = get_file_report_type(&self.tally_type.to_string())
            .context("Error getting file report type")?;
        let report = report_type.and_then(|report_type| {
            find_report_for_encryption(&self.all_reports, &report_type, None)
        });
        let password = match report {
            Some(report) if report.encryption_policy == EReportEncryption::ConfiguredPassword => {
                let secret_key =
                    get_report_secret_key(tenant_id, election_event_id, Some(report.id.clone()));
                let password = vault::read_secret(
                    self.hasura_transaction,
                    tenant_id,
                    Some(election_event_id),
                    &secret_key,
                )
                .await?
                .ok_or_else(|| anyhow!("Encryption password not found"))?;
                Some(password)
            }
            _ => None,
        };
        self.passwords.insert(cache_key, password.clone());
        Ok(password)
    }

    async fn flush(&mut self) -> Result<()> {
        let pending = std::mem::take(&mut self.pending);
        if pending.is_empty() {
            return Ok(());
        }

        let mut new_documents: Vec<NewDocument> = vec![];
        let mut uploads: Vec<DocumentUpload> = vec![];
        let mut saved: Vec<(PendingResultDocuments, ResultDocuments)> =
            Vec::with_capacity(pending.len());
        for item in pending {
            let has_documents = ResultDocumentKind::ALL
                .iter()
                .any(|kind| item.path(*kind).is_some());
            let password = if has_documents {
                self.encryption_password(&item.tenant_id, &item.election_event_id)
                    .await?
            } else {
                None
            };
            let mut documents = ResultDocuments::default();
            for kind in ResultDocumentKind::ALL {
                let Some(path) = item.path(kind) else {
                    continue;
                };
                // Encrypted into a copy: the tally folder is archived at the
                // same time.
                let encrypted_copy = password
                    .as_ref()
                    .map(|password| encrypt_file_to_temp(path, password))
                    .transpose()
                    .map_err(|err| anyhow!("Error encrypting file: {err:?}"))?;
                let path = match &encrypted_copy {
                    Some(encrypted_copy) => encrypted_copy.to_string_lossy().to_string(),
                    None => path.clone(),
                };
                let document_id = Uuid::new_v4();
                new_documents.push(NewDocument {
                    id: document_id,
                    tenant_id: parse_uuid_v4(&item.tenant_id)?,
                    election_event_id: Some(parse_uuid_v4(&item.election_event_id)?),
                    name: kind.name().to_string(),
                    media_type: kind.media_type().to_string(),
                    size: get_file_size(&path)?.try_into()?,
                });
                uploads.push(DocumentUpload {
                    key: s3::get_document_key(
                        &item.tenant_id,
                        Some(&item.election_event_id),
                        &document_id.to_string(),
                        kind.name(),
                    ),
                    name: kind.name(),
                    media_type: kind.media_type(),
                    path,
                    encrypted_copy,
                });
                kind.set(&mut documents, document_id.to_string());
            }
            saved.push((item, documents));
        }

        for chunk in new_documents.chunks(RESULTS_DOCUMENTS_BATCH_ROWS) {
            insert_documents(self.hasura_transaction, chunk).await?;
        }
        let bucket = if uploads.is_empty() {
            None
        } else {
            Some(s3::get_private_bucket()?)
        };
        for upload in uploads {
            let bucket = bucket.clone().context("Missing bucket")?;
            self.uploads.spawn(upload_document(upload, bucket)).await?;
        }
        self.record_documents(&saved).await
    }

    /// Writes each set of document ids on its results row, in Postgres and
    /// in the SQLite results database.
    async fn record_documents(
        &mut self,
        saved: &[(PendingResultDocuments, ResultDocuments)],
    ) -> Result<()> {
        let mut area_contests: Vec<(&PendingResultDocuments, AreaContestKey, &ResultDocuments)> =
            vec![];
        let mut contests: Vec<(&PendingResultDocuments, ContestKey, &ResultDocuments)> = vec![];
        let mut election_areas: Vec<ResultsElectionAreaDocuments> = vec![];
        let mut sqlite_election_areas: Vec<(&PendingResultDocuments, &ResultDocuments)> = vec![];
        for (item, documents) in saved {
            let Some(row) = &item.row else {
                continue;
            };
            let tenant_uuid = parse_uuid_v4(&item.tenant_id)?;
            let election_event_uuid = parse_uuid_v4(&item.election_event_id)?;
            match row {
                ResultsRow::AreaContest {
                    election_id,
                    contest_id,
                    area_id,
                } => area_contests.push((
                    item,
                    (
                        tenant_uuid,
                        election_event_uuid,
                        parse_uuid_v4(election_id)?,
                        parse_uuid_v4(contest_id)?,
                        parse_uuid_v4(area_id)?,
                    ),
                    documents,
                )),
                ResultsRow::Contest {
                    election_id,
                    contest_id,
                } => contests.push((
                    item,
                    (
                        tenant_uuid,
                        election_event_uuid,
                        parse_uuid_v4(election_id)?,
                        parse_uuid_v4(contest_id)?,
                    ),
                    documents,
                )),
                ResultsRow::ElectionArea {
                    election_id,
                    area,
                    blank_ballots,
                    blank_ballots_percent,
                } => {
                    election_areas.push(ResultsElectionAreaDocuments {
                        tenant_id: tenant_uuid,
                        results_event_id: parse_uuid_v4(self.results_event_id)?,
                        election_event_id: election_event_uuid,
                        election_id: parse_uuid_v4(election_id)?,
                        area_id: parse_uuid_v4(&area.id)?,
                        area_name: area.name.clone(),
                        documents: item.paths.is_some().then(|| documents.clone()),
                        blank_ballots: *blank_ballots,
                        blank_ballots_percent: *blank_ballots_percent,
                    });
                    sqlite_election_areas.push((item, documents));
                }
            }
        }

        if let Some((first, _, _)) = area_contests.first() {
            if self.area_contest_ids.is_none() {
                self.area_contest_ids = Some(
                    get_results_area_contest_ids(
                        self.hasura_transaction,
                        &first.tenant_id,
                        &first.election_event_id,
                        self.results_event_id,
                    )
                    .await?,
                );
            }
            let ids = self.area_contest_ids.as_ref().context("area contest ids")?;
            let updates = area_contests
                .iter()
                .map(|(_, key, documents)| {
                    Ok((single_row_id(ids, key, "results_area_contest")?, *documents))
                })
                .collect::<Result<Vec<_>>>()?;
            update_results_area_contest_documents_by_id(
                self.hasura_transaction,
                &first.tenant_id,
                &first.election_event_id,
                self.results_event_id,
                &updates,
            )
            .await?;
        }

        if let Some((first, _, _)) = contests.first() {
            if self.contest_ids.is_none() {
                self.contest_ids = Some(
                    get_results_contest_ids(
                        self.hasura_transaction,
                        &first.tenant_id,
                        &first.election_event_id,
                        self.results_event_id,
                    )
                    .await?,
                );
            }
            let ids = self.contest_ids.as_ref().context("contest ids")?;
            let updates = contests
                .iter()
                .map(|(_, key, documents)| {
                    Ok((single_row_id(ids, key, "results_contest")?, *documents))
                })
                .collect::<Result<Vec<_>>>()?;
            update_results_contest_documents_by_id(
                self.hasura_transaction,
                &first.tenant_id,
                &first.election_event_id,
                self.results_event_id,
                &updates,
            )
            .await?;
        }

        insert_results_election_areas_documents(self.hasura_transaction, &election_areas).await?;

        if self.sqlite_transaction.is_none() {
            return Ok(());
        }
        if !area_contests.is_empty() {
            let rowids = self
                .sqlite_area_contest_rowids
                .as_ref()
                .context("area contest rowids")?;
            for (item, _, documents) in &area_contests {
                let Some(ResultsRow::AreaContest {
                    election_id,
                    contest_id,
                    area_id,
                }) = &item.row
                else {
                    return Err(anyhow!("Expected an area contest row"));
                };
                let key = (
                    item.tenant_id.clone(),
                    item.election_event_id.clone(),
                    election_id.clone(),
                    contest_id.clone(),
                    area_id.clone(),
                );
                self.sqlite_writes.area_contests.push((
                    single_row_id(rowids, &key, "results_area_contest")?,
                    DocumentIds::from_documents(documents)?,
                ));
            }
        }
        for (item, _, documents) in &contests {
            if let Some(ResultsRow::Contest {
                election_id,
                contest_id,
            }) = &item.row
            {
                self.sqlite_writes.contests.push(SqliteContestDocuments {
                    tenant_id: item.tenant_id.clone(),
                    election_event_id: item.election_event_id.clone(),
                    election_id: election_id.clone(),
                    contest_id: contest_id.clone(),
                    documents: (*documents).clone(),
                });
            }
        }
        for (item, documents) in &sqlite_election_areas {
            let Some(ResultsRow::ElectionArea {
                election_id,
                area,
                blank_ballots,
                blank_ballots_percent,
            }) = &item.row
            else {
                return Err(anyhow!("Expected an election area row"));
            };
            self.sqlite_writes.election_areas.push(SqliteElectionArea {
                tenant_id: item.tenant_id.clone(),
                election_event_id: item.election_event_id.clone(),
                election_id: election_id.clone(),
                area: area.clone(),
                documents: item
                    .paths
                    .is_some()
                    .then(|| DocumentIds::from_documents(documents))
                    .transpose()?,
                blank_ballots: *blank_ballots,
                blank_ballots_percent: blank_ballots_percent
                    .map(ordered_float::NotNan::new)
                    .transpose()?,
            });
        }
        Ok(())
    }
}

/// Uploads a file to the private bucket, then removes its encrypted copy if
/// it has one.
async fn upload_document(upload: DocumentUpload, bucket: String) -> Result<()> {
    let DocumentUpload {
        key,
        name,
        media_type,
        path,
        encrypted_copy,
    } = upload;
    s3::upload_file_to_s3(
        key,
        false,
        bucket,
        media_type.to_string(),
        path,
        None,
        Some(name.to_string()),
    )
    .await
    .with_context(|| "Failed uploading file to s3")?;
    drop(encrypted_copy);
    Ok(())
}

/// Whether the tally reports policy rendered a report's documents. The
/// policy can leave out the reports of each area; their area-contest rows
/// then keep the null `documents` that save_results wrote.
fn saves_report_documents(policy: &TallyReportsPolicy, report: &ReportDataComputed) -> bool {
    match policy {
        TallyReportsPolicy::ALL => true,
        TallyReportsPolicy::NO_AREA_REPORTS => report.area.is_none(),
    }
}

/// The documents an area's results row records, or None when the tally
/// reports policy rendered no area report: the row is still inserted, with
/// a null `documents`. With every report rendered an area always gets a
/// documents object, even with no file, as before the policy existed.
fn area_document_paths(
    policy: &TallyReportsPolicy,
    area_id: String,
    election_id: String,
    base_path: &PathBuf,
) -> Option<ResultDocumentPaths> {
    match policy {
        TallyReportsPolicy::ALL => Some(get_area_document_paths(area_id, election_id, base_path)),
        TallyReportsPolicy::NO_AREA_REPORTS => None,
    }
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

    mod documents_phase {
        use super::super::*;
        use super::make_test_result;

        fn area(id: &str) -> BasicArea {
            BasicArea {
                id: id.to_string(),
                name: format!("Area {id}"),
            }
        }

        /// Reports of one election: contest reports without area, then
        /// area-contest reports where several contests share areas.
        fn reports(contests: usize, areas: usize) -> Vec<ReportDataComputed> {
            let template = make_test_result("Election", "", "election", "contest", "Contest")
                .reports
                .remove(0);
            let mut reports = vec![];
            for contest in 0..contests {
                let mut report = template.clone();
                report.contest.as_mut().unwrap().id = format!("contest-{contest}");
                report.tenant_id = "tenant".to_string();
                report.election_event_id = "event".to_string();
                reports.push(report.clone());
                for area_index in (contest % 3..areas).step_by(3) {
                    let mut area_report = report.clone();
                    area_report.area = Some(area(&format!("area-{area_index}")));
                    area_report.election_annotations =
                        HashMap::from([("contest".to_string(), contest.to_string())]);
                    reports.push(area_report);
                }
            }
            reports
        }

        #[test]
        fn first_report_by_area_finds_what_a_linear_search_finds() {
            let reports = reports(7, 40);
            let first_reports = first_report_by_area(&reports);
            for area_index in 0..45 {
                let area_id = format!("area-{area_index}");
                let linear = reports.iter().find(|report| {
                    report.area.as_ref().map(|report_area| &report_area.id) == Some(&area_id)
                });
                let mapped = first_reports.get(area_id.as_str()).copied();
                assert_eq!(
                    linear.map(|report| &report.election_annotations),
                    mapped.map(|report| &report.election_annotations),
                    "{area_id}"
                );
                assert_eq!(linear.is_some(), area_index < 40);
            }
        }

        /// 100,000 area-contest reports over 50,000 areas: a linear search
        /// per area reads billions of reports.
        #[test]
        fn first_report_by_area_scales_with_reports() {
            let template = reports(1, 0).remove(0);
            let reports: Vec<ReportDataComputed> = (0..100_000)
                .map(|index| {
                    let mut report = template.clone();
                    report.area = Some(area(&format!("area-{}", index / 2)));
                    report
                })
                .collect();
            let started = std::time::Instant::now();
            let first_reports = first_report_by_area(&reports);
            let elapsed = started.elapsed();
            println!(
                "{} reports, {} areas mapped in {elapsed:?}",
                reports.len(),
                first_reports.len()
            );
            assert_eq!(first_reports.len(), 50_000);
            assert!(elapsed < std::time::Duration::from_secs(10), "{elapsed:?}");
        }

        #[test]
        fn pending_documents_go_to_the_row_save_documents_updated() {
            let reports = reports(1, 3);
            let paths = ResultDocumentPaths::default();
            let contest = PendingResultDocuments::for_report(&reports[0], paths.clone());
            assert!(matches!(
                contest.row,
                Some(ResultsRow::Contest { ref contest_id, .. }) if contest_id == "contest-0"
            ));
            let area_contest = PendingResultDocuments::for_report(&reports[1], paths.clone());
            assert!(matches!(
                area_contest.row,
                Some(ResultsRow::AreaContest { ref area_id, .. }) if area_id == "area-0"
            ));
            assert_eq!(area_contest.tenant_id, "tenant");
            assert_eq!(area_contest.election_event_id, "event");

            let mut without_contest = reports[0].clone();
            without_contest.contest = None;
            assert!(PendingResultDocuments::for_report(&without_contest, paths)
                .row
                .is_none());
        }

        #[test]
        fn document_kinds_have_the_names_and_media_types_generic_save_documents_uses() {
            let paths = ResultDocumentPaths {
                pdf: Some("a.pdf".to_string()),
                json: Some("a.json".to_string()),
                html: Some("a.html".to_string()),
                all_areas_html: Some("b.html".to_string()),
                all_areas_json: Some("b.json".to_string()),
                ..Default::default()
            };
            let kinds: Vec<(&str, &str, &str)> = ResultDocumentKind::ALL
                .iter()
                .map(|kind| {
                    (
                        kind.path(&paths).unwrap().as_str(),
                        kind.name(),
                        kind.media_type(),
                    )
                })
                .collect();
            assert_eq!(
                kinds,
                vec![
                    ("a.pdf", OUTPUT_PDF, MIME_PDF),
                    ("a.json", OUTPUT_JSON, MIME_JSON),
                    ("a.html", OUTPUT_HTML, MIME_HTML),
                    ("b.html", OUTPUT_ALL_AREAS_HTML, MIME_HTML),
                    ("b.json", OUTPUT_ALL_AREAS_JSON, MIME_HTML),
                ]
            );

            let mut documents = ResultDocuments::default();
            for (index, kind) in ResultDocumentKind::ALL.iter().enumerate() {
                kind.set(&mut documents, index.to_string());
            }
            assert_eq!(
                documents,
                ResultDocuments {
                    pdf: Some("0".to_string()),
                    json: Some("1".to_string()),
                    html: Some("2".to_string()),
                    all_areas_html: Some("3".to_string()),
                    all_areas_json: Some("4".to_string()),
                    ..Default::default()
                }
            );
        }

        #[test]
        fn single_row_id_fails_like_the_per_row_updates() {
            let ids = HashMap::from([("one", vec![1]), ("two", vec![1, 2]), ("none", vec![])]);
            assert_eq!(single_row_id(&ids, &"one", "t").unwrap(), 1);
            assert_eq!(
                single_row_id(&ids, &"two", "t").unwrap_err().to_string(),
                "Too many affected rows in table t: 2"
            );
            for missing in ["none", "missing"] {
                assert_eq!(
                    single_row_id(&ids, &missing, "t").unwrap_err().to_string(),
                    "Rows not found in table t"
                );
            }
        }

        #[test]
        fn upload_concurrency_defaults_to_sixteen() {
            assert_eq!(upload_concurrency_from(None), 16);
            assert_eq!(upload_concurrency_from(Some("")), 16);
            assert_eq!(upload_concurrency_from(Some("0")), 16);
            assert_eq!(upload_concurrency_from(Some("many")), 16);
            assert_eq!(upload_concurrency_from(Some(" 4 ")), 4);
        }
    }

    /// Batched writes against the per-row writes they replace, on a real
    /// database. Everything runs in one transaction that is rolled back;
    /// foreign keys are switched off inside it so no event has to exist.
    mod database {
        use super::super::*;
        use crate::postgres::document::insert_document_with_annotations;
        use crate::postgres::results_election_area::insert_results_election_area_documents;
        use crate::services::database::hasura_test_pool;
        use tokio_postgres::types::ToSql;

        const TABLES: [&str; 4] = [
            "document",
            "results_area_contest",
            "results_contest",
            "results_election_area",
        ];

        fn documents(index: usize) -> ResultDocuments {
            ResultDocuments {
                pdf: Some(Uuid::new_v4().to_string()),
                json: Some(format!("json-{index}")),
                ..Default::default()
            }
        }

        async fn rows(
            transaction: &Transaction<'_>,
            query: &str,
            params: &[&(dyn ToSql + Sync)],
        ) -> Vec<String> {
            transaction
                .query(query, params)
                .await
                .unwrap()
                .iter()
                .map(|row| {
                    (0..row.len())
                        .map(|column| format!("{:?}", row.get::<_, Option<String>>(column)))
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .collect()
        }

        #[tokio::test]
        #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
        async fn batched_document_writes_match_the_per_row_writes() {
            let pool = hasura_test_pool();
            let mut client = pool.get().await.unwrap();
            let transaction = client.transaction().await.unwrap();
            for table in TABLES {
                transaction
                    .batch_execute(&format!(
                        "ALTER TABLE sequent_backend.{table} DISABLE TRIGGER ALL;"
                    ))
                    .await
                    .unwrap();
            }

            let tenant = Uuid::new_v4();
            let event = Uuid::new_v4();
            let election = Uuid::new_v4();
            let contests: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
            let areas: Vec<Uuid> = (0..1_200).map(|_| Uuid::new_v4()).collect();
            let per_row_results = Uuid::new_v4();
            let batched_results = Uuid::new_v4();
            let (tenant_id, event_id, election_id) =
                (tenant.to_string(), event.to_string(), election.to_string());
            let (per_row_id, batched_id) =
                (per_row_results.to_string(), batched_results.to_string());

            for results_event in [per_row_results, batched_results] {
                for contest in &contests {
                    transaction
                        .execute(
                            "INSERT INTO sequent_backend.results_contest
                                (tenant_id, election_event_id, election_id, contest_id, results_event_id)
                             VALUES ($1, $2, $3, $4, $5)",
                            &[&tenant, &event, &election, contest, &results_event],
                        )
                        .await
                        .unwrap();
                    for area in &areas {
                        transaction
                            .execute(
                                "INSERT INTO sequent_backend.results_area_contest
                                    (tenant_id, election_event_id, election_id, contest_id, area_id, results_event_id)
                                 VALUES ($1, $2, $3, $4, $5, $6)",
                                &[&tenant, &event, &election, contest, area, &results_event],
                            )
                            .await
                            .unwrap();
                    }
                }
            }

            // Area-contest and contest documents.
            let mut area_contest_documents = vec![];
            for contest in &contests {
                for area in &areas {
                    area_contest_documents.push((
                        *contest,
                        *area,
                        documents(area_contest_documents.len()),
                    ));
                }
            }
            let started = std::time::Instant::now();
            for (contest, area, documents) in &area_contest_documents {
                update_results_area_contest_documents(
                    &transaction,
                    &tenant_id,
                    &per_row_id,
                    &event_id,
                    &election_id,
                    &contest.to_string(),
                    &area.to_string(),
                    documents,
                )
                .await
                .unwrap();
            }
            let per_row_elapsed = started.elapsed();
            let started = std::time::Instant::now();
            let ids =
                get_results_area_contest_ids(&transaction, &tenant_id, &event_id, &batched_id)
                    .await
                    .unwrap();
            let updates: Vec<(Uuid, &ResultDocuments)> = area_contest_documents
                .iter()
                .map(|(contest, area, documents)| {
                    let key = (tenant, event, election, *contest, *area);
                    (
                        single_row_id(&ids, &key, "results_area_contest").unwrap(),
                        documents,
                    )
                })
                .collect();
            update_results_area_contest_documents_by_id(
                &transaction,
                &tenant_id,
                &event_id,
                &batched_id,
                &updates,
            )
            .await
            .unwrap();
            println!(
                "{} area-contest rows: per row {per_row_elapsed:?}, batched {:?}",
                area_contest_documents.len(),
                started.elapsed()
            );

            let contest_documents: Vec<ResultDocuments> =
                (0..contests.len()).map(documents).collect();
            for (contest, documents) in contests.iter().zip(&contest_documents) {
                update_results_contest_documents(
                    &transaction,
                    &tenant_id,
                    &per_row_id,
                    &event_id,
                    &election_id,
                    &contest.to_string(),
                    documents,
                )
                .await
                .unwrap();
            }
            let ids = get_results_contest_ids(&transaction, &tenant_id, &event_id, &batched_id)
                .await
                .unwrap();
            let updates: Vec<(Uuid, &ResultDocuments)> = contests
                .iter()
                .zip(&contest_documents)
                .map(|(contest, documents)| {
                    let key = (tenant, event, election, *contest);
                    (
                        single_row_id(&ids, &key, "results_contest").unwrap(),
                        documents,
                    )
                })
                .collect();
            update_results_contest_documents_by_id(
                &transaction,
                &tenant_id,
                &event_id,
                &batched_id,
                &updates,
            )
            .await
            .unwrap();

            // Area rows.
            let mut batched_areas = vec![];
            for (index, area) in areas.iter().enumerate() {
                let documents = documents(index);
                let blank_ballots = (index % 2 == 0).then_some(index as i64);
                let blank_ballots_percent = (index % 3 == 0).then_some(index as f64 / 7.0);
                insert_results_election_area_documents(
                    &transaction,
                    &tenant_id,
                    &per_row_id,
                    &event_id,
                    &election_id,
                    &area.to_string(),
                    &format!("Area {index}"),
                    &documents,
                    blank_ballots,
                    blank_ballots_percent,
                )
                .await
                .unwrap();
                batched_areas.push(ResultsElectionAreaDocuments {
                    tenant_id: tenant,
                    results_event_id: batched_results,
                    election_event_id: event,
                    election_id: election,
                    area_id: *area,
                    area_name: format!("Area {index}"),
                    documents: Some(documents),
                    blank_ballots,
                    blank_ballots_percent,
                });
            }
            insert_results_election_areas_documents(&transaction, &batched_areas)
                .await
                .unwrap();

            for query in [
                "SELECT election_id::text, contest_id::text, area_id::text, documents::text
                 FROM sequent_backend.results_area_contest WHERE results_event_id = $1
                 ORDER BY contest_id, area_id",
                "SELECT election_id::text, contest_id::text, documents::text
                 FROM sequent_backend.results_contest WHERE results_event_id = $1
                 ORDER BY contest_id",
                "SELECT tenant_id::text, election_event_id::text, election_id::text, area_id::text,
                        name, documents::text, blank_ballots::text, blank_ballots_percent::text
                 FROM sequent_backend.results_election_area WHERE results_event_id = $1
                 ORDER BY area_id",
            ] {
                let per_row = rows(&transaction, query, &[&per_row_results]).await;
                let batched = rows(&transaction, query, &[&batched_results]).await;
                assert!(!per_row.is_empty());
                assert_eq!(per_row, batched, "{query}");
            }

            // An area the tally rendered no report for keeps a SQL NULL
            // documents column, not a JSON object of nulls.
            let unrendered_results = Uuid::new_v4();
            let unrendered_area = Uuid::new_v4();
            insert_results_election_areas_documents(
                &transaction,
                &[ResultsElectionAreaDocuments {
                    tenant_id: tenant,
                    results_event_id: unrendered_results,
                    election_event_id: event,
                    election_id: election,
                    area_id: unrendered_area,
                    area_name: "Unrendered area".to_string(),
                    documents: None,
                    blank_ballots: Some(3),
                    blank_ballots_percent: None,
                }],
            )
            .await
            .unwrap();
            let unrendered = transaction
                .query_one(
                    "SELECT documents IS NULL, name, blank_ballots
                     FROM sequent_backend.results_election_area
                     WHERE results_event_id = $1 AND area_id = $2",
                    &[&unrendered_results, &unrendered_area],
                )
                .await
                .unwrap();
            assert!(unrendered.get::<_, bool>(0));
            assert_eq!(unrendered.get::<_, String>(1), "Unrendered area");
            assert_eq!(unrendered.get::<_, Option<i64>>(2), Some(3));

            // Document rows.
            let per_row_tenant = Uuid::new_v4();
            let batched_tenant = Uuid::new_v4();
            let mut new_documents = vec![];
            for index in 0..1_500 {
                let (name, media_type) =
                    [(OUTPUT_PDF, MIME_PDF), (OUTPUT_JSON, MIME_JSON)][index % 2];
                insert_document_with_annotations(
                    &transaction,
                    &per_row_tenant.to_string(),
                    Some(event_id.clone()),
                    name,
                    media_type,
                    index as i64,
                    false,
                    None,
                    None,
                )
                .await
                .unwrap();
                new_documents.push(NewDocument {
                    id: Uuid::new_v4(),
                    tenant_id: batched_tenant,
                    election_event_id: Some(event),
                    name: name.to_string(),
                    media_type: media_type.to_string(),
                    size: index as i64,
                });
            }
            for chunk in new_documents.chunks(RESULTS_DOCUMENTS_BATCH_ROWS) {
                insert_documents(&transaction, chunk).await.unwrap();
            }
            let query = "SELECT election_event_id::text, name, media_type, size::text,
                                is_public::text, labels::text, annotations::text
                         FROM sequent_backend.document WHERE tenant_id = $1
                         ORDER BY size";
            let per_row = rows(&transaction, query, &[&per_row_tenant]).await;
            let batched = rows(&transaction, query, &[&batched_tenant]).await;
            assert_eq!(per_row.len(), 1_500);
            assert_eq!(per_row, batched);

            transaction.rollback().await.unwrap();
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
            let bytes = fs::read(path).unwrap();
            let reader: Box<dyn Read> = if bytes.starts_with(&[0x1f, 0x8b]) {
                Box::new(flate2::read::GzDecoder::new(bytes.as_slice()))
            } else {
                Box::new(bytes.as_slice())
            };
            let mut archive = tar::Archive::new(reader);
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
            assert_eq!(fs::read(&new_path).unwrap()[..2], [0x1f, 0x8b]);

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

        /// Every file of a folder with its content.
        fn snapshot(folder: &Path) -> BTreeMap<String, Vec<u8>> {
            WalkDir::new(folder)
                .into_iter()
                .map(|entry| entry.unwrap())
                .filter(|entry| entry.file_type().is_file())
                .map(|entry| {
                    (
                        entry
                            .path()
                            .strip_prefix(folder)
                            .unwrap()
                            .display()
                            .to_string(),
                        fs::read(entry.path()).unwrap(),
                    )
                })
                .collect()
        }

        type Uploaded = std::sync::Arc<std::sync::Mutex<Vec<(String, String, Vec<u8>)>>>;

        /// An uploader that keeps the path, key and content of each upload.
        fn recording_uploader(
            uploaded: Uploaded,
        ) -> impl FnMut(String, String) -> std::future::Ready<Result<()>> {
            move |path, key| {
                let content = fs::read(&path).unwrap();
                uploaded.lock().unwrap().push((path, key, content));
                std::future::ready(Ok(()))
            }
        }

        fn job(folder: &Path, password: Option<&str>) -> TallyArchivesJob {
            TallyArchivesJob {
                folder: folder.to_path_buf(),
                rename_map: rename_map(),
                report_secrets_map: HashMap::from([("report-1".to_string(), PASSWORD.to_string())]),
                all_reports: reports(),
                password: password.map(str::to_string),
                original_key: "original-key".to_string(),
                renamed_key: "renamed-key".to_string(),
            }
        }

        /// The archives the background task uploads are those the
        /// sequential code uploaded: the folder archived as it is, then
        /// renamed, each encrypted when the tally's report asks for it. The
        /// folder is left as it was and no archive is left on disk.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn background_archives_are_the_archives_of_the_folder() {
            let folder = tally_folder();
            let before = snapshot(folder.path());
            let (reference_original, _, _) =
                create_archive_from_folder(folder.path(), false).unwrap();
            let (reference_renamed, _, _) = create_renamed_archive(
                folder.path(),
                &rename_map(),
                &HashMap::from([("report-1".to_string(), PASSWORD.to_string())]),
                &reports(),
            )
            .unwrap();
            let (_, expected_original) = read_archive(&reference_original);
            let (_, expected_renamed) = read_archive(&reference_renamed);

            for password in [None, Some(PASSWORD)] {
                let uploaded: Uploaded = Default::default();
                let sizes = build_and_upload_tally_archives(
                    job(folder.path(), password),
                    recording_uploader(uploaded.clone()),
                )
                .await
                .unwrap();

                let uploaded = uploaded.lock().unwrap().clone();
                let keys: Vec<&str> = uploaded.iter().map(|(_, key, _)| key.as_str()).collect();
                assert_eq!(keys, vec!["original-key", "renamed-key"]);
                let scratch = tempfile::tempdir().unwrap();
                let mut contents = vec![];
                for (index, (path, _, content)) in uploaded.iter().enumerate() {
                    assert!(!Path::new(path).exists(), "{path} was left on disk");
                    let archive = scratch.path().join(format!("archive-{index}"));
                    match password {
                        Some(password) => {
                            assert!(path.ends_with(".enc"));
                            let encrypted = scratch.path().join(format!("encrypted-{index}"));
                            fs::write(&encrypted, content).unwrap();
                            decrypt_file_aes_256_cbc(
                                &encrypted.to_string_lossy(),
                                &archive.to_string_lossy(),
                                password,
                            )
                            .unwrap();
                        }
                        None => fs::write(&archive, content).unwrap(),
                    }
                    contents.push(archive);
                }
                assert_eq!(read_archive(&contents[0]).1, expected_original);
                assert_eq!(read_archive(&contents[1]).1, expected_renamed);
                // The recorded sizes are those of the archives before
                // encryption, as before.
                assert_eq!(
                    sizes,
                    TallyArchiveSizes {
                        original: fs::metadata(&contents[0]).unwrap().len(),
                        renamed: fs::metadata(&contents[1]).unwrap().len(),
                    }
                );
                assert_eq!(snapshot(folder.path()), before);
            }
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_failed_archive_upload_fails_and_leaves_no_archive() {
            let folder = tally_folder();
            let attempts: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
            let recorded = attempts.clone();
            let result = build_and_upload_tally_archives(
                job(folder.path(), None),
                move |path: String, _key: String| {
                    recorded.lock().unwrap().push(path);
                    std::future::ready(Err(anyhow!("upload refused")))
                },
            )
            .await;

            assert!(result.is_err());
            let attempts = attempts.lock().unwrap().clone();
            assert_eq!(attempts.len(), 1, "the renamed archive is not built");
            assert!(!Path::new(&attempts[0]).exists());
        }

        /// Result documents are encrypted into copies, so the folder the
        /// archives read doesn't change under them.
        #[test]
        fn a_document_is_encrypted_into_a_copy() {
            let folder = tally_folder();
            let path = folder.path().join(format!(
                "output/velvet-generate-reports/election__{ELECTION}/report.html"
            ));
            let before = snapshot(folder.path());
            let copy = encrypt_file_to_temp(&path.to_string_lossy(), PASSWORD).unwrap();
            assert_eq!(snapshot(folder.path()), before);

            let scratch = tempfile::tempdir().unwrap();
            let decrypted = scratch.path().join("decrypted");
            decrypt_file_aes_256_cbc(
                &copy.to_string_lossy(),
                &decrypted.to_string_lossy(),
                PASSWORD,
            )
            .unwrap();
            assert_eq!(fs::read(&decrypted).unwrap(), fs::read(&path).unwrap());
            let copy_path = copy.to_path_buf();
            drop(copy);
            assert!(!copy_path.exists());
        }
    }

    mod deferred_writes {
        use super::super::*;
        use rusqlite::Connection;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        #[test]
        fn document_ids_hold_the_documents_the_writer_saves() {
            let mut documents = ResultDocuments::default();
            for kind in [ResultDocumentKind::Json, ResultDocumentKind::AllAreasJson] {
                kind.set(&mut documents, Uuid::new_v4().to_string());
            }
            let ids = DocumentIds::from_documents(&documents).unwrap();
            assert_eq!(ids.to_documents(), documents);
            assert_eq!(
                DocumentIds::default().to_documents(),
                ResultDocuments::default()
            );
            assert!(DocumentIds::from_documents(&ResultDocuments {
                pdf: Some("not a uuid".to_string()),
                ..Default::default()
            })
            .is_err());
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn bounded_tasks_run_at_most_the_limit_at_once() {
            let running = Arc::new(AtomicUsize::new(0));
            let most = Arc::new(AtomicUsize::new(0));
            let done = Arc::new(AtomicUsize::new(0));
            let mut tasks = BoundedTasks::new(3);
            for _ in 0..20 {
                let (running, most, done) = (running.clone(), most.clone(), done.clone());
                tasks
                    .spawn(async move {
                        let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(now, Ordering::SeqCst);
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                        running.fetch_sub(1, Ordering::SeqCst);
                        done.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    })
                    .await
                    .unwrap();
                assert!(tasks.tasks.len() <= 3);
            }
            tasks.join_all().await.unwrap();
            assert_eq!(done.load(Ordering::SeqCst), 20);
            assert!(most.load(Ordering::SeqCst) <= 3);
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn a_failed_task_fails_the_bounded_tasks() {
            let mut tasks = BoundedTasks::new(2);
            tasks.spawn(async { Ok(()) }).await.unwrap();
            tasks
                .spawn(async { Err(anyhow!("upload refused")) })
                .await
                .unwrap();
            let mut failed = false;
            for _ in 0..5 {
                failed |= tasks.spawn(async { Ok(()) }).await.is_err();
            }
            failed |= tasks.join_all().await.is_err();
            assert!(failed);

            let mut panicking = BoundedTasks::new(2);
            panicking
                .spawn(async { panic!("task panicked") })
                .await
                .unwrap();
            assert!(panicking.join_all().await.is_err());
        }

        const TENANT: &str = "tenant";
        const EVENT: &str = "event";
        const RESULTS: &str = "results";

        fn database(area_contests: usize, contests: usize, elections: usize) -> Connection {
            let connection = Connection::open_in_memory().unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE results_area_contest (
                        tenant_id TEXT, election_event_id TEXT, election_id TEXT,
                        contest_id TEXT, area_id TEXT, results_event_id TEXT, documents TEXT);
                     CREATE TABLE results_contest (
                        tenant_id TEXT, election_event_id TEXT, election_id TEXT,
                        contest_id TEXT, results_event_id TEXT, documents TEXT);
                     CREATE TABLE results_election (
                        tenant_id TEXT, election_event_id TEXT, election_id TEXT,
                        results_event_id TEXT, documents TEXT, annotations TEXT);",
                )
                .unwrap();
            for index in 0..area_contests {
                connection
                    .execute(
                        "INSERT INTO results_area_contest VALUES (?1, ?2, 'election', ?3, ?4, ?5, NULL)",
                        rusqlite::params![
                            TENANT,
                            EVENT,
                            format!("contest-{}", index % 7),
                            format!("area-{index}"),
                            RESULTS
                        ],
                    )
                    .unwrap();
            }
            for index in 0..contests {
                connection
                    .execute(
                        "INSERT INTO results_contest VALUES (?1, ?2, 'election', ?3, ?4, NULL)",
                        rusqlite::params![TENANT, EVENT, format!("contest-{index}"), RESULTS],
                    )
                    .unwrap();
            }
            for index in 0..elections {
                connection
                    .execute(
                        "INSERT INTO results_election VALUES (?1, ?2, ?3, ?4, NULL, NULL)",
                        rusqlite::params![TENANT, EVENT, format!("election-{index}"), RESULTS],
                    )
                    .unwrap();
            }
            connection
        }

        fn documents(index: usize) -> ResultDocuments {
            let mut documents = ResultDocuments::default();
            ResultDocumentKind::Json.set(&mut documents, Uuid::new_v4().to_string());
            if index % 2 == 0 {
                ResultDocumentKind::Html.set(&mut documents, Uuid::new_v4().to_string());
            }
            documents
        }

        fn dump(connection: &Connection) -> Vec<String> {
            let mut rows = vec![];
            for query in [
                "SELECT rowid, contest_id, area_id, documents FROM results_area_contest ORDER BY rowid",
                "SELECT contest_id, documents FROM results_contest ORDER BY contest_id",
                "SELECT election_id, documents, annotations FROM results_election ORDER BY election_id",
                "SELECT tenant_id, election_event_id, election_id, area_id, results_event_id,
                        documents, name, blank_ballots, blank_ballots_percent
                 FROM results_election_area ORDER BY area_id",
            ] {
                let mut statement = connection.prepare(query).unwrap();
                let columns = statement.column_count();
                let found = statement
                    .query_map([], |row| {
                        Ok((0..columns)
                            .map(|column| {
                                format!("{:?}", row.get::<_, rusqlite::types::Value>(column).unwrap())
                            })
                            .collect::<Vec<_>>()
                            .join("|"))
                    })
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap();
                rows.extend(found);
            }
            rows
        }

        /// The SQLite writes kept until the archives are built leave the
        /// database as the writes the writer did at once did.
        #[tokio::test]
        async fn kept_sqlite_writes_write_what_the_direct_writes_wrote() {
            let area_contests = SQLITE_DOCUMENTS_CHUNK_ROWS + 1_234;
            let (contests, elections, areas) = (9, 2, 2 * SQLITE_DOCUMENTS_CHUNK_ROWS / 3 + 5);
            let area_contest_documents: Vec<ResultDocuments> =
                (0..area_contests).map(documents).collect();
            let contest_documents: Vec<ResultDocuments> = (0..contests).map(documents).collect();
            let election_documents: Vec<ResultDocuments> = (0..elections).map(documents).collect();
            let area_documents: Vec<Option<ResultDocuments>> = (0..areas)
                .map(|index| (index % 5 != 0).then(|| documents(index)))
                .collect();
            let area = |index: usize| BasicArea {
                id: format!("area-{index:06}"),
                name: format!("Area {index}"),
            };
            let blank_ballots = |index: usize| (index % 3 == 0).then_some(index as i64);
            let blank_ballots_percent = |index: usize| {
                (index % 4 == 0).then(|| ordered_float::NotNan::new(index as f64 / 9.0).unwrap())
            };

            let mut direct = database(area_contests, contests, elections);
            {
                let transaction = direct.transaction().unwrap();
                let rowids = get_results_area_contest_rowids_sqlite(&transaction, RESULTS).unwrap();
                let mut sorted: Vec<i64> = rowids.values().flatten().copied().collect();
                sorted.sort();
                let updates: Vec<(i64, &ResultDocuments)> =
                    sorted.into_iter().zip(&area_contest_documents).collect();
                update_results_area_contest_documents_by_rowid_sqlite(&transaction, &updates)
                    .unwrap();
                for (index, documents) in contest_documents.iter().enumerate() {
                    update_results_contest_documents_sqlite(
                        &transaction,
                        TENANT,
                        RESULTS,
                        EVENT,
                        "election",
                        &format!("contest-{index}"),
                        documents,
                    )
                    .await
                    .unwrap();
                }
                let areas_of: Vec<BasicArea> = (0..areas).map(area).collect();
                let rows: Vec<ResultsElectionAreaSqliteRow> = (0..areas)
                    .map(|index| ResultsElectionAreaSqliteRow {
                        tenant_id: TENANT,
                        results_event_id: RESULTS,
                        election_event_id: EVENT,
                        election_id: "election",
                        area_id: &areas_of[index].id,
                        area_name: &areas_of[index].name,
                        documents: area_documents[index].as_ref(),
                        blank_ballots: blank_ballots(index),
                        blank_ballots_percent: blank_ballots_percent(index),
                    })
                    .collect();
                for chunk in rows.chunks(RESULT_DOCUMENTS_FLUSH_ROWS) {
                    create_results_election_areas_sqlite(&transaction, chunk).unwrap();
                }
                for (index, documents) in election_documents.iter().enumerate() {
                    update_results_election_documents_sqlite(
                        &transaction,
                        TENANT,
                        RESULTS,
                        EVENT,
                        &format!("election-{index}"),
                        documents,
                        &format!("hash-{index}"),
                    )
                    .await
                    .unwrap();
                }
                transaction.commit().unwrap();
            }

            let mut kept = database(area_contests, contests, elections);
            {
                let transaction = kept.transaction().unwrap();
                let rowids = get_results_area_contest_rowids_sqlite(&transaction, RESULTS).unwrap();
                let mut sorted: Vec<i64> = rowids.values().flatten().copied().collect();
                sorted.sort();
                let writes = SqliteDocumentWrites {
                    area_contests: sorted
                        .into_iter()
                        .zip(&area_contest_documents)
                        .map(|(rowid, documents)| {
                            (rowid, DocumentIds::from_documents(documents).unwrap())
                        })
                        .collect(),
                    contests: contest_documents
                        .iter()
                        .enumerate()
                        .map(|(index, documents)| SqliteContestDocuments {
                            tenant_id: TENANT.to_string(),
                            election_event_id: EVENT.to_string(),
                            election_id: "election".to_string(),
                            contest_id: format!("contest-{index}"),
                            documents: documents.clone(),
                        })
                        .collect(),
                    election_areas: (0..areas)
                        .map(|index| SqliteElectionArea {
                            tenant_id: TENANT.to_string(),
                            election_event_id: EVENT.to_string(),
                            election_id: "election".to_string(),
                            area: area(index),
                            documents: area_documents[index]
                                .as_ref()
                                .map(|documents| DocumentIds::from_documents(documents).unwrap()),
                            blank_ballots: blank_ballots(index),
                            blank_ballots_percent: blank_ballots_percent(index),
                        })
                        .collect(),
                    elections: election_documents
                        .iter()
                        .enumerate()
                        .map(|(index, documents)| SqliteElectionDocuments {
                            tenant_id: TENANT.to_string(),
                            election_event_id: EVENT.to_string(),
                            election_id: format!("election-{index}"),
                            documents: documents.clone(),
                            json_hash: format!("hash-{index}"),
                        })
                        .collect(),
                };
                writes.write(&transaction, RESULTS).await.unwrap();
                transaction.commit().unwrap();
            }

            let (direct, kept) = (dump(&direct), dump(&kept));
            assert_eq!(direct.len(), area_contests + contests + elections + areas);
            assert_eq!(direct, kept);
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

#[cfg(test)]
mod rendered_documents_tests {
    use super::*;
    use sequent_core::ballot::Contest;

    fn area_contest_report(election_id: &str, contest_id: &str) -> ReportDataComputed {
        ReportDataComputed {
            election_name: String::new(),
            election_alias: String::new(),
            election_id: election_id.to_string(),
            election_event_id: String::new(),
            tenant_id: String::new(),
            contest: Some(Contest {
                id: contest_id.to_string(),
                election_id: election_id.to_string(),
                ..Default::default()
            }),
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
        }
    }

    fn area_report(area_id: &str) -> ReportDataComputed {
        let mut report = area_contest_report("election", "contest");
        report.area = Some(BasicArea {
            id: area_id.to_string(),
            name: area_id.to_string(),
        });
        report
    }

    #[test]
    fn every_report_is_saved_when_every_report_is_rendered() {
        let policy = TallyReportsPolicy::ALL;
        assert!(saves_report_documents(
            &policy,
            &area_contest_report("election", "contest")
        ));
        assert!(saves_report_documents(&policy, &area_report("area")));
    }

    #[test]
    fn only_reports_without_an_area_are_saved_without_area_reports() {
        let policy = TallyReportsPolicy::NO_AREA_REPORTS;
        assert!(saves_report_documents(
            &policy,
            &area_contest_report("election", "contest")
        ));
        assert!(!saves_report_documents(&policy, &area_report("area")));
    }

    /// With every report rendered an area row records a documents object
    /// even when the area has no file, as before the policy existed.
    #[test]
    fn an_area_without_files_keeps_its_documents_object_when_every_report_is_rendered() {
        let base = tempfile::tempdir().unwrap();
        let paths = area_document_paths(
            &TallyReportsPolicy::ALL,
            "area".to_string(),
            "election".to_string(),
            &base.path().into(),
        );
        assert_eq!(paths, Some(ResultDocumentPaths::default()));
        let pending = PendingResultDocuments {
            tenant_id: String::new(),
            election_event_id: String::new(),
            row: None,
            paths,
        };
        assert!(ResultDocumentKind::ALL
            .iter()
            .all(|kind| pending.path(*kind).is_none()));
    }

    /// Without area reports the area row gets no documents (SQL NULL),
    /// whatever files the folder holds.
    #[test]
    fn an_area_has_no_documents_without_area_reports() {
        let base = tempfile::tempdir().unwrap();
        let folder = base
            .path()
            .join("output/velvet-generate-reports/election__election/area__area");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(OUTPUT_JSON), "{}").unwrap();

        let rendered = area_document_paths(
            &TallyReportsPolicy::ALL,
            "area".to_string(),
            "election".to_string(),
            &base.path().into(),
        );
        assert!(rendered.unwrap().json.is_some());
        let left_out = area_document_paths(
            &TallyReportsPolicy::NO_AREA_REPORTS,
            "area".to_string(),
            "election".to_string(),
            &base.path().into(),
        );
        assert_eq!(left_out, None);
    }
}
