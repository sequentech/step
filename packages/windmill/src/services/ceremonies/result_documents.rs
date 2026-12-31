// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Stores the documents of a tally's results: the reports of each election,
//! contest and area, and the archives of the tally's folder.

use super::document_uploads::{
    AbortOnDrop, DocumentSink, DocumentUpload, DocumentUploader, S3DocumentSink, UploadLimits,
    UploadTotals,
};
use super::encrypter::{get_file_report_type, report_encryption_password, TallyFileEncryption};
use super::renamer::{resolve_display_name, take_first_n_chars, FOLDER_MAX_CHARS};
use super::tally_archives::{
    build_and_upload_tally_archives, TallyArchivesJob, UploadedTallyArchives,
    TALLY_ARCHIVE_MEDIA_TYPE, TALLY_ARCHIVE_NAME,
};
use crate::domain::tally_ceremony::{EXECUTER_USERNAME_ANNOTATION, EXECUTER_USER_ID_ANNOTATION};
use crate::postgres::document::{insert_documents, NewDocument};
use crate::postgres::keys_ceremony::get_keys_ceremony_by_id;
use crate::postgres::reports::{get_reports_by_election_event_id, ReportType};
use crate::postgres::results_area_contest::{
    get_results_area_contest_ids, update_results_area_contest_documents_by_id, AreaContestKey,
    RESULTS_DOCUMENTS_BATCH_ROWS,
};
use crate::postgres::results_contest::{
    get_results_contest_ids, update_results_contest_documents_by_id, ContestKey,
};
use crate::postgres::results_election::update_results_election_documents;
use crate::postgres::results_election_area::{
    insert_results_election_areas_documents, ResultsElectionAreaDocuments,
};
use crate::postgres::results_event::update_results_event_documents;
use crate::postgres::signing::get_signing_rule;
use crate::postgres::tally_session::get_tally_session_by_id;
use crate::services::reports::generation::{
    folder_annotations, log_sealed_manifests, seal_tally_outputs, ReportRequester,
};
use crate::services::signing::actions::reports::{
    hold_tally_report, ChromiumReportRenderer, ReportRenderer, TallyReport, TallyRequester,
};
use crate::services::signing::guard::effective_rule;
use crate::services::signing::operational_policy::{
    direct_hsm_approval_build, verified_automated_zero_report,
};
use crate::services::signing::pdf::{tally_signing_action, RevisionStore, S3RevisionStore};
use crate::tasks::render_document_pdf::tally_pdf_options;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Transaction;
use ordered_float::NotNan;
use rusqlite::Transaction as SqliteTransaction;
use sequent_core::ballot::{Contest, TallyReportsPolicy};
use sequent_core::services::s3;
use sequent_core::services::translations::Name;
use sequent_core::services::uuid_validation::parse_uuid_v4;
use sequent_core::signing::SigningAction;
use sequent_core::sqlite::results_area_contest::{
    get_results_area_contest_rowids_sqlite, update_results_area_contest_documents_by_rowid_sqlite,
};
use sequent_core::sqlite::results_contest::update_results_contest_documents_sqlite;
use sequent_core::sqlite::results_election::update_results_election_documents_sqlite;
use sequent_core::sqlite::results_election_area::{
    create_results_election_areas_sqlite, ResultsElectionAreaSqliteRow,
};
use sequent_core::sqlite::results_event::update_results_event_documents_sqlite;
use sequent_core::types::ceremonies::{CeremoniesPolicy, KeysCeremonyExecutionStatus, TallyType};
use sequent_core::types::hasura::core::{Area, DocumentAnnotations};
use sequent_core::types::results::ResultDocuments;
use sequent_core::types::templates::PrintToPdfOptionsLocal;
use std::{
    cmp,
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use tracing::{info, instrument};
use uuid::Uuid;
use velvet::pipes::generate_reports::{
    ElectionReportDataComputed, ElectionResults, ReportDataComputed, OUTPUT_ALL_AREAS_HTML,
    OUTPUT_ALL_AREAS_JSON, OUTPUT_HTML, OUTPUT_JSON, OUTPUT_PDF,
};
use velvet::pipes::pipe_inputs::{
    InputAreaConfig, PREFIX_ALL_AREAS, PREFIX_AREA, PREFIX_CONTEST, PREFIX_ELECTION,
};
use velvet::pipes::report_manifest::{read_folder_manifest, SealedManifests};
use voting_crypto::hash::hash_b64;

pub const MIME_PDF: &str = "application/pdf";
pub const MIME_JSON: &str = "application/json";
pub const MIME_HTML: &str = "text/html";

/// Results rows whose documents are written to the databases together.
const SAVE_BATCH_ROWS: usize = 500;

/// A file of a report that is stored as a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResultDocumentKind {
    Pdf,
    Json,
    Html,
    AllAreasHtml,
    AllAreasJson,
}

impl ResultDocumentKind {
    /// Those of an election's report.
    const ALL: [Self; 5] = [
        Self::Pdf,
        Self::Json,
        Self::Html,
        Self::AllAreasHtml,
        Self::AllAreasJson,
    ];
    /// Those of a contest's report, or an area's.
    const REPORT: [Self; 3] = [Self::Pdf, Self::Json, Self::Html];

    fn name(self) -> &'static str {
        match self {
            Self::Pdf => OUTPUT_PDF,
            Self::Json => OUTPUT_JSON,
            Self::Html => OUTPUT_HTML,
            Self::AllAreasHtml => OUTPUT_ALL_AREAS_HTML,
            Self::AllAreasJson => OUTPUT_ALL_AREAS_JSON,
        }
    }

    fn media_type(self) -> &'static str {
        match self {
            Self::Pdf => MIME_PDF,
            Self::Json => MIME_JSON,
            Self::Html | Self::AllAreasHtml | Self::AllAreasJson => MIME_HTML,
        }
    }

    /// Where the file is in the folder of its report.
    fn path(self, report_folder: &Path) -> PathBuf {
        match self {
            Self::Pdf | Self::Json | Self::Html => report_folder.join(self.name()),
            Self::AllAreasHtml | Self::AllAreasJson => {
                report_folder.join(PREFIX_ALL_AREAS).join(self.name())
            }
        }
    }
}

/// The ids of a report's documents, by kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DocumentIds([Option<Uuid>; ResultDocumentKind::ALL.len()]);

impl DocumentIds {
    fn set(&mut self, kind: ResultDocumentKind, id: Uuid) {
        self.0[kind as usize] = Some(id);
    }

    fn to_documents(self) -> ResultDocuments {
        let id = |kind: ResultDocumentKind| self.0[kind as usize].map(|id| id.to_string());
        ResultDocuments {
            json: id(ResultDocumentKind::Json),
            pdf: id(ResultDocumentKind::Pdf),
            html: id(ResultDocumentKind::Html),
            tar_gz: None,
            tar_gz_original: None,
            tar_gz_pdfs: None,
            all_areas_html: id(ResultDocumentKind::AllAreasHtml),
            all_areas_json: id(ResultDocumentKind::AllAreasJson),
        }
    }
}

/// A row of the results tables that lists the documents of its report.
#[derive(Debug, Clone)]
enum ResultsRow<'a> {
    Election {
        election_id: Uuid,
        json_hash: String,
    },
    Contest {
        election_id: Uuid,
        contest_id: Uuid,
    },
    AreaContest {
        election_id: Uuid,
        contest_id: Uuid,
        area_id: Uuid,
    },
    ElectionArea {
        election_id: Uuid,
        area_id: Uuid,
        area_name: &'a str,
        blank_ballots: Option<i32>,
        blank_ballots_percent: Option<f64>,
    },
}

/// A results row and its documents, or `None` when the tally renders no
/// report for it.
type RowDocuments<'a> = (ResultsRow<'a>, Option<DocumentIds>);

fn documents_of(rows: &[RowDocuments<'_>]) -> Vec<ResultDocuments> {
    rows.iter()
        .map(|(_, ids)| ids.unwrap_or_default().to_documents())
        .collect()
}

/// The blank ballots of each area of an election, stored with the area's
/// documents.
#[derive(Debug, Default)]
pub struct AreaBlankBallots(HashMap<(Uuid, Uuid), Option<BlankBallots>>);

#[derive(Debug, Clone, Copy)]
struct BlankBallots {
    count: u64,
    total_votes: u64,
}

impl AreaBlankBallots {
    /// Adds the areas of `reports`, some of the reports of an election that
    /// counts blank ballots, in report order. The first report of each area
    /// counts, whichever its contest is: a MULTIPLE_CONTESTS election's
    /// contests can have non-identical area coverage.
    pub fn add_reports(&mut self, election_id: Uuid, reports: &[ReportDataComputed]) -> Result<()> {
        for report in reports {
            let Some(area) = &report.area else {
                continue;
            };
            let area_id = Uuid::parse_str(&area.id).context("Invalid area id")?;
            self.0.entry((election_id, area_id)).or_insert_with(|| {
                let result = report.contest_result.as_ref()?;
                let metrics = result.extended_metrics.as_ref()?;
                Some(BlankBallots {
                    count: metrics.total_blank_ballots,
                    total_votes: result.total_votes,
                })
            });
        }
        Ok(())
    }

    /// An area's blank ballots and their share of its votes, as the results
    /// tables store them.
    fn of_area(&self, election_id: Uuid, area_id: Uuid) -> Result<(Option<i32>, Option<f64>)> {
        let Some(Some(blank_ballots)) = self.0.get(&(election_id, area_id)) else {
            return Ok((None, None));
        };
        let BlankBallots { count, total_votes } = *blank_ballots;
        // The results tables store this count as a 32-bit integer.
        let stored_count = i32::try_from(count).map_err(|_| {
            anyhow!("Area {area_id}: blank ballots ({count}) does not fit the results tables")
        })?;
        // Percentage over total votes cast, not census: a blank ballot
        // is a valid cast ballot, matching results.rs/generate_db.rs.
        let percent = (count as f64) / (cmp::max(total_votes, 1) as f64);
        Ok((Some(stored_count), Some(percent)))
    }
}

/// The names that the folders of an election's reports get in the renamed
/// archive.
struct ReportNames<'a> {
    election_id: String,
    election_name: &'a str,
    election_alias: &'a str,
    contests: Vec<&'a Contest>,
}

impl<'a> ReportNames<'a> {
    fn of(election: &ElectionResults<'a>) -> Self {
        let config = election.election();
        ReportNames {
            election_id: config.id.to_string(),
            election_name: &config.name,
            election_alias: &config.alias,
            contests: election
                .contests()
                .map(|contest| &contest.contest)
                .collect(),
        }
    }
}

fn generate_ids_map(
    elections: &[ReportNames<'_>],
    areas: &[Area],
    default_language: &str,
) -> HashMap<String, String> {
    let mut rename_map: HashMap<String, String> = HashMap::new();

    const UUID_LEN: usize = 36;
    // Account for each folder prefix so that prefix + name + __ + uuid <= FOLDER_MAX_CHARS
    const MAX_ELECTION_NAME_LEN: usize = FOLDER_MAX_CHARS - UUID_LEN - 2 - PREFIX_ELECTION.len();
    const MAX_CONTEST_NAME_LEN: usize = FOLDER_MAX_CHARS - UUID_LEN - 2 - PREFIX_CONTEST.len();

    for election in elections {
        let election_display_name =
            resolve_display_name(election.election_name, election.election_alias);
        rename_map.insert(
            election.election_id.clone(),
            format!(
                "{}__{}",
                take_first_n_chars(&election_display_name, MAX_ELECTION_NAME_LEN),
                election.election_id
            ),
        );

        for contest in &election.contests {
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

    rename_map
}

/// A tally whose results are being saved.
pub struct TallyResults<'a> {
    pub hasura_transaction: &'a Transaction<'a>,
    /// The transaction of the tally's SQLite database, which is in `folder`.
    pub sqlite_transaction: Option<&'a SqliteTransaction<'a>>,
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    pub tally_session_id: &'a str,
    pub results_event_id: &'a str,
    pub tally_type: TallyType,
    pub reports_policy: TallyReportsPolicy,
    pub folder: &'a Path,
    pub elections: &'a [ElectionResults<'a>],
}

/// A tally whose reports that need signatures are held, and whose archives
/// are being built and uploaded. Dropping it stops them.
pub struct StartedResultDocuments<'a> {
    tally: TallyResults<'a>,
    sink: Arc<dyn DocumentSink>,
    /// The password that the reports are encrypted with, if any.
    password: Option<Arc<str>>,
    /// The hash manifests that the archive of the folder as it is holds.
    sealed: Vec<SealedManifests>,
    archives: AbortOnDrop<Result<UploadedTallyArchives>>,
    original_archive_id: Uuid,
    renamed_archive_id: Uuid,
}

/// Holds the reports that need signatures, and then starts the tally's
/// archives: they only read its folder, so they are built while the results
/// tables are written.
#[instrument(err, skip_all)]
pub async fn start_result_documents<'a>(
    tally: TallyResults<'a>,
    areas: &[Area],
    default_language: &str,
    execution_complete: bool,
) -> Result<StartedResultDocuments<'a>> {
    let report_type = get_file_report_type(&tally.tally_type.to_string())?
        .context("Error getting file report type")?;
    // Reports that need signatures are held before anything is stored or
    // archived.
    hold_reports_to_sign(&tally, &report_type, execution_complete).await?;

    let names: Vec<ReportNames<'_>> = tally.elections.iter().map(ReportNames::of).collect();
    let election_ids: Vec<String> = names
        .iter()
        .map(|election| election.election_id.clone())
        .collect();
    let all_reports = get_reports_by_election_event_id(
        tally.hasura_transaction,
        tally.tenant_id,
        tally.election_event_id,
    )
    .await
    .context("Error getting reports")?;
    let password = async |election_ids: Option<&[String]>| -> Result<Option<Arc<str>>> {
        let password = report_encryption_password(
            tally.hasura_transaction,
            tally.tenant_id,
            tally.election_event_id,
            election_ids,
            &report_type,
            &all_reports,
        )
        .await?;
        Ok(password.map(Arc::from))
    };
    let reports_password = password(None).await?;
    let archives_password = password(Some(&election_ids)).await?;
    let file_encryption = TallyFileEncryption::read(
        tally.hasura_transaction,
        tally.tenant_id,
        tally.election_event_id,
        &election_ids,
        &all_reports,
    )
    .await?;

    // The hash manifests list what is archived: a report held for its
    // signatures is not.
    let folder = tally.folder.to_path_buf();
    let sealed = tokio::task::spawn_blocking(move || seal_tally_outputs(&folder)).await??;

    let sink: Arc<dyn DocumentSink> = Arc::new(S3DocumentSink::new()?);
    let original_archive_id = Uuid::new_v4();
    let renamed_archive_id = Uuid::new_v4();
    let archives = AbortOnDrop::new(tokio::spawn(build_and_upload_tally_archives(
        TallyArchivesJob {
            folder: tally.folder.to_path_buf(),
            names: generate_ids_map(&names, areas, default_language),
            file_encryption,
            password: archives_password,
            original_key: document_key(&tally, original_archive_id, TALLY_ARCHIVE_NAME),
            renamed_key: document_key(&tally, renamed_archive_id, TALLY_ARCHIVE_NAME),
        },
        Arc::clone(&sink),
    )));
    Ok(StartedResultDocuments {
        tally,
        sink,
        password: reports_password,
        sealed,
        archives,
        original_archive_id,
        renamed_archive_id,
    })
}

fn document_key(tally: &TallyResults<'_>, document_id: Uuid, name: &str) -> String {
    s3::get_document_key(
        tally.tenant_id,
        Some(tally.election_event_id),
        &document_id.to_string(),
        name,
    )
}

impl StartedResultDocuments<'_> {
    /// Uploads the tally's reports and writes their documents to its results
    /// rows, which must have been inserted, and then the archives'.
    #[instrument(err, skip_all)]
    pub async fn save(self, blank_ballots: &AreaBlankBallots) -> Result<()> {
        let StartedResultDocuments {
            tally,
            sink,
            password,
            sealed,
            archives,
            original_archive_id,
            renamed_archive_id,
        } = self;
        let started = Instant::now();
        let log_sealed = async |sealed: &[SealedManifests]| {
            log_sealed_manifests(
                tally.hasura_transaction,
                tally.tenant_id,
                tally.election_event_id,
                sealed,
                &ReportRequester::default(),
            )
            .await
        };
        log_sealed(&sealed).await?;

        let limits = UploadLimits::from_env();
        let uploader = DocumentUploader::start(sink, limits);
        let mut writer = DocumentsWriter::new(&tally, password, uploader).await?;
        for election in tally.elections {
            writer
                .save_election(election, blank_ballots)
                .await
                .with_context(|| {
                    format!(
                        "Error saving the documents of election {}",
                        election.election().id
                    )
                })?;
        }
        let (rows, uploaded) = writer.finish().await?;

        // The renamed folders and the encrypted files are another delivery,
        // with hash manifests of its own.
        let archives = archives.join().await??;
        log_sealed(&archives.renamed_manifests).await?;
        let archive_documents = save_archive_documents(
            &tally,
            (original_archive_id, archives.original_size),
            (renamed_archive_id, archives.renamed_size),
        )
        .await?;

        // The archives hold the SQLite database: it is only written once they
        // are built.
        if let Some(sqlite_transaction) = tally.sqlite_transaction {
            save_documents_to_sqlite(
                sqlite_transaction,
                tally.tenant_id,
                tally.results_event_id,
                tally.election_event_id,
                &rows,
                &archive_documents,
            )
            .await?;
        }
        info!(
            "Result documents saved in {:?}: {} reports' files ({} bytes), at most {} uploaded at \
             the same time",
            started.elapsed(),
            uploaded.documents,
            uploaded.bytes,
            limits.concurrency,
        );
        Ok(())
    }
}

/// Writes the documents of results rows, a batch of rows at a time, while
/// their files are uploaded.
struct DocumentsWriter<'a> {
    tally: &'a TallyResults<'a>,
    tenant_id: Uuid,
    election_event_id: Uuid,
    results_event_id: Uuid,
    password: Option<Arc<str>>,
    uploader: DocumentUploader,
    contest_ids: HashMap<ContestKey, Vec<Uuid>>,
    area_contest_ids: HashMap<AreaContestKey, Vec<Uuid>>,
    /// The batch: rows that aren't written yet, and their document rows.
    rows: Vec<RowDocuments<'a>>,
    documents: Vec<NewDocument>,
    written: Vec<RowDocuments<'a>>,
}

impl<'a> DocumentsWriter<'a> {
    async fn new(
        tally: &'a TallyResults<'a>,
        password: Option<Arc<str>>,
        uploader: DocumentUploader,
    ) -> Result<Self> {
        let (tx, tenant_id, election_event_id, results_event_id) = (
            tally.hasura_transaction,
            tally.tenant_id,
            tally.election_event_id,
            tally.results_event_id,
        );
        Ok(DocumentsWriter {
            tally,
            tenant_id: parse_uuid_v4(tenant_id)?,
            election_event_id: parse_uuid_v4(election_event_id)?,
            results_event_id: parse_uuid_v4(results_event_id)?,
            password,
            uploader,
            contest_ids: get_results_contest_ids(
                tx,
                tenant_id,
                election_event_id,
                results_event_id,
            )
            .await?,
            area_contest_ids: match tally.reports_policy {
                TallyReportsPolicy::ALL => {
                    get_results_area_contest_ids(tx, tenant_id, election_event_id, results_event_id)
                        .await?
                }
                TallyReportsPolicy::NO_AREA_REPORTS => HashMap::new(),
            },
            rows: Vec::with_capacity(SAVE_BATCH_ROWS),
            documents: vec![],
            written: vec![],
        })
    }

    async fn save_election(
        &mut self,
        election: &ElectionResults<'a>,
        blank_ballots: &AreaBlankBallots,
    ) -> Result<()> {
        let election_id = election.election().id;
        let folder =
            reports_folder(self.tally.folder).join(format!("{PREFIX_ELECTION}{election_id}"));
        let json_hash = election_json_hash(&folder)?;
        self.add_report(
            ResultsRow::Election {
                election_id,
                json_hash,
            },
            &folder,
            &ResultDocumentKind::ALL,
        )
        .await?;

        let mut areas: BTreeMap<Uuid, &'a InputAreaConfig> = BTreeMap::new();
        for contest in election.contests() {
            let contest_id = contest.id;
            let folder = folder.join(format!("{PREFIX_CONTEST}{contest_id}"));
            self.add_report(
                ResultsRow::Contest {
                    election_id,
                    contest_id,
                },
                &folder,
                &ResultDocumentKind::REPORT,
            )
            .await?;
            for area in &contest.area_list {
                let area_id = area.id;
                areas.insert(area_id, area);
                match self.tally.reports_policy {
                    TallyReportsPolicy::ALL => {
                        self.add_report(
                            ResultsRow::AreaContest {
                                election_id,
                                contest_id,
                                area_id,
                            },
                            &folder.join(format!("{PREFIX_AREA}{area_id}")),
                            &ResultDocumentKind::REPORT,
                        )
                        .await?
                    }
                    TallyReportsPolicy::NO_AREA_REPORTS => {}
                }
            }
        }

        for (area_id, area) in areas {
            let (blank_ballots, blank_ballots_percent) =
                blank_ballots.of_area(election_id, area_id)?;
            let row = ResultsRow::ElectionArea {
                election_id,
                area_id,
                area_name: &area.area.name,
                blank_ballots,
                blank_ballots_percent,
            };
            match self.tally.reports_policy {
                TallyReportsPolicy::ALL => {
                    let folder = folder.join(format!("{PREFIX_AREA}{area_id}"));
                    self.add_report(row, &folder, &ResultDocumentKind::REPORT)
                        .await?
                }
                TallyReportsPolicy::NO_AREA_REPORTS => self.add_row(row, None).await?,
            }
        }
        Ok(())
    }

    /// Adds a row with the documents of the report in `folder`: those of
    /// `kinds` that the tally rendered.
    async fn add_report(
        &mut self,
        row: ResultsRow<'a>,
        folder: &Path,
        kinds: &[ResultDocumentKind],
    ) -> Result<()> {
        let mut ids = DocumentIds::default();
        for kind in kinds {
            let path = kind.path(folder);
            if path.is_file() {
                ids.set(*kind, self.add_document(*kind, &path).await?);
            }
        }
        self.add_row(row, Some(ids)).await
    }

    async fn add_document(&mut self, kind: ResultDocumentKind, path: &Path) -> Result<Uuid> {
        let id = Uuid::new_v4();
        let upload = DocumentUpload::new(
            document_key(self.tally, id, kind.name()),
            kind.name(),
            kind.media_type(),
            &path.to_string_lossy(),
            self.password.clone(),
        )?;
        // A file stored as the tally wrote it says which hash manifest
        // lists it: a PDF rendered from it later is stamped with the same.
        let annotations = match self.password {
            Some(_) => DocumentAnnotations::default(),
            None => folder_annotations(path)?,
        };
        self.documents.push(NewDocument {
            id,
            tenant_id: self.tenant_id,
            election_event_id: Some(self.election_event_id),
            name: kind.name().to_string(),
            media_type: kind.media_type().to_string(),
            size: i64::try_from(upload.size())?,
            annotations: Some(annotations),
        });
        self.uploader.send(upload).await?;
        Ok(id)
    }

    async fn add_row(&mut self, row: ResultsRow<'a>, ids: Option<DocumentIds>) -> Result<()> {
        self.rows.push((row, ids));
        if self.rows.len() >= SAVE_BATCH_ROWS {
            self.write_batch().await?;
        }
        Ok(())
    }

    async fn write_batch(&mut self) -> Result<()> {
        let TallyResults {
            hasura_transaction,
            tenant_id,
            election_event_id,
            results_event_id,
            ..
        } = *self.tally;
        for documents in self.documents.chunks(RESULTS_DOCUMENTS_BATCH_ROWS) {
            insert_documents(hasura_transaction, documents).await?;
        }
        self.documents.clear();

        let documents = documents_of(&self.rows);
        let mut contests = vec![];
        let mut area_contests = vec![];
        let mut election_areas = vec![];
        for ((row, ids), documents) in self.rows.iter().zip(&documents) {
            match row {
                ResultsRow::Election {
                    election_id,
                    json_hash,
                } => {
                    update_results_election_documents(
                        hasura_transaction,
                        tenant_id,
                        results_event_id,
                        election_event_id,
                        &election_id.to_string(),
                        documents,
                        json_hash,
                    )
                    .await?
                }
                ResultsRow::Contest {
                    election_id,
                    contest_id,
                } => {
                    let key = (
                        self.tenant_id,
                        self.election_event_id,
                        *election_id,
                        *contest_id,
                    );
                    let id = single_row_id(&self.contest_ids, &key, "results_contest")?;
                    contests.push((id, documents));
                }
                ResultsRow::AreaContest {
                    election_id,
                    contest_id,
                    area_id,
                } => {
                    let key = (
                        self.tenant_id,
                        self.election_event_id,
                        *election_id,
                        *contest_id,
                        *area_id,
                    );
                    let id = single_row_id(&self.area_contest_ids, &key, "results_area_contest")?;
                    area_contests.push((id, documents));
                }
                ResultsRow::ElectionArea {
                    election_id,
                    area_id,
                    area_name,
                    blank_ballots,
                    blank_ballots_percent,
                } => election_areas.push(ResultsElectionAreaDocuments {
                    tenant_id: self.tenant_id,
                    results_event_id: self.results_event_id,
                    election_event_id: self.election_event_id,
                    election_id: *election_id,
                    area_id: *area_id,
                    area_name: area_name.to_string(),
                    documents: ids.map(|_| documents.clone()),
                    blank_ballots: *blank_ballots,
                    blank_ballots_percent: *blank_ballots_percent,
                }),
            }
        }
        update_results_contest_documents_by_id(
            hasura_transaction,
            tenant_id,
            election_event_id,
            results_event_id,
            &contests,
        )
        .await?;
        update_results_area_contest_documents_by_id(
            hasura_transaction,
            tenant_id,
            election_event_id,
            results_event_id,
            &area_contests,
        )
        .await?;
        insert_results_election_areas_documents(hasura_transaction, &election_areas).await?;
        self.written.append(&mut self.rows);
        Ok(())
    }

    /// Writes the last batch and waits for the uploads. Returns every row it
    /// wrote.
    async fn finish(mut self) -> Result<(Vec<RowDocuments<'a>>, UploadTotals)> {
        self.write_batch().await?;
        let uploaded = self.uploader.finish().await?;
        Ok((self.written, uploaded))
    }
}

/// The hash of an election's results that its results row keeps.
fn election_json_hash(election_folder: &Path) -> Result<String> {
    let path = ResultDocumentKind::Json.path(election_folder);
    let content = fs::read(&path)
        .with_context(|| format!("Failed to read the file at {}", path.display()))?;
    hash_b64(&content).map_err(|err| anyhow!("Error hashing json: {err:?}"))
}

/// The id of the one row of `table` that has `key`.
fn single_row_id<K: std::hash::Hash + Eq, I: Copy>(
    ids: &HashMap<K, Vec<I>>,
    key: &K,
    table: &str,
) -> Result<I> {
    match ids.get(key).map(Vec::as_slice) {
        Some([id]) => Ok(*id),
        Some([_, _, ..]) => Err(anyhow!("Too many affected rows in table {table}")),
        Some([]) | None => Err(anyhow!("Rows not found in table {table}")),
    }
}

/// Inserts the document rows of the two archives, given with their sizes, and
/// lists them in the results event.
async fn save_archive_documents(
    tally: &TallyResults<'_>,
    (original_id, original_size): (Uuid, u64),
    (renamed_id, renamed_size): (Uuid, u64),
) -> Result<ResultDocuments> {
    let tenant_id = parse_uuid_v4(tally.tenant_id)?;
    let election_event_id = parse_uuid_v4(tally.election_event_id)?;
    let document = |id: Uuid, size: u64| -> Result<NewDocument> {
        Ok(NewDocument {
            id,
            tenant_id,
            election_event_id: Some(election_event_id),
            name: TALLY_ARCHIVE_NAME.to_string(),
            media_type: TALLY_ARCHIVE_MEDIA_TYPE.to_string(),
            size: i64::try_from(size)?,
            annotations: None,
        })
    };
    insert_documents(
        tally.hasura_transaction,
        &[
            document(original_id, original_size)?,
            document(renamed_id, renamed_size)?,
        ],
    )
    .await?;
    let documents = ResultDocuments {
        json: None,
        pdf: None,
        html: None,
        tar_gz: Some(renamed_id.to_string()),
        tar_gz_original: Some(original_id.to_string()),
        tar_gz_pdfs: None,
        all_areas_html: None,
        all_areas_json: None,
    };
    update_results_event_documents(
        tally.hasura_transaction,
        tally.tenant_id,
        tally.results_event_id,
        tally.election_event_id,
        &documents,
    )
    .await?;
    Ok(documents)
}

/// Writes to the tally's SQLite database the documents of its results rows
/// and of its archives, as the results tables have them.
#[instrument(err, skip_all, fields(rows = rows.len()))]
async fn save_documents_to_sqlite(
    sqlite_transaction: &SqliteTransaction<'_>,
    tenant_id: &str,
    results_event_id: &str,
    election_event_id: &str,
    rows: &[RowDocuments<'_>],
    archives: &ResultDocuments,
) -> Result<()> {
    let has_area_contests = rows
        .iter()
        .any(|(row, _)| matches!(row, ResultsRow::AreaContest { .. }));
    let area_contest_ids = if has_area_contests {
        get_results_area_contest_rowids_sqlite(sqlite_transaction, results_event_id)?
    } else {
        HashMap::new()
    };
    for batch in rows.chunks(SAVE_BATCH_ROWS) {
        let documents = documents_of(batch);
        let mut area_contests = vec![];
        let mut election_areas = vec![];
        for ((row, ids), documents) in batch.iter().zip(&documents) {
            match row {
                ResultsRow::Election {
                    election_id,
                    json_hash,
                } => {
                    update_results_election_documents_sqlite(
                        sqlite_transaction,
                        tenant_id,
                        results_event_id,
                        election_event_id,
                        &election_id.to_string(),
                        documents,
                        json_hash,
                    )
                    .await?
                }
                ResultsRow::Contest {
                    election_id,
                    contest_id,
                } => {
                    update_results_contest_documents_sqlite(
                        sqlite_transaction,
                        tenant_id,
                        results_event_id,
                        election_event_id,
                        &election_id.to_string(),
                        &contest_id.to_string(),
                        documents,
                    )
                    .await?
                }
                ResultsRow::AreaContest {
                    election_id,
                    contest_id,
                    area_id,
                } => {
                    let key = (
                        tenant_id.to_string(),
                        election_event_id.to_string(),
                        election_id.to_string(),
                        contest_id.to_string(),
                        area_id.to_string(),
                    );
                    let id = single_row_id(&area_contest_ids, &key, "results_area_contest")?;
                    area_contests.push((id, documents));
                }
                ResultsRow::ElectionArea {
                    election_id,
                    area_id,
                    area_name,
                    blank_ballots,
                    blank_ballots_percent,
                } => election_areas.push((
                    election_id.to_string(),
                    area_id.to_string(),
                    *area_name,
                    ids.map(|_| documents),
                    blank_ballots.map(i64::from),
                    blank_ballots_percent.map(NotNan::new).transpose()?,
                )),
            }
        }
        update_results_area_contest_documents_by_rowid_sqlite(sqlite_transaction, &area_contests)?;
        if election_areas.is_empty() {
            continue;
        }
        let election_areas: Vec<ResultsElectionAreaSqliteRow<'_>> = election_areas
            .iter()
            .map(
                |(election_id, area_id, area_name, documents, blank_ballots, percent)| {
                    ResultsElectionAreaSqliteRow {
                        tenant_id,
                        results_event_id,
                        election_event_id,
                        election_id,
                        area_id,
                        area_name,
                        documents: *documents,
                        blank_ballots: *blank_ballots,
                        blank_ballots_percent: *percent,
                    }
                },
            )
            .collect();
        create_results_election_areas_sqlite(sqlite_transaction, &election_areas)?;
    }
    update_results_event_documents_sqlite(
        sqlite_transaction,
        tenant_id,
        results_event_id,
        election_event_id,
        archives,
    )?;
    Ok(())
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

/// [`is_exact_zero_initialization_result`] for the results of a tally, read
/// a chunk of reports at a time.
fn is_exact_zero_initialization(
    elections: &[ElectionResults<'_>],
    tenant: &str,
    event: &str,
    post: &str,
) -> Result<bool> {
    let [election] = elections else {
        return Ok(false);
    };
    for reports in election.chunks() {
        let result = ElectionReportDataComputed {
            reports: reports?,
            ..election.summary()
        };
        if !is_exact_zero_initialization_result(&[result], tenant, event, post) {
            return Ok(false);
        }
    }
    Ok(election.report_count() > 0)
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
    elections: &[ElectionResults<'_>],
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
                && is_exact_zero_initialization(elections, tenant_id, event_id, post)?,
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

/// Holds the tally's reports when the action that issues them needs
/// signatures.
async fn hold_reports_to_sign(
    tally: &TallyResults<'_>,
    report_type: &ReportType,
    execution_complete: bool,
) -> Result<()> {
    let Some(action) = tally_signing_action(report_type) else {
        return Ok(());
    };
    let (tx, tenant_id, election_event_id) = (
        tally.hasura_transaction,
        tally.tenant_id,
        tally.election_event_id,
    );
    let needs_approval = tally_report_needs_approval(
        tx,
        tenant_id,
        election_event_id,
        tally.tally_session_id,
        &tally.tally_type,
        action,
        tally.elections,
        execution_complete,
    )
    .await?;
    if !needs_approval {
        return Ok(());
    }
    let renderer = ChromiumReportRenderer {
        options: tally_pdf_options(tally.folder)?.map(PrintToPdfOptionsLocal::from_pdf_options),
    };
    let requester =
        tally_requester(tx, tenant_id, election_event_id, tally.tally_session_id).await?;
    hold_tally_reports(
        tx,
        &TallyPost::of(tally.elections, &tally.reports_policy),
        tenant_id,
        election_event_id,
        tally.results_event_id,
        tally.folder,
        &tally.tally_type,
        &S3RevisionStore,
        &renderer,
        &requester,
    )
    .await?;
    Ok(())
}

/// The folder of the tally's rendered reports.
fn reports_folder(base_path: &Path) -> PathBuf {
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
    base_tally_path: &Path,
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
    /// The Posts of a tally. Their countries are listed when the tally
    /// renders a report for each one.
    fn of(
        elections: &[ElectionResults<'_>],
        reports_policy: &TallyReportsPolicy,
    ) -> Vec<TallyPost> {
        elections
            .iter()
            .map(|election| {
                let mut area_ids: Vec<String> = match reports_policy {
                    TallyReportsPolicy::ALL => election
                        .contests()
                        .flat_map(|contest| &contest.area_list)
                        .map(|area| area.id.to_string())
                        .collect(),
                    TallyReportsPolicy::NO_AREA_REPORTS => vec![],
                };
                area_ids.sort();
                area_ids.dedup();
                TallyPost {
                    election_id: election.election().id.to_string(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;
    use velvet::pipes::do_tally::{ContestResult, ExtendedMetricsContest};
    use velvet::pipes::generate_reports::BasicArea;

    fn uuid(kind: u32, index: usize) -> Uuid {
        Uuid::parse_str(&format!("{kind:08x}-0000-4000-8000-{index:012x}")).unwrap()
    }

    fn report(election_id: &str, area_id: Option<&str>) -> ReportDataComputed {
        ReportDataComputed {
            election_name: String::new(),
            election_alias: String::new(),
            election_id: election_id.to_string(),
            election_event_id: String::new(),
            tenant_id: String::new(),
            contest: Some(Contest::default()),
            contest_result: None,
            election_description: String::new(),
            election_dates: None,
            election_annotations: HashMap::new(),
            election_event_annotations: HashMap::new(),
            area: area_id.map(|id| BasicArea {
                id: id.to_string(),
                name: format!("Area {id}"),
            }),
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

    #[test]
    fn a_reports_files_are_stored_with_their_names_and_media_types() {
        let folder = Path::new("election__1");
        let files: Vec<(PathBuf, &str, &str)> = ResultDocumentKind::ALL
            .iter()
            .map(|kind| (kind.path(folder), kind.name(), kind.media_type()))
            .collect();
        let expected = [
            ("report.pdf", "report.pdf", "application/pdf"),
            ("report.json", "report.json", "application/json"),
            ("report.html", "report.html", "text/html"),
            (
                "all_areas/all_areas_results.html",
                "all_areas_results.html",
                "text/html",
            ),
            (
                "all_areas/all_areas_results.json",
                "all_areas_results.json",
                "text/html",
            ),
        ]
        .map(|(path, name, media_type)| (folder.join(path), name, media_type));
        assert_eq!(files, expected);
        assert_eq!(
            ResultDocumentKind::REPORT[..],
            ResultDocumentKind::ALL[..3],
            "a contest or an area has no report of all its areas"
        );
    }

    #[test]
    fn each_document_is_listed_under_its_kind() {
        let mut ids = DocumentIds::default();
        assert_eq!(ids.to_documents(), ResultDocuments::default());
        for (index, kind) in ResultDocumentKind::ALL.into_iter().enumerate() {
            ids.set(kind, uuid(1, index));
        }
        let id = |index| Some(uuid(1, index).to_string());
        assert_eq!(
            ids.to_documents(),
            ResultDocuments {
                pdf: id(0),
                json: id(1),
                html: id(2),
                all_areas_html: id(3),
                all_areas_json: id(4),
                ..Default::default()
            }
        );
    }

    #[test]
    fn documents_are_written_to_exactly_one_row() {
        let ids = HashMap::from([("one", vec![1]), ("two", vec![1, 2]), ("none", vec![])]);
        assert_eq!(single_row_id(&ids, &"one", "t").unwrap(), 1);
        for (key, expected) in [
            ("two", "Too many affected rows in table t"),
            ("none", "Rows not found in table t"),
            ("missing", "Rows not found in table t"),
        ] {
            let error = single_row_id(&ids, &key, "t").unwrap_err();
            assert_eq!(error.to_string(), expected);
        }
    }

    #[test]
    fn an_elections_results_are_hashed_and_must_be_there() {
        let folder = tempfile::tempdir().unwrap();
        let error = election_json_hash(folder.path()).unwrap_err();
        assert!(error.to_string().contains(OUTPUT_JSON), "{error:#}");
        fs::write(folder.path().join(OUTPUT_JSON), "{}").unwrap();
        assert_eq!(
            election_json_hash(folder.path()).unwrap(),
            hash_b64(b"{}").unwrap()
        );
    }

    fn area_report(area_id: Uuid, total_votes: u64, blank: Option<u64>) -> ReportDataComputed {
        ReportDataComputed {
            contest_result: Some(ContestResult {
                total_votes,
                extended_metrics: blank.map(|total_blank_ballots| ExtendedMetricsContest {
                    total_blank_ballots,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..report("election", Some(&area_id.to_string()))
        }
    }

    #[test]
    fn an_areas_blank_ballots_are_those_of_its_first_report() {
        let (election, other_election) = (uuid(1, 1), uuid(1, 2));
        let [counted, uncounted, empty, too_many, missing] = [1, 2, 3, 4, 5].map(|n| uuid(2, n));
        let mut blank_ballots = AreaBlankBallots::default();
        let reports = [
            report("election", None),
            area_report(counted, 40, Some(10)),
            area_report(uncounted, 40, None),
            area_report(counted, 100, Some(1)),
            area_report(empty, 0, Some(0)),
            area_report(uncounted, 40, Some(5)),
            area_report(too_many, 1, Some(1 << 31)),
        ];
        for chunk in reports.chunks(2) {
            blank_ballots.add_reports(election, chunk).unwrap();
        }
        blank_ballots
            .add_reports(other_election, &[area_report(counted, 5, Some(5))])
            .unwrap();

        let of_area = |election, area| blank_ballots.of_area(election, area).unwrap();
        assert_eq!(of_area(election, counted), (Some(10), Some(0.25)));
        assert_eq!(of_area(other_election, counted), (Some(5), Some(1.0)));
        assert_eq!(of_area(election, uncounted), (None, None));
        assert_eq!(of_area(election, empty), (Some(0), Some(0.0)));
        assert_eq!(of_area(election, missing), (None, None));
        let error = blank_ballots.of_area(election, too_many).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Area {too_many}: blank ballots (2147483648) does not fit the results tables")
        );
        assert!(blank_ballots
            .add_reports(election, &[report("election", Some("not an id"))])
            .is_err());
    }

    const TENANT: &str = "tenant";
    const EVENT: &str = "event";
    const RESULTS: &str = "results";

    /// A tally's database with an election, `contests` contests and
    /// `area_contests` areas in each one.
    fn database(contests: usize, area_contests: usize) -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE results_event (
                    id TEXT, tenant_id TEXT, election_event_id TEXT, documents TEXT);
                 CREATE TABLE results_election (
                    tenant_id TEXT, election_event_id TEXT, results_event_id TEXT,
                    election_id TEXT, documents TEXT, annotations TEXT);
                 CREATE TABLE results_contest (
                    tenant_id TEXT, election_event_id TEXT, results_event_id TEXT,
                    election_id TEXT, contest_id TEXT, documents TEXT);
                 CREATE TABLE results_area_contest (
                    tenant_id TEXT, election_event_id TEXT, results_event_id TEXT,
                    election_id TEXT, contest_id TEXT, area_id TEXT, documents TEXT);
                 INSERT INTO results_event VALUES ('results', 'tenant', 'event', NULL);",
            )
            .unwrap();
        let election_id = uuid(1, 0).to_string();
        let row = [TENANT, EVENT, RESULTS, &election_id];
        connection
            .execute(
                "INSERT INTO results_election VALUES (?1, ?2, ?3, ?4, NULL, '{\"kept\": 1}')",
                row,
            )
            .unwrap();
        for contest in 0..contests {
            let contest_id = uuid(2, contest).to_string();
            let row = [TENANT, EVENT, RESULTS, &election_id, &contest_id];
            connection
                .execute(
                    "INSERT INTO results_contest VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                    row,
                )
                .unwrap();
            for area in 0..area_contests {
                let area_id = uuid(3, area).to_string();
                let row = [TENANT, EVENT, RESULTS, &election_id, &contest_id, &area_id];
                connection
                    .execute(
                        "INSERT INTO results_area_contest VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
                        row,
                    )
                    .unwrap();
            }
        }
        connection
    }

    /// A row's only document, its JSON.
    fn json_document(id: Uuid) -> Option<DocumentIds> {
        let mut ids = DocumentIds::default();
        ids.set(ResultDocumentKind::Json, id);
        Some(ids)
    }

    fn json_document_of(documents: Option<String>) -> Option<Uuid> {
        let documents: ResultDocuments = serde_json::from_str(&documents?).unwrap();
        let id = documents.json.clone().unwrap();
        assert_eq!(
            documents,
            ResultDocuments {
                json: Some(id.clone()),
                ..Default::default()
            }
        );
        Some(Uuid::parse_str(&id).unwrap())
    }

    async fn save_to(connection: &mut Connection, rows: &[RowDocuments<'_>]) -> Result<()> {
        let transaction = connection.transaction()?;
        let archives = ResultDocuments {
            tar_gz: Some("renamed".to_string()),
            ..Default::default()
        };
        save_documents_to_sqlite(&transaction, TENANT, RESULTS, EVENT, rows, &archives).await?;
        transaction.commit()?;
        Ok(())
    }

    #[tokio::test]
    async fn the_sqlite_database_lists_the_documents_of_each_row() {
        let (contests, areas) = (2, SAVE_BATCH_ROWS / 2 + 30);
        let election_id = uuid(1, 0);
        let mut rows: Vec<RowDocuments<'_>> = vec![(
            ResultsRow::Election {
                election_id,
                json_hash: "the hash".to_string(),
            },
            json_document(uuid(11, 0)),
        )];
        for contest in 0..contests {
            let contest_id = uuid(2, contest);
            rows.push((
                ResultsRow::Contest {
                    election_id,
                    contest_id,
                },
                json_document(uuid(12, contest)),
            ));
            for area in 0..areas {
                rows.push((
                    ResultsRow::AreaContest {
                        election_id,
                        contest_id,
                        area_id: uuid(3, area),
                    },
                    json_document(uuid(13, contest * areas + area)),
                ));
            }
        }
        for area in 0..areas {
            rows.push((
                ResultsRow::ElectionArea {
                    election_id,
                    area_id: uuid(3, area),
                    area_name: "An area",
                    blank_ballots: (area == 1).then_some(3),
                    blank_ballots_percent: (area == 1).then_some(0.5),
                },
                (area != 2).then(|| json_document(uuid(14, area))).flatten(),
            ));
        }
        let mut connection = database(contests, areas);
        save_to(&mut connection, &rows).await.unwrap();

        let documents = |query: &str, ids: &[&dyn rusqlite::ToSql]| {
            let documents = connection
                .query_row(query, ids, |row| row.get::<_, Option<String>>(0))
                .unwrap();
            json_document_of(documents)
        };
        assert_eq!(
            documents("SELECT documents FROM results_election", &[]),
            Some(uuid(11, 0))
        );
        let annotations: String = connection
            .query_row("SELECT annotations FROM results_election", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&annotations).unwrap(),
            json!({"kept": 1, "results_hash": "the hash"})
        );
        for contest in 0..contests {
            let contest_id = uuid(2, contest).to_string();
            assert_eq!(
                documents(
                    "SELECT documents FROM results_contest WHERE contest_id = ?1",
                    &[&contest_id]
                ),
                Some(uuid(12, contest))
            );
            for area in 0..areas {
                assert_eq!(
                    documents(
                        "SELECT documents FROM results_area_contest
                         WHERE contest_id = ?1 AND area_id = ?2",
                        &[&contest_id, &uuid(3, area).to_string()]
                    ),
                    Some(uuid(13, contest * areas + area))
                );
            }
        }
        let mut statement = connection
            .prepare(
                "SELECT area_id, name, documents, blank_ballots, blank_ballots_percent
                 FROM results_election_area ORDER BY area_id",
            )
            .unwrap();
        let election_areas = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<f64>>(4)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(election_areas.len(), areas);
        for (area, (area_id, name, documents, count, percent)) in
            election_areas.into_iter().enumerate()
        {
            assert_eq!(area_id, uuid(3, area).to_string());
            assert_eq!(name, "An area");
            assert_eq!(
                json_document_of(documents),
                (area != 2).then(|| uuid(14, area))
            );
            let expected = if area == 1 {
                (Some(3), Some(0.5))
            } else {
                (None, None)
            };
            assert_eq!((count, percent), expected);
        }
        let archives: String = connection
            .query_row("SELECT documents FROM results_event", [], |row| row.get(0))
            .unwrap();
        let archives: ResultDocuments = serde_json::from_str(&archives).unwrap();
        assert_eq!(archives.tar_gz.as_deref(), Some("renamed"));
    }

    #[tokio::test]
    async fn a_row_missing_in_the_sqlite_database_fails_and_writes_nothing() {
        let (election_id, contest_id) = (uuid(1, 0), uuid(2, 0));
        let mut connection = database(1, 1);
        let rows = [
            (
                ResultsRow::Contest {
                    election_id,
                    contest_id,
                },
                json_document(uuid(12, 0)),
            ),
            (
                ResultsRow::AreaContest {
                    election_id,
                    contest_id,
                    area_id: uuid(3, 1),
                },
                json_document(uuid(13, 0)),
            ),
        ];
        let error = save_to(&mut connection, &rows).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "Rows not found in table results_area_contest"
        );
        let documents: Option<String> = connection
            .query_row("SELECT documents FROM results_contest", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(documents, None);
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
        let mut exact = ElectionReportDataComputed {
            election_id: post.to_owned(),
            area: None,
            census: 0,
            total_votes: 0,
            blank_ballots: None,
            reports: vec![ReportDataComputed {
                tenant_id: tenant.to_owned(),
                election_event_id: event.to_owned(),
                contest_result: Some(Default::default()),
                ..report(post, None)
            }],
        };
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

    fn named_contest(id: &str, name: &str, alias: Option<&str>) -> Contest {
        let translated = |text: &str| HashMap::from([("en".to_string(), Some(text.to_string()))]);
        Contest {
            id: id.to_string(),
            name: Some(name.to_string()),
            name_i18n: Some(translated(name)),
            alias_i18n: alias.map(translated),
            ..Default::default()
        }
    }

    fn ids_map_of(
        election_id: &str,
        (name, alias): (&str, &str),
        contest: &Contest,
    ) -> HashMap<String, String> {
        let election = ReportNames {
            election_id: election_id.to_string(),
            election_name: name,
            election_alias: alias,
            contests: vec![contest],
        };
        generate_ids_map(&[election], &[], "en")
    }

    #[test]
    fn an_areas_folder_is_renamed_with_the_first_characters_of_its_name() {
        let area = |id: &str, name: Option<&str>| Area {
            id: id.to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            name: name.map(str::to_string),
            description: None,
            r#type: None,
            parent_id: None,
            presentation: None,
        };
        let long_name = "A name of more than thirty characters";
        let areas = [
            area("1", Some("North")),
            area("2", Some(long_name)),
            area("3", None),
        ];
        assert_eq!(
            generate_ids_map(&[], &areas, "en"),
            HashMap::from([
                ("1".to_string(), "North__1".to_string()),
                (
                    "2".to_string(),
                    "A name of more than thirty cha__2".to_string()
                ),
            ])
        );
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
        let contest = named_contest(&contest_id, &long_name, None);
        let map = ids_map_of(&election_id, (&long_name, ""), &contest);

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
    // later in FolderRenamer via sanitize_filename.
    #[test]
    fn test_generate_ids_map_name_is_preserved_verbatim() {
        let election_id = "a1b2c3d4-0000-0000-0000-000000000000".to_string();
        let contest_id = "b2c3d4e5-0000-0000-0000-000000000001".to_string();
        let contest = named_contest(&contest_id, "Contest (Round 1)", None);
        let map = ids_map_of(&election_id, ("My Election 2024!", ""), &contest);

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
        let contest = named_contest(&contest_id, "", None);
        let map = ids_map_of(&election_id, ("", ""), &contest);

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
        let contest = named_contest(&contest_id, "Contest Name", Some("Contest Alias"));
        let map = ids_map_of(&election_id, ("My Election", "my-election"), &contest);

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
        let contest = named_contest(&contest_id, "Contest Name", None);
        let map = ids_map_of(&election_id, ("My Election", "my-election"), &contest);

        let contest_folder = map.get(&contest_id).unwrap();
        assert!(
            contest_folder.starts_with("Contest Name"),
            "expected name in contest folder when no alias, got: {contest_folder}"
        );
    }
}
